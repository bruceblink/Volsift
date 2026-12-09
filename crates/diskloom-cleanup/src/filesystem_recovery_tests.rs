use super::*;
use crate::access::{CleanupAccessError, CleanupSession, FinalDecision, ScopeEvidence, ScopeRole};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    WrongSelection,
    DestinationDenied,
    StaleLease,
    Disconnect,
    Decline,
    ContextChanged,
    Cancel,
    Panic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Select(ScopeRole),
    Acquire(ScopeRole),
    Review,
    ReconciliationReview,
    RetentionReview,
    Release(ScopeRole),
}

#[derive(Default)]
struct Audit {
    active: Cell<usize>,
    events: RefCell<Vec<Action>>,
}

struct Lease {
    evidence: ScopeEvidence,
    audit: Rc<Audit>,
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.audit.active.set(self.audit.active.get() - 1);
        self.audit
            .events
            .borrow_mut()
            .push(Action::Release(self.evidence.role));
    }
}

struct Backend {
    request: RecoveryRequest,
    source: ScopeEvidence,
    destination: ScopeEvidence,
    store: PathBuf,
    fault: Fault,
    connected: bool,
    scan_idle: bool,
    changed: bool,
    cancel: CancellationToken,
    audit: Rc<Audit>,
    after_review: Option<Box<dyn FnOnce()>>,
    expected_restore_index: usize,
}

impl Backend {
    fn new(f: &Fixture, request: &RecoveryRequest) -> Self {
        let manifest = f.manifest();
        let scope = |root: &RootRecord, role| ScopeEvidence {
            key: request.key(),
            role,
            path: root.path.to_path(),
            device: root.object.0,
            inode: root.object.1,
        };
        Self {
            request: request.clone(),
            source: scope(&manifest.source, ScopeRole::Source),
            destination: scope(&manifest.quarantine, ScopeRole::Destination),
            store: f.store.clone(),
            fault: Fault::None,
            connected: true,
            scan_idle: true,
            changed: false,
            cancel: CancellationToken::new(),
            audit: Rc::new(Audit::default()),
            after_review: None,
            expected_restore_index: 0,
        }
    }

    fn events(&self) -> Vec<Action> {
        self.audit.events.borrow().clone()
    }
    fn released(&self) -> Vec<ScopeRole> {
        assert_eq!(self.audit.active.get(), 0);
        self.events()
            .into_iter()
            .filter_map(|event| match event {
                Action::Release(role) => Some(role),
                _ => None,
            })
            .collect()
    }
}

impl RecoveryAccessBackend for Backend {
    type Selection = ScopeEvidence;
    type Lease = Lease;
    fn live_context(&mut self) -> Result<RecoveryContext, CleanupAccessError> {
        Ok(RecoveryContext {
            key: self.request.key(),
            operation_id: self.request.operation_id(),
            journal_sha256: if self.changed {
                "stale".into()
            } else {
                self.request.journal_sha256().into()
            },
            connected: self.connected,
            scan_idle: self.scan_idle,
        })
    }
    fn select(
        &mut self,
        request: &RecoveryRequest,
        role: ScopeRole,
    ) -> Result<Self::Selection, CleanupAccessError> {
        assert_eq!(request, &self.request);
        self.audit.events.borrow_mut().push(Action::Select(role));
        let mut selected = if role == ScopeRole::Source {
            self.source.clone()
        } else {
            self.destination.clone()
        };
        if role == ScopeRole::Destination && self.fault == Fault::WrongSelection {
            selected.inode ^= 1;
        }
        Ok(selected)
    }
    fn inspect_selection(
        &mut self,
        selection: &Self::Selection,
    ) -> Result<ScopeEvidence, CleanupAccessError> {
        Ok(selection.clone())
    }
    fn acquire(&mut self, selection: Self::Selection) -> Result<Self::Lease, CleanupAccessError> {
        self.audit
            .events
            .borrow_mut()
            .push(Action::Acquire(selection.role));
        if selection.role == ScopeRole::Destination {
            assert_eq!(self.audit.active.get(), 1);
            if self.fault == Fault::DestinationDenied {
                return Err(CleanupAccessError::ScopeDenied);
            }
            if self.fault == Fault::Disconnect {
                self.connected = false;
            }
        }
        self.audit.active.set(self.audit.active.get() + 1);
        Ok(Lease {
            evidence: selection,
            audit: self.audit.clone(),
        })
    }
    fn inspect_active(&mut self, lease: &Self::Lease) -> Result<ScopeEvidence, CleanupAccessError> {
        let mut evidence = lease.evidence.clone();
        if self.fault == Fault::StaleLease && evidence.role == ScopeRole::Destination {
            evidence.inode ^= 1;
        }
        Ok(evidence)
    }
    fn final_review(
        &mut self,
        review: &RecoveryReview,
    ) -> Result<FinalDecision, CleanupAccessError> {
        assert_eq!(review.request(), &self.request);
        assert_eq!(self.audit.active.get(), 2);
        self.audit.events.borrow_mut().push(Action::Review);
        // The original historical lock is still held while the user reviews.
        assert!(matches!(
            DurableCleanupJournal::inspect_existing(&self.store, self.request.operation_id()),
            Err(JournalError::Unavailable)
        ));
        if let Some(action) = self.after_review.take() {
            action();
        }
        match self.fault {
            Fault::Decline => Ok(FinalDecision::Cancel),
            Fault::ContextChanged => {
                self.changed = true;
                Ok(FinalDecision::Approve)
            }
            Fault::Cancel => {
                self.cancel.cancel();
                Ok(FinalDecision::Approve)
            }
            Fault::Panic => panic!("injected review panic"),
            _ => Ok(FinalDecision::Approve),
        }
    }
}

fn request(f: &Fixture) -> RecoveryRequest {
    RecoveryRequest::new(
        RequestKey {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        },
        &f.read().unwrap(),
    )
    .unwrap()
}

fn probe(
    f: &Fixture,
    session: &mut CleanupSession,
    request: &RecoveryRequest,
    backend: &mut Backend,
) -> Result<RecoveryReview, RecoveryError> {
    let cancel = backend.cancel.clone();
    session.probe_recovery(&f.store, request, backend, &cancel)
}

// All file changes here are inside Fixture's owned TempDir, never product
// execution. Persist only an intent, so the historical outcome is uncertain.
fn attempted_fixture(f: &Fixture, moved: bool) -> (PathBuf, PathBuf) {
    let mut writer = f.create().unwrap();
    writer.begin_move(0).unwrap();
    let (_, source, destination, _) = writer.report().unwrap().entries().next().unwrap();
    if moved {
        stdfs::create_dir_all(destination.parent().unwrap()).unwrap();
        let from = AbsoluteChain::open(source.parent().unwrap()).unwrap();
        let to = AbsoluteChain::open(destination.parent().unwrap()).unwrap();
        fs::renameat_with(
            &from.root().file,
            source.file_name().unwrap(),
            &to.root().file,
            destination.file_name().unwrap(),
            fs::RenameFlags::NOREPLACE,
        )
        .unwrap();
    }
    drop(writer);
    (source, destination)
}

#[test]
fn both_real_locations_after_unfinished_intent_require_fresh_review_only() {
    for moved in [false, true] {
        let f = Fixture::new();
        let (source, dest) = attempted_fixture(&f, moved);
        let bytes = stdfs::read(f.path()).unwrap();
        let request = request(&f);
        let mut session = CleanupSession::new(request.key().session_id).unwrap();
        let mut backend = Backend::new(&f, &request);
        let review = probe(&f, &mut session, &request, &mut backend).unwrap();
        assert_eq!(
            review.entries()[0].recorded_state,
            JournalItemState::Uncertain
        );
        assert_eq!(
            review.entries()[0].disposition,
            if moved {
                RecoveryDisposition::ObservedInQuarantine
            } else {
                RecoveryDisposition::ObservedAtSource
            }
        );
        assert_eq!(
            review.entries()[1].disposition,
            RecoveryDisposition::ObservedAtSource
        );
        assert_eq!(
            backend.events(),
            vec![
                Action::Select(ScopeRole::Source),
                Action::Select(ScopeRole::Destination),
                Action::Acquire(ScopeRole::Source),
                Action::Acquire(ScopeRole::Destination),
                Action::Review,
                Action::Release(ScopeRole::Destination),
                Action::Release(ScopeRole::Source)
            ]
        );
        assert_eq!(
            backend.released(),
            vec![ScopeRole::Destination, ScopeRole::Source]
        );
        assert_eq!(stdfs::read(f.path()).unwrap(), bytes);
        assert_eq!(source.exists(), !moved);
        assert_eq!(dest.exists(), moved);
        assert!(matches!(
            probe(&f, &mut session, &request, &mut backend),
            Err(RecoveryError::Access(CleanupAccessError::Replay))
        ));
    }
}

#[test]
fn cannot_construct_review_from_live_receipt_or_original_request_id() {
    let f = Fixture::new();
    let writer = f.create().unwrap();
    let key = RequestKey {
        session_id: Uuid::new_v4(),
        request_id: Uuid::new_v4(),
    };
    assert!(matches!(
        RecoveryRequest::new(key, writer.report().unwrap()),
        Err(RecoveryError::InvalidRequest)
    ));
    drop(writer);
    let report = f.read().unwrap();
    assert!(matches!(
        RecoveryRequest::new(f.request.key(), &report),
        Err(RecoveryError::InvalidRequest)
    ));
    assert!(matches!(
        RecoveryRequest::new(
            RequestKey {
                request_id: Uuid::nil(),
                ..key
            },
            &report
        ),
        Err(RecoveryError::InvalidRequest)
    ));
}

#[test]
fn session_admission_is_shared_and_wrong_connection_does_not_consume() {
    let f = Fixture::new();
    drop(f.create().unwrap());
    let request = request(&f);
    let mut wrong = CleanupSession::new(Uuid::new_v4()).unwrap();
    let mut backend = Backend::new(&f, &request);
    assert!(matches!(
        probe(&f, &mut wrong, &request, &mut backend),
        Err(RecoveryError::Access(CleanupAccessError::SessionMismatch))
    ));
    assert!(backend.events().is_empty());
    let mut session = CleanupSession::new(request.key().session_id).unwrap();
    session.admit_request(request.key()).unwrap();
    assert!(matches!(
        probe(&f, &mut session, &request, &mut backend),
        Err(RecoveryError::Access(CleanupAccessError::Replay))
    ));
    assert!(backend.events().is_empty());
}

#[test]
fn occupied_and_missing_endpoints_are_never_treated_as_restore_permission() {
    for case in 0..4 {
        let f = Fixture::new();
        let (source, dest) = attempted_fixture(&f, true);
        match case {
            0 => stdfs::write(&source, b"protected").unwrap(),
            1 => symlink(&dest, &source).unwrap(),
            2 => {
                let parent = source.parent().unwrap();
                stdfs::rename(parent, parent.with_file_name("moved-parent")).unwrap();
            }
            _ => {
                stdfs::rename(&dest, dest.with_file_name("missing-object")).unwrap();
            }
        }
        let request = request(&f);
        let mut session = CleanupSession::new(request.key().session_id).unwrap();
        let mut backend = Backend::new(&f, &request);
        let review = probe(&f, &mut session, &request, &mut backend).unwrap();
        let entry = &review.entries()[0];
        assert_eq!(
            entry.disposition,
            if case == 3 {
                RecoveryDisposition::Missing
            } else {
                RecoveryDisposition::Conflict
            }
        );
        assert_eq!(
            entry.source_location,
            match case {
                0 | 1 => RecoveryLocation::Occupied,
                2 => RecoveryLocation::MissingAncestor,
                _ => RecoveryLocation::Absent,
            }
        );
        assert_eq!(
            backend.released(),
            vec![ScopeRole::Destination, ScopeRole::Source]
        );
        if case == 0 {
            assert_eq!(stdfs::read(&source).unwrap(), b"protected");
        }
        if case == 1 {
            assert!(
                stdfs::symlink_metadata(&source)
                    .unwrap()
                    .file_type()
                    .is_symlink()
            );
        }
    }
}

#[test]
fn intermediate_symlink_is_reported_blocked_without_following() {
    let f = Fixture::new();
    let (source, dest) = attempted_fixture(&f, true);
    let parent = source.parent().unwrap();
    let original = parent.with_file_name("original-parent");
    stdfs::rename(parent, &original).unwrap();
    symlink(&original, parent).unwrap();
    let request = request(&f);
    let mut session = CleanupSession::new(request.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &request);
    let result = probe(&f, &mut session, &request, &mut backend).unwrap();
    assert_eq!(
        result.entries()[0].source_location,
        RecoveryLocation::BlockedAncestor
    );
    assert_eq!(
        result.entries()[0].disposition,
        RecoveryDisposition::Conflict
    );
    assert!(dest.is_dir());
}

#[test]
fn wrong_scope_stale_lease_denial_and_decline_fail_closed() {
    for fault in [
        Fault::WrongSelection,
        Fault::DestinationDenied,
        Fault::StaleLease,
        Fault::Decline,
        Fault::Cancel,
        Fault::ContextChanged,
    ] {
        let f = Fixture::new();
        drop(f.create().unwrap());
        let request = request(&f);
        let mut session = CleanupSession::new(request.key().session_id).unwrap();
        let mut backend = Backend::new(&f, &request);
        backend.fault = fault;
        let result = probe(&f, &mut session, &request, &mut backend);
        match fault {
            Fault::WrongSelection | Fault::StaleLease => {
                assert!(matches!(result, Err(RecoveryError::RootChanged)))
            }
            Fault::DestinationDenied => assert!(matches!(
                result,
                Err(RecoveryError::Access(CleanupAccessError::ScopeDenied))
            )),
            Fault::Decline | Fault::Cancel => assert!(matches!(
                result,
                Err(RecoveryError::Access(CleanupAccessError::Cancelled))
            )),
            Fault::ContextChanged => assert!(matches!(result, Err(RecoveryError::ContextChanged))),
            _ => unreachable!(),
        }
        let released = backend.released();
        match fault {
            Fault::WrongSelection => assert!(released.is_empty()),
            Fault::DestinationDenied => assert_eq!(released, vec![ScopeRole::Source]),
            _ => assert_eq!(released, vec![ScopeRole::Destination, ScopeRole::Source]),
        }
        assert!(matches!(
            probe(&f, &mut session, &request, &mut backend),
            Err(RecoveryError::Access(CleanupAccessError::Replay))
        ));
        f.unchanged();
    }
}

#[test]
fn disconnected_recovery_closes_session_and_releases_both_leases() {
    let f = Fixture::new();
    drop(f.create().unwrap());
    let req = request(&f);
    let mut session = CleanupSession::new(req.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &req);
    backend.fault = Fault::Disconnect;
    assert!(matches!(
        probe(&f, &mut session, &req, &mut backend),
        Err(RecoveryError::Access(CleanupAccessError::Disconnected))
    ));
    assert_eq!(
        backend.released(),
        vec![ScopeRole::Destination, ScopeRole::Source]
    );
    let next = RecoveryRequest::new(
        RequestKey {
            request_id: Uuid::new_v4(),
            ..req.key()
        },
        &f.read().unwrap(),
    )
    .unwrap();
    let mut backend = Backend::new(&f, &next);
    assert!(matches!(
        probe(&f, &mut session, &next, &mut backend),
        Err(RecoveryError::Access(CleanupAccessError::SessionClosed))
    ));
    assert!(backend.events().is_empty());
}

#[test]
fn live_scan_or_cancelled_request_never_opens_native_selection() {
    let f = Fixture::new();
    drop(f.create().unwrap());
    for cancel in [false, true] {
        let req = request(&f);
        let mut session = CleanupSession::new(req.key().session_id).unwrap();
        let mut backend = Backend::new(&f, &req);
        if cancel {
            backend.cancel.cancel();
        } else {
            backend.scan_idle = false;
        }
        assert!(probe(&f, &mut session, &req, &mut backend).is_err());
        assert!(backend.events().is_empty());
    }
}

#[test]
fn changed_endpoint_during_review_is_rejected_and_original_log_unchanged() {
    let f = Fixture::new();
    let (source, dest) = attempted_fixture(&f, true);
    let bytes = stdfs::read(f.path()).unwrap();
    let req = request(&f);
    let mut session = CleanupSession::new(req.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &req);
    let path = source.clone();
    backend.after_review = Some(Box::new(move || {
        stdfs::write(path, b"new source object").unwrap();
    }));
    assert!(matches!(
        probe(&f, &mut session, &req, &mut backend),
        Err(RecoveryError::ObservationChanged)
    ));
    assert_eq!(
        backend.released(),
        vec![ScopeRole::Destination, ScopeRole::Source]
    );
    assert_eq!(stdfs::read(source).unwrap(), b"new source object");
    assert!(dest.is_dir());
    assert_eq!(stdfs::read(f.path()).unwrap(), bytes);
}

#[test]
fn journal_digest_change_is_rejected_before_or_during_review() {
    for during in [false, true] {
        let f = Fixture::new();
        let mut writer = f.create().unwrap();
        writer.begin_move(0).unwrap();
        drop(writer);
        let req = request(&f);
        let bytes = stdfs::read(f.path()).unwrap();
        // A syntactically valid prefix is deliberately used, not only
        // a corrupt tail. The current review binds exact historical bytes.
        let prefix = bytes
            .split_inclusive(|&b| b == b'\n')
            .next()
            .unwrap()
            .to_vec();
        let mut session = CleanupSession::new(req.key().session_id).unwrap();
        let mut backend = Backend::new(&f, &req);
        let path = f.path();
        if during {
            backend.after_review = Some(Box::new(move || stdfs::write(path, prefix).unwrap()));
        } else {
            stdfs::write(path, prefix).unwrap();
        }
        assert!(matches!(
            probe(&f, &mut session, &req, &mut backend),
            Err(RecoveryError::JournalChanged)
        ));
        if during {
            assert_eq!(
                backend.released(),
                vec![ScopeRole::Destination, ScopeRole::Source]
            );
        } else {
            assert!(backend.events().is_empty());
        }
        f.unchanged();
    }
}

#[test]
fn actual_root_replacement_fails_even_with_matching_fake_scope_evidence() {
    let f = Fixture::new();
    drop(f.create().unwrap());
    let req = request(&f);
    let mut session = CleanupSession::new(req.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &req);
    // Keep the original object alive: the replacement cannot reuse its inode.
    let old = f.quarantine.with_file_name("old-quarantine");
    stdfs::rename(&f.quarantine, &old).unwrap();
    stdfs::create_dir(&f.quarantine).unwrap();
    assert!(matches!(
        probe(&f, &mut session, &req, &mut backend),
        Err(RecoveryError::RootChanged)
    ));
    assert_eq!(
        backend.released(),
        vec![ScopeRole::Destination, ScopeRole::Source]
    );
    assert!(!backend.events().contains(&Action::Review));
}

#[test]
fn panic_in_final_review_releases_both_and_consumes_request() {
    let f = Fixture::new();
    drop(f.create().unwrap());
    let req = request(&f);
    let mut session = CleanupSession::new(req.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &req);
    backend.fault = Fault::Panic;
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        probe(&f, &mut session, &req, &mut backend)
    }));
    assert!(result.is_err());
    assert_eq!(
        backend.released(),
        vec![ScopeRole::Destination, ScopeRole::Source]
    );
    assert!(matches!(
        probe(&f, &mut session, &req, &mut backend),
        Err(RecoveryError::Access(CleanupAccessError::Replay))
    ));
    f.unchanged();
}

#[test]
fn historical_moved_result_conflicts_with_object_observed_at_original_source() {
    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    writer.begin_move(0).unwrap();
    // The synthetic acknowledgement deliberately contradicts actual
    // fixture state. A recorded result alone cannot authorize recovery.
    writer
        .record_move_result(0, MoveOutcome::VerifiedMoved)
        .unwrap();
    drop(writer);
    let req = request(&f);
    let mut session = CleanupSession::new(req.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &req);
    let report = probe(&f, &mut session, &req, &mut backend).unwrap();
    assert_eq!(report.entries()[0].recorded_state, JournalItemState::Moved);
    assert_eq!(
        report.entries()[0].source_location,
        RecoveryLocation::MatchesRecordedDirectory
    );
    assert_eq!(
        report.entries()[0].disposition,
        RecoveryDisposition::Conflict
    );
    f.unchanged();
}

#[path = "filesystem_restore_tests.rs"]
mod restore_tests;
