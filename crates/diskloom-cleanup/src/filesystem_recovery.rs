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
    JournalError, JournalItemState, JournalReport, Manifest, RootRecord, chain_overlaps,
    object_key, open_historical,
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
    /// Conservative location classification.
    pub disposition: RecoveryDisposition,
}

/// Confirmed read-only reconciliation observations. Both leases are released
/// before this is returned. A further independent restore authorization,
/// current safety checks and durable restore intent are required.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryReview {
    request: RecoveryRequest,
    entries: Vec<RecoveryEntryReview>,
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
    /// Connection, request or reviewed operation changed.
    #[error("recovery review context changed")]
    ContextChanged,
    /// A selected root does not match the recorded or active object.
    #[error("recovery root identity changed")]
    RootChanged,
    /// Endpoint evidence changed during the review.
    #[error("recovery endpoint observations changed")]
    ObservationChanged,
    /// Too many path component observations.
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
        },
        evidence,
    })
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
    context(request, backend, cancellation)?;
    let locked = open_historical(request.operation_id, store)?;
    let historical = locked.read_report(request.operation_id)?;
    request.verify_report(&historical)?;
    component_budget(&historical.manifest)?;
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
    let observed = observe(request, &historical, &source, &quarantine, cancellation)?;
    context(request, backend, cancellation)?;
    check_active(request, backend, &left_lease, &right_lease)?;
    request.verify_report(&locked.read_report(request.operation_id)?)?;
    if backend.final_review(&observed.review)? != FinalDecision::Approve {
        return Err(CleanupAccessError::Cancelled.into());
    }
    context(request, backend, cancellation)?;
    check_active(request, backend, &left_lease, &right_lease)?;
    if observe(request, &historical, &source, &quarantine, cancellation)? != observed {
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
    Ok(observed.review)
}

#[path = "filesystem_restore.rs"]
mod restore;
pub use restore::{
    DurableRestoreReport, RestoreAccessBackend, RestoreAttempt, RestoreError, RestoreInFlight,
    RestoreOutcome, RestorePreview, RestoreRequest, RestoreState,
};
