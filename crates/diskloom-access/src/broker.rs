use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, Ordering},
    },
};

use diskloom_core::{
    ScanEvent, ScanRequest,
    usage::{DiskUsageTree, TreeLimits},
};
use diskloom_scanner::{ScanControl, scan, scan_with_tree};

use crate::{
    AccessError,
    record::{
        Catalog, CatalogStore, GrantId, GrantRef, GrantView, MAX_RECORDS, PathIdentity, Record,
        now, validate_bookmark,
    },
};

/// Native URL and its access scope, retained on the worker that resolves it.
///
/// Implementations must retain the actual native URL, not recreate it from
/// the display path. start/stop must not panic; stop must balance exactly one
/// successful start. The trait intentionally has no Send or Sync bound.
pub trait NativeScope {
    /// Begin explicit native access; false does not acquire a scope.
    fn start(&mut self) -> bool;
    /// End one successful explicit start.
    fn stop(&mut self);
    /// Obtain the directory path from the resolved native URL while scoped.
    fn root(&self) -> Result<PathBuf, AccessError>;
    /// Recreate an app-scoped read-only bookmark from this scoped URL.
    fn refresh_read_only_bookmark(&self) -> Result<Vec<u8>, AccessError>;
}

/// Native resolution result. No explicit access has been started yet.
pub struct ResolvedScope<S> {
    /// Resolved URL and its platform scope operations.
    pub scope: S,
    /// Native bookmark resolution reported a stale bookmark.
    pub stale: bool,
}

/// Trusted native adapter boundary. Resolve opaque bytes without UI or a
/// path fallback. This trait is not itself a grant of OS-level authority.
pub trait AccessBackend {
    /// Worker-local native scope type.
    type Scope: NativeScope;
    /// Resolve a read-only app-scoped bookmark into its original native URL.
    fn resolve(&mut self, bookmark: &[u8]) -> Result<ResolvedScope<Self::Scope>, AccessError>;
}

struct Lease<S: NativeScope> {
    scope: S,
}

impl<S: NativeScope> Lease<S> {
    fn acquire(mut scope: S) -> Result<Self, AccessError> {
        if !scope.start() {
            return Err(AccessError::ScopeDenied);
        }
        Ok(Self { scope })
    }
}

impl<S: NativeScope> Drop for Lease<S> {
    fn drop(&mut self) {
        self.scope.stop();
    }
}

/// Monotonic job ID within one broker lifetime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct JobId(u64);

/// Active job lifecycle. The slot is not idle until the worker releases it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobPhase {
    /// Admitted but not yet started by a worker.
    Admitted,
    /// Resolving and acquiring native access.
    Acquiring,
    /// Running the read-only scanner.
    Scanning,
    /// Cancellation requested; the worker may still hold access.
    Cancelling,
    /// Scanner returned or delivered a terminal event; access may remain held.
    Draining,
    /// Grant removal requested; the active job must finish releasing access.
    Revoking,
}

/// Read-only snapshot of the active admission slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveJob {
    /// Unique job identity.
    pub id: JobId,
    /// Current grant generation (may advance on stale refresh).
    pub grant: GrantRef,
    /// Lifecycle phase.
    pub phase: JobPhase,
}

/// Result of durably removing a grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Revocation {
    /// Catalog no longer contains the grant and no worker owns it.
    Removed,
    /// Catalog no longer contains the grant; wait for this job to finish.
    Draining(JobId),
}

/// Bounded per-job scanner parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanLimits {
    /// Maximum traversal depth, 1 through 64.
    pub max_depth: usize,
    /// Maximum directory entries, 1 through 1,000,000.
    pub max_entries: usize,
    /// Include hidden descendant directories.
    pub include_hidden: bool,
}

impl Default for ScanLimits {
    fn default() -> Self {
        Self {
            max_depth: 32,
            max_entries: 200_000,
            include_hidden: true,
        }
    }
}

impl ScanLimits {
    fn validate(self) -> Result<(), AccessError> {
        if !(1..=64).contains(&self.max_depth) || !(1..=1_000_000).contains(&self.max_entries) {
            return Err(AccessError::InvalidLimits);
        }
        Ok(())
    }
}

/// Scanner event tagged with its job. Completed/Cancelled events alone
/// are NOT proof that the worker's native lease has been released.
pub struct JobEvent {
    /// Originating job; consumers must ignore obsolete IDs.
    pub job: JobId,
    /// Original scanner event, including partial-result metadata.
    pub event: ScanEvent,
}

/// Terminal outcome reported by the scanner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanTermination {
    /// Scanner emitted Completed (possibly with partial completeness).
    Completed,
    /// Scanner emitted Cancelled.
    Cancelled,
}

/// Returned only after the lease and admission slot are released.
/// This is the worker completion notification, not a scanner event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobFinished {
    /// Finished job.
    pub job: JobId,
    /// Scanner terminal outcome or acquisition/worker failure.
    pub result: Result<ScanTermination, AccessError>,
}

/// Read-only snapshot associated with the effective grant generation.
#[derive(Debug)]
pub struct AuthorizedUsageTree {
    /// Effective grant used by the worker, including stale refresh.
    pub grant: GrantRef,
    /// Immutable tree; this is not permission to reopen any path.
    pub tree: DiskUsageTree,
}

/// Opt-in worker completion. No tree leaves the worker before lease release.
#[derive(Debug)]
pub struct JobTreeFinished {
    /// Original job outcome, unchanged.
    pub finished: JobFinished,
    /// Absent on failure, revoked grant or unavailable capture.
    pub snapshot: Option<AuthorizedUsageTree>,
}

#[derive(Clone)]
struct Cancel {
    requested: Arc<AtomicBool>,
    scanner: ScanControl,
}

impl Cancel {
    fn new() -> Self {
        Self {
            requested: Arc::new(AtomicBool::new(false)),
            scanner: ScanControl::new(),
        }
    }

    fn request(&self) -> bool {
        let first = !self.requested.swap(true, Ordering::AcqRel);
        self.scanner.cancel();
        first
    }

    fn is_requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }
}

/// Lock-free cancellation handle for UI input and dropped consumers.
/// It contains no grant or native scope and cannot admit a job.
#[derive(Clone)]
pub struct CancellationHandle(Cancel);

impl CancellationHandle {
    /// Request cancellation without waiting for catalog I/O.
    /// Returns true only for the first request.
    pub fn request_cancel(&self) -> bool {
        self.0.request()
    }
}

struct Active {
    view: ActiveJob,
    cancel: Cancel,
}

struct Inner<S> {
    store: S,
    catalog: Catalog,
    // A failed or uncertain durable write blocks new acquisitions. The
    // in-memory catalog remains the desired state; a failed removal is never
    // undone by a refresh or by a retry.
    dirty: bool,
    active: Option<Active>,
    last_job: u64,
}

impl<S: CatalogStore> Inner<S> {
    fn idle_and_clean(&self) -> Result<(), AccessError> {
        if self.dirty {
            return Err(AccessError::PersistenceFailed);
        }
        if self.active.is_some() {
            return Err(AccessError::Busy);
        }
        Ok(())
    }

    fn record(&self, grant: GrantRef) -> Result<&Record, AccessError> {
        let record = self
            .catalog
            .get(grant.id)
            .ok_or(AccessError::UnknownGrant)?;
        if record.grant != grant {
            return Err(AccessError::GenerationChanged);
        }
        Ok(record)
    }

    fn poison_persistence(&mut self) {
        self.dirty = true;
        if let Some(active) = &mut self.active {
            active.cancel.request();
            if active.view.phase != JobPhase::Revoking {
                active.view.phase = JobPhase::Cancelling;
            }
        }
    }

    fn persist_next(&mut self, next: Catalog) -> Result<(), AccessError> {
        // Reject invalid or oversized data before touching the durable store.
        next.encode()?;
        if let Err(error) = self.store.replace(&next) {
            self.poison_persistence();
            return Err(error);
        }
        self.catalog = next;
        self.dirty = false;
        Ok(())
    }

    fn check_job(&self, job: JobId) -> Result<GrantRef, AccessError> {
        if self.dirty {
            return Err(AccessError::PersistenceFailed);
        }
        let active = self
            .active
            .as_ref()
            .filter(|active| active.view.id == job)
            .ok_or(AccessError::Cancelled)?;
        self.record(active.view.grant)?;
        if active.cancel.is_requested() {
            return Err(AccessError::Cancelled);
        }
        Ok(active.view.grant)
    }
}

/// One broker owns the local catalog and permits at most one admitted job.
/// Native objects are created on the worker; the broker contains no native URL.
///
/// Store mutations and job execution may block and belong off the UI thread.
/// Admission and cancellation only coordinate the in-process state.
pub struct Broker<S: CatalogStore> {
    inner: Arc<Mutex<Inner<S>>>,
}

impl<S: CatalogStore> Clone for Broker<S> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<S: CatalogStore> Broker<S> {
    /// Load a validated catalog. Does not resolve a bookmark or start a scan.
    pub fn open(mut store: S) -> Result<Self, AccessError> {
        let catalog = store.load()?;
        catalog.encode()?;
        Ok(Self {
            inner: Arc::new(Mutex::new(Inner {
                store,
                catalog,
                dirty: false,
                active: None,
                last_job: 0,
            })),
        })
    }

    fn lock(&self) -> Result<MutexGuard<'_, Inner<S>>, AccessError> {
        self.inner
            .lock()
            .map_err(|_| AccessError::BrokerUnavailable)
    }

    /// List saved directories, all requiring native verification on use.
    /// No bookmark bytes or active native scope are returned.
    pub fn list(&self) -> Result<Vec<GrantView>, AccessError> {
        let inner = self.lock()?;
        if inner.dirty {
            return Err(AccessError::PersistenceFailed);
        }
        inner.catalog.records.iter().map(Record::view).collect()
    }

    /// Register the output of an explicit native directory selection.
    ///
    /// Only the trusted picker adapter should call this. It must have created
    /// a read-only app-scoped bookmark using the original selected URL and
    /// validated the selected directory. The stored root is for confirmation,
    /// not for opening files; each scan must resolve and start native access.
    pub fn register_selection(
        &self,
        selected_root: &Path,
        bookmark: Vec<u8>,
    ) -> Result<GrantRef, AccessError> {
        let root = PathIdentity::from_path(selected_root)?;
        validate_bookmark(&bookmark)?;
        let mut inner = self.lock()?;
        inner.idle_and_clean()?;
        if inner.catalog.records.len() >= MAX_RECORDS {
            return Err(AccessError::CapacityExceeded);
        }
        let mut id = GrantId::new();
        while inner.catalog.get(id).is_some() {
            id = GrantId::new();
        }
        let grant = GrantRef { id, generation: 1 };
        let timestamp = now();
        let mut next = inner.catalog.clone();
        next.records.push(Record {
            grant,
            root,
            bookmark,
            created_at: timestamp,
            updated_at: timestamp,
        });
        inner.persist_next(next)?;
        Ok(grant)
    }

    /// Replace a grant using a fresh explicit native picker result.
    /// The old generation becomes invalid. This is also the conservative
    /// moved-directory recovery path until a separate confirmation UI exists.
    pub fn reauthorize_selection(
        &self,
        grant: GrantRef,
        selected_root: &Path,
        bookmark: Vec<u8>,
    ) -> Result<GrantRef, AccessError> {
        let root = PathIdentity::from_path(selected_root)?;
        validate_bookmark(&bookmark)?;
        let mut inner = self.lock()?;
        inner.idle_and_clean()?;
        inner.record(grant)?;
        let mut next = inner.catalog.clone();
        let record = next.get_mut(grant.id).ok_or(AccessError::UnknownGrant)?;
        record.grant.generation = record
            .grant
            .generation
            .checked_add(1)
            .ok_or(AccessError::CounterExhausted)?;
        record.root = root;
        record.bookmark = bookmark;
        record.updated_at = record.updated_at.max(now());
        let replacement = record.grant;
        inner.persist_next(next)?;
        Ok(replacement)
    }

    /// Admit an exact saved generation. The returned job owns the slot;
    /// dropping it before spawn or execution releases the slot.
    pub fn admit(&self, grant: GrantRef) -> Result<Job<S>, AccessError> {
        let mut inner = self.lock()?;
        inner.idle_and_clean()?;
        let record = inner.record(grant)?.clone();
        let id = JobId(
            inner
                .last_job
                .checked_add(1)
                .ok_or(AccessError::CounterExhausted)?,
        );
        inner.last_job = id.0;
        let cancel = Cancel::new();
        inner.active = Some(Active {
            view: ActiveJob {
                id,
                grant,
                phase: JobPhase::Admitted,
            },
            cancel: cancel.clone(),
        });
        Ok(Job {
            broker: self.clone(),
            record,
            id,
            cancel,
        })
    }

    /// Snapshot the active slot, including during cancellation and revocation.
    pub fn active_job(&self) -> Result<Option<ActiveJob>, AccessError> {
        Ok(self.lock()?.active.as_ref().map(|active| {
            let mut view = active.view;
            if active.cancel.is_requested()
                && !matches!(view.phase, JobPhase::Revoking | JobPhase::Draining)
            {
                view.phase = JobPhase::Cancelling;
            }
            view
        }))
    }

    /// Request cancellation of exactly one active job. Does not release it.
    pub fn cancel(&self, id: JobId) -> Result<bool, AccessError> {
        let mut inner = self.lock()?;
        let Some(active) = inner.active.as_mut().filter(|active| active.view.id == id) else {
            return Ok(false);
        };
        if active.cancel.is_requested() {
            return Ok(false);
        }
        active.cancel.request();
        if !matches!(active.view.phase, JobPhase::Revoking | JobPhase::Draining) {
            active.view.phase = JobPhase::Cancelling;
        }
        Ok(true)
    }

    /// Durably remove the stable grant ID, regardless of its current generation.
    /// A running job must still release its native scope. A persistence error
    /// does not mean durable removal: admission stays blocked, the desired
    /// removal remains in memory, and the worker is cancelled.
    pub fn revoke(&self, id: GrantId) -> Result<Revocation, AccessError> {
        let mut inner = self.lock()?;
        // Serialize deletion with refresh and admission. An atomic deletion
        // from the catalog is the durable revocation marker; IDs aren't reused.
        inner.catalog.records.retain(|record| record.grant.id != id);
        let draining = inner
            .active
            .as_ref()
            .filter(|active| active.view.grant.id == id)
            .map(|active| active.view.id);
        if let Some(active) = inner
            .active
            .as_mut()
            .filter(|active| active.view.grant.id == id)
        {
            active.view.phase = JobPhase::Revoking;
        }
        let next = inner.catalog.clone();
        let result = inner.persist_next(next);
        if let Some(active) = inner
            .active
            .as_ref()
            .filter(|active| active.view.grant.id == id)
        {
            active.cancel.request();
        }
        result?;
        Ok(draining.map_or(Revocation::Removed, Revocation::Draining))
    }

    /// Retry the desired catalog after a failed or uncertain write.
    /// No new authorization is admitted until the write succeeds and any
    /// cancelled worker has released its slot.
    pub fn retry_persistence(&self) -> Result<(), AccessError> {
        let mut inner = self.lock()?;
        if inner.active.is_some() {
            return Err(AccessError::Busy);
        }
        if inner.dirty {
            let next = inner.catalog.clone();
            inner.persist_next(next)?;
        }
        Ok(())
    }

    fn begin_acquire(&self, job: JobId) -> Result<(), AccessError> {
        let mut inner = self.lock()?;
        inner.check_job(job)?;
        inner
            .active
            .as_mut()
            .ok_or(AccessError::Cancelled)?
            .view
            .phase = JobPhase::Acquiring;
        Ok(())
    }

    fn check(&self, job: JobId) -> Result<(), AccessError> {
        self.lock()?.check_job(job)?;
        Ok(())
    }

    fn refresh(&self, job: JobId, bookmark: Vec<u8>) -> Result<(), AccessError> {
        validate_bookmark(&bookmark).map_err(|_| AccessError::StaleRefreshFailed)?;
        let mut inner = self.lock()?;
        let grant = inner.check_job(job)?;
        let mut next = inner.catalog.clone();
        let record = next.get_mut(grant.id).ok_or(AccessError::UnknownGrant)?;
        record.grant.generation = record
            .grant
            .generation
            .checked_add(1)
            .ok_or(AccessError::CounterExhausted)?;
        record.bookmark = bookmark;
        record.updated_at = record.updated_at.max(now());
        let refreshed = record.grant;
        inner.persist_next(next)?;
        inner
            .active
            .as_mut()
            .ok_or(AccessError::Cancelled)?
            .view
            .grant = refreshed;
        Ok(())
    }

    fn begin_scan(&self, job: JobId) -> Result<(), AccessError> {
        let mut inner = self.lock()?;
        inner.check_job(job)?;
        inner
            .active
            .as_mut()
            .ok_or(AccessError::Cancelled)?
            .view
            .phase = JobPhase::Scanning;
        Ok(())
    }

    fn mark_draining(&self, job: JobId) {
        if let Ok(mut inner) = self.lock()
            && let Some(active) = inner.active.as_mut().filter(|active| active.view.id == job)
            && active.view.phase != JobPhase::Revoking
        {
            active.view.phase = JobPhase::Draining;
        }
    }
}

/// Admission guard and opaque grant snapshot. Transfer this to the worker,
/// not the native URL. The worker consumes it exactly once.
#[must_use = "drop unused jobs to release their admission slot"]
pub struct Job<S: CatalogStore> {
    broker: Broker<S>,
    record: Record,
    id: JobId,
    cancel: Cancel,
}

impl<S: CatalogStore> Job<S> {
    /// Identity to use for event routing and cancellation.
    pub fn id(&self) -> JobId {
        self.id
    }

    /// Create a cancellation handle before transferring this job to a worker.
    pub fn cancellation_handle(&self) -> CancellationHandle {
        CancellationHandle(self.cancel.clone())
    }

    /// Resolve, acquire, validate, optionally refresh and then scan the
    /// resolved directory. Call on a worker, with a native autorelease pool
    /// when required. A scope is never sent across threads. Callback panics
    /// are treated as worker failures; access and admission are released.
    pub fn run<B: AccessBackend>(
        self,
        backend: &mut B,
        limits: ScanLimits,
        mut emit: impl FnMut(JobEvent),
    ) -> JobFinished {
        let id = self.id;
        let result = catch_unwind(AssertUnwindSafe(|| {
            self.run_inner(backend, limits, &mut emit, false, &mut None)
        }))
        .unwrap_or(Err(AccessError::WorkerPanicked));
        // run_inner's lease was destroyed before this point, including on
        // unwind. Only now may another job be admitted or removal completed.
        drop(self);
        JobFinished { job: id, result }
    }

    /// Run the same authorized worker with default bounded tree capture.
    /// No bookmark or native scope is exposed. Consumers must still reject
    /// obsolete job IDs and grant generations (including later revocations).
    pub fn run_with_tree<B: AccessBackend>(
        self,
        backend: &mut B,
        limits: ScanLimits,
        mut emit: impl FnMut(JobEvent),
    ) -> JobTreeFinished {
        let id = self.id;
        let mut snapshot = None;
        let result = catch_unwind(AssertUnwindSafe(|| {
            self.run_inner(backend, limits, &mut emit, true, &mut snapshot)
        }))
        .unwrap_or(Err(AccessError::WorkerPanicked));
        // The native lease is gone. A grant removed while draining must not
        // publish a tree. A later revocation is also checked by the consumer.
        if result.is_err()
            || snapshot.as_ref().is_some_and(|snapshot| {
                !self
                    .broker
                    .lock()
                    .is_ok_and(|inner| !inner.dirty && inner.record(snapshot.grant).is_ok())
            })
        {
            snapshot = None;
        }
        drop(self);
        JobTreeFinished {
            finished: JobFinished { job: id, result },
            snapshot,
        }
    }

    fn run_inner<B: AccessBackend>(
        &self,
        backend: &mut B,
        limits: ScanLimits,
        emit: &mut impl FnMut(JobEvent),
        capture_tree: bool,
        snapshot: &mut Option<AuthorizedUsageTree>,
    ) -> Result<ScanTermination, AccessError> {
        limits.validate()?;
        self.broker.begin_acquire(self.id)?;
        let resolved = backend.resolve(&self.record.bookmark)?;
        self.broker.check(self.id)?;
        let lease = Lease::acquire(resolved.scope)?;
        let result = (|| {
            self.broker.check(self.id)?;
            let root = lease.scope.root()?;
            let identity = PathIdentity::from_path(&root)?;
            // Compare native path units, not lossy display strings.
            if identity != self.record.root {
                return Err(AccessError::MovedNeedsConfirmation);
            }
            // No path probing until successful native start and identity check.
            if !std::fs::metadata(&root).is_ok_and(|metadata| metadata.is_dir()) {
                return Err(AccessError::Unavailable);
            }
            if resolved.stale {
                let bookmark = lease
                    .scope
                    .refresh_read_only_bookmark()
                    .map_err(|_| AccessError::StaleRefreshFailed)?;
                self.broker.refresh(self.id, bookmark)?;
            }
            self.broker.begin_scan(self.id)?;
            // Only the actual scoped URL path is used in the request.
            // The scanner checks cancellation before touching the root.
            let mut request = ScanRequest::new(vec![root]);
            request.max_depth = limits.max_depth;
            request.max_entries = limits.max_entries;
            request.include_hidden = limits.include_hidden;
            let mut terminal = None;
            let event_handler = |event| {
                match &event {
                    ScanEvent::Completed { .. } => {
                        terminal = Some(ScanTermination::Completed);
                        self.broker.mark_draining(self.id);
                    }
                    ScanEvent::Cancelled { .. } => {
                        terminal = Some(ScanTermination::Cancelled);
                        self.broker.mark_draining(self.id);
                    }
                    _ => {}
                }
                emit(JobEvent {
                    job: self.id,
                    event,
                });
            };
            if capture_tree {
                let grant = self.broker.lock()?.check_job(self.id)?;
                let tree = scan_with_tree(
                    &request,
                    &self.cancel.scanner,
                    TreeLimits::default(),
                    event_handler,
                )
                .map_err(|_| AccessError::ScanFailed)?;
                *snapshot = tree.map(|tree| AuthorizedUsageTree { grant, tree });
            } else {
                scan(&request, &self.cancel.scanner, event_handler)
                    .map_err(|_| AccessError::ScanFailed)?;
            }
            terminal.ok_or(AccessError::ScanFailed)
        })();
        self.broker.mark_draining(self.id);
        drop(lease);
        result
    }
}

impl<S: CatalogStore> Drop for Job<S> {
    fn drop(&mut self) {
        let mut inner = self
            .broker
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner
            .active
            .as_ref()
            .is_some_and(|active| active.view.id == self.id)
        {
            inner.active = None;
        }
    }
}
