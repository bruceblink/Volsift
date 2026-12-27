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

#[path = "filesystem_restore_snapshot.rs"]
mod snapshot;
use snapshot::{Snapshot, metadata_digest};

#[path = "filesystem_restore_execution.rs"]
mod execution;
pub use execution::{RestoreAttempt, RestoreInFlight};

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
#[path = "filesystem_restore_recorder_tests.rs"]
mod recorder_tests;
