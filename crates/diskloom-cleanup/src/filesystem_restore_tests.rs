use super::*;
use crate::filesystem::{
    DurableRestoreReport, RestoreAccessBackend, RestoreError, RestoreOutcome, RestorePreview,
    RestoreRequest, RestoreState,
};

impl RestoreAccessBackend for Backend {
    fn confirm_restore(
        &mut self,
        preview: &RestorePreview,
    ) -> Result<FinalDecision, CleanupAccessError> {
        assert_eq!(preview.request().authorization(), &self.request);
        assert_eq!(self.audit.active.get(), 2);
        assert_eq!(preview.request().source_index(), 0);
        assert_eq!(preview.metadata_sha256().len(), 64);
        assert!(matches!(
            DurableCleanupJournal::inspect_existing(&self.store, self.request.operation_id()),
            Err(JournalError::Unavailable)
        ));
        self.audit.events.borrow_mut().push(Action::Review);
        if let Some(action) = self.after_review.take() {
            action();
        }
        match self.fault {
            Fault::Decline => Ok(FinalDecision::Cancel),
            Fault::Cancel => {
                self.cancel.cancel();
                Ok(FinalDecision::Approve)
            }
            Fault::ContextChanged => {
                self.changed = true;
                Ok(FinalDecision::Approve)
            }
            Fault::Panic => panic!("injected restore confirmation panic"),
            _ => Ok(FinalDecision::Approve),
        }
    }
}

fn reviewed(f: &Fixture) -> RecoveryReview {
    let request = request(f);
    let mut session = CleanupSession::new(request.key().session_id).unwrap();
    let mut backend = Backend::new(f, &request);
    probe(f, &mut session, &request, &mut backend).unwrap()
}

fn restore_request(review: &RecoveryReview) -> RestoreRequest {
    RestoreRequest::new(
        RequestKey {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        },
        review,
        0,
    )
    .unwrap()
}

fn side(f: &Fixture) -> PathBuf {
    f.store.join(format!("{}.restore-v1", f.id))
}
fn inspect(f: &Fixture) -> DurableRestoreReport {
    DurableRestoreReport::inspect_existing(&f.store, f.id).unwrap()
}

// Test-only action inside Fixture's private directories. No production
// restore method is called or exposed by the logging contract.
fn move_back(source: &Path, quarantine: &Path) {
    let from = AbsoluteChain::open(quarantine.parent().unwrap()).unwrap();
    let to = AbsoluteChain::open(source.parent().unwrap()).unwrap();
    fs::renameat_with(
        &from.root().file,
        quarantine.file_name().unwrap(),
        &to.root().file,
        source.file_name().unwrap(),
        fs::RenameFlags::NOREPLACE,
    )
    .unwrap();
}

#[test]
fn actual_restore_result_requires_separate_confirmation_and_durable_intent() {
    let f = Fixture::new();
    let (source, destination) = attempted_fixture(&f, true);
    let prior = stdfs::read(f.path()).unwrap();
    let review = reviewed(&f);
    let req = restore_request(&review);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let cancellation = CancellationToken::new();
    let attempt = session
        .prepare_restore(&f.store, &req, &mut backend, &cancellation)
        .unwrap();
    assert_eq!(attempt.report().state(), RestoreState::Prepared);
    assert_eq!(
        attempt.report().paths(),
        (source.clone(), destination.clone())
    );
    assert!(source.parent().unwrap().is_dir() && !source.exists() && destination.is_dir());
    assert!(matches!(
        DurableRestoreReport::inspect_existing(&f.store, f.id),
        Err(RestoreError::Journal(JournalError::Unavailable))
    ));
    let pending = attempt.begin().unwrap();
    move_back(&source, &destination);
    assert_eq!(pending.finish().unwrap(), RestoreOutcome::ObservedRestored);
    let report = inspect(&f);
    assert_eq!(report.state(), RestoreState::Restored);
    assert_eq!(report.request_key(), req.authorization().key());
    assert_eq!(report.source_index(), 0);
    assert_eq!(stdfs::read(f.path()).unwrap(), prior);
    assert!(source.is_dir() && !destination.exists());
    assert_eq!(
        backend.released(),
        vec![ScopeRole::Destination, ScopeRole::Source]
    );
}

#[test]
fn no_move_and_interrupted_attempts_remain_terminal_and_distinct() {
    for case in 0..3 {
        let f = Fixture::new();
        let (source, destination) = attempted_fixture(&f, true);
        let prior = stdfs::read(f.path()).unwrap();
        let review = reviewed(&f);
        let req = restore_request(&review);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        let attempt = session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .unwrap();
        match case {
            0 => drop(attempt),
            1 => drop(attempt.begin().unwrap()),
            _ => assert_eq!(
                attempt.begin().unwrap().finish().unwrap(),
                RestoreOutcome::ObservedNotRestored
            ),
        }
        assert_eq!(
            inspect(&f).state(),
            match case {
                0 => RestoreState::InterruptedBeforeIntent,
                1 => RestoreState::Uncertain,
                _ => RestoreState::NotRestored,
            }
        );
        assert_eq!(
            backend.released(),
            vec![ScopeRole::Destination, ScopeRole::Source]
        );
        let next = restore_request(&review);
        let mut session = CleanupSession::new(next.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, next.authorization());
        assert!(matches!(
            session.prepare_restore(&f.store, &next, &mut backend, &CancellationToken::new()),
            Err(RestoreError::AlreadyAttempted)
        ));
        assert!(backend.events().is_empty());
        assert_eq!(stdfs::read(f.path()).unwrap(), prior);
        assert!(!source.exists() && destination.is_dir());
    }
}

#[test]
fn prior_review_cannot_authorize_conflicted_or_original_position() {
    let f = Fixture::new();
    attempted_fixture(&f, false);
    let review = reviewed(&f);
    let key = RequestKey {
        session_id: Uuid::new_v4(),
        request_id: Uuid::new_v4(),
    };
    assert!(matches!(
        RestoreRequest::new(key, &review, 0),
        Err(RestoreError::InvalidRequest)
    ));
    let f = Fixture::new();
    let (source, _) = attempted_fixture(&f, true);
    stdfs::write(&source, b"protected").unwrap();
    let review = reviewed(&f);
    assert!(matches!(
        RestoreRequest::new(key, &review, 0),
        Err(RestoreError::InvalidRequest)
    ));
    assert_eq!(stdfs::read(source).unwrap(), b"protected");
}

#[test]
fn actual_rule_or_inventory_changes_block_before_creating_sidecar() {
    for case in 0..3 {
        let f = Fixture::new();
        let (source, destination) = attempted_fixture(&f, true);
        let review = reviewed(&f);
        let req = restore_request(&review);
        match case {
            0 => stdfs::remove_file(source.parent().unwrap().join("Cargo.toml")).unwrap(),
            1 => stdfs::write(destination.join("artifact"), b"different bytes").unwrap(),
            _ => {
                let old = destination.join("artifact");
                stdfs::hard_link(&old, f.source.join("external-link")).unwrap();
            }
        }
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        assert!(
            session
                .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
                .is_err()
        );
        assert!(!side(&f).exists());
        assert!(!source.exists() && destination.is_dir());
        assert_eq!(
            backend.released(),
            vec![ScopeRole::Destination, ScopeRole::Source]
        );
    }
}

#[test]
fn new_confirmation_denial_cancellation_or_change_leaves_no_sidecar() {
    for fault in [
        Fault::Decline,
        Fault::Cancel,
        Fault::ContextChanged,
        Fault::DestinationDenied,
    ] {
        let f = Fixture::new();
        let (source, destination) = attempted_fixture(&f, true);
        let review = reviewed(&f);
        let req = restore_request(&review);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        backend.fault = fault;
        let cancellation = backend.cancel.clone();
        assert!(
            session
                .prepare_restore(&f.store, &req, &mut backend, &cancellation)
                .is_err()
        );
        assert!(!side(&f).exists());
        assert!(matches!(
            session.prepare_restore(&f.store, &req, &mut backend, &cancellation),
            Err(RestoreError::Access(CleanupAccessError::Replay))
        ));
        assert_eq!(backend.audit.active.get(), 0);
        assert!(!source.exists() && destination.is_dir());
    }
}

#[test]
fn same_size_rename_during_confirmation_invalidates_current_metadata() {
    let f = Fixture::new();
    let (source, destination) = attempted_fixture(&f, true);
    let review = reviewed(&f);
    let req = restore_request(&review);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let path = destination.clone();
    backend.after_review = Some(Box::new(move || {
        stdfs::rename(path.join("artifact"), path.join("renamed")).unwrap()
    }));
    assert!(
        session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .is_err()
    );
    assert!(!side(&f).exists());
    assert!(!source.exists() && destination.join("renamed").is_file());
}

#[test]
fn source_conflict_after_durable_intent_is_uncertain_never_overwritten() {
    let f = Fixture::new();
    let (source, destination) = attempted_fixture(&f, true);
    let review = reviewed(&f);
    let req = restore_request(&review);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let pending = session
        .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    stdfs::write(&source, b"new protected object").unwrap();
    assert!(pending.finish().is_err());
    assert_eq!(inspect(&f).state(), RestoreState::Uncertain);
    assert_eq!(stdfs::read(&source).unwrap(), b"new protected object");
    assert!(destination.is_dir());
}

#[test]
fn cancellation_before_intent_and_after_intent_stop_the_attempt() {
    for after in [false, true] {
        let f = Fixture::new();
        let (source, destination) = attempted_fixture(&f, true);
        let review = reviewed(&f);
        let req = restore_request(&review);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        let cancellation = CancellationToken::new();
        let attempt = session
            .prepare_restore(&f.store, &req, &mut backend, &cancellation)
            .unwrap();
        if after {
            let pending = attempt.begin().unwrap();
            cancellation.cancel();
            assert!(pending.finish().is_err());
            assert_eq!(inspect(&f).state(), RestoreState::Uncertain);
        } else {
            cancellation.cancel();
            assert!(attempt.begin().is_err());
            assert_eq!(inspect(&f).state(), RestoreState::InterruptedBeforeIntent);
        }
        assert!(!source.exists() && destination.is_dir());
        assert_eq!(backend.audit.active.get(), 0);
    }
}

#[test]
fn existing_invalid_sidecar_and_changed_historical_log_fail_closed() {
    let f = Fixture::new();
    attempted_fixture(&f, true);
    let review = reviewed(&f);
    let req = restore_request(&review);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    stdfs::write(side(&f), b"invalid retained sidecar").unwrap();
    assert!(matches!(
        session.prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new()),
        Err(RestoreError::AlreadyAttempted)
    ));
    assert_eq!(stdfs::read(side(&f)).unwrap(), b"invalid retained sidecar");
    assert!(DurableRestoreReport::inspect_existing(&f.store, f.id).is_err());
    let f = Fixture::new();
    attempted_fixture(&f, true);
    let review = reviewed(&f);
    let req = restore_request(&review);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    drop(
        session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .unwrap()
            .begin()
            .unwrap(),
    );
    let bytes = stdfs::read(f.path()).unwrap();
    let header = bytes.split_inclusive(|&b| b == b'\n').next().unwrap();
    stdfs::write(f.path(), header).unwrap();
    assert!(DurableRestoreReport::inspect_existing(&f.store, f.id).is_err());
}

#[test]
fn abrupt_restore_process_exit_before_or_after_fixture_move() {
    for after_move in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().canonicalize().unwrap();
        let output = parent.join("restore-child.json");
        let mut child=std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored","--exact","filesystem::plan::journal::tests::recovery_tests::restore_tests::restore_interruption_child","--nocapture"])
            .env("DISKLOOM_TEST_RESTORE_PARENT",&parent)
            .env("DISKLOOM_TEST_RESTORE_HANDOFF",&output)
            .env("DISKLOOM_TEST_RESTORE_AFTER_MOVE",if after_move{"1"}else{"0"}).spawn().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                let _ = child.wait();
                panic!("restore interruption child timeout");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(status.code(), Some(74));
        let handoff: serde_json::Value =
            serde_json::from_slice(&stdfs::read(&output).unwrap()).unwrap();
        let store = PathBuf::from(handoff["store"].as_str().unwrap());
        let id: Uuid = handoff["id"].as_str().unwrap().parse().unwrap();
        let root = store.parent().unwrap();
        assert_eq!(root.parent(), Some(parent.as_path()));
        assert_eq!(store.file_name().unwrap(), "journal");
        let report = DurableRestoreReport::inspect_existing(&store, id).unwrap();
        assert_eq!(report.state(), RestoreState::Uncertain);
        let (source, destination) = report.paths();
        assert!(
            source.starts_with(root.join("source"))
                && destination.starts_with(root.join("quarantine"))
        );
        let observed = if after_move { &source } else { &destination };
        assert!(observed.join("artifact").is_file());
        assert_eq!(source.exists(), after_move);
        assert_eq!(destination.exists(), !after_move);
        eprintln!("P4_B1_RESTORE_INTERRUPTION after_fixture_move={after_move} status=uncertain");
    }
}

#[test]
#[ignore = "internal restore-interruption helper; executed by parent test"]
fn restore_interruption_child() {
    let parent =
        PathBuf::from(std::env::var_os("DISKLOOM_TEST_RESTORE_PARENT").expect("parent fixture"));
    let output =
        PathBuf::from(std::env::var_os("DISKLOOM_TEST_RESTORE_HANDOFF").expect("parent handoff"));
    let f = Fixture::from_temp(tempfile::tempdir_in(parent).unwrap());
    let (source, destination) = attempted_fixture(&f, true);
    let review = reviewed(&f);
    let req = restore_request(&review);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let _pending = session
        .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    if std::env::var("DISKLOOM_TEST_RESTORE_AFTER_MOVE").as_deref() == Ok("1") {
        move_back(&source, &destination);
    }
    stdfs::write(
        &output,
        serde_json::to_vec(&serde_json::json!({"store":f.store,"id":f.id})).unwrap(),
    )
    .unwrap();
    std::process::exit(74);
}
