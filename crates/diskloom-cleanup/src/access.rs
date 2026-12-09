//! P4-B1 portable, one-shot dual-scope authorization preflight.
//!
//! This is NOT a write capability and does not call the legacy CleanupExecutor.
//! Only a trusted local adapter may implement the interaction/lease methods.
//! For independent distribution these are process-local selection guards,
//! not an OS security-scoped bookmark or additional native write authority. No IPC DTO,
//! scan bookmark, ordinary path or report acknowledgement may implement them.

use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
};

use diskloom_access::GrantRef;
use diskloom_core::cleanup::{CleanupDestination, CleanupPlan};
use uuid::Uuid;

use crate::CancellationToken;

/// Maximum requests in one authenticated connection, with no replay eviction.
/// A new connection must have a new locally generated session identity.
pub const MAX_SESSION_REQUESTS: usize = 4096;
/// Maximum selected findings admitted by this portable preflight.
/// The future IPC decoder must also enforce a bounded byte/path budget.
pub const MAX_REQUEST_ENTRIES: usize = 4096;

/// Identity of a request within the authenticated connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RequestKey {
    /// Locally generated connection/session identity, not a credential.
    pub session_id: Uuid,
    /// Unique request identity, never reused in the connection.
    pub request_id: Uuid,
}

/// Immutable report context. A request is descriptive, not authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupRequest {
    key: RequestKey,
    scan_grant: GrantRef,
    plan: CleanupPlan,
}

impl CleanupRequest {
    /// Freeze the descriptive quarantine request; reject unsupported plans.
    pub fn new(
        key: RequestKey,
        scan_grant: GrantRef,
        plan: CleanupPlan,
    ) -> Result<Self, CleanupAccessError> {
        if key.session_id.is_nil() || key.request_id.is_nil() || scan_grant.generation == 0 {
            return Err(CleanupAccessError::InvalidRequest);
        }
        if plan.destination() != CleanupDestination::Quarantine {
            return Err(CleanupAccessError::UnsupportedIntent);
        }
        if !plan.assessment().can_confirm()
            || plan.entries().len() > MAX_REQUEST_ENTRIES
            || !absolute_clean(plan.root())
        {
            return Err(CleanupAccessError::InvalidRequest);
        }
        Ok(Self {
            key,
            scan_grant,
            plan,
        })
    }

    /// Freeze an ordinary independent-distribution report. The journal's
    /// existing GrantRef field is a descriptive local context identity,
    /// not a sandbox grant, catalog record or bookmark.
    pub fn new_local(key: RequestKey, plan: CleanupPlan) -> Result<Self, CleanupAccessError> {
        let generation = plan
            .report_revision()
            .checked_add(1)
            .ok_or(CleanupAccessError::InvalidRequest)?;
        Self::new(key, GrantRef::local_report(generation), plan)
    }

    /// Exact request identity.
    pub fn key(&self) -> RequestKey {
        self.key
    }

    /// Read-only scan generation, never a write capability.
    pub fn scan_grant(&self) -> GrantRef {
        self.scan_grant
    }

    /// Exact immutable report plan, including its original revision.
    pub fn plan(&self) -> &CleanupPlan {
        &self.plan
    }
}

/// Trusted process-local observation, not an IPC acknowledgement.
pub struct LiveContext<'a> {
    /// The currently authenticated connection identity.
    pub session_id: Uuid,
    /// Current reviewed plan, including the complete frozen findings.
    pub plan: &'a CleanupPlan,
    /// Current read-only scan grant generation.
    pub scan_grant: GrantRef,
    /// The scan worker has exited and its scope has been released.
    pub scan_idle: bool,
    /// The current plan has been reviewed.
    pub reviewed: bool,
    /// The authenticated connection is still live.
    pub connected: bool,
}

/// A role must be bound to the original request; it is not interchangeable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeRole {
    /// The exact scan root, selected again in the cleanup process.
    Source,
    /// An existing, independently selected quarantine directory.
    Destination,
}

/// Observed directory identity, not an authorization token.
///
/// The adapter must obtain this from the actual selected/active directory
/// object, never from a request field. The native no-follow/identity checks
/// and real ancestry/volume verification remain separate B1/B2 requirements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopeEvidence {
    /// The request whose native selection produced this evidence.
    pub key: RequestKey,
    /// The explicitly selected role.
    pub role: ScopeRole,
    /// The exact absolute native path of the observed directory.
    pub path: PathBuf,
    /// Filesystem device identifier.
    pub device: u64,
    /// Stable object identifier within that device.
    pub inode: u64,
}

/// Result of the trusted cleanup process's separate final confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinalDecision {
    /// The user approved the complete frozen plan and both selected roots.
    Approve,
    /// The user declined or closed the confirmation.
    Cancel,
}

/// Trusted local interaction adapter contract; no production UI adapter here.
///
/// Selection/lease associated types are owned and opaque to this coordinator.
/// Each lease must own exactly one successful acquisition and release it on
/// Drop (including unwind). Partial acquisition failures must be cleaned up
/// inside the adapter. A native implementation must verify selected objects,
/// consent, signed process identity, and real access independently. Implementing
/// this trait in arbitrary code does not establish OS authorization.
pub trait WriteScopeBackend {
    /// Opaque native selection, bound to a request/role.
    type Selection;
    /// Opaque active scope, with RAII release.
    type Lease;

    /// Observe the currently authenticated context from trusted local state.
    fn live_context(&mut self) -> Result<LiveContext<'_>, CleanupAccessError>;

    /// Perform explicit native selection in the independent cleanup domain.
    fn select(
        &mut self,
        request: &CleanupRequest,
        role: ScopeRole,
    ) -> Result<Self::Selection, CleanupAccessError>;

    /// Observe the actual object behind the native selection.
    fn inspect_selection(
        &mut self,
        selection: &Self::Selection,
    ) -> Result<ScopeEvidence, CleanupAccessError>;

    /// Show a separate final confirmation of the exact plan and both roots.
    /// This is a trusted process-local user action, never an IPC boolean.
    fn final_confirmation(
        &mut self,
        request: &CleanupRequest,
        source: &ScopeEvidence,
        destination: &ScopeEvidence,
    ) -> Result<FinalDecision, CleanupAccessError>;

    /// Consume a selection to acquire a scope. Deny stale or moved selections.
    fn acquire(&mut self, selection: Self::Selection) -> Result<Self::Lease, CleanupAccessError>;

    /// Re-observe the actual live scope and directory identity.
    fn inspect_active(&mut self, lease: &Self::Lease) -> Result<ScopeEvidence, CleanupAccessError>;
}

/// Independent portable authorization errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum CleanupAccessError {
    /// Malformed, inconsistent or oversized request.
    #[error("invalid cleanup request")]
    InvalidRequest,
    /// Restore/system trash are not admitted by this preflight increment.
    #[error("unsupported cleanup intent")]
    UnsupportedIntent,
    /// A request belongs to a different authenticated connection.
    #[error("cleanup session mismatch")]
    SessionMismatch,
    /// A request was already attempted, including cancelled/failed attempts.
    #[error("cleanup request already consumed")]
    Replay,
    /// The bounded connection request history is full; do not evict IDs.
    #[error("cleanup session request limit reached")]
    SessionExhausted,
    /// Report, scan generation, review or worker lifetime changed.
    #[error("cleanup scan context changed")]
    ScanContextChanged,
    /// User cancellation requested stopping this request.
    #[error("cleanup cancelled")]
    Cancelled,
    /// The authenticated connection is no longer live.
    #[error("cleanup connection disconnected")]
    Disconnected,
    /// The session was permanently closed; do not reuse it after reconnect.
    #[error("cleanup session closed")]
    SessionClosed,
    /// An independent native scope was denied.
    #[error("cleanup scope denied")]
    ScopeDenied,
    /// Selection or lease does not match the approved request/role/root.
    #[error("cleanup scope mismatch")]
    ScopeMismatch,
    /// Source and destination overlap, alias, or lack usable identity.
    #[error("invalid or overlapping cleanup roots")]
    InvalidRoots,
    /// The two directories are on different filesystems.
    #[error("cleanup roots are on different filesystems")]
    CrossDevice,
    /// A previously selected object changed or became stale.
    #[error("cleanup scope identity changed")]
    IdentityChanged,
}

/// Non-capability receipt of the portable preflight. Both leases have already
/// been released. This result cannot be converted into execution confirmation.
#[derive(Debug, PartialEq, Eq)]
pub struct AuthorizationProbe {
    key: RequestKey,
}

impl AuthorizationProbe {
    /// Identity of the completed probe, not a grant or execution receipt.
    pub fn key(&self) -> RequestKey {
        self.key
    }
}

/// One authenticated connection's bounded one-shot request coordinator.
///
/// A trusted IPC adapter must generate a fresh local session ID per connection
/// and discard the entire session on disconnect. Do not reconstruct sessions
/// from incoming request IDs. The read-only probe returns no execution
/// permission; the direct-distribution executor independently checks consent.
pub struct CleanupSession {
    id: Uuid,
    used: HashSet<Uuid>,
    closed: bool,
}

impl CleanupSession {
    /// Create a fresh locally identified session; the caller must authenticate
    /// the connection (or own the trusted local UI context) before admitting any request.
    pub fn new(id: Uuid) -> Result<Self, CleanupAccessError> {
        if id.is_nil() {
            return Err(CleanupAccessError::InvalidRequest);
        }
        Ok(Self {
            id,
            used: HashSet::new(),
            closed: false,
        })
    }

    /// Permanently close this session. A reconnect requires a new session ID.
    pub fn close(&mut self) {
        self.closed = true;
    }

    // Share one replay namespace across cleanup and recovery admission.
    pub(crate) fn admit_request(&mut self, key: RequestKey) -> Result<(), CleanupAccessError> {
        if self.closed {
            return Err(CleanupAccessError::SessionClosed);
        }
        if key.session_id != self.id {
            return Err(CleanupAccessError::SessionMismatch);
        }
        if self.used.contains(&key.request_id) {
            return Err(CleanupAccessError::Replay);
        }
        if self.used.len() >= MAX_SESSION_REQUESTS {
            return Err(CleanupAccessError::SessionExhausted);
        }
        self.used.insert(key.request_id);
        Ok(())
    }

    /// Run selection, separate confirmation, acquisition and live validation.
    ///
    /// The ID is consumed before selection, even on error or unwind. All
    /// successful acquisitions are held together through validation, then
    /// released in reverse order before returning. This function does not move
    /// files, write receipts, return leases, or enable the legacy executor.
    pub fn probe<B: WriteScopeBackend>(
        &mut self,
        request: &CleanupRequest,
        backend: &mut B,
        cancellation: &CancellationToken,
    ) -> Result<AuthorizationProbe, CleanupAccessError> {
        self.admit_request(request.key)?;
        let result = probe_once(request, backend, cancellation);
        if matches!(
            result,
            Err(CleanupAccessError::Disconnected | CleanupAccessError::SessionMismatch)
        ) {
            self.close();
        }
        result
    }
}

fn probe_once<B: WriteScopeBackend>(
    request: &CleanupRequest,
    backend: &mut B,
    cancellation: &CancellationToken,
) -> Result<AuthorizationProbe, CleanupAccessError> {
    check_context(request, backend, cancellation)?;
    let source = backend.select(request, ScopeRole::Source)?;
    let source_info = backend.inspect_selection(&source)?;
    check_scope(request, ScopeRole::Source, &source_info)?;
    check_context(request, backend, cancellation)?;
    let destination = backend.select(request, ScopeRole::Destination)?;
    let destination_info = backend.inspect_selection(&destination)?;
    check_scope(request, ScopeRole::Destination, &destination_info)?;
    check_pair(&source_info, &destination_info)?;
    check_context(request, backend, cancellation)?;
    if backend.final_confirmation(request, &source_info, &destination_info)?
        != FinalDecision::Approve
    {
        return Err(CleanupAccessError::Cancelled);
    }
    check_context(request, backend, cancellation)?;

    // Selections are consumed once. A failed second acquisition, cancellation
    // or panic drops the first lease automatically.
    let source_lease = backend.acquire(source)?;
    check_context(request, backend, cancellation)?;
    if backend.inspect_active(&source_lease)? != source_info {
        return Err(CleanupAccessError::IdentityChanged);
    }
    check_context(request, backend, cancellation)?;
    let destination_lease = backend.acquire(destination)?;
    check_context(request, backend, cancellation)?;
    // Observe both again while both leases are actually held.
    if backend.inspect_active(&source_lease)? != source_info
        || backend.inspect_active(&destination_lease)? != destination_info
    {
        return Err(CleanupAccessError::IdentityChanged);
    }
    check_context(request, backend, cancellation)?;
    drop(destination_lease);
    drop(source_lease);
    check_context(request, backend, cancellation)?;
    Ok(AuthorizationProbe { key: request.key })
}

fn absolute_clean(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|c| c == Component::ParentDir)
}

pub(crate) fn check_context<B: WriteScopeBackend>(
    request: &CleanupRequest,
    backend: &mut B,
    cancellation: &CancellationToken,
) -> Result<(), CleanupAccessError> {
    if cancellation.is_cancelled() {
        return Err(CleanupAccessError::Cancelled);
    }
    let live = backend.live_context()?;
    if !live.connected {
        return Err(CleanupAccessError::Disconnected);
    }
    if live.session_id != request.key.session_id {
        return Err(CleanupAccessError::SessionMismatch);
    }
    if !live.scan_idle
        || !live.reviewed
        || live.scan_grant != request.scan_grant
        || live.plan != &request.plan
    {
        return Err(CleanupAccessError::ScanContextChanged);
    }
    if cancellation.is_cancelled() {
        return Err(CleanupAccessError::Cancelled);
    }
    Ok(())
}

pub(crate) fn check_scope(
    request: &CleanupRequest,
    role: ScopeRole,
    evidence: &ScopeEvidence,
) -> Result<(), CleanupAccessError> {
    if evidence.key != request.key
        || evidence.role != role
        || (role == ScopeRole::Source && evidence.path != request.plan.root())
    {
        return Err(CleanupAccessError::ScopeMismatch);
    }
    if !absolute_clean(&evidence.path) || evidence.inode == 0 {
        return Err(CleanupAccessError::InvalidRoots);
    }
    Ok(())
}

pub(crate) fn check_pair(
    source: &ScopeEvidence,
    destination: &ScopeEvidence,
) -> Result<(), CleanupAccessError> {
    if source.device != destination.device {
        return Err(CleanupAccessError::CrossDevice);
    }
    if source.inode == destination.inode
        || source.path.starts_with(&destination.path)
        || destination.path.starts_with(&source.path)
    {
        return Err(CleanupAccessError::InvalidRoots);
    }
    Ok(())
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
