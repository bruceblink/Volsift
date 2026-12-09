//! B1-c2-a: separately authorized, read-only recovery reconciliation.
//!
//! V1 journals are never reopened for writing. Matching device/inode is
//! historical identity evidence, not proof against inode reuse or permission
//! to restore. No filesystem mutation or restore intent is provided here.

use super::super::super::{
    AbsoluteChain, FilesystemError, Identity, PinnedDir, relative_names, verify_disjoint,
};
use super::super::{EntryObservation, PlanPreflightError, observe_entry};
use super::{
    FileSink, JournalError, JournalItemState, JournalReport, MAX_CONTINUATION_ATTEMPTS,
    MAX_RESTORE_HISTORY_BYTES, Manifest, RootRecord, chain_overlaps, digest, object_key,
    open_file_sink, open_historical, private_store,
};
use crate::{
    CancellationToken,
    access::{
        CleanupAccessError, CleanupSession, FinalDecision, RequestKey, ScopeEvidence, ScopeRole,
    },
};
use rustix::fs::{self, FileType};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use uuid::Uuid;

// Bound the total path-component observations per pass, not total RSS.
const MAX_RECOVERY_COMPONENTS: usize = 16_384;
// Includes each retained private-store ancestor chain and its log handle.
// Separate from filesystem inventory/lease budgets.
const MAX_RESTORE_HISTORY_HANDLES: usize = 512;

/// A new review request bound to exact validated historical journal bytes.
/// Neither the old scan grant nor this descriptive object is write authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryRequest {
    key: RequestKey,
    operation_id: Uuid,
    journal_sha256: String,
    source: RootRecord,
    quarantine: RootRecord,
}

impl RecoveryRequest {
    /// Freeze an independently identified review of a reopened journal.
    pub fn new(key: RequestKey, report: &JournalReport) -> Result<Self, RecoveryError> {
        let manifest = &report.manifest;
        if !report.reopened
            || key.session_id.is_nil()
            || key.request_id.is_nil()
            || key.request_id == manifest.request_id
        {
            return Err(RecoveryError::InvalidRequest);
        }
        Ok(Self {
            key,
            operation_id: manifest.operation_id,
            journal_sha256: report
                .historical_sha256
                .clone()
                .ok_or(RecoveryError::InvalidRequest)?,
            source: manifest.source.clone(),
            quarantine: manifest.quarantine.clone(),
        })
    }

    /// Fresh request identity, shared with cleanup session replay protection.
    pub fn key(&self) -> RequestKey {
        self.key
    }

    /// Historical operation identifier.
    pub fn operation_id(&self) -> Uuid {
        self.operation_id
    }

    /// Digest of exact historical bytes reviewed, not authentication.
    pub fn journal_sha256(&self) -> &str {
        &self.journal_sha256
    }

    /// Recorded roots to select again, never paths to use as authorization.
    pub fn roots(&self) -> (PathBuf, PathBuf) {
        (self.source.path.to_path(), self.quarantine.path.to_path())
    }

    fn scope(&self, role: ScopeRole) -> ScopeEvidence {
        let root = match role {
            ScopeRole::Source => &self.source,
            ScopeRole::Destination => &self.quarantine,
        };
        ScopeEvidence {
            key: self.key,
            role,
            path: root.path.to_path(),
            device: root.object.0,
            inode: root.object.1,
        }
    }

    fn verify_report(&self, report: &JournalReport) -> Result<(), RecoveryError> {
        if !report.reopened
            || report.manifest.operation_id != self.operation_id
            || report.historical_sha256.as_deref() != Some(self.journal_sha256.as_str())
            || report.manifest.source != self.source
            || report.manifest.quarantine != self.quarantine
        {
            return Err(RecoveryError::JournalChanged);
        }
        Ok(())
    }
}

/// Current process-local context for the separately initiated recovery review.
pub struct RecoveryContext {
    /// Current authenticated connection and request.
    pub key: RequestKey,
    /// Operation currently being reviewed.
    pub operation_id: Uuid,
    /// Digest of the historical journal actually selected for review.
    pub journal_sha256: String,
    /// Authenticated connection is still live.
    pub connected: bool,
    /// Scanning has stopped and its scope has been released.
    pub scan_idle: bool,
}

/// Future trusted native adapter contract. An implementation must obtain
/// actual native selections and release every acquired scope on Drop.
/// No production adapter or trusted IPC implementation is supplied here.
pub trait RecoveryAccessBackend {
    /// Opaque selection from this review's native interaction.
    type Selection;
    /// Opaque active native lease, released on Drop.
    type Lease;

    /// Observe trusted local context, not a request echo from IPC.
    fn live_context(&mut self) -> Result<RecoveryContext, CleanupAccessError>;
    /// Ask the user to select the exact recorded root again for this role.
    fn select(
        &mut self,
        request: &RecoveryRequest,
        role: ScopeRole,
    ) -> Result<Self::Selection, CleanupAccessError>;
    /// Observe the actual native selection's identity.
    fn inspect_selection(
        &mut self,
        selection: &Self::Selection,
    ) -> Result<ScopeEvidence, CleanupAccessError>;
    /// Consume one native selection to acquire its scope.
    fn acquire(&mut self, selection: Self::Selection) -> Result<Self::Lease, CleanupAccessError>;
    /// Observe the actual active scope, not a cached selection.
    fn inspect_active(&mut self, lease: &Self::Lease) -> Result<ScopeEvidence, CleanupAccessError>;
    /// Explicitly review the exact current observations while both leases
    /// are active. Approval is for reconciliation only, never a restore.
    fn final_review(
        &mut self,
        review: &RecoveryReview,
    ) -> Result<FinalDecision, CleanupAccessError>;
}

/// Observed endpoint, not an assertion of historical identity or safety.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryLocation {
    /// Existing parent chain; exact leaf was absent.
    Absent,
    /// A parent component was absent; no parent will be created.
    MissingAncestor,
    /// A directory's current device/inode match the recorded values.
    MatchesRecordedDirectory,
    /// Exact leaf occupied by another object, including a symbolic link.
    Occupied,
    /// An ancestor is not a traversable directory; never follow it.
    BlockedAncestor,
}

/// Conservative location classification, not a restore decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryDisposition {
    /// Recorded identity observed only at the source path.
    ObservedAtSource,
    /// Recorded identity observed only in quarantine, with source parent present.
    ObservedInQuarantine,
    /// A durable restore result agrees with the current observed original location.
    ObservedRestored,
    /// A stopped restore attempt agrees with the current quarantined location.
    RestoreStoppedInQuarantine,
    /// An unresolved restore intent has a plausible current location, but
    /// remains uncertain; a location observation is not a durable outcome.
    RestoreUncertain,
    /// Both endpoints are missing; require human investigation.
    Missing,
    /// Occupied, overlapping or contradictory state; require investigation.
    Conflict,
}

/// One entry in the new review. No authority or mutable filesystem handle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryEntryReview {
    /// Original report index.
    pub source_index: usize,
    /// Historical original path.
    pub source: PathBuf,
    /// Historical quarantine path.
    pub quarantine: PathBuf,
    /// Historical journal state (unresolved intent remains uncertain).
    pub recorded_state: JournalItemState,
    /// Current source observation.
    pub source_location: RecoveryLocation,
    /// Current quarantine observation.
    pub quarantine_location: RecoveryLocation,
    /// Validated historical restore state for this entry, if any.
    pub recorded_restore: Option<RestoreState>,
    /// Conservative location classification.
    pub disposition: RecoveryDisposition,
}

/// Validated sidecar evidence, bound to the exact historical move journal.
/// This describes recorded facts, never a new restore capability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreHistory {
    source_index: usize,
    state: RestoreState,
    sha256: String,
    request_id: Uuid,
    review_request_id: Uuid,
}

impl RestoreHistory {
    /// Original report index associated with the sidecar.
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    /// Recorded historical state, not an independent proof of movement.
    pub fn state(&self) -> RestoreState {
        self.state
    }
    /// Digest of the exact sidecar bytes read under the historical lock.
    pub fn sha256(&self) -> &str {
        &self.sha256
    }
}

/// Operation-wide coordination status. No variant grants permission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryCoordination {
    /// Missing, occupied or contradictory endpoints require investigation.
    NeedsInvestigation,
    /// Unresolved restore intent requires separate reconciliation.
    NeedsReconciliation,
    /// A historical attempt exists; the legacy V1 entry point remains closed.
    ExistingAttempt,
    /// At least one quarantined candidate needs separate selection/consent.
    AwaitingSelection,
    /// No candidate is currently observed in quarantine.
    NoQuarantinedItems,
}

/// Confirmed read-only reconciliation observations. Both leases are released
/// before this is returned. A further independent restore authorization,
/// current safety checks and durable restore intent are required.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryReview {
    request: RecoveryRequest,
    entries: Vec<RecoveryEntryReview>,
    restore_history: Option<RestoreHistory>,
    continuations: Vec<RestoreHistory>,
}

impl RecoveryReview {
    /// Exact new review request and historical journal digest.
    pub fn request(&self) -> &RecoveryRequest {
        &self.request
    }
    /// All observed entries, including pending and conflicting entries.
    pub fn entries(&self) -> &[RecoveryEntryReview] {
        &self.entries
    }

    /// Historical restore log observed during this exact dual-scope review.
    pub fn restore_history(&self) -> Option<&RestoreHistory> {
        self.restore_history.as_ref()
    }

    /// Ordered, validated V2 follow-up receipts after the immutable V1 attempt.
    pub fn continuation_history(&self) -> &[RestoreHistory] {
        &self.continuations
    }

    fn restore_ids(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.restore_history
            .iter()
            .chain(&self.continuations)
            .flat_map(|h| [h.request_id, h.review_request_id])
    }

    /// Descriptive eligibility for a new explicitly selected V2 attempt.
    /// Only a fully successful, currently consistent prefix admits another
    /// candidate, and every candidate still needs a new dual-scope confirmation.
    pub fn continuation_indices(&self) -> impl Iterator<Item = usize> + '_ {
        let eligible = self.restore_history.is_some()
            && self.continuations.len() < MAX_CONTINUATION_ATTEMPTS as usize
            && self
                .restore_history
                .iter()
                .chain(&self.continuations)
                .all(|h| {
                    h.state == RestoreState::Restored
                        && self.entries.iter().any(|entry| {
                            entry.source_index == h.source_index
                                && entry.disposition == RecoveryDisposition::ObservedRestored
                        })
                })
            && !self.entries.iter().any(|e| {
                matches!(
                    e.disposition,
                    RecoveryDisposition::Missing
                        | RecoveryDisposition::Conflict
                        | RecoveryDisposition::RestoreUncertain
                )
            });
        self.entries
            .iter()
            .filter(move |e| {
                eligible
                    && e.disposition == RecoveryDisposition::ObservedInQuarantine
                    && e.recorded_restore.is_none()
            })
            .map(|e| e.source_index)
    }

    /// Conservative aggregate across all entries, with conflicts and
    /// unresolved intents taking priority over any quarantined candidates.
    pub fn coordination(&self) -> RecoveryCoordination {
        if self.entries.iter().any(|e| {
            matches!(
                e.disposition,
                RecoveryDisposition::Missing | RecoveryDisposition::Conflict
            )
        }) {
            RecoveryCoordination::NeedsInvestigation
        } else if self
            .restore_history
            .iter()
            .chain(&self.continuations)
            .any(|h| h.state == RestoreState::Uncertain)
        {
            RecoveryCoordination::NeedsReconciliation
        } else if self.restore_history.is_some() {
            RecoveryCoordination::ExistingAttempt
        } else if self
            .entries
            .iter()
            .any(|e| e.disposition == RecoveryDisposition::ObservedInQuarantine)
        {
            RecoveryCoordination::AwaitingSelection
        } else {
            RecoveryCoordination::NoQuarantinedItems
        }
    }

    /// Original indices currently observed in quarantine, in frozen report
    /// order. This is only a display queue, not a list of executable actions.
    pub fn observed_quarantine_indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.entries
            .iter()
            .filter(|e| {
                e.source_location == RecoveryLocation::Absent
                    && e.quarantine_location == RecoveryLocation::MatchesRecordedDirectory
            })
            .map(|e| e.source_index)
    }
}

/// Read-only recovery preflight failure.
#[derive(Debug, thiserror::Error)]
pub enum RecoveryError {
    /// Request is not a fresh review of a historical operation.
    #[error("invalid recovery review request")]
    InvalidRequest,
    /// The journal changed after the review request was constructed.
    #[error("historical cleanup journal changed")]
    JournalChanged,
    /// An existing sidecar changed or appeared during review.
    #[error("historical restore journal changed")]
    RestoreJournalChanged,
    /// Connection, request or reviewed operation changed.
    #[error("recovery review context changed")]
    ContextChanged,
    /// A selected root does not match the recorded or active object.
    #[error("recovery root identity changed")]
    RootChanged,
    /// Endpoint evidence changed during the review.
    #[error("recovery endpoint observations changed")]
    ObservationChanged,
    /// Recovery path observation or retained history handle budget exceeded.
    #[error("recovery observation budget exceeded")]
    Budget,
    /// Journal was missing, invalid or unavailable.
    #[error(transparent)]
    Journal(#[from] JournalError),
    /// A trusted selection, consent or session check failed.
    #[error(transparent)]
    Access(#[from] CleanupAccessError),
    /// A handle-relative path or mount check failed.
    #[error(transparent)]
    Filesystem(#[from] FilesystemError),
    /// A no-follow metadata observation failed.
    #[error(transparent)]
    Preflight(#[from] PlanPreflightError),
}

fn check_cancel(cancellation: &CancellationToken) -> Result<(), RecoveryError> {
    if cancellation.is_cancelled() {
        return Err(CleanupAccessError::Cancelled.into());
    }
    Ok(())
}

fn context<B: RecoveryAccessBackend>(
    request: &RecoveryRequest,
    backend: &mut B,
    cancellation: &CancellationToken,
) -> Result<(), RecoveryError> {
    check_cancel(cancellation)?;
    let live = backend.live_context()?;
    if !live.connected {
        return Err(CleanupAccessError::Disconnected.into());
    }
    if live.key.session_id != request.key.session_id {
        return Err(CleanupAccessError::SessionMismatch.into());
    }
    if live.key != request.key
        || !live.scan_idle
        || live.operation_id != request.operation_id
        || live.journal_sha256 != request.journal_sha256
    {
        return Err(RecoveryError::ContextChanged);
    }
    check_cancel(cancellation)
}

#[derive(PartialEq, Eq)]
struct Endpoint {
    location: RecoveryLocation,
    components: Vec<Option<EntryObservation>>,
    directories: Vec<Identity>,
}

fn endpoint(
    root: &AbsoluteChain,
    path: &Path,
    expected: (u64, u64),
    protected: &HashSet<(u64, u64)>,
    cancellation: &CancellationToken,
) -> Result<Endpoint, RecoveryError> {
    let names = relative_names(&root.path, path, false)?;
    let mut evidence = Endpoint {
        location: RecoveryLocation::Absent,
        components: Vec::new(),
        directories: Vec::new(),
    };
    let mut current: Option<PinnedDir> = None;
    let mut seen = protected.clone();
    for (i, name) in names.iter().enumerate() {
        check_cancel(cancellation)?;
        let parent = current.as_ref().unwrap_or(root.root());
        let last = i + 1 == names.len();
        let Some(observed) = observe_entry(parent, name, &root.root().identity)? else {
            evidence.components.push(None);
            evidence.location = if last {
                RecoveryLocation::Absent
            } else {
                RecoveryLocation::MissingAncestor
            };
            return Ok(evidence);
        };
        if observed.kind != FileType::Directory {
            evidence.components.push(Some(observed));
            evidence.location = if last {
                RecoveryLocation::Occupied
            } else {
                RecoveryLocation::BlockedAncestor
            };
            return Ok(evidence);
        }
        let child = parent.open_child(name)?;
        if !child.identity.same_mount(&root.root().identity) {
            return Err(FilesystemError::MountBoundary.into());
        }
        if object_key(&child.identity) != observed.key
            || EntryObservation::from_stat(
                &fs::fstat(&child.file).map_err(FilesystemError::Inspect)?,
            )? != observed
        {
            return Err(RecoveryError::ObservationChanged);
        }
        if !seen.insert(observed.key) {
            return Err(FilesystemError::OverlappingRoots.into());
        }
        evidence.location = if last && observed.key == expected {
            RecoveryLocation::MatchesRecordedDirectory
        } else {
            RecoveryLocation::Occupied
        };
        evidence.components.push(Some(observed));
        evidence.directories.push(child.identity.clone());
        current = Some(child);
    }
    Ok(evidence)
}

fn classify(
    state: JournalItemState,
    source: RecoveryLocation,
    destination: RecoveryLocation,
) -> RecoveryDisposition {
    use RecoveryDisposition::{Conflict, Missing, ObservedAtSource, ObservedInQuarantine};
    use RecoveryLocation::{Absent, MatchesRecordedDirectory, MissingAncestor};
    match (source, destination) {
        (MatchesRecordedDirectory, Absent | MissingAncestor)
            if matches!(
                state,
                JournalItemState::Pending
                    | JournalItemState::NotMoved
                    | JournalItemState::Uncertain
            ) =>
        {
            ObservedAtSource
        }
        (Absent, MatchesRecordedDirectory)
            if matches!(state, JournalItemState::Moved | JournalItemState::Uncertain) =>
        {
            ObservedInQuarantine
        }
        (Absent | MissingAncestor, Absent | MissingAncestor) => Missing,
        _ => Conflict,
    }
}

#[derive(PartialEq, Eq)]
struct Observation {
    review: RecoveryReview,
    evidence: Vec<(Endpoint, Endpoint)>,
}

fn component_budget(manifest: &Manifest) -> Result<(), RecoveryError> {
    let source = manifest.source.path.to_path();
    let destination = manifest.quarantine.path.to_path();
    let mut total = 0;
    for item in &manifest.items {
        total += relative_names(&source, &item.source.to_path(), false)?.len();
        total += relative_names(&destination, &item.destination.to_path(), false)?.len();
        if total > MAX_RECOVERY_COMPONENTS {
            return Err(RecoveryError::Budget);
        }
    }
    Ok(())
}

fn observe(
    request: &RecoveryRequest,
    report: &JournalReport,
    source: &AbsoluteChain,
    quarantine: &AbsoluteChain,
    cancellation: &CancellationToken,
) -> Result<Observation, RecoveryError> {
    source.revalidate()?;
    quarantine.revalidate()?;
    verify_disjoint(source, quarantine)?;
    let protected = source
        .dirs
        .iter()
        .chain(&quarantine.dirs)
        .map(|dir| object_key(&dir.identity))
        .collect();
    let mut entries = Vec::new();
    let mut evidence = Vec::new();
    for (item, (_, source_path, quarantine_path, state)) in
        report.manifest.items.iter().zip(report.entries())
    {
        check_cancel(cancellation)?;
        let left = endpoint(source, &source_path, item.object, &protected, cancellation)?;
        let right = endpoint(
            quarantine,
            &quarantine_path,
            item.object,
            &protected,
            cancellation,
        )?;
        entries.push(RecoveryEntryReview {
            source_index: item.index,
            source: source_path,
            quarantine: quarantine_path,
            recorded_state: state,
            recorded_restore: None,
            source_location: left.location,
            quarantine_location: right.location,
            disposition: classify(state, left.location, right.location),
        });
        evidence.push((left, right));
    }
    source.revalidate()?;
    quarantine.revalidate()?;
    check_cancel(cancellation)?;
    Ok(Observation {
        review: RecoveryReview {
            request: request.clone(),
            entries,
            restore_history: None,
            continuations: Vec::new(),
        },
        evidence,
    })
}

// The original historical move lock must be acquired first. Keep the
// optional sidecar lock through final review and lease release. Absence is
// also evidence and must be checked again (no-follow, no silent fallback).
struct LockedRestoreHistory {
    // Drop all sidecar locks before the caller drops the operation lock.
    continuation_files: Vec<FileSink>,
    continuations: Vec<RestoreHistory>,
    file: Option<FileSink>,
    history: Option<RestoreHistory>,
    name: String,
    total_bytes: usize,
}

fn sidecar_present(locked: &FileSink, name: &str) -> Result<bool, RecoveryError> {
    locked.check_live()?;
    match fs::statat(
        &locked.store.root().file,
        name,
        fs::AtFlags::SYMLINK_NOFOLLOW,
    ) {
        Ok(_) => Ok(true),
        Err(rustix::io::Errno::NOENT) => Ok(false),
        Err(error) => Err(FilesystemError::Inspect(error).into()),
    }
}

fn open_sidecar(locked: &FileSink, name: &str) -> Result<FileSink, RecoveryError> {
    let store = private_store(&locked.store.path)?;
    if store.root().identity != locked.store.root().identity {
        return Err(JournalError::InvalidStore.into());
    }
    Ok(open_file_sink(store, name.to_owned())?)
}

fn restore_evidence(report: &DurableRestoreReport, bytes: &[u8]) -> RestoreHistory {
    RestoreHistory {
        source_index: report.source_index(),
        state: report.state(),
        sha256: digest(bytes),
        request_id: report.request_key().request_id,
        review_request_id: report.review_request_id(),
    }
}

impl LockedRestoreHistory {
    fn check_handle_budget(locked: &FileSink, sidecars: usize) -> Result<(), RecoveryError> {
        if (locked.store.dirs.len() + 1).saturating_mul(sidecars + 1) > MAX_RESTORE_HISTORY_HANDLES
        {
            return Err(RecoveryError::Budget);
        }
        Ok(())
    }

    fn open(locked: &FileSink, historical: &JournalReport) -> Result<Self, RecoveryError> {
        Self::open_inner(locked, historical, false)
    }

    fn open_inner(
        locked: &FileSink,
        historical: &JournalReport,
        sealed: bool,
    ) -> Result<Self, RecoveryError> {
        let id = historical.operation_id();
        let name = restore::restore_filename(id);
        let mut result = Self {
            continuation_files: Vec::new(),
            continuations: Vec::new(),
            file: None,
            history: None,
            name,
            total_bytes: 0,
        };
        let mut ids = HashSet::from([historical.manifest.request_id]);
        let mut indices = HashSet::new();
        if sidecar_present(locked, &result.name)? {
            Self::check_handle_budget(locked, 1)?;
            let file = open_sidecar(locked, &result.name)?;
            let bytes = file.read_bytes()?;
            let report = restore::read_restore(&bytes, historical)?;
            let evidence = restore_evidence(&report, &bytes);
            ids.insert(evidence.request_id);
            ids.insert(evidence.review_request_id);
            indices.insert(evidence.source_index);
            result.total_bytes = bytes.len();
            result.file = Some(file);
            result.history = Some(evidence);
        }
        let mut gap = result.history.is_none();
        for sequence in 1..=MAX_CONTINUATION_ATTEMPTS {
            let name = restore::continuation_filename(id, sequence);
            if !sidecar_present(locked, &name)? {
                gap = true;
                continue;
            }
            let previous = result
                .continuations
                .last()
                .or(result.history.as_ref())
                .ok_or(JournalError::InvalidLog)?;
            if gap || previous.state != RestoreState::Restored {
                return Err(JournalError::InvalidLog.into());
            }
            Self::check_handle_budget(locked, result.continuations.len() + 2)?;
            let file = open_sidecar(locked, &name)?;
            let size = file
                .file
                .metadata()
                .map_err(|_| JournalError::InvalidLog)?
                .len();
            if size > (MAX_RESTORE_HISTORY_BYTES - result.total_bytes) as u64 {
                return Err(JournalError::Budget.into());
            }
            let bytes = file.read_bytes()?;
            if bytes.len() > MAX_RESTORE_HISTORY_BYTES - result.total_bytes {
                return Err(JournalError::Budget.into());
            }
            let binding = restore::ContinuationBinding {
                sequence,
                previous_sha256: previous.sha256.clone(),
            };
            let report = restore::read_continuation(&bytes, historical, &binding)?;
            let evidence = restore_evidence(&report, &bytes);
            if !ids.insert(evidence.request_id)
                || !ids.insert(evidence.review_request_id)
                || !indices.insert(evidence.source_index)
            {
                return Err(JournalError::InvalidLog.into());
            }
            result.total_bytes += bytes.len();
            result.continuations.push(evidence);
            result.continuation_files.push(file);
        }
        result.revalidate_inner(locked, historical, None, sealed)?;
        Ok(result)
    }

    fn verify_request(&self, request: &RestoreRequest) -> Result<(), RestoreError> {
        if self.history != request.reviewed.restore_history
            || self.continuations != request.reviewed.continuations
        {
            return Err(RestoreError::ObservationChanged);
        }
        match &request.continuation {
            None if self.history.is_none() => Ok(()),
            Some(binding) => {
                let previous = self
                    .continuations
                    .last()
                    .or(self.history.as_ref())
                    .ok_or(RestoreError::InvalidRequest)?;
                if binding.sequence as usize != self.continuations.len() + 1
                    || binding.previous_sha256 != previous.sha256
                    || !request
                        .reviewed
                        .continuation_indices()
                        .any(|index| index == request.source_index())
                    || request.reviewed.restore_ids().any(|id| {
                        id == request.authorization.key.request_id
                            || id == request.reviewed.request.key.request_id
                    })
                {
                    return Err(RestoreError::InvalidRequest);
                }
                Ok(())
            }
            _ => Err(RestoreError::AlreadyAttempted),
        }
    }

    fn revalidate(
        &self,
        locked: &FileSink,
        historical: &JournalReport,
    ) -> Result<(), RecoveryError> {
        self.revalidate_inner(locked, historical, None, false)
    }

    // The live writer owns its new slot exclusively. Do not treat that
    // specific name as an unexpected file, but validate every other slot.
    fn revalidate_except(
        &self,
        locked: &FileSink,
        historical: &JournalReport,
        sequence: Option<u8>,
    ) -> Result<(), RecoveryError> {
        self.revalidate_inner(locked, historical, Some(sequence), false)
    }

    fn revalidate_inner(
        &self,
        locked: &FileSink,
        historical: &JournalReport,
        live: Option<Option<u8>>,
        sealed: bool,
    ) -> Result<(), RecoveryError> {
        locked.check_live()?;
        if !sealed {
            ensure_unsealed(locked)?;
        }
        match (&self.file, &self.history) {
            (Some(file), Some(history)) => {
                if digest(&file.read_bytes()?) != history.sha256 {
                    return Err(RecoveryError::RestoreJournalChanged);
                }
            }
            (None, None) => {
                if live != Some(None) && sidecar_present(locked, &self.name)? {
                    return Err(RecoveryError::RestoreJournalChanged);
                }
            }
            _ => return Err(JournalError::InvalidLog.into()),
        }
        for sequence in 1..=MAX_CONTINUATION_ATTEMPTS {
            let position = sequence as usize - 1;
            if let Some(evidence) = self.continuations.get(position) {
                if digest(&self.continuation_files[position].read_bytes()?) != evidence.sha256 {
                    return Err(RecoveryError::RestoreJournalChanged);
                }
            } else if live != Some(Some(sequence))
                && sidecar_present(
                    locked,
                    &restore::continuation_filename(historical.operation_id(), sequence),
                )?
            {
                return Err(RecoveryError::RestoreJournalChanged);
            }
        }
        // A V1 observation receipt is evidence that an uncertain V1
        // restore already existed. Never treat an orphaned receipt as an
        // unused operation, or allow a receipt beside a successful prefix.
        // Check again throughout preparation and the live writer lifetime.
        // Existing (even malformed) observations beside an uncertain V1
        // remain inspectable without granting any retry.
        if sidecar_present(locked, &reconciliation::filename(historical.operation_id()))?
            && (self
                .history
                .as_ref()
                .is_none_or(|h| h.state != RestoreState::Uncertain)
                || !self.continuations.is_empty()
                || live.is_some())
        {
            return Err(RecoveryError::RestoreJournalChanged);
        }
        // A V2 observation can only refer to the final uncertain attempt
        // of this contiguous history. Orphaned, earlier, incompatible or
        // in-flight observation names block admission instead of permitting
        // reuse of a missing attempt slot. No receipt is a success outcome.
        for sequence in 1..=MAX_CONTINUATION_ATTEMPTS {
            if sidecar_present(
                locked,
                &reconciliation::continuation_filename(historical.operation_id(), sequence),
            )? && (live.is_some()
                || usize::from(sequence) != self.continuations.len()
                || self
                    .continuations
                    .last()
                    .is_none_or(|h| h.state != RestoreState::Uncertain))
            {
                return Err(RecoveryError::RestoreJournalChanged);
            }
        }
        Ok(())
    }

    fn read_continuation(
        &self,
        historical: &JournalReport,
        sequence: u8,
    ) -> Result<DurableRestoreReport, RecoveryError> {
        let position = usize::from(
            sequence
                .checked_sub(1)
                .ok_or(RecoveryError::InvalidRequest)?,
        );
        let file = self
            .continuation_files
            .get(position)
            .ok_or(RecoveryError::InvalidRequest)?;
        let previous = if position == 0 {
            self.history.as_ref()
        } else {
            self.continuations.get(position - 1)
        }
        .ok_or(JournalError::InvalidLog)?;
        let bytes = file.read_bytes()?;
        if digest(&bytes) != self.continuations[position].sha256 {
            return Err(RecoveryError::RestoreJournalChanged);
        }
        Ok(restore::read_continuation(
            &bytes,
            historical,
            &restore::ContinuationBinding {
                sequence,
                previous_sha256: previous.sha256.clone(),
            },
        )?)
    }

    fn annotate(&self, mut observation: Observation) -> Result<Observation, RecoveryError> {
        for history in self.history.iter().chain(&self.continuations) {
            let entry = observation
                .review
                .entries
                .iter_mut()
                .find(|entry| entry.source_index == history.source_index)
                .ok_or(JournalError::InvalidLog)?;
            entry.recorded_restore = Some(history.state);
            entry.disposition = classify_restore(
                history.state,
                entry.source_location,
                entry.quarantine_location,
            );
        }
        observation.review.restore_history = self.history.clone();
        observation.review.continuations = self.continuations.clone();
        Ok(observation)
    }
}

fn classify_restore(
    state: RestoreState,
    source: RecoveryLocation,
    quarantine: RecoveryLocation,
) -> RecoveryDisposition {
    use RecoveryDisposition::{
        Conflict, Missing, ObservedRestored, RestoreStoppedInQuarantine, RestoreUncertain,
    };
    use RecoveryLocation::{Absent, MatchesRecordedDirectory, MissingAncestor};
    let at_source =
        source == MatchesRecordedDirectory && matches!(quarantine, Absent | MissingAncestor);
    let in_quarantine = source == Absent && quarantine == MatchesRecordedDirectory;
    if matches!(source, Absent | MissingAncestor) && matches!(quarantine, Absent | MissingAncestor)
    {
        return Missing;
    }
    match state {
        RestoreState::Restored if at_source => ObservedRestored,
        RestoreState::InterruptedBeforeIntent | RestoreState::NotRestored if in_quarantine => {
            RestoreStoppedInQuarantine
        }
        RestoreState::Uncertain if at_source || in_quarantine => RestoreUncertain,
        _ => Conflict,
    }
}

impl CleanupSession {
    /// Perform a new two-root selection and read-only reconciliation. Consume
    /// the request ID even on failure; share the cleanup session replay budget.
    /// Retain the historical file's lock throughout and compare its exact bytes
    /// and current endpoint metadata again after explicit review. Never append
    /// to the journal, issue a restore permit, or mutate source/quarantine.
    pub fn probe_recovery<B: RecoveryAccessBackend>(
        &mut self,
        store: &Path,
        request: &RecoveryRequest,
        backend: &mut B,
        cancellation: &CancellationToken,
    ) -> Result<RecoveryReview, RecoveryError> {
        self.admit_request(request.key)?;
        let result = probe(store, request, backend, cancellation);
        if matches!(
            result,
            Err(RecoveryError::Access(
                CleanupAccessError::Disconnected | CleanupAccessError::SessionMismatch
            ))
        ) {
            self.close();
        }
        result
    }
}

fn check_active<B: RecoveryAccessBackend>(
    request: &RecoveryRequest,
    backend: &mut B,
    left: &B::Lease,
    right: &B::Lease,
) -> Result<(), RecoveryError> {
    if backend.inspect_active(left)? != request.scope(ScopeRole::Source)
        || backend.inspect_active(right)? != request.scope(ScopeRole::Destination)
    {
        return Err(RecoveryError::RootChanged);
    }
    Ok(())
}

fn probe<B: RecoveryAccessBackend>(
    store: &Path,
    request: &RecoveryRequest,
    backend: &mut B,
    cancellation: &CancellationToken,
) -> Result<RecoveryReview, RecoveryError> {
    probe_with(
        store,
        request,
        backend,
        cancellation,
        |_, _, _| Ok(()),
        |backend, review| Ok(backend.final_review(review)?),
        |_, _, _, review| Ok(review),
    )
}

// Keep the existing lock, lease and re-observation protocol in one place.
// Callers may add a distinct confirmation and a private-store-only receipt
// after both leases are released; neither hook is an execution capability.
fn probe_with<B: RecoveryAccessBackend, T>(
    store: &Path,
    request: &RecoveryRequest,
    backend: &mut B,
    cancellation: &CancellationToken,
    prepare: impl FnOnce(&FileSink, &JournalReport, &LockedRestoreHistory) -> Result<(), RecoveryError>,
    review: impl FnOnce(&mut B, &RecoveryReview) -> Result<FinalDecision, RecoveryError>,
    finish: impl FnOnce(
        &FileSink,
        &JournalReport,
        &LockedRestoreHistory,
        RecoveryReview,
    ) -> Result<T, RecoveryError>,
) -> Result<T, RecoveryError> {
    context(request, backend, cancellation)?;
    let locked = open_historical(request.operation_id, store)?;
    let historical = locked.read_report(request.operation_id)?;
    request.verify_report(&historical)?;
    component_budget(&historical.manifest)?;
    let restore_history = LockedRestoreHistory::open(&locked, &historical)?;
    prepare(&locked, &historical, &restore_history)?;
    let left = backend.select(request, ScopeRole::Source)?;
    if backend.inspect_selection(&left)? != request.scope(ScopeRole::Source) {
        return Err(RecoveryError::RootChanged);
    }
    context(request, backend, cancellation)?;
    let right = backend.select(request, ScopeRole::Destination)?;
    if backend.inspect_selection(&right)? != request.scope(ScopeRole::Destination) {
        return Err(RecoveryError::RootChanged);
    }
    context(request, backend, cancellation)?;
    let left_lease = backend.acquire(left)?;
    context(request, backend, cancellation)?;
    if backend.inspect_active(&left_lease)? != request.scope(ScopeRole::Source) {
        return Err(RecoveryError::RootChanged);
    }
    let right_lease = backend.acquire(right)?;
    context(request, backend, cancellation)?;
    check_active(request, backend, &left_lease, &right_lease)?;
    let (source_path, quarantine_path) = request.roots();
    let source = AbsoluteChain::open(&source_path)?;
    let quarantine = AbsoluteChain::open(&quarantine_path)?;
    if object_key(&source.root().identity) != request.source.object
        || object_key(&quarantine.root().identity) != request.quarantine.object
    {
        return Err(RecoveryError::RootChanged);
    }
    verify_disjoint(&source, &quarantine)?;
    if chain_overlaps(&locked.store, &source) || chain_overlaps(&locked.store, &quarantine) {
        return Err(JournalError::InvalidStore.into());
    }
    restore_history.revalidate(&locked, &historical)?;
    let observed = restore_history.annotate(observe(
        request,
        &historical,
        &source,
        &quarantine,
        cancellation,
    )?)?;
    context(request, backend, cancellation)?;
    check_active(request, backend, &left_lease, &right_lease)?;
    request.verify_report(&locked.read_report(request.operation_id)?)?;
    restore_history.revalidate(&locked, &historical)?;
    if review(backend, &observed.review)? != FinalDecision::Approve {
        return Err(CleanupAccessError::Cancelled.into());
    }
    context(request, backend, cancellation)?;
    check_active(request, backend, &left_lease, &right_lease)?;
    restore_history.revalidate(&locked, &historical)?;
    if restore_history.annotate(observe(
        request,
        &historical,
        &source,
        &quarantine,
        cancellation,
    )?)? != observed
    {
        return Err(RecoveryError::ObservationChanged);
    }
    request.verify_report(&locked.read_report(request.operation_id)?)?;
    context(request, backend, cancellation)?;
    check_active(request, backend, &left_lease, &right_lease)?;
    drop(quarantine);
    drop(source);
    drop(right_lease);
    drop(left_lease);
    context(request, backend, cancellation)?;
    request.verify_report(&locked.read_report(request.operation_id)?)?;
    restore_history.revalidate(&locked, &historical)?;
    finish(&locked, &historical, &restore_history, observed.review)
}

#[path = "filesystem_restore.rs"]
mod restore;
pub use restore::{
    DurableRestoreReport, RestoreAccessBackend, RestoreAttempt, RestoreError, RestoreInFlight,
    RestoreOutcome, RestorePreview, RestoreRequest, RestoreState,
};

#[path = "filesystem_reconciliation.rs"]
mod reconciliation;
pub use reconciliation::{
    DurableReconciliationReceipt, ReconciliationAccessBackend, ReconciliationRequest,
    UncertainRestoreObservation,
};

#[path = "filesystem_retention.rs"]
mod retention;
pub(super) use retention::ensure_unsealed;
pub use retention::{
    DurableArchiveIndex, DurableJournalArchive, DurableRetentionSeal, RetentionAccessBackend,
    RetentionRequest,
};
