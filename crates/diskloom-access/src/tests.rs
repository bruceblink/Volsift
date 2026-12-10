use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

use diskloom_core::ScanEvent;

use super::*;
use crate::record::{MAX_BOOKMARK_BYTES, MAX_CATALOG_BYTES, MAX_RECORDS};

#[derive(Default)]
struct Memory {
    catalog: Catalog,
    fail: bool,
    write_before_failure: bool,
    writes: usize,
}

#[derive(Clone, Default)]
struct MemoryStore(Arc<Mutex<Memory>>);

impl MemoryStore {
    fn set_failure(&self, fail: bool, after_write: bool) {
        let mut memory = self.0.lock().unwrap();
        memory.fail = fail;
        memory.write_before_failure = after_write;
    }
}

impl CatalogStore for MemoryStore {
    fn load(&mut self) -> Result<Catalog, AccessError> {
        Ok(self.0.lock().unwrap().catalog.clone())
    }

    fn replace(&mut self, catalog: &Catalog) -> Result<(), AccessError> {
        let mut memory = self.0.lock().unwrap();
        memory.writes += 1;
        if !memory.fail || memory.write_before_failure {
            memory.catalog = catalog.clone();
        }
        if memory.fail {
            Err(AccessError::PersistenceFailed)
        } else {
            Ok(())
        }
    }
}

type Trace = Arc<Mutex<Vec<&'static str>>>;

struct Pause {
    entered: mpsc::Sender<()>,
    resume: mpsc::Receiver<()>,
}

impl Pause {
    fn wait(&self) {
        self.entered.send(()).unwrap();
        self.resume.recv_timeout(Duration::from_secs(10)).unwrap();
    }
}

fn pause() -> (Pause, mpsc::Receiver<()>, mpsc::Sender<()>) {
    let (entered, reached) = mpsc::channel();
    let (release, resume) = mpsc::channel();
    (Pause { entered, resume }, reached, release)
}

struct FakeScope {
    // A real native URL need not implement Send or Sync. Ensure the broker
    // never requires either trait on a worker-local scope.
    _worker_local: Rc<()>,
    root: PathBuf,
    trace: Trace,
    allow_start: bool,
    started: bool,
    refresh_fails: bool,
    refresh_pause: Option<Pause>,
}

impl NativeScope for FakeScope {
    fn start(&mut self) -> bool {
        self.trace.lock().unwrap().push("start");
        assert!(!self.started);
        self.started = self.allow_start;
        self.started
    }

    fn stop(&mut self) {
        assert!(self.started);
        self.trace.lock().unwrap().push("stop");
        self.started = false;
    }

    fn root(&self) -> Result<PathBuf, AccessError> {
        assert!(self.started);
        self.trace.lock().unwrap().push("root");
        Ok(self.root.clone())
    }

    fn refresh_read_only_bookmark(&self) -> Result<Vec<u8>, AccessError> {
        assert!(self.started);
        self.trace.lock().unwrap().push("refresh");
        if let Some(pause) = &self.refresh_pause {
            pause.wait();
        }
        if self.refresh_fails {
            Err(AccessError::StaleRefreshFailed)
        } else {
            Ok(vec![9, 8, 7])
        }
    }
}

impl Drop for FakeScope {
    fn drop(&mut self) {
        assert!(!self.started, "scope was not balanced");
        self.trace.lock().unwrap().push("drop_url");
    }
}

struct FakeBackend {
    root: PathBuf,
    trace: Trace,
    received: Vec<Vec<u8>>,
    stale: bool,
    deny: bool,
    resolve_fails: bool,
    refresh_fails: bool,
    resolve_pause: Option<Pause>,
    refresh_pause: Option<Pause>,
}

impl FakeBackend {
    fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            trace: Trace::default(),
            received: Vec::new(),
            stale: false,
            deny: false,
            resolve_fails: false,
            refresh_fails: false,
            resolve_pause: None,
            refresh_pause: None,
        }
    }

    fn trace(&self) -> Vec<&'static str> {
        self.trace.lock().unwrap().clone()
    }
}

impl AccessBackend for FakeBackend {
    type Scope = FakeScope;

    fn resolve(&mut self, bookmark: &[u8]) -> Result<ResolvedScope<Self::Scope>, AccessError> {
        self.trace.lock().unwrap().push("resolve");
        self.received.push(bookmark.to_vec());
        if let Some(pause) = &self.resolve_pause {
            pause.wait();
        }
        if self.resolve_fails {
            return Err(AccessError::ResolveFailed);
        }
        Ok(ResolvedScope {
            scope: FakeScope {
                _worker_local: Rc::new(()),
                root: self.root.clone(),
                trace: self.trace.clone(),
                allow_start: !self.deny,
                started: false,
                refresh_fails: self.refresh_fails,
                refresh_pause: self.refresh_pause.take(),
            },
            stale: self.stale,
        })
    }
}

fn fixture() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("project");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("package.json"), b"{}").unwrap();
    fs::create_dir(root.join("node_modules")).unwrap();
    fs::write(root.join("node_modules/file"), b"fixture only").unwrap();
    (dir, root)
}

fn registered(root: &Path) -> (Broker<MemoryStore>, MemoryStore, GrantRef) {
    let store = MemoryStore::default();
    let broker = Broker::open(store.clone()).unwrap();
    let grant = broker.register_selection(root, vec![1, 2, 3]).unwrap();
    (broker, store, grant)
}

fn no_event(_: JobEvent) {
    panic!("acquisition failure must not emit scanner events");
}

#[test]
fn opening_and_listing_never_resolves_or_starts_access() {
    let (_dir, root) = fixture();
    let (broker, store, grant) = registered(&root);
    drop(broker);
    let reopened = Broker::open(store).unwrap();
    let views = reopened.list().unwrap();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].grant, grant);
    assert_eq!(views[0].display_path, root);
    assert_eq!(reopened.active_job().unwrap(), None);
}

#[test]
fn actual_scanner_runs_with_scope_held_and_finished_follows_release() {
    let (_dir, root) = fixture();
    let (broker, _, grant) = registered(&root);
    let job = broker.admit(grant).unwrap();
    let id = job.id();
    assert_eq!(
        broker.active_job().unwrap().unwrap().phase,
        JobPhase::Admitted
    );
    assert!(matches!(broker.admit(grant), Err(AccessError::Busy)));
    let mut backend = FakeBackend::new(&root);
    let trace = backend.trace.clone();
    let mut started = false;
    let mut finding = false;
    let mut terminal = false;
    let finished = job.run(&mut backend, ScanLimits::default(), |event| {
        assert_eq!(event.job, id);
        assert!(!trace.lock().unwrap().contains(&"stop"));
        match event.event {
            ScanEvent::Started { .. } => {
                started = true;
                assert_eq!(
                    broker.active_job().unwrap().unwrap().phase,
                    JobPhase::Scanning
                );
            }
            ScanEvent::Finding(_) => finding = true,
            ScanEvent::Completed { .. } => {
                terminal = true;
                assert_eq!(
                    broker.active_job().unwrap().unwrap().phase,
                    JobPhase::Draining
                );
                assert!(matches!(broker.admit(grant), Err(AccessError::Busy)));
            }
            _ => {}
        }
    });
    assert!(started && finding && terminal);
    assert_eq!(finished.job, id);
    assert_eq!(finished.result, Ok(ScanTermination::Completed));
    assert_eq!(backend.received, vec![vec![1, 2, 3]]);
    assert_eq!(
        backend.trace(),
        vec!["resolve", "start", "root", "stop", "drop_url"]
    );
    assert_eq!(broker.active_job().unwrap(), None);
    assert_eq!(
        fs::read(root.join("node_modules/file")).unwrap(),
        b"fixture only"
    );
    assert!(broker.admit(grant).is_ok());
}

#[test]
fn scoped_worker_preserves_hidden_policy_and_releases_lease() {
    use diskloom_core::{IncompleteReason, ScanCompleteness};
    let (_dir, root) = fixture();
    fs::create_dir(root.join("node_modules/.hidden")).unwrap();
    fs::write(root.join("node_modules/.hidden/secret"), b"excluded").unwrap();
    let (broker, _, grant) = registered(&root);
    let mut backend = FakeBackend::new(&root);
    let mut observed = false;
    let mut partial = false;
    let limits = ScanLimits {
        include_hidden: false,
        ..ScanLimits::default()
    };
    let result = broker.admit(grant).unwrap().run(&mut backend, limits, |event| {
        match event.event {
            ScanEvent::Finding(finding) => {
                observed = true;
                assert_eq!(finding.bytes, 12);
                assert_eq!(finding.item_count, 1);
                assert!(matches!(finding.completeness, ScanCompleteness::Partial { reasons } if reasons.contains(&IncompleteReason::HiddenDirectoryExcluded)));
            }
            ScanEvent::Completed { completeness: ScanCompleteness::Partial { reasons }, .. } => {
                partial = reasons.contains(&IncompleteReason::HiddenDirectoryExcluded);
            }
            _ => {}
        }
    });
    assert!(observed && partial);
    assert_eq!(result.result, Ok(ScanTermination::Completed));
    assert_eq!(
        backend.trace(),
        vec!["resolve", "start", "root", "stop", "drop_url"]
    );
    assert_eq!(broker.active_job().unwrap(), None);
}

#[test]
fn resolve_failure_and_denied_start_never_scan_or_stop_unacquired_scope() {
    let (_dir, root) = fixture();
    let (broker, _, grant) = registered(&root);
    let mut backend = FakeBackend::new(&root);
    backend.resolve_fails = true;
    let done = broker
        .admit(grant)
        .unwrap()
        .run(&mut backend, ScanLimits::default(), no_event);
    assert_eq!(done.result, Err(AccessError::ResolveFailed));
    assert_eq!(backend.trace(), vec!["resolve"]);
    let mut backend = FakeBackend::new(&root);
    backend.deny = true;
    let done = broker
        .admit(grant)
        .unwrap()
        .run(&mut backend, ScanLimits::default(), no_event);
    assert_eq!(done.result, Err(AccessError::ScopeDenied));
    assert_eq!(backend.trace(), vec!["resolve", "start", "drop_url"]);
    assert_eq!(broker.active_job().unwrap(), None);
}

#[test]
fn moved_or_missing_directory_does_not_fall_back_to_saved_path() {
    let (dir, root) = fixture();
    let (broker, _, grant) = registered(&root);
    let other = dir.path().canonicalize().unwrap().join("moved");
    fs::create_dir(&other).unwrap();
    let mut backend = FakeBackend::new(&other);
    let done = broker
        .admit(grant)
        .unwrap()
        .run(&mut backend, ScanLimits::default(), no_event);
    assert_eq!(done.result, Err(AccessError::MovedNeedsConfirmation));
    assert_eq!(
        backend.trace(),
        vec!["resolve", "start", "root", "stop", "drop_url"]
    );
    assert_eq!(broker.list().unwrap()[0].display_path, root);
    let replacement = broker
        .reauthorize_selection(grant, &other, vec![4, 5])
        .unwrap();
    assert_eq!(replacement.id, grant.id);
    assert_eq!(replacement.generation, grant.generation + 1);
    assert!(matches!(
        broker.admit(grant),
        Err(AccessError::GenerationChanged)
    ));
    fs::remove_dir(&other).unwrap();
    let mut backend = FakeBackend::new(&other);
    let done =
        broker
            .admit(replacement)
            .unwrap()
            .run(&mut backend, ScanLimits::default(), no_event);
    assert_eq!(done.result, Err(AccessError::Unavailable));
    assert_eq!(
        backend
            .trace()
            .iter()
            .filter(|event| **event == "stop")
            .count(),
        1
    );
}

#[test]
fn successful_stale_refresh_is_durable_before_scanner_and_advances_generation() {
    let (_dir, root) = fixture();
    let (broker, store, grant) = registered(&root);
    let mut backend = FakeBackend::new(&root);
    backend.stale = true;
    let done = broker
        .admit(grant)
        .unwrap()
        .run(&mut backend, ScanLimits::default(), |event| {
            if matches!(event.event, ScanEvent::Started { .. }) {
                let persisted = store
                    .0
                    .lock()
                    .unwrap()
                    .catalog
                    .get(grant.id)
                    .unwrap()
                    .clone();
                assert_eq!(persisted.grant.generation, grant.generation + 1);
                assert_eq!(persisted.bookmark, vec![9, 8, 7]);
            }
        });
    assert_eq!(done.result, Ok(ScanTermination::Completed));
    assert_eq!(
        backend.trace(),
        vec!["resolve", "start", "root", "refresh", "stop", "drop_url"]
    );
    assert!(matches!(
        broker.admit(grant),
        Err(AccessError::GenerationChanged)
    ));
    let new_grant = broker.list().unwrap()[0].grant;
    drop(broker);
    let reopened = Broker::open(store).unwrap();
    let mut backend = FakeBackend::new(&root);
    let done = reopened
        .admit(new_grant)
        .unwrap()
        .run(&mut backend, ScanLimits::default(), |_| {});
    assert_eq!(done.result, Ok(ScanTermination::Completed));
    assert_eq!(backend.received, vec![vec![9, 8, 7]]);
}

#[test]
fn stale_refresh_native_failure_never_starts_scanner() {
    let (_dir, root) = fixture();
    let (broker, _, grant) = registered(&root);
    let mut backend = FakeBackend::new(&root);
    backend.stale = true;
    backend.refresh_fails = true;
    let done = broker
        .admit(grant)
        .unwrap()
        .run(&mut backend, ScanLimits::default(), no_event);
    assert_eq!(done.result, Err(AccessError::StaleRefreshFailed));
    assert_eq!(
        backend.trace(),
        vec!["resolve", "start", "root", "refresh", "stop", "drop_url"]
    );
    assert_eq!(broker.list().unwrap()[0].grant, grant);
}

#[test]
fn stale_refresh_persistence_failure_blocks_admission_until_explicit_repair() {
    let (_dir, root) = fixture();
    let (broker, store, grant) = registered(&root);
    store.set_failure(true, false);
    let mut backend = FakeBackend::new(&root);
    backend.stale = true;
    let done = broker
        .admit(grant)
        .unwrap()
        .run(&mut backend, ScanLimits::default(), no_event);
    assert_eq!(done.result, Err(AccessError::PersistenceFailed));
    assert_eq!(
        backend.trace(),
        vec!["resolve", "start", "root", "refresh", "stop", "drop_url"]
    );
    assert!(matches!(
        broker.admit(grant),
        Err(AccessError::PersistenceFailed)
    ));
    assert!(matches!(broker.list(), Err(AccessError::PersistenceFailed)));
    assert_eq!(
        broker.retry_persistence(),
        Err(AccessError::PersistenceFailed)
    );
    store.set_failure(false, false);
    broker.retry_persistence().unwrap();
    assert_eq!(broker.list().unwrap()[0].grant, grant);
}

#[test]
fn cancelled_or_unscheduled_admission_releases_slot_and_ignores_old_job_ids() {
    let (_dir, root) = fixture();
    let (broker, _, grant) = registered(&root);
    let unspawned = broker.admit(grant).unwrap();
    let old = unspawned.id();
    drop(unspawned);
    let job = broker.admit(grant).unwrap();
    assert_ne!(job.id(), old);
    assert!(!broker.cancel(old).unwrap());
    assert!(broker.cancel(job.id()).unwrap());
    assert!(!broker.cancel(job.id()).unwrap());
    let mut backend = FakeBackend::new(&root);
    let done = job.run(&mut backend, ScanLimits::default(), no_event);
    assert_eq!(done.result, Err(AccessError::Cancelled));
    assert!(backend.trace().is_empty());
    assert_eq!(broker.active_job().unwrap(), None);
}

#[test]
fn cancellation_during_resolution_prevents_start() {
    let (_dir, root) = fixture();
    let (broker, _, grant) = registered(&root);
    let job = broker.admit(grant).unwrap();
    let id = job.id();
    let (pause, reached, release) = pause();
    let worker = thread::spawn(move || {
        let mut backend = FakeBackend::new(root);
        backend.resolve_pause = Some(pause);
        let done = job.run(&mut backend, ScanLimits::default(), no_event);
        (done, backend.trace())
    });
    reached.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(
        broker.active_job().unwrap().unwrap().phase,
        JobPhase::Acquiring
    );
    assert!(broker.cancel(id).unwrap());
    assert!(matches!(broker.admit(grant), Err(AccessError::Busy)));
    release.send(()).unwrap();
    let (done, trace) = worker.join().unwrap();
    assert_eq!(done.result, Err(AccessError::Cancelled));
    assert_eq!(trace, vec!["resolve", "drop_url"]);
    assert_eq!(broker.active_job().unwrap(), None);
}

#[test]
fn revoke_during_resolution_durably_removes_and_never_starts_access() {
    let (_dir, root) = fixture();
    let (broker, store, grant) = registered(&root);
    let job = broker.admit(grant).unwrap();
    let id = job.id();
    let (pause, reached, release) = pause();
    let worker = thread::spawn(move || {
        let mut backend = FakeBackend::new(root);
        backend.resolve_pause = Some(pause);
        let done = job.run(&mut backend, ScanLimits::default(), no_event);
        (done, backend.trace())
    });
    reached.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(broker.revoke(grant.id).unwrap(), Revocation::Draining(id));
    assert_eq!(
        broker.active_job().unwrap().unwrap().phase,
        JobPhase::Revoking
    );
    assert!(broker.list().unwrap().is_empty());
    assert!(matches!(broker.admit(grant), Err(AccessError::Busy)));
    release.send(()).unwrap();
    let (done, trace) = worker.join().unwrap();
    assert_eq!(done.result, Err(AccessError::UnknownGrant));
    assert_eq!(trace, vec!["resolve", "drop_url"]);
    assert!(matches!(
        broker.admit(grant),
        Err(AccessError::UnknownGrant)
    ));
    drop(broker);
    assert!(Broker::open(store).unwrap().list().unwrap().is_empty());
}

#[test]
fn revoke_during_stale_refresh_cannot_resurrect_grant() {
    let (_dir, root) = fixture();
    let (broker, store, grant) = registered(&root);
    let job = broker.admit(grant).unwrap();
    let id = job.id();
    let (pause, reached, release) = pause();
    let worker = thread::spawn(move || {
        let mut backend = FakeBackend::new(root);
        backend.stale = true;
        backend.refresh_pause = Some(pause);
        let done = job.run(&mut backend, ScanLimits::default(), no_event);
        (done, backend.trace())
    });
    reached.recv_timeout(Duration::from_secs(10)).unwrap();
    assert_eq!(broker.revoke(grant.id).unwrap(), Revocation::Draining(id));
    release.send(()).unwrap();
    let (done, trace) = worker.join().unwrap();
    assert_eq!(done.result, Err(AccessError::UnknownGrant));
    assert_eq!(
        trace,
        vec!["resolve", "start", "root", "refresh", "stop", "drop_url"]
    );
    assert!(broker.list().unwrap().is_empty());
    drop(broker);
    assert!(Broker::open(store).unwrap().list().unwrap().is_empty());
}

#[cfg(unix)]
#[test]
fn tree_completion_uses_refreshed_grant_and_follows_native_stop() {
    let (_dir, root) = fixture();
    let (broker, _, grant) = registered(&root);
    let job = broker.admit(grant).unwrap();
    let id = job.id();
    let mut backend = FakeBackend::new(&root);
    backend.stale = true;
    let trace = backend.trace.clone();
    let done = job.run_with_tree(&mut backend, ScanLimits::default(), |event| {
        assert_eq!(event.job, id);
        assert!(!trace.lock().unwrap().contains(&"stop"));
        if matches!(event.event, ScanEvent::Completed { .. }) {
            assert_eq!(
                broker.active_job().unwrap().unwrap().phase,
                JobPhase::Draining
            );
        }
    });
    assert_eq!(done.finished.result, Ok(ScanTermination::Completed));
    assert_eq!(done.finished.job, id);
    assert!(trace.lock().unwrap().contains(&"stop"));
    assert!(broker.active_job().unwrap().is_none());
    let snapshot = done.snapshot.unwrap();
    assert_eq!(snapshot.grant, broker.list().unwrap()[0].grant);
    assert_ne!(snapshot.grant, grant);
    assert_eq!(snapshot.tree.root(), root.as_path());
}

#[cfg(unix)]
#[test]
fn revoke_during_terminal_event_discards_tree_after_native_stop() {
    let (_dir, root) = fixture();
    let (broker, _, grant) = registered(&root);
    let job = broker.admit(grant).unwrap();
    let id = job.id();
    let mut backend = FakeBackend::new(&root);
    let trace = backend.trace.clone();
    let done = job.run_with_tree(&mut backend, ScanLimits::default(), |event| {
        if matches!(event.event, ScanEvent::Completed { .. }) {
            assert!(!trace.lock().unwrap().contains(&"stop"));
            assert_eq!(broker.revoke(grant.id).unwrap(), Revocation::Draining(id));
        }
    });
    assert_eq!(done.finished.result, Ok(ScanTermination::Completed));
    assert!(done.snapshot.is_none());
    assert!(trace.lock().unwrap().contains(&"stop"));
    assert!(broker.active_job().unwrap().is_none());
}

#[test]
fn revoking_active_scan_cancels_and_keeps_slot_until_native_stop() {
    let (_dir, root) = fixture();
    let (broker, store, grant) = registered(&root);
    let job = broker.admit(grant).unwrap();
    let id = job.id();
    let mut backend = FakeBackend::new(&root);
    let trace = backend.trace.clone();
    let mut cancelled = false;
    let finished = job.run(&mut backend, ScanLimits::default(), |event| {
        assert_eq!(event.job, id);
        if matches!(event.event, ScanEvent::Started { .. }) {
            assert_eq!(broker.revoke(grant.id).unwrap(), Revocation::Draining(id));
        }
        if matches!(event.event, ScanEvent::Cancelled { .. }) {
            cancelled = true;
            assert_eq!(
                broker.active_job().unwrap().unwrap().phase,
                JobPhase::Revoking
            );
            assert!(!trace.lock().unwrap().contains(&"stop"));
            assert!(matches!(broker.admit(grant), Err(AccessError::Busy)));
        }
    });
    assert!(cancelled);
    assert_eq!(finished.result, Ok(ScanTermination::Cancelled));
    assert_eq!(
        backend
            .trace()
            .iter()
            .filter(|event| **event == "stop")
            .count(),
        1
    );
    assert_eq!(broker.active_job().unwrap(), None);
    assert!(matches!(
        broker.admit(grant),
        Err(AccessError::UnknownGrant)
    ));
    drop(broker);
    assert!(Broker::open(store).unwrap().list().unwrap().is_empty());
}

#[test]
fn failed_revocation_stays_denied_and_retry_never_restores_removed_id() {
    let (_dir, root) = fixture();
    for after_write in [false, true] {
        let (broker, store, grant) = registered(&root);
        let job = broker.admit(grant).unwrap();
        store.set_failure(true, after_write);
        assert_eq!(broker.revoke(grant.id), Err(AccessError::PersistenceFailed));
        assert_eq!(broker.retry_persistence(), Err(AccessError::Busy));
        let mut backend = FakeBackend::new(&root);
        let done = job.run(&mut backend, ScanLimits::default(), no_event);
        assert_eq!(done.result, Err(AccessError::PersistenceFailed));
        assert!(backend.trace().is_empty());
        assert!(matches!(
            broker.admit(grant),
            Err(AccessError::PersistenceFailed)
        ));
        store.set_failure(false, false);
        broker.retry_persistence().unwrap();
        assert!(matches!(
            broker.admit(grant),
            Err(AccessError::UnknownGrant)
        ));
        drop(broker);
        assert!(Broker::open(store).unwrap().list().unwrap().is_empty());
    }
}

#[test]
fn ambiguous_failed_reauthorization_retries_last_acknowledged_generation() {
    let (dir, root) = fixture();
    let (broker, store, grant) = registered(&root);
    let other = dir.path().canonicalize().unwrap().join("other");
    fs::create_dir(&other).unwrap();
    store.set_failure(true, true);
    assert_eq!(
        broker.reauthorize_selection(grant, &other, vec![4, 5]),
        Err(AccessError::PersistenceFailed)
    );
    assert!(matches!(
        broker.admit(grant),
        Err(AccessError::PersistenceFailed)
    ));
    store.set_failure(false, false);
    broker.retry_persistence().unwrap();
    let view = &broker.list().unwrap()[0];
    assert_eq!(view.grant, grant);
    assert_eq!(view.display_path, root);
    assert_eq!(
        store
            .0
            .lock()
            .unwrap()
            .catalog
            .get(grant.id)
            .unwrap()
            .bookmark,
        vec![1, 2, 3]
    );
}

#[test]
fn panic_during_scan_callback_balances_scope_and_releases_slot() {
    let (_dir, root) = fixture();
    let (broker, _, grant) = registered(&root);
    let mut backend = FakeBackend::new(&root);
    let done = broker
        .admit(grant)
        .unwrap()
        .run(&mut backend, ScanLimits::default(), |_| {
            panic!("synthetic worker unwind");
        });
    assert_eq!(done.result, Err(AccessError::WorkerPanicked));
    assert_eq!(
        backend.trace(),
        vec!["resolve", "start", "root", "stop", "drop_url"]
    );
    assert_eq!(broker.active_job().unwrap(), None);
    assert!(broker.admit(grant).is_ok());
}

#[test]
fn invalid_limits_fail_before_native_resolution() {
    let (_dir, root) = fixture();
    let (broker, _, grant) = registered(&root);
    for limits in [
        ScanLimits {
            include_hidden: true,
            max_depth: 0,
            max_entries: 1,
        },
        ScanLimits {
            include_hidden: true,
            max_depth: 65,
            max_entries: 1,
        },
        ScanLimits {
            include_hidden: true,
            max_depth: 32,
            max_entries: 1_000_001,
        },
    ] {
        let mut backend = FakeBackend::new(&root);
        let done = broker
            .admit(grant)
            .unwrap()
            .run(&mut backend, limits, no_event);
        assert_eq!(done.result, Err(AccessError::InvalidLimits));
        assert!(backend.trace().is_empty());
    }
}

#[test]
fn invalid_selection_and_catalog_capacity_are_rejected() {
    let (_dir, root) = fixture();
    let broker = Broker::open(MemoryStore::default()).unwrap();
    assert_eq!(
        broker.register_selection(Path::new("relative"), vec![1]),
        Err(AccessError::InvalidDirectory)
    );
    assert_eq!(
        broker.register_selection(&root, Vec::new()),
        Err(AccessError::InvalidBookmark)
    );
    assert_eq!(
        broker.register_selection(&root, vec![1; MAX_BOOKMARK_BYTES + 1]),
        Err(AccessError::InvalidBookmark)
    );
    for _ in 0..MAX_RECORDS {
        broker.register_selection(&root, vec![1]).unwrap();
    }
    assert_eq!(
        broker.register_selection(&root, vec![1]),
        Err(AccessError::CapacityExceeded)
    );
    assert_eq!(broker.list().unwrap().len(), MAX_RECORDS);
}

#[test]
fn catalog_rejects_corrupt_schema_namespace_duplicates_and_bounds() {
    let (_dir, root) = fixture();
    let (_, store, _) = registered(&root);
    let encoded = store.0.lock().unwrap().catalog.encode().unwrap();
    let valid: serde_json::Value = serde_json::from_slice(&encoded).unwrap();
    for (key, value) in [
        ("schema_version", serde_json::json!(999)),
        ("namespace", serde_json::json!("developer-id")),
        ("unexpected", serde_json::json!(true)),
    ] {
        let mut invalid = valid.clone();
        invalid[key] = value;
        let bytes = serde_json::to_vec(&invalid).unwrap();
        assert!(matches!(
            Catalog::decode(&bytes),
            Err(AccessError::InvalidCatalog)
        ));
    }
    let mut duplicate = valid;
    let first = duplicate["records"][0].clone();
    duplicate["records"].as_array_mut().unwrap().push(first);
    assert!(matches!(
        Catalog::decode(&serde_json::to_vec(&duplicate).unwrap()),
        Err(AccessError::InvalidCatalog)
    ));
    assert!(matches!(
        Catalog::decode(b"{broken"),
        Err(AccessError::InvalidCatalog)
    ));
    assert!(matches!(
        Catalog::decode(&vec![b' '; MAX_CATALOG_BYTES + 1]),
        Err(AccessError::InvalidCatalog)
    ));
}

// macOS 文件系统 API 拒绝包含非法 UTF-8 字节的路径。Linux 仍需要覆盖
// 原生路径字节的保存、恢复和扫描边界，因此此测试只在其他 Unix 平台运行。
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn non_unicode_root_identity_round_trips_without_display_loss() {
    use std::os::unix::ffi::OsStringExt;
    let dir = tempfile::tempdir().unwrap();
    let root = dir
        .path()
        .canonicalize()
        .unwrap()
        .join(std::ffi::OsString::from_vec(b"project-\xff".to_vec()));
    fs::create_dir(&root).unwrap();
    let (broker, store, grant) = registered(&root);
    let encoded = store.0.lock().unwrap().catalog.encode().unwrap();
    let catalog = Catalog::decode(&encoded).unwrap();
    assert_eq!(catalog.get(grant.id).unwrap().root.to_path().unwrap(), root);
    assert_eq!(broker.list().unwrap()[0].display_path, root);
    let mut backend = FakeBackend::new(root);
    let done = broker
        .admit(grant)
        .unwrap()
        .run(&mut backend, ScanLimits::default(), |_| {});
    assert_eq!(done.result, Ok(ScanTermination::Completed));
}

#[cfg(unix)]
#[test]
fn private_file_store_reopens_and_removal_is_durable() {
    use std::os::unix::fs::MetadataExt;
    let (dir, root) = fixture();
    let private = dir.path().canonicalize().unwrap().join("grants");
    let store = FileStore::open(&private).unwrap();
    assert!(matches!(
        FileStore::open(&private),
        Err(AccessError::StoreLocked)
    ));
    let broker = Broker::open(store).unwrap();
    let grant = broker.register_selection(&root, vec![1, 2, 3]).unwrap();
    assert_eq!(fs::metadata(&private).unwrap().mode() & 0o777, 0o700);
    for file in ["grants.json", "grants.lock"] {
        assert_eq!(
            fs::metadata(private.join(file)).unwrap().mode() & 0o777,
            0o600
        );
    }
    drop(broker);
    let broker = Broker::open(FileStore::open(&private).unwrap()).unwrap();
    assert_eq!(broker.list().unwrap()[0].grant, grant);
    assert_eq!(broker.revoke(grant.id).unwrap(), Revocation::Removed);
    drop(broker);
    let broker = Broker::open(FileStore::open(&private).unwrap()).unwrap();
    assert!(broker.list().unwrap().is_empty());
    assert!(matches!(
        broker.admit(grant),
        Err(AccessError::UnknownGrant)
    ));
}

#[cfg(unix)]
#[test]
fn private_file_store_refuses_corrupt_or_permissive_or_linked_catalog() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let private = root.join("grants");
    let store = FileStore::open(&private).unwrap();
    drop(store);
    let path = private.join("grants.json");
    fs::write(&path, b"{broken").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    assert!(matches!(
        Broker::open(FileStore::open(&private).unwrap()),
        Err(AccessError::InvalidCatalog)
    ));
    assert_eq!(fs::read(&path).unwrap(), b"{broken");
    fs::write(&path, Catalog::default().encode().unwrap()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        Broker::open(FileStore::open(&private).unwrap()),
        Err(AccessError::InvalidCatalog)
    ));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    let hard_link = root.join("copy");
    fs::hard_link(&path, &hard_link).unwrap();
    assert!(matches!(
        Broker::open(FileStore::open(&private).unwrap()),
        Err(AccessError::InvalidCatalog)
    ));
    fs::remove_file(&hard_link).unwrap();
    fs::remove_file(&path).unwrap();
    let sentinel = root.join("sentinel");
    fs::write(&sentinel, b"not a catalog").unwrap();
    symlink(&sentinel, &path).unwrap();
    assert!(matches!(
        Broker::open(FileStore::open(&private).unwrap()),
        Err(AccessError::InvalidCatalog)
    ));
    assert_eq!(fs::read(&sentinel).unwrap(), b"not a catalog");
    fs::set_permissions(&private, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(
        FileStore::open(&private),
        Err(AccessError::InvalidCatalog)
    ));
}
