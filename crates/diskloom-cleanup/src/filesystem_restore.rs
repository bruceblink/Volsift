//! Single-entry, separately confirmed durable restore-attempt contract.
//! The direct-distribution executor consumes a separately confirmed attempt.
//! The native rename never grants OS authority. A historical inode is not proof against reuse.

use super::super::super::super::{
    AbsoluteChain, CandidateStamp, FilesystemError, PinnedDir, RelativeChain, relative_names,
    require_absent, verify_disjoint,
};
use super::super::super::{
    Budget, EntryObservation, Identities, Inventory, PROJECT_MARKERS, PlanLimits,
    PlanPreflightError, Walker, object_key, observe_entry,
};
use super::super::{
    ConfiguredJournalStore, FileSink, ItemRecord, JournalError, JournalItemState, JournalReport,
    MAX_JOURNAL_BYTES, Sink, chain_overlaps, create_file_sink, digest, frame, open_file_sink,
    open_historical, private_store,
};
use super::{
    LockedRestoreHistory, MAX_CONTINUATION_ATTEMPTS, MAX_RESTORE_HISTORY_BYTES,
    RecoveryAccessBackend, RecoveryDisposition, RecoveryError, RecoveryRequest, RecoveryReview,
    check_active, check_cancel, component_budget, context, observe,
};
use crate::{
    CancellationToken,
    access::{CleanupAccessError, CleanupSession, FinalDecision, RequestKey, ScopeRole},
};
use diskloom_rules::classify_directory;
use rustix::fs::{self, FileType};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsStr,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};
use uuid::Uuid;

/// Fresh, descriptive request to prepare one restoration attempt.
/// The previously approved reconciliation does not authorize restoration.
#[derive(Clone, PartialEq, Eq)]
pub struct RestoreRequest {
    pub(super) authorization: RecoveryRequest,
    pub(super) reviewed: RecoveryReview,
    index: usize,
    pub(super) continuation: Option<ContinuationBinding>,
}

impl RestoreRequest {
    /// Bind a new request ID and one eligible item from the prior review.
    /// Refuse a review with unresolved missing or conflicting entries.
    pub fn new(
        key: RequestKey,
        reviewed: &RecoveryReview,
        index: usize,
    ) -> Result<Self, RestoreError> {
        if key.session_id.is_nil()
            || key.request_id.is_nil()
            || key.request_id == reviewed.request.key.request_id
            || reviewed.restore_history().is_some()
            || reviewed.entries.iter().any(|e| {
                matches!(
                    e.disposition,
                    RecoveryDisposition::Missing | RecoveryDisposition::Conflict
                )
            })
            || !reviewed.entries.iter().any(|e| {
                e.source_index == index
                    && e.disposition == RecoveryDisposition::ObservedInQuarantine
            })
        {
            return Err(RestoreError::InvalidRequest);
        }
        let mut authorization = reviewed.request.clone();
        authorization.key = key;
        Ok(Self {
            authorization,
            reviewed: reviewed.clone(),
            index,
            continuation: None,
        })
    }

    /// Explicitly select one additional candidate after a fresh, conflict-free
    /// review of an entirely successful historical restore prefix. The fixed
    /// V1 attempt is immutable; this request does not authorize a move.
    pub fn continuation(
        key: RequestKey,
        reviewed: &RecoveryReview,
        index: usize,
    ) -> Result<Self, RestoreError> {
        if key.session_id.is_nil()
            || key.request_id.is_nil()
            || key.request_id == reviewed.request.key.request_id
            || !reviewed
                .continuation_indices()
                .any(|candidate| candidate == index)
        {
            return Err(RestoreError::InvalidRequest);
        }
        let previous = reviewed
            .continuations
            .last()
            .or(reviewed.restore_history.as_ref())
            .ok_or(RestoreError::InvalidRequest)?;
        let sequence = u8::try_from(reviewed.continuations.len() + 1)
            .map_err(|_| RestoreError::InvalidRequest)?;
        if reviewed
            .restore_ids()
            .any(|id| id == key.request_id || id == reviewed.request.key.request_id)
        {
            return Err(RestoreError::InvalidRequest);
        }
        let mut authorization = reviewed.request.clone();
        authorization.key = key;
        Ok(Self {
            authorization,
            reviewed: reviewed.clone(),
            index,
            continuation: Some(ContinuationBinding {
                sequence,
                previous_sha256: previous.sha256().to_owned(),
            }),
        })
    }

    /// Sequence of the separately approved continuation; None is the original V1 attempt.
    pub fn continuation_sequence(&self) -> Option<u8> {
        self.continuation.as_ref().map(|binding| binding.sequence)
    }

    /// Fresh root-selection request; not an OS write grant.
    pub fn authorization(&self) -> &RecoveryRequest {
        &self.authorization
    }

    /// Original report index selected for the new attempt.
    pub fn source_index(&self) -> usize {
        self.index
    }
}

/// Exact current metadata review presented for a separate restore confirmation.
#[derive(Clone, PartialEq, Eq)]
pub struct RestorePreview {
    request: RestoreRequest,
    metadata_sha256: String,
    bytes: u64,
    entries: u64,
    rule_id: String,
}

impl RestorePreview {
    /// The exact request and selected index.
    pub fn request(&self) -> &RestoreRequest {
        &self.request
    }
    /// Native original and quarantine paths for this selected entry.
    pub fn paths(&self) -> (&Path, &Path) {
        let entry = self
            .request
            .reviewed
            .entries
            .iter()
            .find(|e| e.source_index == self.request.index)
            .expect("validated selection");
        (&entry.source, &entry.quarantine)
    }
    /// SHA-256 of the current bounded metadata inventory, not file contents.
    pub fn metadata_sha256(&self) -> &str {
        &self.metadata_sha256
    }
    /// Logical bytes and descendant entry count.
    pub fn statistics(&self) -> (u64, u64) {
        (self.bytes, self.entries)
    }
    /// Current rule identifier checked at the original parent.
    pub fn rule_id(&self) -> &str {
        &self.rule_id
    }
}

/// A separate trusted restore-confirmation interaction, in addition to the
/// two fresh native selections and leases. No production backend is supplied.
pub trait RestoreAccessBackend: RecoveryAccessBackend {
    /// Ask the user to approve this exact single-entry restore preview.
    /// Never interpret a reconciliation approval or IPC boolean as approval.
    fn confirm_restore(
        &mut self,
        preview: &RestorePreview,
    ) -> Result<FinalDecision, CleanupAccessError>;
}

/// Outcome of a fresh location/metadata observation after a durable intent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreOutcome {
    /// The recorded object was observed at the original path and synced.
    ObservedRestored,
    /// The object still matches the quarantine observation, source absent.
    ObservedNotRestored,
    /// Location, identity, metadata or durability could not be established.
    Unknown,
}

/// Read-only disposition of the restore sidecar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreState {
    /// New confirmation persisted, no restore intent yet.
    Prepared,
    /// Intent persisted; result not yet established in this live attempt.
    InFlight,
    /// Historical attempt ended before recording an intent.
    InterruptedBeforeIntent,
    /// Recorded positive observed result.
    Restored,
    /// Recorded observation of object still in quarantine.
    NotRestored,
    /// Unresolved intent or explicit unknown result. Never auto-retry.
    Uncertain,
}

/// Fail-closed restoration contract error.
#[derive(Debug, thiserror::Error)]
pub enum RestoreError {
    /// Not a fresh single-item request from a conflict-free review.
    #[error("invalid restore request")]
    InvalidRequest,
    /// The live endpoints, inventory or selected rule no longer agree.
    #[error("restore observation changed or is unsafe")]
    ObservationChanged,
    /// The fixed per-operation sidecar already exists.
    #[error("restore attempt already exists; reconcile independently")]
    AlreadyAttempted,
    /// Historical or durable store checks failed.
    #[error(transparent)]
    Journal(#[from] JournalError),
    /// Root, scope, review or context checks failed.
    #[error(transparent)]
    Recovery(#[from] RecoveryError),
    /// A fresh selection or final restore consent failed.
    #[error(transparent)]
    Access(#[from] CleanupAccessError),
    /// Handle-relative filesystem check failed.
    #[error(transparent)]
    Filesystem(#[from] FilesystemError),
    /// Bounded metadata inventory check failed.
    #[error(transparent)]
    Preflight(#[from] PlanPreflightError),
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ContinuationBinding {
    pub(super) sequence: u8,
    pub(super) previous_sha256: String,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreManifest {
    operation_id: Uuid,
    journal_sha256: String,
    review_request_id: Uuid,
    session_id: Uuid,
    request_id: Uuid,
    item: ItemRecord,
    metadata_sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    continuation: Option<ContinuationBinding>,
}

impl RestoreManifest {
    fn version(&self) -> u32 {
        if self.continuation.is_some() { 2 } else { 1 }
    }

    fn validate(&self, historical: &JournalReport) -> Result<(), JournalError> {
        let hash = |s: &str| {
            s.len() == 64
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        let item_pos = historical
            .manifest
            .items
            .iter()
            .position(|i| i == &self.item);
        if !historical.reopened
            || self.operation_id != historical.manifest.operation_id
            || historical.historical_sha256.as_deref() != Some(self.journal_sha256.as_str())
            || !hash(&self.journal_sha256)
            || !hash(&self.metadata_sha256)
            || self.continuation.as_ref().is_some_and(|binding| {
                binding.sequence == 0
                    || binding.sequence > MAX_CONTINUATION_ATTEMPTS
                    || !hash(&binding.previous_sha256)
            })
            || self.review_request_id.is_nil()
            || self.session_id.is_nil()
            || self.request_id.is_nil()
            || self.request_id == self.review_request_id
            || self.request_id == historical.manifest.request_id
            || self.review_request_id == historical.manifest.request_id
            || !item_pos.is_some_and(|pos| {
                matches!(
                    historical.states[pos],
                    JournalItemState::Moved
                        | JournalItemState::InFlight
                        | JournalItemState::Uncertain
                )
            })
        {
            return Err(JournalError::InvalidLog);
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum RestoreEvent {
    Create { manifest: Box<RestoreManifest> },
    Intent,
    Result { outcome: RestoreOutcome },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreRecord {
    version: u32,
    sequence: u64,
    previous: Option<String>,
    event: RestoreEvent,
}

/// Validated, descriptive restore-sidecar report. Not a restore permit.
pub struct DurableRestoreReport {
    manifest: RestoreManifest,
    state: RestoreState,
}

impl DurableRestoreReport {
    /// Original operation.
    pub fn operation_id(&self) -> Uuid {
        self.manifest.operation_id
    }
    /// Original item index.
    pub fn source_index(&self) -> usize {
        self.manifest.item.index
    }
    /// Fresh restore request identity.
    pub fn request_key(&self) -> RequestKey {
        RequestKey {
            session_id: self.manifest.session_id,
            request_id: self.manifest.request_id,
        }
    }
    pub(super) fn review_request_id(&self) -> Uuid {
        self.manifest.review_request_id
    }
    /// Sequence of a continuation, or None for the unchanged V1 format.
    pub fn continuation_sequence(&self) -> Option<u8> {
        self.manifest
            .continuation
            .as_ref()
            .map(|binding| binding.sequence)
    }
    /// Exact historical journal digest.
    pub fn journal_sha256(&self) -> &str {
        &self.manifest.journal_sha256
    }
    /// Current reviewed metadata digest.
    pub fn metadata_sha256(&self) -> &str {
        &self.manifest.metadata_sha256
    }
    /// Original and quarantine paths.
    pub fn paths(&self) -> (PathBuf, PathBuf) {
        (
            self.manifest.item.source.to_path(),
            self.manifest.item.destination.to_path(),
        )
    }
    /// Recorded disposition. Reopening cannot resume a writer.
    pub fn state(&self) -> RestoreState {
        self.state
    }
}

fn outcome_state(outcome: RestoreOutcome) -> RestoreState {
    match outcome {
        RestoreOutcome::ObservedRestored => RestoreState::Restored,
        RestoreOutcome::ObservedNotRestored => RestoreState::NotRestored,
        RestoreOutcome::Unknown => RestoreState::Uncertain,
    }
}

pub(super) fn read_restore(
    bytes: &[u8],
    historical: &JournalReport,
) -> Result<DurableRestoreReport, JournalError> {
    read_restore_bound(bytes, historical, None)
}

pub(super) fn read_continuation(
    bytes: &[u8],
    historical: &JournalReport,
    binding: &ContinuationBinding,
) -> Result<DurableRestoreReport, JournalError> {
    read_restore_bound(bytes, historical, Some(binding))
}

fn read_restore_bound(
    bytes: &[u8],
    historical: &JournalReport,
    binding: Option<&ContinuationBinding>,
) -> Result<DurableRestoreReport, JournalError> {
    let version = if binding.is_some() { 2 } else { 1 };
    if bytes.is_empty() || bytes.len() > MAX_JOURNAL_BYTES || !bytes.ends_with(b"\n") {
        return Err(JournalError::InvalidLog);
    }
    let mut report: Option<DurableRestoreReport> = None;
    let mut previous = None;
    for (seq, line) in bytes[..bytes.len() - 1].split(|&b| b == b'\n').enumerate() {
        if seq > 2 || line.len() <= 65 || line[64] != b' ' {
            return Err(JournalError::InvalidLog);
        }
        let payload = &line[65..];
        let checksum = digest(payload);
        if checksum.as_bytes() != &line[..64] {
            return Err(JournalError::InvalidLog);
        }
        let rec: RestoreRecord =
            serde_json::from_slice(payload).map_err(|_| JournalError::InvalidLog)?;
        if rec.version != version
            || rec.sequence != seq as u64
            || rec.previous != previous
            || serde_json::to_vec(&rec).map_err(|_| JournalError::InvalidLog)? != payload
        {
            return Err(JournalError::InvalidLog);
        }
        match (report.as_mut(), rec.event) {
            (None, RestoreEvent::Create { manifest }) if seq == 0 => {
                manifest.validate(historical)?;
                if manifest.continuation.as_ref() != binding {
                    return Err(JournalError::InvalidLog);
                }
                report = Some(DurableRestoreReport {
                    manifest: *manifest,
                    state: RestoreState::Prepared,
                });
            }
            (Some(r), RestoreEvent::Intent) if r.state == RestoreState::Prepared => {
                r.state = RestoreState::InFlight
            }
            (Some(r), RestoreEvent::Result { outcome }) if r.state == RestoreState::InFlight => {
                r.state = outcome_state(outcome)
            }
            _ => return Err(JournalError::InvalidLog),
        }
        previous = Some(checksum);
    }
    let mut report = report.ok_or(JournalError::InvalidLog)?;
    report.state = match report.state {
        RestoreState::Prepared => RestoreState::InterruptedBeforeIntent,
        RestoreState::InFlight => RestoreState::Uncertain,
        state => state,
    };
    Ok(report)
}

struct RestoreRecorder<S: Sink> {
    sink: S,
    report: DurableRestoreReport,
    previous: String,
    expected_bytes: Sha256,
    poisoned: bool,
}

impl<S: Sink> RestoreRecorder<S> {
    fn create(
        mut sink: S,
        manifest: RestoreManifest,
        historical: &JournalReport,
    ) -> Result<Self, JournalError> {
        manifest.validate(historical)?;
        let (bytes, previous) = frame(&RestoreRecord {
            version: manifest.version(),
            sequence: 0,
            previous: None,
            event: RestoreEvent::Create {
                manifest: Box::new(manifest.clone()),
            },
        })?;
        if bytes.len() > MAX_JOURNAL_BYTES - 1024 {
            return Err(JournalError::Budget);
        }
        sink.append(&bytes)?;
        Ok(Self {
            sink,
            report: DurableRestoreReport {
                manifest,
                state: RestoreState::Prepared,
            },
            previous,
            expected_bytes: Sha256::new_with_prefix(&bytes),
            poisoned: false,
        })
    }

    fn append(&mut self, event: RestoreEvent) -> Result<(), JournalError> {
        if self.poisoned {
            return Err(JournalError::PersistenceUncertain);
        }
        let (sequence, state) = match (&event, self.report.state) {
            (RestoreEvent::Intent, RestoreState::Prepared) => (1, RestoreState::InFlight),
            (RestoreEvent::Result { outcome }, RestoreState::InFlight) => {
                (2, outcome_state(*outcome))
            }
            _ => return Err(JournalError::InvalidTransition),
        };
        let (bytes, checksum) = frame(&RestoreRecord {
            version: self.report.manifest.version(),
            sequence,
            previous: Some(self.previous.clone()),
            event,
        })?;
        if bytes.len() > 512 || self.sink.append(&bytes).is_err() {
            self.poisoned = true;
            return Err(JournalError::PersistenceUncertain);
        }
        self.previous = checksum;
        self.expected_bytes.update(&bytes);
        self.report.state = state;
        Ok(())
    }
}

pub(super) fn restore_filename(id: Uuid) -> String {
    format!("{id}.restore-v1")
}

pub(super) fn continuation_filename(id: Uuid, sequence: u8) -> String {
    format!("{id}.restore-next-v2-{sequence:02}")
}

fn metadata_inventory(
    source: &AbsoluteChain,
    quarantine: &AbsoluteChain,
    parents: (&RelativeChain, &RelativeChain),
    leaf: &PinnedDir,
    item: &ItemRecord,
    historical: &JournalReport,
    cancellation: &CancellationToken,
) -> Result<Inventory, RestoreError> {
    let mut budget = Budget::new(PlanLimits::default());
    let mut identities = Identities::protect_roots(source, quarantine);
    for other in &historical.manifest.items {
        if other.index != item.index {
            identities.directories.insert(other.object);
        }
    }
    // Protect the already observed ancestors of both endpoints as well as
    // both roots and other historical candidates. A same-object directory
    // alias is not admissible merely because the path is lexically distinct.
    for dir in parents.0.dirs.iter().chain(&parents.1.dirs) {
        identities.directory(object_key(&dir.identity))?;
    }
    let mut walker = Walker {
        budget: &mut budget,
        identities: &mut identities,
        root: &leaf.identity,
        owner: item.index,
        cancellation,
        inventory: Inventory {
            entries: Default::default(),
            logical_bytes: 0,
        },
    };
    walker.walk(leaf, &mut PathBuf::new(), 0)?;
    let inventory = walker.inventory;
    // Conservative initial restore policy: reject hard-linked regular files,
    // since a single selected subtree cannot prove all other names are safe.
    if inventory
        .entries
        .values()
        .any(|e| e.kind == FileType::RegularFile && e.links != 1)
        || inventory.logical_bytes != item.bytes
        || inventory.entries.len() as u64 != item.item_count
    {
        return Err(RestoreError::ObservationChanged);
    }
    Ok(inventory)
}

fn markers(
    parent: &PinnedDir,
    item: &ItemRecord,
    cancellation: &CancellationToken,
) -> Result<Vec<(&'static str, EntryObservation)>, RestoreError> {
    let mut evidence = Vec::new();
    let mut names = Vec::new();
    for marker in PROJECT_MARKERS {
        check_cancel(cancellation)?;
        if let Some(observed) = observe_entry(parent, OsStr::new(marker), &parent.identity)?
            && observed.kind == FileType::RegularFile
        {
            names.push(marker.to_owned());
            evidence.push((marker, observed));
        }
    }
    if !classify_directory(&item.source.to_path(), &names)
        .is_some_and(|r| r.rule_id == item.rule_id)
    {
        return Err(PlanPreflightError::RuleChanged.into());
    }
    Ok(evidence)
}

fn metadata_digest(
    inventory: &Inventory,
    stamp: &CandidateStamp,
    markers: &[(&str, EntryObservation)],
) -> Result<String, RestoreError> {
    // Canonical, length-delimited compact JSON tuples with native bytes;
    // no lossy paths, no dependence on readdir order or Debug formatting.
    let mut hash = Sha256::new();
    hash.update(b"diskloom-restore-metadata-v1\0");
    fn add<T: Serialize>(hash: &mut Sha256, value: &T) -> Result<(), RestoreError> {
        let bytes = serde_json::to_vec(value).map_err(|_| JournalError::InvalidLog)?;
        hash.update((bytes.len() as u64).to_be_bytes());
        hash.update(bytes);
        Ok(())
    }
    add(
        &mut hash,
        &(
            stamp.bytes,
            stamp.mode,
            stamp.modified,
            stamp.changed,
            inventory.logical_bytes,
            inventory.entries.len(),
        ),
    )?;
    for (name, entry) in markers {
        add(
            &mut hash,
            &(
                name,
                entry.key,
                entry.mode,
                entry.size,
                entry.links,
                entry.modified,
                entry.changed,
            ),
        )?;
    }
    for (path, e) in &inventory.entries {
        add(
            &mut hash,
            &(
                path.as_os_str().as_bytes(),
                e.key,
                e.mode,
                e.size,
                e.links,
                e.modified,
                e.changed,
            ),
        )?;
    }
    Ok(format!("{:x}", hash.finalize()))
}

struct Snapshot {
    source: AbsoluteChain,
    quarantine: AbsoluteChain,
    source_parent: RelativeChain,
    quarantine_parent: RelativeChain,
    leaf: PinnedDir,
    stamp: CandidateStamp,
    inventory: Inventory,
    markers: Vec<(&'static str, EntryObservation)>,
}

impl Snapshot {
    fn prepare(
        source: AbsoluteChain,
        quarantine: AbsoluteChain,
        item: &ItemRecord,
        historical: &JournalReport,
        cancellation: &CancellationToken,
    ) -> Result<Self, RestoreError> {
        let mut src = relative_names(&source.path, &item.source.to_path(), false)?;
        let mut dst = relative_names(&quarantine.path, &item.destination.to_path(), false)?;
        let src_name = src.pop().ok_or(FilesystemError::InvalidPath)?;
        let dst_name = dst.pop().ok_or(FilesystemError::InvalidPath)?;
        let mut budget = Budget::new(PlanLimits::default());
        budget.pin(source.dirs.len() + quarantine.dirs.len() + src.len() + dst.len() + 1)?;
        let source_parent = RelativeChain::open(source.root(), src)?;
        let quarantine_parent = RelativeChain::open(quarantine.root(), dst)?;
        require_absent(source_parent.last(source.root()), &src_name)?;
        let leaf = quarantine_parent
            .last(quarantine.root())
            .open_child(&dst_name)?;
        if !leaf.identity.same_mount(&quarantine.root().identity)
            || object_key(&leaf.identity) != item.object
        {
            return Err(RestoreError::ObservationChanged);
        }
        let stamp = CandidateStamp::read(&leaf.file)?;
        let markers = markers(source_parent.last(source.root()), item, cancellation)?;
        let inventory = metadata_inventory(
            &source,
            &quarantine,
            (&source_parent, &quarantine_parent),
            &leaf,
            item,
            historical,
            cancellation,
        )?;
        let result = Self {
            source,
            quarantine,
            source_parent,
            quarantine_parent,
            leaf,
            stamp,
            inventory,
            markers,
        };
        result.verify_position(item, historical, false, cancellation)?;
        Ok(result)
    }

    fn verify_position(
        &self,
        item: &ItemRecord,
        historical: &JournalReport,
        restored: bool,
        cancellation: &CancellationToken,
    ) -> Result<(), RestoreError> {
        check_cancel(cancellation)?;
        self.source.revalidate()?;
        self.quarantine.revalidate()?;
        verify_disjoint(&self.source, &self.quarantine)?;
        self.source_parent.revalidate(self.source.root())?;
        self.quarantine_parent.revalidate(self.quarantine.root())?;
        let src = self.source_parent.last(self.source.root());
        let dst = self.quarantine_parent.last(self.quarantine.root());
        let source = item.source.to_path();
        let destination = item.destination.to_path();
        let source_name = source.file_name().ok_or(FilesystemError::InvalidPath)?;
        let destination_name = destination
            .file_name()
            .ok_or(FilesystemError::InvalidPath)?;
        let current = if restored {
            require_absent(dst, destination_name)?;
            src.open_child(source_name)?
        } else {
            require_absent(src, source_name)?;
            dst.open_child(destination_name)?
        };
        let stamp = CandidateStamp::read(&current.file)?;
        // Rename changes the moved directory's ctime. Descendant metadata
        // and the root's mode, mtime and size must still match the review.
        if current.identity != self.leaf.identity
            || (!restored && stamp != self.stamp)
            || (restored
                && (stamp.mode, stamp.modified, stamp.bytes)
                    != (self.stamp.mode, self.stamp.modified, self.stamp.bytes))
            || markers(src, item, cancellation)? != self.markers
            || metadata_inventory(
                &self.source,
                &self.quarantine,
                (&self.source_parent, &self.quarantine_parent),
                &current,
                item,
                historical,
                cancellation,
            )? != self.inventory
            || CandidateStamp::read(&current.file)? != stamp
        {
            return Err(RestoreError::ObservationChanged);
        }
        self.source_parent.revalidate(self.source.root())?;
        self.quarantine_parent.revalidate(self.quarantine.root())?;
        if restored {
            require_absent(dst, destination_name)?;
            if src.open_child(source_name)?.identity != current.identity {
                return Err(RestoreError::ObservationChanged);
            }
        } else {
            require_absent(src, source_name)?;
            if dst.open_child(destination_name)?.identity != current.identity {
                return Err(RestoreError::ObservationChanged);
            }
        }
        self.source.revalidate()?;
        self.quarantine.revalidate()?;
        check_cancel(cancellation)?;
        Ok(())
    }
}

/// A live, separately confirmed logging attempt. Both freshly acquired
/// leases remain owned until this value (or its in-flight successor) drops.
/// It does not expose a file-move method or a native capability.
pub struct RestoreAttempt<'a, B: RestoreAccessBackend> {
    // Release filesystem handles and both scopes before the operation lock.
    snapshot: Snapshot,
    right: B::Lease,
    left: B::Lease,
    recorder: RestoreRecorder<FileSink>,
    prior_history: LockedRestoreHistory,
    locked: FileSink,
    historical: JournalReport,
    request: RestoreRequest,
    session: &'a mut CleanupSession,
    backend: &'a mut B,
    cancellation: CancellationToken,
}

/// One durable, unresolved intent. Only a new live observation can finish
/// it; dropping this value leaves an uncertain historical record.
pub struct RestoreInFlight<'a, B: RestoreAccessBackend>(RestoreAttempt<'a, B>);

fn close_on_disconnect(session: &mut CleanupSession, error: &RestoreError) {
    if matches!(
        error,
        RestoreError::Access(
            CleanupAccessError::Disconnected | CleanupAccessError::SessionMismatch
        ) | RestoreError::Recovery(RecoveryError::Access(
            CleanupAccessError::Disconnected | CleanupAccessError::SessionMismatch
        ))
    ) {
        session.close();
    }
}

struct Prepared<L> {
    snapshot: Snapshot,
    right: L,
    left: L,
    recorder: RestoreRecorder<FileSink>,
    prior_history: LockedRestoreHistory,
    locked: FileSink,
    historical: JournalReport,
}

fn prepare<B: RestoreAccessBackend>(
    store: &Path,
    request: &RestoreRequest,
    backend: &mut B,
    cancellation: &CancellationToken,
) -> Result<Prepared<B::Lease>, RestoreError> {
    let auth = &request.authorization;
    context(auth, backend, cancellation)?;
    let locked = open_historical(auth.operation_id, store)?;
    let historical = locked.read_report(auth.operation_id)?;
    auth.verify_report(&historical)?;
    component_budget(&historical.manifest)?;
    if auth.key.request_id == historical.manifest.request_id {
        return Err(RestoreError::InvalidRequest);
    }
    let name = match &request.continuation {
        Some(binding) => continuation_filename(auth.operation_id, binding.sequence),
        None => restore_filename(auth.operation_id),
    };
    // Any existing target, even an empty file or dangling link, blocks reuse.
    match fs::statat(
        &locked.store.root().file,
        name.as_str(),
        fs::AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Ok(_) => return Err(RestoreError::AlreadyAttempted),
        Err(rustix::io::Errno::NOENT) => {}
        Err(_) => return Err(JournalError::Unavailable.into()),
    }
    let prior_history = LockedRestoreHistory::open(&locked, &historical)?;
    prior_history.verify_request(request)?;
    LockedRestoreHistory::check_handle_budget(
        &locked,
        prior_history.continuations.len() + usize::from(prior_history.history.is_some()) + 1,
    )?;
    if request.continuation.is_some()
        && super::sidecar_present(&locked, &super::reconciliation::filename(auth.operation_id))?
    {
        return Err(JournalError::InvalidLog.into());
    }
    let left = backend.select(auth, ScopeRole::Source)?;
    if backend.inspect_selection(&left)? != auth.scope(ScopeRole::Source) {
        return Err(RecoveryError::RootChanged.into());
    }
    context(auth, backend, cancellation)?;
    let right = backend.select(auth, ScopeRole::Destination)?;
    if backend.inspect_selection(&right)? != auth.scope(ScopeRole::Destination) {
        return Err(RecoveryError::RootChanged.into());
    }
    context(auth, backend, cancellation)?;
    let left = backend.acquire(left)?;
    context(auth, backend, cancellation)?;
    if backend.inspect_active(&left)? != auth.scope(ScopeRole::Source) {
        return Err(RecoveryError::RootChanged.into());
    }
    let right = backend.acquire(right)?;
    context(auth, backend, cancellation)?;
    check_active(auth, backend, &left, &right)?;
    let (source_path, quarantine_path) = auth.roots();
    let source = AbsoluteChain::open(&source_path)?;
    let quarantine = AbsoluteChain::open(&quarantine_path)?;
    if object_key(&source.root().identity) != auth.source.object
        || object_key(&quarantine.root().identity) != auth.quarantine.object
    {
        return Err(RecoveryError::RootChanged.into());
    }
    verify_disjoint(&source, &quarantine)?;
    if chain_overlaps(&locked.store, &source) || chain_overlaps(&locked.store, &quarantine) {
        return Err(JournalError::InvalidStore.into());
    }
    prior_history.revalidate(&locked, &historical)?;
    let observed = prior_history.annotate(observe(
        auth,
        &historical,
        &source,
        &quarantine,
        cancellation,
    )?)?;
    if observed.review.entries != request.reviewed.entries
        || observed.review.restore_history != request.reviewed.restore_history
        || observed.review.continuations != request.reviewed.continuations
    {
        return Err(RestoreError::ObservationChanged);
    }
    let item = historical
        .manifest
        .items
        .iter()
        .find(|i| i.index == request.index)
        .ok_or(RestoreError::InvalidRequest)?;
    let snapshot = Snapshot::prepare(source, quarantine, item, &historical, cancellation)?;
    let preview = RestorePreview {
        request: request.clone(),
        metadata_sha256: metadata_digest(&snapshot.inventory, &snapshot.stamp, &snapshot.markers)?,
        bytes: item.bytes,
        entries: item.item_count,
        rule_id: item.rule_id.clone(),
    };
    context(auth, backend, cancellation)?;
    check_active(auth, backend, &left, &right)?;
    auth.verify_report(&locked.read_report(auth.operation_id)?)?;
    if backend.confirm_restore(&preview)? != FinalDecision::Approve {
        return Err(CleanupAccessError::Cancelled.into());
    }
    context(auth, backend, cancellation)?;
    check_active(auth, backend, &left, &right)?;
    prior_history.revalidate(&locked, &historical)?;
    if prior_history.annotate(observe(
        auth,
        &historical,
        &snapshot.source,
        &snapshot.quarantine,
        cancellation,
    )?)? != observed
    {
        return Err(RestoreError::ObservationChanged);
    }
    snapshot.verify_position(item, &historical, false, cancellation)?;
    auth.verify_report(&locked.read_report(auth.operation_id)?)?;
    let new_store = private_store(store)?;
    if new_store.root().identity != locked.store.root().identity {
        return Err(JournalError::InvalidStore.into());
    }
    let manifest = RestoreManifest {
        operation_id: auth.operation_id,
        journal_sha256: auth.journal_sha256.clone(),
        review_request_id: request.reviewed.request.key.request_id,
        session_id: auth.key.session_id,
        request_id: auth.key.request_id,
        item: item.clone(),
        metadata_sha256: preview.metadata_sha256,
        continuation: request.continuation.clone(),
    };
    manifest.validate(&historical)?;
    context(auth, backend, cancellation)?;
    check_active(auth, backend, &left, &right)?;
    prior_history.revalidate(&locked, &historical)?;
    // Reserve the complete create frame and maximum remaining two frames.
    let initial = frame(&RestoreRecord {
        version: manifest.version(),
        sequence: 0,
        previous: None,
        event: RestoreEvent::Create {
            manifest: Box::new(manifest.clone()),
        },
    })?
    .0
    .len();
    if initial > MAX_JOURNAL_BYTES - 1024
        || prior_history.total_bytes + initial + 1024 > MAX_RESTORE_HISTORY_BYTES
    {
        return Err(JournalError::Budget.into());
    }
    if request.continuation.is_some()
        && super::sidecar_present(&locked, &super::reconciliation::filename(auth.operation_id))?
    {
        return Err(JournalError::InvalidLog.into());
    }
    let sink = create_file_sink(new_store, name, cancellation)?;
    let recorder = RestoreRecorder::create(sink, manifest, &historical)?;
    Ok(Prepared {
        recorder,
        prior_history,
        locked,
        historical,
        snapshot,
        right,
        left,
    })
}

impl CleanupSession {
    /// Prepare a single, separately confirmed restore journal. A new request
    /// is consumed before any interaction. The legacy entry point still has
    /// one attempt; an explicit V2 continuation is allowed only after a
    /// fully successful and freshly reviewed prefix. No file is moved.
    pub fn prepare_restore<'a, B: RestoreAccessBackend>(
        &'a mut self,
        store: &Path,
        request: &RestoreRequest,
        backend: &'a mut B,
        cancellation: &CancellationToken,
    ) -> Result<RestoreAttempt<'a, B>, RestoreError> {
        self.admit_request(request.authorization.key)?;
        let prepared = match prepare(store, request, backend, cancellation) {
            Ok(prepared) => prepared,
            Err(error) => {
                close_on_disconnect(self, &error);
                return Err(error);
            }
        };
        Ok(RestoreAttempt {
            recorder: prepared.recorder,
            prior_history: prepared.prior_history,
            locked: prepared.locked,
            historical: prepared.historical,
            snapshot: prepared.snapshot,
            request: request.clone(),
            right: prepared.right,
            left: prepared.left,
            session: self,
            backend,
            cancellation: cancellation.clone(),
        })
    }
}

impl CleanupSession {
    /// Restore exactly one separately re-selected and confirmed item using
    /// the direct-distribution path. The configured roots are fixed; no
    /// destination path, overwrite, retry or rollback option is exposed.
    /// A later V2 attempt requires a fresh review and separate confirmation.
    pub fn execute_restore<B: RestoreAccessBackend>(
        &mut self,
        config: &ConfiguredJournalStore,
        request: &RestoreRequest,
        backend: &mut B,
        cancellation: &CancellationToken,
    ) -> Result<RestoreOutcome, RestoreError> {
        config.check_unindexed(request.authorization.operation_id)?;
        let attempt = self.prepare_restore(&config.active.path, request, backend, cancellation)?;
        config.check_roots(&attempt.snapshot.source, &attempt.snapshot.quarantine)?;
        if config.active.root().identity != attempt.locked.store.root().identity {
            return Err(JournalError::InvalidStore.into());
        }
        let mut pending = attempt.begin()?;
        let attempt = &mut pending.0;
        // Intent is durable. No syscall is admitted if the final checks fail.
        let before = (|| -> Result<(), RestoreError> {
            config.check_unindexed(request.authorization.operation_id)?;
            config.check_roots(&attempt.snapshot.source, &attempt.snapshot.quarantine)?;
            attempt.live()?;
            attempt.snapshot.verify_position(
                &attempt.recorder.report.manifest.item,
                &attempt.historical,
                false,
                cancellation,
            )?;
            attempt.verify_live_receipt()?;
            check_cancel(cancellation)?;
            Ok(())
        })();
        if let Err(error) = before {
            close_on_disconnect(attempt.session, &error);
            attempt.append_checked(RestoreEvent::Result {
                outcome: RestoreOutcome::Unknown,
            })?;
            return Err(error);
        }
        let item = &attempt.recorder.report.manifest.item;
        let source = item.source.to_path();
        let quarantine = item.destination.to_path();
        let src = attempt
            .snapshot
            .source_parent
            .last(attempt.snapshot.source.root());
        let dst = attempt
            .snapshot
            .quarantine_parent
            .last(attempt.snapshot.quarantine.root());
        let result = fs::renameat_with(
            &dst.file,
            quarantine.file_name().ok_or(FilesystemError::InvalidPath)?,
            &src.file,
            source.file_name().ok_or(FilesystemError::InvalidPath)?,
            fs::RenameFlags::NOREPLACE,
        );
        // Reconcile the actual location, not the syscall return code alone.
        // Never roll back if the move or receipt is uncertain.
        if let Err(error) = config.check_unindexed(request.authorization.operation_id) {
            attempt.append_checked(RestoreEvent::Result {
                outcome: RestoreOutcome::Unknown,
            })?;
            return Err(error.into());
        }
        // The rename has returned; cancellation cannot erase its outcome.
        // Only the bounded observation runs with this fresh token.
        attempt.cancellation = CancellationToken::new();
        let expected = if result.is_ok() {
            RestoreOutcome::ObservedRestored
        } else {
            RestoreOutcome::ObservedNotRestored
        };
        pending.finish_expected(Some(expected))
    }
}

impl<'a, B: RestoreAccessBackend> RestoreAttempt<'a, B> {
    /// Read the new durable confirmation, not an execution permission.
    pub fn report(&self) -> &DurableRestoreReport {
        &self.recorder.report
    }

    fn live(&mut self) -> Result<(), RestoreError> {
        let auth = &self.request.authorization;
        context(auth, self.backend, &self.cancellation)?;
        check_active(auth, self.backend, &self.left, &self.right)?;
        auth.verify_report(&self.locked.read_report(auth.operation_id)?)?;
        self.prior_history.revalidate_except(
            &self.locked,
            &self.historical,
            self.request.continuation_sequence(),
        )?;
        self.verify_live_receipt()
    }

    fn verify_live_receipt(&self) -> Result<(), RestoreError> {
        let bytes = self.recorder.sink.read_bytes()?;
        if Sha256::digest(&bytes) != self.recorder.expected_bytes.clone().finalize() {
            return Err(JournalError::InvalidLog.into());
        }
        Ok(())
    }

    fn append_checked(&mut self, event: RestoreEvent) -> Result<(), RestoreError> {
        self.verify_live_receipt()?;
        self.recorder.append(event)?;
        self.verify_live_receipt()
            .map_err(|_| JournalError::PersistenceUncertain.into())
    }

    fn before_intent(&mut self) -> Result<(), RestoreError> {
        self.live()?;
        if self
            .prior_history
            .annotate(observe(
                &self.request.authorization,
                &self.historical,
                &self.snapshot.source,
                &self.snapshot.quarantine,
                &self.cancellation,
            )?)?
            .review
            .entries
            != self.request.reviewed.entries
        {
            return Err(RestoreError::ObservationChanged);
        }
        self.snapshot.verify_position(
            &self.recorder.report.manifest.item,
            &self.historical,
            false,
            &self.cancellation,
        )?;
        self.live()?;
        self.append_checked(RestoreEvent::Intent)?;
        Ok(())
    }

    /// Recheck the live scope, review and inventory, then sync the intent.
    /// Consumes the preparation even if it fails. No restore syscall exists.
    pub fn begin(mut self) -> Result<RestoreInFlight<'a, B>, RestoreError> {
        if let Err(error) = self.before_intent() {
            close_on_disconnect(self.session, &error);
            return Err(error);
        }
        Ok(RestoreInFlight(self))
    }
}

impl<B: RestoreAccessBackend> RestoreInFlight<'_, B> {
    fn observe_result(&mut self) -> Result<RestoreOutcome, RestoreError> {
        let a = &mut self.0;
        a.live()?;
        let item = &a.recorder.report.manifest.item;
        a.snapshot.source.revalidate()?;
        a.snapshot.quarantine.revalidate()?;
        verify_disjoint(&a.snapshot.source, &a.snapshot.quarantine)?;
        a.snapshot
            .source_parent
            .revalidate(a.snapshot.source.root())?;
        a.snapshot
            .quarantine_parent
            .revalidate(a.snapshot.quarantine.root())?;
        let path = item.source.to_path();
        let parent = a.snapshot.source_parent.last(a.snapshot.source.root());
        let occupied = observe_entry(
            parent,
            path.file_name().ok_or(FilesystemError::InvalidPath)?,
            &a.snapshot.source.root().identity,
        )?
        .is_some();
        a.snapshot
            .verify_position(item, &a.historical, occupied, &a.cancellation)?;
        if occupied {
            // Sync current object and both pinned parents before a positive
            // receipt. A platform sync failure is not a success.
            for file in [
                &a.snapshot.leaf.file,
                &parent.file,
                &a.snapshot
                    .quarantine_parent
                    .last(a.snapshot.quarantine.root())
                    .file,
            ] {
                file.sync_all()
                    .map_err(|_| JournalError::PersistenceUncertain)?;
            }
            a.snapshot
                .verify_position(item, &a.historical, true, &a.cancellation)?;
        }
        a.live()?;
        Ok(if occupied {
            RestoreOutcome::ObservedRestored
        } else {
            RestoreOutcome::ObservedNotRestored
        })
    }

    /// Observe the outcome without performing a move. On failed observation
    /// record Unknown when the private log is available, then return the error.
    /// No result alone authorizes another attempt. A separate V2 request
    /// requires a fresh, consistent review of the complete successful prefix.
    pub fn finish(self) -> Result<RestoreOutcome, RestoreError> {
        self.finish_expected(None)
    }

    fn finish_expected(
        mut self,
        expected: Option<RestoreOutcome>,
    ) -> Result<RestoreOutcome, RestoreError> {
        let observed = self.observe_result().and_then(|outcome| {
            if expected.is_some_and(|expected| expected != outcome) {
                Err(RestoreError::ObservationChanged)
            } else {
                Ok(outcome)
            }
        });
        match observed {
            Ok(outcome) => {
                self.0.append_checked(RestoreEvent::Result { outcome })?;
                Ok(outcome)
            }
            Err(error) => {
                close_on_disconnect(self.0.session, &error);
                // Never append even Unknown to a receipt that no longer
                // matches the live writer's exact prefix.
                self.0.append_checked(RestoreEvent::Result {
                    outcome: RestoreOutcome::Unknown,
                })?;
                Err(error)
            }
        }
    }
}

impl DurableRestoreReport {
    /// Inspect a continuation in the validated, contiguous historical prefix.
    /// This never reopens a journal for writing.
    pub fn inspect_continuation(
        store: &Path,
        operation_id: Uuid,
        sequence: u8,
    ) -> Result<Self, RestoreError> {
        let locked = open_historical(operation_id, store)?;
        let historical = locked.read_report(operation_id)?;
        let history = LockedRestoreHistory::open(&locked, &historical)?;
        let report = history.read_continuation(&historical, sequence)?;
        history.revalidate(&locked, &historical)?;
        if locked.read_report(operation_id)?.historical_sha256 != historical.historical_sha256 {
            return Err(RecoveryError::JournalChanged.into());
        }
        Ok(report)
    }

    /// Inspect the existing sidecar under its exclusive read-only lock and
    /// the historical journal's lock. Never repair, resume or move a file.
    pub fn inspect_existing(store: &Path, operation_id: Uuid) -> Result<Self, RestoreError> {
        let locked = open_historical(operation_id, store)?;
        let historical = locked.read_report(operation_id)?;
        let side_store = private_store(store)?;
        if side_store.root().identity != locked.store.root().identity {
            return Err(JournalError::InvalidStore.into());
        }
        let side = open_file_sink(side_store, restore_filename(operation_id))?;
        let report = read_restore(&side.read_bytes()?, &historical)?;
        if locked.read_report(operation_id)?.historical_sha256 != historical.historical_sha256 {
            return Err(RecoveryError::JournalChanged.into());
        }
        Ok(report)
    }
}

#[cfg(test)]
mod recorder_tests {
    use super::super::super::tests::Fixture;
    use super::*;

    #[derive(Default)]
    struct FaultSink {
        bytes: Vec<u8>,
        fail_after: Option<usize>,
        calls: usize,
    }

    impl Sink for FaultSink {
        fn append(&mut self, bytes: &[u8]) -> Result<(), JournalError> {
            self.calls += 1;
            if let Some(count) = self.fail_after.take() {
                self.bytes
                    .extend_from_slice(&bytes[..count.min(bytes.len())]);
                return Err(JournalError::PersistenceUncertain);
            }
            self.bytes.extend_from_slice(bytes);
            Ok(())
        }
    }

    fn history() -> (Fixture, JournalReport, RestoreManifest) {
        let f = Fixture::new();
        let mut writer = f.create().unwrap();
        writer.begin_move(0).unwrap();
        drop(writer);
        let historical = f.read().unwrap();
        let manifest = RestoreManifest {
            operation_id: historical.operation_id(),
            journal_sha256: historical.historical_sha256.clone().unwrap(),
            review_request_id: Uuid::new_v4(),
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
            item: historical.manifest.items[0].clone(),
            metadata_sha256: "a".repeat(64),
            continuation: None,
        };
        (f, historical, manifest)
    }

    #[test]
    fn restore_intent_and_result_append_failures_poison_writer() {
        let (_fixture, historical, manifest) = history();
        for fail_result in [false, true] {
            for count in [0, 7, usize::MAX] {
                let mut recorder =
                    RestoreRecorder::create(FaultSink::default(), manifest.clone(), &historical)
                        .unwrap();
                if fail_result {
                    recorder.append(RestoreEvent::Intent).unwrap();
                }
                recorder.sink.fail_after = Some(count);
                let result = if fail_result {
                    recorder.append(RestoreEvent::Result {
                        outcome: RestoreOutcome::ObservedRestored,
                    })
                } else {
                    recorder.append(RestoreEvent::Intent)
                };
                assert!(matches!(result, Err(JournalError::PersistenceUncertain)));
                let calls = recorder.sink.calls;
                assert!(matches!(
                    recorder.append(RestoreEvent::Intent),
                    Err(JournalError::PersistenceUncertain)
                ));
                assert!(matches!(
                    recorder.append(RestoreEvent::Result {
                        outcome: RestoreOutcome::Unknown,
                    }),
                    Err(JournalError::PersistenceUncertain)
                ));
                assert_eq!(recorder.sink.calls, calls);
                let reopened = read_restore(&recorder.sink.bytes, &historical);
                match (fail_result, count) {
                    (false, 0) => assert_eq!(
                        reopened.unwrap().state(),
                        RestoreState::InterruptedBeforeIntent
                    ),
                    (false, usize::MAX) | (true, 0) => {
                        assert_eq!(reopened.unwrap().state(), RestoreState::Uncertain)
                    }
                    (true, usize::MAX) => {
                        assert_eq!(reopened.unwrap().state(), RestoreState::Restored)
                    }
                    _ => assert!(matches!(reopened, Err(JournalError::InvalidLog))),
                }
            }
        }
    }

    #[test]
    fn restore_replay_refuses_unbound_malformed_and_out_of_order_records() {
        let (_fixture, historical, manifest) = history();
        let mut recorder =
            RestoreRecorder::create(FaultSink::default(), manifest.clone(), &historical).unwrap();
        assert!(matches!(
            recorder.append(RestoreEvent::Result {
                outcome: RestoreOutcome::ObservedRestored,
            }),
            Err(JournalError::InvalidTransition)
        ));
        let (wrong_order, _) = frame(&RestoreRecord {
            version: 1,
            sequence: 1,
            previous: Some(recorder.previous.clone()),
            event: RestoreEvent::Result {
                outcome: RestoreOutcome::ObservedRestored,
            },
        })
        .unwrap();
        let mut invalid = recorder.sink.bytes.clone();
        invalid.extend_from_slice(&wrong_order);
        assert!(matches!(
            read_restore(&invalid, &historical),
            Err(JournalError::InvalidLog)
        ));
        recorder.append(RestoreEvent::Intent).unwrap();
        assert!(matches!(
            recorder.append(RestoreEvent::Intent),
            Err(JournalError::InvalidTransition)
        ));
        recorder
            .append(RestoreEvent::Result {
                outcome: RestoreOutcome::Unknown,
            })
            .unwrap();
        assert!(matches!(
            recorder.append(RestoreEvent::Result {
                outcome: RestoreOutcome::ObservedRestored,
            }),
            Err(JournalError::InvalidTransition)
        ));
        assert_eq!(
            read_restore(&recorder.sink.bytes, &historical)
                .unwrap()
                .state(),
            RestoreState::Uncertain
        );
        let mut corrupt = recorder.sink.bytes.clone();
        corrupt[0] ^= 1;
        assert!(matches!(
            read_restore(&corrupt, &historical),
            Err(JournalError::InvalidLog)
        ));
        assert!(matches!(
            read_restore(
                &recorder.sink.bytes[..recorder.sink.bytes.len() - 1],
                &historical
            ),
            Err(JournalError::InvalidLog)
        ));
        let mut wrong = manifest;
        wrong.item.bytes += 1;
        assert!(matches!(
            RestoreRecorder::create(FaultSink::default(), wrong, &historical),
            Err(JournalError::InvalidLog)
        ));
    }
}
