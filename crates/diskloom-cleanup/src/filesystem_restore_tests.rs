use super::*;
use crate::filesystem::{
    DurableRestoreReport, RestoreAccessBackend, RestoreError, RestoreOutcome, RestorePreview,
    RestoreRequest, RestoreState,
};

#[cfg(target_os = "macos")]
#[path = "filesystem_cargo_temp_restore_tests.rs"]
mod cargo_tests;

impl RestoreAccessBackend for Backend {
    fn confirm_restore(
        &mut self,
        preview: &RestorePreview,
    ) -> Result<FinalDecision, CleanupAccessError> {
        assert_eq!(preview.request().authorization(), &self.request);
        assert_eq!(self.audit.active.get(), 2);
        assert_eq!(
            preview.request().source_index(),
            self.expected_restore_index
        );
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

#[test]
fn coordinated_review_preserves_multiple_candidates_and_stops_after_one_attempt() {
    use crate::filesystem::RecoveryCoordination;
    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    let entries: Vec<_> = writer.report().unwrap().entries().collect();
    for (index, source, quarantine, _) in &entries {
        writer.begin_move(*index).unwrap();
        stdfs::create_dir_all(quarantine.parent().unwrap()).unwrap();
        let from = AbsoluteChain::open(source.parent().unwrap()).unwrap();
        let to = AbsoluteChain::open(quarantine.parent().unwrap()).unwrap();
        fs::renameat_with(
            &from.root().file,
            source.file_name().unwrap(),
            &to.root().file,
            quarantine.file_name().unwrap(),
            fs::RenameFlags::NOREPLACE,
        )
        .unwrap();
        writer
            .record_move_result(*index, MoveOutcome::VerifiedMoved)
            .unwrap();
    }
    drop(writer);
    let prior = stdfs::read(f.path()).unwrap();
    let review = reviewed(&f);
    assert_eq!(
        review.coordination(),
        RecoveryCoordination::AwaitingSelection
    );
    assert_eq!(
        review.observed_quarantine_indices().collect::<Vec<_>>(),
        vec![0, 1]
    );
    let req = restore_request(&review);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let pending = session
        .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    move_back(&entries[0].1, &entries[0].2);
    assert_eq!(pending.finish().unwrap(), RestoreOutcome::ObservedRestored);
    let side_bytes = stdfs::read(side(&f)).unwrap();
    let report = reviewed(&f);
    assert_eq!(report.coordination(), RecoveryCoordination::ExistingAttempt);
    assert_eq!(
        report.entries()[0].disposition,
        RecoveryDisposition::ObservedRestored
    );
    assert_eq!(report.entries()[0].recorded_state, JournalItemState::Moved);
    assert_eq!(
        report.entries()[0].recorded_restore,
        Some(RestoreState::Restored)
    );
    assert_eq!(
        report.entries()[1].disposition,
        RecoveryDisposition::ObservedInQuarantine
    );
    assert_eq!(
        report.observed_quarantine_indices().collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(
        report.restore_history().unwrap().sha256(),
        digest(&side_bytes)
    );
    let key = RequestKey {
        session_id: Uuid::new_v4(),
        request_id: Uuid::new_v4(),
    };
    assert!(matches!(
        RestoreRequest::new(key, &report, 1),
        Err(RestoreError::InvalidRequest)
    ));
    assert_eq!(stdfs::read(f.path()).unwrap(), prior);
    assert_eq!(stdfs::read(side(&f)).unwrap(), side_bytes);
}

#[test]
fn uncertain_restore_location_review_never_converts_to_success_or_retry() {
    use crate::filesystem::RecoveryCoordination;
    for after_move in [false, true] {
        let f = Fixture::new();
        let (source, destination) = attempted_fixture(&f, true);
        let prior = reviewed(&f);
        let req = restore_request(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        let pending = session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .unwrap()
            .begin()
            .unwrap();
        if after_move {
            move_back(&source, &destination);
        }
        drop(pending);
        let bytes = stdfs::read(side(&f)).unwrap();
        let report = reviewed(&f);
        assert_eq!(
            report.coordination(),
            RecoveryCoordination::NeedsReconciliation
        );
        assert_eq!(
            report.entries()[0].disposition,
            RecoveryDisposition::RestoreUncertain
        );
        assert_eq!(
            report.entries()[0].recorded_restore,
            Some(RestoreState::Uncertain)
        );
        assert_eq!(
            report.restore_history().unwrap().state(),
            RestoreState::Uncertain
        );
        assert_eq!(
            report.observed_quarantine_indices().collect::<Vec<_>>(),
            if after_move { vec![] } else { vec![0] }
        );
        let key = RequestKey {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        };
        assert!(matches!(
            RestoreRequest::new(key, &report, 0),
            Err(RestoreError::InvalidRequest)
        ));
        assert_eq!(stdfs::read(side(&f)).unwrap(), bytes);
        assert_eq!(source.exists(), after_move);
        assert_eq!(destination.exists(), !after_move);
    }
}

#[test]
fn stopped_sidecar_and_contradictory_current_location_are_distinct() {
    use crate::filesystem::RecoveryCoordination;
    for with_intent in [false, true] {
        let f = Fixture::new();
        let (source, destination) = attempted_fixture(&f, true);
        let prior = reviewed(&f);
        let req = restore_request(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        let attempt = session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .unwrap();
        if with_intent {
            assert_eq!(
                attempt.begin().unwrap().finish().unwrap(),
                RestoreOutcome::ObservedNotRestored
            );
        } else {
            drop(attempt);
        }
        let report = reviewed(&f);
        assert_eq!(report.coordination(), RecoveryCoordination::ExistingAttempt);
        assert_eq!(
            report.entries()[0].disposition,
            RecoveryDisposition::RestoreStoppedInQuarantine
        );
        let bytes = stdfs::read(side(&f)).unwrap();
        move_back(&source, &destination);
        let report = reviewed(&f);
        assert_eq!(
            report.coordination(),
            RecoveryCoordination::NeedsInvestigation
        );
        assert_eq!(
            report.entries()[0].disposition,
            RecoveryDisposition::Conflict
        );
        assert_eq!(stdfs::read(side(&f)).unwrap(), bytes);
    }
}

#[test]
fn invalid_or_changed_sidecar_prevents_reconciliation_approval() {
    for case in 0..3 {
        let f = Fixture::new();
        attempted_fixture(&f, true);
        let prior = reviewed(&f);
        if case != 0 {
            let req = restore_request(&prior);
            let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
            let mut backend = Backend::new(&f, req.authorization());
            drop(
                session
                    .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
                    .unwrap()
                    .begin()
                    .unwrap(),
            );
        }
        let req = request(&f);
        let mut session = CleanupSession::new(req.key().session_id).unwrap();
        let mut backend = Backend::new(&f, &req);
        let path = side(&f);
        if case == 2 {
            stdfs::write(&path, b"corrupted sidecar").unwrap();
        } else if case == 1 {
            let bytes = stdfs::read(&path).unwrap();
            let prefix = bytes
                .split_inclusive(|&b| b == b'\n')
                .next()
                .unwrap()
                .to_vec();
            backend.after_review = Some(Box::new(move || stdfs::write(path, prefix).unwrap()));
        } else {
            backend.after_review = Some(Box::new(move || {
                stdfs::write(path, b"unexpected sidecar").unwrap()
            }));
        }
        let result = probe(&f, &mut session, &req, &mut backend);
        if case == 2 {
            assert!(matches!(result, Err(RecoveryError::Journal(_))));
            assert!(backend.events().is_empty());
        } else {
            assert!(matches!(result, Err(RecoveryError::RestoreJournalChanged)));
            assert_eq!(
                backend.released(),
                vec![ScopeRole::Destination, ScopeRole::Source]
            );
        }
    }
}

#[test]
fn coordinated_review_locks_both_logs_until_completion_or_denial() {
    use crate::filesystem::RecoveryCoordination;
    for decline in [false, true] {
        let f = Fixture::new();
        attempted_fixture(&f, true);
        let prior = reviewed(&f);
        let req = restore_request(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        drop(
            session
                .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
                .unwrap()
                .begin()
                .unwrap(),
        );
        let original = stdfs::read(f.path()).unwrap();
        let sidecar = stdfs::read(side(&f)).unwrap();
        let review_request = request(&f);
        let mut review_session = CleanupSession::new(review_request.key().session_id).unwrap();
        let mut review_backend = Backend::new(&f, &review_request);
        let store = f.store.clone();
        let name = format!("{}.restore-v1", f.id);
        let name_in_review = name.clone();
        review_backend.after_review = Some(Box::new(move || {
            // Try the sidecar directly: checking the public inspection API
            // alone would only prove that the original journal is locked.
            assert!(matches!(
                open_file_sink(private_store(&store).unwrap(), name_in_review),
                Err(JournalError::Unavailable)
            ));
        }));
        if decline {
            review_backend.fault = Fault::Decline;
        }
        let result = probe(
            &f,
            &mut review_session,
            &review_request,
            &mut review_backend,
        );
        if decline {
            assert!(matches!(
                result,
                Err(RecoveryError::Access(CleanupAccessError::Cancelled))
            ));
        } else {
            assert_eq!(
                result.unwrap().coordination(),
                RecoveryCoordination::NeedsReconciliation
            );
        }
        assert_eq!(
            review_backend.released(),
            vec![ScopeRole::Destination, ScopeRole::Source]
        );
        // Both historical files must be independently readable after review.
        assert!(f.read().is_ok());
        let lock = open_file_sink(private_store(&f.store).unwrap(), name).unwrap();
        assert_eq!(lock.read_bytes().unwrap(), sidecar);
        drop(lock);
        assert_eq!(stdfs::read(f.path()).unwrap(), original);
        assert!(matches!(
            probe(
                &f,
                &mut review_session,
                &review_request,
                &mut review_backend
            ),
            Err(RecoveryError::Access(CleanupAccessError::Replay))
        ));
    }
}

#[test]
fn sidecar_alias_or_same_bytes_replacement_never_passes_review() {
    for case in 0..3 {
        let f = Fixture::new();
        attempted_fixture(&f, true);
        let prior = reviewed(&f);
        let req = restore_request(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        drop(
            session
                .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
                .unwrap()
                .begin()
                .unwrap(),
        );
        let original = stdfs::read(f.path()).unwrap();
        let path = side(&f);
        let bytes = stdfs::read(&path).unwrap();
        let other = f.store.join("retained-original");
        let review_request = request(&f);
        let mut review_session = CleanupSession::new(review_request.key().session_id).unwrap();
        let mut review_backend = Backend::new(&f, &review_request);
        match case {
            0 => {
                stdfs::rename(&path, &other).unwrap();
                std::os::unix::fs::symlink(&other, &path).unwrap();
            }
            1 => stdfs::hard_link(&path, &other).unwrap(),
            _ => {
                let path = path.clone();
                let other = other.clone();
                let bytes = bytes.clone();
                review_backend.after_review = Some(Box::new(move || {
                    use std::io::Write;
                    use std::os::unix::fs::OpenOptionsExt;
                    stdfs::rename(&path, &other).unwrap();
                    let mut replacement = stdfs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(&path)
                        .unwrap();
                    replacement.write_all(&bytes).unwrap();
                }));
            }
        }
        assert!(matches!(
            probe(
                &f,
                &mut review_session,
                &review_request,
                &mut review_backend
            ),
            Err(RecoveryError::Journal(_))
        ));
        if case < 2 {
            assert!(review_backend.events().is_empty());
        } else {
            assert_eq!(
                review_backend.released(),
                vec![ScopeRole::Destination, ScopeRole::Source]
            );
        }
        assert_eq!(stdfs::read(f.path()).unwrap(), original);
        assert_eq!(stdfs::read(&path).unwrap(), bytes);
        assert_eq!(stdfs::read(&other).unwrap(), bytes);
    }
}

use crate::filesystem::{
    DurableReconciliationReceipt, ReconciliationAccessBackend, ReconciliationRequest,
    UncertainRestoreObservation,
};

impl ReconciliationAccessBackend for Backend {
    fn confirm_reconciliation(
        &mut self,
        request: &ReconciliationRequest,
        current: &RecoveryReview,
    ) -> Result<FinalDecision, CleanupAccessError> {
        assert_eq!(current.request(), request.authorization());
        assert_eq!(current.request(), &self.request);
        assert_eq!(current.entries(), request.prior().entries());
        assert_eq!(self.audit.active.get(), 2);
        assert!(matches!(
            DurableRestoreReport::inspect_existing(&self.store, self.request.operation_id()),
            Err(RestoreError::Journal(JournalError::Unavailable))
        ));
        self.audit
            .events
            .borrow_mut()
            .push(Action::ReconciliationReview);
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
            Fault::Panic => panic!("injected reconciliation confirmation panic"),
            _ => Ok(FinalDecision::Approve),
        }
    }
}

fn uncertain_fixture(f: &Fixture, after_move: bool) -> (RecoveryReview, PathBuf, PathBuf) {
    let (source, destination) = attempted_fixture(f, true);
    let prior = reviewed(f);
    let req = restore_request(&prior);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(f, req.authorization());
    let pending = session
        .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    if after_move {
        move_back(&source, &destination);
    }
    drop(pending);
    (reviewed(f), source, destination)
}

fn new_reconciliation(prior: &RecoveryReview) -> ReconciliationRequest {
    ReconciliationRequest::new(
        RequestKey {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        },
        prior,
    )
    .unwrap()
}

fn reconciliation_path(f: &Fixture) -> PathBuf {
    f.store.join(format!("{}.reconcile-v1", f.id))
}

fn reconcile(
    f: &Fixture,
    session: &mut CleanupSession,
    request: &ReconciliationRequest,
    backend: &mut Backend,
) -> Result<DurableReconciliationReceipt, RecoveryError> {
    let cancel = backend.cancel.clone();
    session.reconcile_uncertain_restore(&f.store, request, backend, &cancel)
}

#[test]
fn uncertain_receipt_is_independent_one_shot_and_never_resolves_restore() {
    for after_move in [false, true] {
        let f = Fixture::new();
        let (prior, source, destination) = uncertain_fixture(&f, after_move);
        let move_bytes = stdfs::read(f.path()).unwrap();
        let restore_bytes = stdfs::read(side(&f)).unwrap();
        let req = new_reconciliation(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        let receipt = reconcile(&f, &mut session, &req, &mut backend).unwrap();
        let expected = if after_move {
            UncertainRestoreObservation::AtSource
        } else {
            UncertainRestoreObservation::InQuarantine
        };
        assert_eq!(receipt.observation(), expected);
        assert_eq!(receipt.source_index(), 0);
        assert_eq!(receipt.request_key(), req.authorization().key());
        assert_eq!(receipt.operation_id(), f.id);
        assert_eq!(receipt.journal_sha256(), digest(&move_bytes));
        assert_eq!(receipt.restore_sha256(), digest(&restore_bytes));
        assert_eq!(
            backend.released(),
            vec![ScopeRole::Destination, ScopeRole::Source]
        );
        assert!(backend.events().contains(&Action::ReconciliationReview));
        assert!(!backend.events().contains(&Action::Review));
        let persisted = stdfs::read(reconciliation_path(&f)).unwrap();
        assert!(persisted.len() <= 2048);
        assert_eq!(
            DurableReconciliationReceipt::inspect_existing(&f.store, f.id).unwrap(),
            receipt
        );
        assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
        let second = new_reconciliation(&prior);
        let mut session = CleanupSession::new(second.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, second.authorization());
        assert!(reconcile(&f, &mut session, &second, &mut backend).is_err());
        assert!(backend.events().is_empty());
        assert_eq!(stdfs::read(reconciliation_path(&f)).unwrap(), persisted);
        assert_eq!(stdfs::read(f.path()).unwrap(), move_bytes);
        assert_eq!(stdfs::read(side(&f)).unwrap(), restore_bytes);
        assert_eq!(inspect(&f).state(), RestoreState::Uncertain);
        let later = reviewed(&f);
        assert_eq!(
            later.coordination(),
            crate::filesystem::RecoveryCoordination::NeedsReconciliation
        );
        assert!(
            RestoreRequest::new(
                RequestKey {
                    session_id: Uuid::new_v4(),
                    request_id: Uuid::new_v4(),
                },
                &later,
                0
            )
            .is_err()
        );
        assert_eq!(source.exists(), after_move);
        assert_eq!(destination.exists(), !after_move);
    }
}

#[test]
fn reconciliation_denial_cancellation_or_context_loss_does_not_create_receipt() {
    for fault in [
        Fault::Decline,
        Fault::Cancel,
        Fault::ContextChanged,
        Fault::Disconnect,
        Fault::DestinationDenied,
    ] {
        let f = Fixture::new();
        let (prior, _, _) = uncertain_fixture(&f, false);
        let req = new_reconciliation(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        backend.fault = fault;
        assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
        assert_eq!(backend.audit.active.get(), 0);
        assert!(!reconciliation_path(&f).exists());
        assert_eq!(inspect(&f).state(), RestoreState::Uncertain);
        assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
    }
}

#[test]
fn changed_endpoints_before_or_during_new_confirmation_fail_closed() {
    for during in [false, true] {
        let f = Fixture::new();
        let (prior, source, destination) = uncertain_fixture(&f, false);
        let req = new_reconciliation(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        if during {
            backend.after_review = Some(Box::new(move || move_back(&source, &destination)));
        } else {
            move_back(&source, &destination);
        }
        assert!(matches!(
            reconcile(&f, &mut session, &req, &mut backend),
            Err(RecoveryError::ObservationChanged)
        ));
        assert_eq!(backend.audit.active.get(), 0);
        assert!(!reconciliation_path(&f).exists());
    }
}

#[test]
fn reconciliation_receipt_corruption_and_aliases_are_never_overwritten() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let (prior, _, _) = uncertain_fixture(&f, false);
    let path = reconciliation_path(&f);
    let req = new_reconciliation(&prior);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    symlink(side(&f), &path).unwrap();
    assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());
    assert!(DurableReconciliationReceipt::inspect_existing(&f.store, f.id).is_err());
    stdfs::remove_file(&path).unwrap();
    let req = new_reconciliation(&prior);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let receipt = reconcile(&f, &mut session, &req, &mut backend).unwrap();
    let bytes = stdfs::read(&path).unwrap();
    stdfs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
    assert!(DurableReconciliationReceipt::inspect_existing(&f.store, f.id).is_err());
    let next = new_reconciliation(&prior);
    let mut session = CleanupSession::new(next.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, next.authorization());
    assert!(reconcile(&f, &mut session, &next, &mut backend).is_err());
    assert_eq!(stdfs::read(&path).unwrap(), bytes[..bytes.len() - 1]);
    stdfs::write(&path, &bytes).unwrap();
    assert_eq!(
        DurableReconciliationReceipt::inspect_existing(&f.store, f.id).unwrap(),
        receipt
    );
    let alias = path.with_extension("alias");
    stdfs::hard_link(&path, &alias).unwrap();
    assert!(DurableReconciliationReceipt::inspect_existing(&f.store, f.id).is_err());
    stdfs::remove_file(&alias).unwrap();
    let mut restore_bytes = stdfs::read(side(&f)).unwrap();
    restore_bytes.pop();
    stdfs::write(side(&f), restore_bytes).unwrap();
    assert!(DurableReconciliationReceipt::inspect_existing(&f.store, f.id).is_err());
}

#[test]
fn receipt_name_inserted_during_confirmation_remains_untouched() {
    let f = Fixture::new();
    let (prior, _, _) = uncertain_fixture(&f, false);
    let req = new_reconciliation(&prior);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let path = reconciliation_path(&f);
    let inserted = path.clone();
    backend.after_review = Some(Box::new(move || {
        stdfs::write(inserted, b"invalid existing receipt").unwrap()
    }));
    assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
    assert_eq!(backend.audit.active.get(), 0);
    assert_eq!(stdfs::read(&path).unwrap(), b"invalid existing receipt");
    assert!(DurableReconciliationReceipt::inspect_existing(&f.store, f.id).is_err());
}

#[test]
fn reconciliation_rejects_reused_restore_request_and_non_uncertain_review() {
    let f = Fixture::new();
    let _ = attempted_fixture(&f, true);
    let prior = reviewed(&f);
    let key = RequestKey {
        session_id: Uuid::new_v4(),
        request_id: Uuid::new_v4(),
    };
    assert!(ReconciliationRequest::new(key, &prior).is_err());
    let f = Fixture::new();
    let (prior, _, _) = uncertain_fixture(&f, false);
    let reused = RequestKey {
        session_id: Uuid::new_v4(),
        request_id: inspect(&f).request_key().request_id,
    };
    let req = ReconciliationRequest::new(reused, &prior).unwrap();
    let mut session = CleanupSession::new(reused.session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());
    assert!(!reconciliation_path(&f).exists());
}

fn move_all(f: &Fixture) -> Vec<(usize, PathBuf, PathBuf, JournalItemState)> {
    let mut writer = f.create().unwrap();
    let entries: Vec<_> = writer.report().unwrap().entries().collect();
    for (index, source, quarantine, _) in &entries {
        writer.begin_move(*index).unwrap();
        stdfs::create_dir_all(quarantine.parent().unwrap()).unwrap();
        let from = AbsoluteChain::open(source.parent().unwrap()).unwrap();
        let to = AbsoluteChain::open(quarantine.parent().unwrap()).unwrap();
        fs::renameat_with(
            &from.root().file,
            source.file_name().unwrap(),
            &to.root().file,
            quarantine.file_name().unwrap(),
            fs::RenameFlags::NOREPLACE,
        )
        .unwrap();
        writer
            .record_move_result(*index, MoveOutcome::VerifiedMoved)
            .unwrap();
    }
    drop(writer);
    entries
}

fn complete_first(f: &Fixture, entries: &[(usize, PathBuf, PathBuf, JournalItemState)]) {
    let review = reviewed(f);
    let req = restore_request(&review);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(f, req.authorization());
    let pending = session
        .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    move_back(&entries[0].1, &entries[0].2);
    assert_eq!(pending.finish().unwrap(), RestoreOutcome::ObservedRestored);
}

fn continuation_path(f: &Fixture, seq: u8) -> PathBuf {
    f.store.join(format!("{}.restore-next-v2-{seq:02}", f.id))
}

fn next_request(review: &RecoveryReview, index: usize) -> RestoreRequest {
    RestoreRequest::continuation(
        RequestKey {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        },
        review,
        index,
    )
    .unwrap()
}

#[test]
fn three_candidates_restore_separately_with_durable_contiguous_prefix() {
    let f = Fixture::with_count(3);
    let entries = move_all(&f);
    let original = stdfs::read(f.path()).unwrap();
    complete_first(&f, &entries);
    let first = stdfs::read(side(&f)).unwrap();
    // Selection order is explicit, not forced or inferred from the display queue.
    let mut previous = first.clone();
    for (seq, index) in [(1, 2), (2, 1)] {
        let prior = reviewed(&f);
        let req = next_request(&prior, index);
        assert_eq!(req.continuation_sequence(), Some(seq));
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        backend.expected_restore_index = index;
        let prior_log = if seq == 1 {
            side(&f)
        } else {
            continuation_path(&f, seq - 1)
        };
        let attempt = session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .unwrap();
        assert_eq!(attempt.report().continuation_sequence(), Some(seq));
        assert_eq!(attempt.report().state(), RestoreState::Prepared);
        assert!(matches!(
            DurableRestoreReport::inspect_existing(&f.store, f.id),
            Err(RestoreError::Journal(JournalError::Unavailable))
        ));
        let pending = attempt.begin().unwrap();
        move_back(&entries[index].1, &entries[index].2);
        assert_eq!(pending.finish().unwrap(), RestoreOutcome::ObservedRestored);
        assert_eq!(
            backend.released(),
            vec![ScopeRole::Destination, ScopeRole::Source]
        );
        assert_eq!(stdfs::read(prior_log).unwrap(), previous);
        previous = stdfs::read(continuation_path(&f, seq)).unwrap();
        let report = DurableRestoreReport::inspect_continuation(&f.store, f.id, seq).unwrap();
        assert_eq!(report.state(), RestoreState::Restored);
        assert_eq!(report.source_index(), index);
        assert_eq!(report.request_key(), req.authorization().key());
        let after = reviewed(&f);
        assert_eq!(after.continuation_history().len(), seq as usize);
        assert_eq!(
            after.continuation_history().last().unwrap().sha256(),
            digest(&previous)
        );
        assert_eq!(
            after.entries()[index].disposition,
            RecoveryDisposition::ObservedRestored
        );
        assert!(
            RestoreRequest::new(
                RequestKey {
                    session_id: Uuid::new_v4(),
                    request_id: Uuid::new_v4()
                },
                &after,
                index
            )
            .is_err()
        );
    }
    let final_review = reviewed(&f);
    assert!(final_review.continuation_indices().next().is_none());
    assert!(final_review.observed_quarantine_indices().next().is_none());
    assert_eq!(stdfs::read(f.path()).unwrap(), original);
    assert_eq!(stdfs::read(side(&f)).unwrap(), first);
    assert_eq!(inspect(&f).continuation_sequence(), None);
    assert_eq!(inspect(&f).state(), RestoreState::Restored);
}

#[test]
fn interrupted_or_failed_continuation_blocks_every_later_candidate() {
    for mode in 0..4 {
        let f = Fixture::with_count(3);
        let entries = move_all(&f);
        complete_first(&f, &entries);
        let review = reviewed(&f);
        let req = next_request(&review, 1);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        backend.expected_restore_index = 1;
        let attempt = session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .unwrap();
        match mode {
            0 => drop(attempt),
            1 => drop(attempt.begin().unwrap()),
            2 => {
                let pending = attempt.begin().unwrap();
                move_back(&entries[1].1, &entries[1].2);
                drop(pending);
            }
            _ => assert_eq!(
                attempt.begin().unwrap().finish().unwrap(),
                RestoreOutcome::ObservedNotRestored
            ),
        }
        let later = reviewed(&f);
        assert_eq!(later.continuation_history().len(), 1);
        assert_eq!(
            later.continuation_history()[0].state(),
            match mode {
                0 => RestoreState::InterruptedBeforeIntent,
                1 | 2 => RestoreState::Uncertain,
                _ => RestoreState::NotRestored,
            }
        );
        assert!(later.continuation_indices().next().is_none());
        assert!(
            RestoreRequest::continuation(
                RequestKey {
                    session_id: Uuid::new_v4(),
                    request_id: Uuid::new_v4()
                },
                &later,
                2
            )
            .is_err()
        );
        assert!(entries[2].2.is_dir() && !entries[2].1.exists());
        assert!(!continuation_path(&f, 2).exists());
        assert!(
            ReconciliationRequest::new(
                RequestKey {
                    session_id: Uuid::new_v4(),
                    request_id: Uuid::new_v4()
                },
                &later
            )
            .is_err()
        );
    }
}

#[test]
fn continuation_rejects_denied_stale_conflicting_and_replayed_selection() {
    let f = Fixture::with_count(3);
    let entries = move_all(&f);
    complete_first(&f, &entries);
    let review = reviewed(&f);
    assert_eq!(
        review.continuation_indices().collect::<Vec<_>>(),
        vec![1, 2]
    );
    let reused = inspect(&f).request_key();
    assert!(RestoreRequest::continuation(reused, &review, 1).is_err());
    let req = next_request(&review, 1);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.expected_restore_index = 1;
    backend.fault = Fault::Decline;
    assert!(
        session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .is_err()
    );
    assert!(!continuation_path(&f, 1).exists());
    assert_eq!(backend.audit.active.get(), 0);
    backend.fault = Fault::None;
    assert!(
        session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .is_err()
    );
    let stale = next_request(&review, 1);
    // A prior restored endpoint no longer agrees with the history.
    stdfs::rename(&entries[0].1, &entries[0].2).unwrap();
    let mut session = CleanupSession::new(stale.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, stale.authorization());
    backend.expected_restore_index = 1;
    assert!(
        session
            .prepare_restore(&f.store, &stale, &mut backend, &CancellationToken::new())
            .is_err()
    );
    assert!(!continuation_path(&f, 1).exists());
    assert!(reviewed(&f).continuation_indices().next().is_none());
}

#[test]
fn orphan_gap_corruption_and_aliases_never_fall_back_to_first_attempt() {
    let f = Fixture::with_count(3);
    let entries = move_all(&f);
    let orphan = continuation_path(&f, 2);
    stdfs::write(&orphan, b"orphan").unwrap();
    let request = request(&f);
    let mut session = CleanupSession::new(request.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &request);
    assert!(probe(&f, &mut session, &request, &mut backend).is_err());
    assert!(backend.events().is_empty());
    stdfs::remove_file(&orphan).unwrap();
    complete_first(&f, &entries);
    let review = reviewed(&f);
    let req = next_request(&review, 1);
    stdfs::write(&orphan, b"gap").unwrap();
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    assert!(
        session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .is_err()
    );
    assert!(backend.events().is_empty());
    stdfs::remove_file(&orphan).unwrap();
    let req = next_request(&review, 1);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.expected_restore_index = 1;
    let pending = session
        .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    move_back(&entries[1].1, &entries[1].2);
    pending.finish().unwrap();
    let path = continuation_path(&f, 1);
    let bytes = stdfs::read(&path).unwrap();
    stdfs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
    assert!(DurableRestoreReport::inspect_continuation(&f.store, f.id, 1).is_err());
    stdfs::write(&path, &bytes).unwrap();
    let alias = path.with_extension("alias");
    stdfs::hard_link(&path, &alias).unwrap();
    assert!(DurableRestoreReport::inspect_continuation(&f.store, f.id, 1).is_err());
    stdfs::remove_file(&alias).unwrap();
    stdfs::rename(&path, &orphan).unwrap();
    assert!(DurableRestoreReport::inspect_continuation(&f.store, f.id, 2).is_err());
    stdfs::rename(&orphan, &path).unwrap();
    assert_eq!(
        DurableRestoreReport::inspect_continuation(&f.store, f.id, 1)
            .unwrap()
            .state(),
        RestoreState::Restored
    );
}

#[test]
fn continuation_prefix_tampering_during_confirmation_prevents_creation() {
    let f = Fixture::with_count(3);
    let entries = move_all(&f);
    complete_first(&f, &entries);
    let review = reviewed(&f);
    let req = next_request(&review, 1);
    let prior = side(&f);
    let original = stdfs::read(&prior).unwrap();
    let altered = prior.clone();
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.expected_restore_index = 1;
    backend.after_review = Some(Box::new(move || {
        let mut bytes = stdfs::read(&altered).unwrap();
        bytes[0] ^= 1;
        stdfs::write(&altered, bytes).unwrap();
    }));
    assert!(
        session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .is_err()
    );
    assert!(!continuation_path(&f, 1).exists());
    assert_eq!(backend.audit.active.get(), 0);
    stdfs::write(&prior, original).unwrap();
    assert_eq!(
        reviewed(&f).continuation_indices().collect::<Vec<_>>(),
        vec![1, 2]
    );
}

#[test]
fn live_continuation_rejects_same_length_receipt_mutation_before_intent() {
    let f = Fixture::with_count(3);
    let entries = move_all(&f);
    complete_first(&f, &entries);
    let review = reviewed(&f);
    let req = next_request(&review, 1);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.expected_restore_index = 1;
    let attempt = session
        .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
        .unwrap();
    let path = continuation_path(&f, 1);
    let mut bytes = stdfs::read(&path).unwrap();
    bytes[0] ^= 1;
    stdfs::write(&path, &bytes).unwrap();
    assert!(attempt.begin().is_err());
    assert_eq!(stdfs::read(&path).unwrap(), bytes);
    assert!(DurableRestoreReport::inspect_continuation(&f.store, f.id, 1).is_err());
    assert!(entries[1].2.exists() && !entries[1].1.exists());
}

#[test]
fn continuation_attempt_count_is_bounded_without_retrying_or_discarding_history() {
    let f = Fixture::with_count(18);
    let entries = move_all(&f);
    complete_first(&f, &entries);
    let first = stdfs::read(side(&f)).unwrap();
    for (index, entry) in entries.iter().enumerate().take(17).skip(1) {
        let review = reviewed(&f);
        let req = next_request(&review, index);
        assert_eq!(req.continuation_sequence(), Some(index as u8));
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        backend.expected_restore_index = index;
        let pending = session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .unwrap()
            .begin()
            .unwrap();
        move_back(&entry.1, &entry.2);
        assert_eq!(pending.finish().unwrap(), RestoreOutcome::ObservedRestored);
    }
    let review = reviewed(&f);
    assert_eq!(review.continuation_history().len(), 16);
    assert_eq!(
        review.observed_quarantine_indices().collect::<Vec<_>>(),
        vec![17]
    );
    assert!(review.continuation_indices().next().is_none());
    assert!(
        RestoreRequest::continuation(
            RequestKey {
                session_id: Uuid::new_v4(),
                request_id: Uuid::new_v4()
            },
            &review,
            17
        )
        .is_err()
    );
    assert!(!continuation_path(&f, 17).exists());
    assert_eq!(stdfs::read(side(&f)).unwrap(), first);
    assert!(entries[17].2.exists() && !entries[17].1.exists());
}

#[test]
fn live_continuation_does_not_append_to_a_mutated_inflight_receipt() {
    let f = Fixture::with_count(3);
    let entries = move_all(&f);
    complete_first(&f, &entries);
    let review = reviewed(&f);
    let req = next_request(&review, 1);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.expected_restore_index = 1;
    let pending = session
        .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    let path = continuation_path(&f, 1);
    let mut bytes = stdfs::read(&path).unwrap();
    bytes[0] ^= 1;
    stdfs::write(&path, &bytes).unwrap();
    assert!(pending.finish().is_err());
    assert_eq!(stdfs::read(&path).unwrap(), bytes);
    assert!(DurableRestoreReport::inspect_continuation(&f.store, f.id, 1).is_err());
    assert!(entries[1].2.exists() && !entries[1].1.exists());
    assert!(entries[2].2.exists() && !entries[2].1.exists());
}

#[test]
fn abrupt_continuation_process_exit_preserves_uncertain_history() {
    for after_move in [false, true] {
        let temp = tempfile::tempdir().unwrap();
        let parent = temp.path().canonicalize().unwrap();
        let output = parent.join("continuation-child.json");
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "filesystem::plan::journal::tests::recovery_tests::restore_tests::continuation_interruption_child", "--nocapture"])
            .env("VOLSIFT_TEST_CONTINUATION_PARENT", &parent)
            .env("VOLSIFT_TEST_CONTINUATION_HANDOFF", &output)
            .env("VOLSIFT_TEST_CONTINUATION_AFTER_MOVE", if after_move { "1" } else { "0" })
            .spawn().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                let _ = child.wait();
                panic!("continuation interruption child timeout");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(status.code(), Some(75));
        let handoff: serde_json::Value =
            serde_json::from_slice(&stdfs::read(&output).unwrap()).unwrap();
        let store = PathBuf::from(handoff["store"].as_str().unwrap());
        let id: Uuid = handoff["id"].as_str().unwrap().parse().unwrap();
        let root = store.parent().unwrap();
        assert_eq!(root.parent(), Some(parent.as_path()));
        assert_eq!(store.file_name().unwrap(), "journal");
        assert_eq!(
            DurableRestoreReport::inspect_existing(&store, id)
                .unwrap()
                .state(),
            RestoreState::Restored
        );
        let report = DurableRestoreReport::inspect_continuation(&store, id, 1).unwrap();
        assert_eq!(report.state(), RestoreState::Uncertain);
        let (source, destination) = report.paths();
        assert!(
            source.starts_with(root.join("source"))
                && destination.starts_with(root.join("quarantine"))
        );
        assert_eq!(source.exists(), after_move);
        assert_eq!(destination.exists(), !after_move);
        assert!(!store.join(format!("{id}.restore-next-v2-02")).exists());
        eprintln!(
            "P4_B1_CONTINUATION_INTERRUPTION after_fixture_move={after_move} status=uncertain"
        );
    }
}

#[test]
#[ignore = "internal continuation interruption helper; executed by parent test"]
fn continuation_interruption_child() {
    let parent = PathBuf::from(
        std::env::var_os("VOLSIFT_TEST_CONTINUATION_PARENT").expect("parent fixture"),
    );
    let output = PathBuf::from(
        std::env::var_os("VOLSIFT_TEST_CONTINUATION_HANDOFF").expect("parent handoff"),
    );
    let f = Fixture::from_temp_count(tempfile::tempdir_in(parent).unwrap(), 3);
    let entries = move_all(&f);
    complete_first(&f, &entries);
    let review = reviewed(&f);
    let req = next_request(&review, 1);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.expected_restore_index = 1;
    let _pending = session
        .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    if std::env::var("VOLSIFT_TEST_CONTINUATION_AFTER_MOVE").as_deref() == Ok("1") {
        move_back(&entries[1].1, &entries[1].2);
    }
    stdfs::write(
        &output,
        serde_json::to_vec(&serde_json::json!({"store": f.store, "id": f.id})).unwrap(),
    )
    .unwrap();
    std::process::exit(75);
}

#[test]
fn orphaned_reconciliation_receipt_blocks_fresh_and_stale_restore_requests() {
    let f = Fixture::new();
    let (source, quarantine) = attempted_fixture(&f, true);
    let initial_review = reviewed(&f);
    let first = restore_request(&initial_review);
    let stale = restore_request(&initial_review);
    let mut session = CleanupSession::new(first.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, first.authorization());
    let pending = session
        .prepare_restore(&f.store, &first, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    drop(pending);
    let prior = reviewed(&f);
    let reconcile_request = new_reconciliation(&prior);
    let mut session =
        CleanupSession::new(reconcile_request.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, reconcile_request.authorization());
    reconcile(&f, &mut session, &reconcile_request, &mut backend).unwrap();
    let receipt_bytes = stdfs::read(reconciliation_path(&f)).unwrap();
    let historical_bytes = stdfs::read(f.path()).unwrap();

    // Simulate unexpected loss of the original restore log inside the
    // synthetic private store. Its independently durable receipt survives.
    stdfs::remove_file(side(&f)).unwrap();
    let req = request(&f);
    let mut session = CleanupSession::new(req.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &req);
    assert!(probe(&f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());

    let mut session = CleanupSession::new(stale.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, stale.authorization());
    assert!(
        session
            .prepare_restore(&f.store, &stale, &mut backend, &CancellationToken::new())
            .is_err()
    );
    assert!(backend.events().is_empty());
    assert!(!side(&f).exists());
    assert_eq!(stdfs::read(reconciliation_path(&f)).unwrap(), receipt_bytes);
    assert_eq!(stdfs::read(f.path()).unwrap(), historical_bytes);
    assert!(quarantine.exists() && !source.exists());
}

#[test]
fn reconciliation_name_appearing_during_first_restore_confirmation_blocks_creation() {
    let f = Fixture::new();
    let (source, quarantine) = attempted_fixture(&f, true);
    let review = reviewed(&f);
    let req = restore_request(&review);
    let path = reconciliation_path(&f);
    let inserted = path.clone();
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.after_review = Some(Box::new(move || {
        stdfs::write(inserted, b"unexpected existing observation").unwrap();
    }));
    assert!(
        session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .is_err()
    );
    assert_eq!(backend.audit.active.get(), 0);
    assert!(!side(&f).exists());
    assert_eq!(
        stdfs::read(path).unwrap(),
        b"unexpected existing observation"
    );
    assert!(quarantine.exists() && !source.exists());
}

#[test]
fn incompatible_reconciliation_receipt_blocks_successful_prefix_review() {
    let f = Fixture::with_count(3);
    let entries = move_all(&f);
    complete_first(&f, &entries);
    let first = stdfs::read(side(&f)).unwrap();
    let path = reconciliation_path(&f);
    stdfs::write(&path, b"unexpected receipt beside successful history").unwrap();
    let req = request(&f);
    let mut session = CleanupSession::new(req.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &req);
    assert!(probe(&f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());
    assert_eq!(stdfs::read(side(&f)).unwrap(), first);
    assert_eq!(
        stdfs::read(path).unwrap(),
        b"unexpected receipt beside successful history"
    );
    assert!(entries[1].2.exists() && !entries[1].1.exists());
}

// Every mutation in these fixtures is confined to Fixture's private test
// directories. V2 reconciliation itself never performs a restore.
fn v2_uncertain_fixture(f: &Fixture, location: u8) -> (RecoveryReview, PathBuf, PathBuf) {
    let entries = move_all(f);
    complete_first(f, &entries);
    for (index, entry) in entries.iter().enumerate().take(3).skip(1) {
        let prior = reviewed(f);
        let req = next_request(&prior, index);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(f, req.authorization());
        backend.expected_restore_index = index;
        let pending = session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .unwrap()
            .begin()
            .unwrap();
        if index == 1 {
            move_back(&entry.1, &entry.2);
            assert_eq!(pending.finish().unwrap(), RestoreOutcome::ObservedRestored);
        } else {
            if location != 0 {
                move_back(&entry.1, &entry.2);
            }
            drop(pending);
            if location == 2 {
                stdfs::remove_dir(entry.2.parent().unwrap()).unwrap();
            }
        }
    }
    let review = reviewed(f);
    assert_eq!(review.continuation_history().len(), 2);
    assert_eq!(
        review.continuation_history()[0].state(),
        RestoreState::Restored
    );
    assert_eq!(
        review.continuation_history()[1].state(),
        RestoreState::Uncertain
    );
    (review, entries[2].1.clone(), entries[2].2.clone())
}

fn new_v2_reconciliation(prior: &RecoveryReview) -> ReconciliationRequest {
    ReconciliationRequest::continuation(
        RequestKey {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        },
        prior,
        2,
    )
    .unwrap()
}

fn v2_observation_path(f: &Fixture, sequence: u8) -> PathBuf {
    f.store
        .join(format!("{}.reconcile-next-v2-{sequence:02}", f.id))
}

fn v2_receipt(f: &Fixture, prior: &RecoveryReview) -> DurableReconciliationReceipt {
    let req = new_v2_reconciliation(prior);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(f, req.authorization());
    reconcile(f, &mut session, &req, &mut backend).unwrap()
}

#[test]
fn v2_observation_is_independent_bounded_immutable_and_never_allows_next_attempt() {
    use crate::filesystem::RecoveryCoordination;
    for location in 0..3 {
        let f = Fixture::with_count(4);
        let (prior, source, quarantine) = v2_uncertain_fixture(&f, location);
        let immutable_paths = [
            f.path(),
            side(&f),
            continuation_path(&f, 1),
            continuation_path(&f, 2),
        ];
        let original: Vec<_> = immutable_paths
            .iter()
            .map(|p| stdfs::read(p).unwrap())
            .collect();
        let req = new_v2_reconciliation(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        let receipt = reconcile(&f, &mut session, &req, &mut backend).unwrap();
        let expected = match location {
            0 => UncertainRestoreObservation::InQuarantine,
            1 => UncertainRestoreObservation::AtSource,
            _ => UncertainRestoreObservation::AtSourceWithMissingQuarantineAncestor,
        };
        assert_eq!(receipt.observation(), expected);
        assert_eq!(receipt.continuation_sequence(), Some(2));
        assert_eq!(req.continuation_sequence(), Some(2));
        assert_eq!(receipt.source_index(), 2);
        assert_eq!(receipt.operation_id(), f.id);
        assert_eq!(receipt.request_key(), req.authorization().key());
        assert_eq!(receipt.journal_sha256(), digest(&original[0]));
        assert_eq!(receipt.restore_sha256(), digest(&original[3]));
        assert!(backend.events().contains(&Action::ReconciliationReview));
        assert!(!backend.events().contains(&Action::Review));
        assert_eq!(
            backend.released(),
            vec![ScopeRole::Destination, ScopeRole::Source]
        );
        let path = v2_observation_path(&f, 2);
        let bytes = stdfs::read(&path).unwrap();
        assert!(bytes.len() <= 2048);
        assert_eq!(
            DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).unwrap(),
            receipt
        );
        assert!(DurableReconciliationReceipt::inspect_existing(&f.store, f.id).is_err());
        for seq in [0, 1, 3, 17, 255] {
            assert!(
                DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, seq).is_err()
            );
        }
        assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
        let repeated = new_v2_reconciliation(&prior);
        let mut session = CleanupSession::new(repeated.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, repeated.authorization());
        assert!(reconcile(&f, &mut session, &repeated, &mut backend).is_err());
        assert!(backend.events().is_empty());
        let reopened = reviewed(&f);
        assert_eq!(
            reopened.coordination(),
            RecoveryCoordination::NeedsReconciliation
        );
        assert_eq!(
            reopened.continuation_history()[1].state(),
            RestoreState::Uncertain
        );
        assert!(reopened.continuation_indices().next().is_none());
        assert!(
            RestoreRequest::continuation(
                RequestKey {
                    session_id: Uuid::new_v4(),
                    request_id: Uuid::new_v4()
                },
                &reopened,
                3
            )
            .is_err()
        );
        assert_eq!(stdfs::read(path).unwrap(), bytes);
        for (p, b) in immutable_paths.iter().zip(&original) {
            assert_eq!(stdfs::read(p).unwrap(), *b);
        }
        assert!(!reconciliation_path(&f).exists());
        assert!(!continuation_path(&f, 3).exists());
        assert_eq!(source.exists(), location != 0);
        assert_eq!(quarantine.exists(), location == 0);
    }
}

#[test]
fn v2_observation_rejects_wrong_sequence_and_all_prior_restore_request_ids() {
    let f = Fixture::with_count(4);
    let (prior, _, _) = v2_uncertain_fixture(&f, 0);
    let key = RequestKey {
        session_id: Uuid::new_v4(),
        request_id: Uuid::new_v4(),
    };
    for sequence in [0, 1, 3, 17, 255] {
        assert!(ReconciliationRequest::continuation(key, &prior, sequence).is_err());
    }
    assert!(ReconciliationRequest::new(key, &prior).is_err());
    let first = inspect(&f).request_key().request_id;
    let previous = DurableRestoreReport::inspect_continuation(&f.store, f.id, 1)
        .unwrap()
        .request_key()
        .request_id;
    let terminal = DurableRestoreReport::inspect_continuation(&f.store, f.id, 2)
        .unwrap()
        .request_key()
        .request_id;
    for request_id in [first, previous, terminal] {
        let reused = RequestKey {
            session_id: Uuid::new_v4(),
            request_id,
        };
        let req = ReconciliationRequest::continuation(reused, &prior, 2).unwrap();
        let mut session = CleanupSession::new(reused.session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
        assert!(backend.events().is_empty());
    }
    assert!(!v2_observation_path(&f, 2).exists());
}

#[test]
fn v2_observation_denial_context_loss_and_endpoint_changes_create_no_receipt() {
    for fault in [
        Fault::Decline,
        Fault::Cancel,
        Fault::ContextChanged,
        Fault::Disconnect,
        Fault::DestinationDenied,
    ] {
        let f = Fixture::with_count(4);
        let (prior, _, _) = v2_uncertain_fixture(&f, 0);
        let req = new_v2_reconciliation(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        backend.fault = fault;
        assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
        assert_eq!(backend.audit.active.get(), 0);
        assert!(!v2_observation_path(&f, 2).exists());
        assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
    }
    for during in [false, true] {
        let f = Fixture::with_count(4);
        let (prior, source, quarantine) = v2_uncertain_fixture(&f, 0);
        let req = new_v2_reconciliation(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        if during {
            backend.after_review = Some(Box::new(move || move_back(&source, &quarantine)));
        } else {
            move_back(&source, &quarantine);
        }
        assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
        assert_eq!(backend.audit.active.get(), 0);
        assert!(!v2_observation_path(&f, 2).exists());
    }
}

#[test]
fn v2_observation_requires_the_exact_complete_restore_prefix() {
    let f = Fixture::with_count(4);
    let (prior, _, _) = v2_uncertain_fixture(&f, 0);
    let req = new_v2_reconciliation(&prior);
    let previous = continuation_path(&f, 1);
    let bytes = stdfs::read(&previous).unwrap();
    let changed = previous.clone();
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.after_review = Some(Box::new(move || {
        let mut bad = stdfs::read(&changed).unwrap();
        bad[0] ^= 1;
        stdfs::write(changed, bad).unwrap();
    }));
    assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
    assert_eq!(backend.audit.active.get(), 0);
    assert!(!v2_observation_path(&f, 2).exists());
    stdfs::write(&previous, &bytes).unwrap();
    let receipt = v2_receipt(&f, &prior);
    let terminal = continuation_path(&f, 2);
    let terminal_bytes = stdfs::read(&terminal).unwrap();
    stdfs::write(&previous, &bytes[..bytes.len() - 1]).unwrap();
    assert!(DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).is_err());
    assert_eq!(stdfs::read(terminal).unwrap(), terminal_bytes);
    stdfs::write(&previous, bytes).unwrap();
    assert_eq!(
        DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).unwrap(),
        receipt
    );
}

#[test]
fn v2_observation_receipt_rejects_corruption_valid_checksum_wrong_binding_and_aliases() {
    use std::os::unix::fs::symlink;
    let f = Fixture::with_count(4);
    let (prior, _, _) = v2_uncertain_fixture(&f, 0);
    let path = v2_observation_path(&f, 2);
    let req = new_v2_reconciliation(&prior);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    symlink(continuation_path(&f, 2), &path).unwrap();
    assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());
    assert!(DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).is_err());
    stdfs::remove_file(&path).unwrap();
    let receipt = v2_receipt(&f, &prior);
    let bytes = stdfs::read(&path).unwrap();
    let payload = std::str::from_utf8(&bytes[65..bytes.len() - 1]).unwrap();
    for altered in [
        payload.replace("\"continuation_sequence\":2", "\"continuation_sequence\":1"),
        payload.replace("\"version\":2", "\"version\":1"),
        payload.replace("\"source_index\":2", "\"source_index\":1"),
        payload.replace(receipt.restore_sha256(), &"0".repeat(64)),
        payload.replace(
            &format!("\"request_id\":\"{}\"", receipt.request_key().request_id),
            &format!(
                "\"request_id\":\"{}\"",
                inspect(&f).request_key().request_id
            ),
        ),
    ] {
        assert_ne!(altered, payload);
        let frame = format!("{} {}\n", digest(altered.as_bytes()), altered);
        stdfs::write(&path, frame.as_bytes()).unwrap();
        assert!(DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).is_err());
    }
    stdfs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
    assert!(DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).is_err());
    stdfs::write(&path, vec![0; 2049]).unwrap();
    assert!(DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).is_err());
    stdfs::write(&path, &bytes).unwrap();
    let alias = path.with_extension("alias");
    stdfs::hard_link(&path, &alias).unwrap();
    assert!(DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).is_err());
    stdfs::remove_file(alias).unwrap();
    assert_eq!(
        DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).unwrap(),
        receipt
    );
}

#[test]
fn orphaned_v2_observation_blocks_stale_restore_and_incompatible_slot_admission() {
    let f = Fixture::with_count(4);
    let (prior, _, _) = v2_uncertain_fixture(&f, 0);
    v2_receipt(&f, &prior);
    let path = v2_observation_path(&f, 2);
    let receipt_bytes = stdfs::read(&path).unwrap();
    // Simulate unexpected loss of the uncertain terminal restore journal,
    // while preserving the independent observation in the fixture.
    stdfs::remove_file(continuation_path(&f, 2)).unwrap();
    let req = request(&f);
    let mut session = CleanupSession::new(req.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &req);
    assert!(probe(&f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());
    assert!(DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).is_err());
    assert_eq!(stdfs::read(&path).unwrap(), receipt_bytes);
    assert!(!continuation_path(&f, 2).exists());

    let f = Fixture::with_count(4);
    let entries = move_all(&f);
    complete_first(&f, &entries);
    let review = reviewed(&f);
    let stale = next_request(&review, 1);
    let orphan = v2_observation_path(&f, 1);
    stdfs::write(&orphan, b"orphaned observation").unwrap();
    let mut session = CleanupSession::new(stale.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, stale.authorization());
    assert!(
        session
            .prepare_restore(&f.store, &stale, &mut backend, &CancellationToken::new())
            .is_err()
    );
    assert!(backend.events().is_empty());
    assert!(!continuation_path(&f, 1).exists());
    assert_eq!(stdfs::read(orphan).unwrap(), b"orphaned observation");
}

#[test]
fn v2_observation_appearing_during_confirmation_or_restore_blocks_without_overwrite() {
    let f = Fixture::with_count(4);
    let (prior, _, _) = v2_uncertain_fixture(&f, 0);
    let req = new_v2_reconciliation(&prior);
    let path = v2_observation_path(&f, 2);
    let inserted = path.clone();
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.after_review = Some(Box::new(move || {
        stdfs::write(inserted, b"unexpected existing receipt").unwrap()
    }));
    assert!(reconcile(&f, &mut session, &req, &mut backend).is_err());
    assert_eq!(backend.audit.active.get(), 0);
    assert_eq!(stdfs::read(&path).unwrap(), b"unexpected existing receipt");
    assert!(DurableReconciliationReceipt::inspect_continuation(&f.store, f.id, 2).is_err());
    stdfs::remove_file(&path).unwrap();
    stdfs::write(v2_observation_path(&f, 1), b"wrong preceding slot").unwrap();
    let req = request(&f);
    let mut session = CleanupSession::new(req.key().session_id).unwrap();
    let mut backend = Backend::new(&f, &req);
    assert!(probe(&f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());

    let f = Fixture::with_count(4);
    let entries = move_all(&f);
    complete_first(&f, &entries);
    let prior = reviewed(&f);
    let req = next_request(&prior, 1);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.expected_restore_index = 1;
    let path = v2_observation_path(&f, 1);
    let inserted = path.clone();
    backend.after_review = Some(Box::new(move || {
        stdfs::write(inserted, b"unexpected observation").unwrap()
    }));
    assert!(
        session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .is_err()
    );
    assert_eq!(backend.audit.active.get(), 0);
    assert!(!continuation_path(&f, 1).exists());
    assert_eq!(stdfs::read(path).unwrap(), b"unexpected observation");
    assert!(entries[1].2.exists() && !entries[1].1.exists());
}

#[test]
fn full_global_reservation_preserves_admitted_v1_v2_and_observation_capacity() {
    let f = Fixture::with_count(4);
    let entries = move_all(&f);
    // Fill all remaining operation reservations with incomplete fixture logs.
    fill_store_to_slots(&f, reservation_slots());
    let reserved = store_inventory(&f).unwrap().reserved_bytes();
    complete_first(&f, &entries);
    let prior = reviewed(&f);
    let next = next_request(&prior, 1);
    let mut session = CleanupSession::new(next.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, next.authorization());
    backend.expected_restore_index = 1;
    let pending = session
        .prepare_restore(&f.store, &next, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    move_back(&entries[1].1, &entries[1].2);
    pending.finish().unwrap();
    let prior = reviewed(&f);
    let next = next_request(&prior, 2);
    let mut session = CleanupSession::new(next.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, next.authorization());
    backend.expected_restore_index = 2;
    let pending = session
        .prepare_restore(&f.store, &next, &mut backend, &CancellationToken::new())
        .unwrap()
        .begin()
        .unwrap();
    drop(pending);
    let prior = reviewed(&f);
    let receipt = v2_receipt(&f, &prior);
    assert_eq!(receipt.continuation_sequence(), Some(2));
    let after = store_inventory(&f).unwrap();
    assert_eq!(after.operation_count(), reservation_slots());
    assert_eq!(after.reserved_bytes(), reserved);
    assert!(after.within_quota() && after.namespace_consistent());
    assert!(matches!(
        create_file_sink(
            private_store(&f.store).unwrap(),
            filename(Uuid::new_v4()),
            &CancellationToken::new()
        ),
        Err(JournalError::Budget)
    ));
    assert!(reviewed(&f).continuation_indices().next().is_none());
    assert!(entries[2].2.exists() && !entries[2].1.exists());
}

use crate::filesystem::{DurableRetentionSeal, RetentionAccessBackend, RetentionRequest};

impl RetentionAccessBackend for Backend {
    fn confirm_retention(
        &mut self,
        request: &RetentionRequest,
        current: &RecoveryReview,
    ) -> Result<FinalDecision, CleanupAccessError> {
        assert_eq!(self.audit.active.get(), 2);
        assert_eq!(current.request(), request.authorization());
        assert_eq!(current.entries(), request.prior().entries());
        assert!(matches!(
            DurableCleanupJournal::inspect_existing(&self.store, self.request.operation_id()),
            Err(JournalError::Unavailable)
        ));
        self.audit.events.borrow_mut().push(Action::RetentionReview);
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
            Fault::Panic => panic!("injected retention confirmation panic"),
            _ => Ok(FinalDecision::Approve),
        }
    }
}

fn seal_path(f: &Fixture) -> PathBuf {
    f.store.join(format!("{}.retain-v1", f.id))
}

fn retention_request(prior: &RecoveryReview) -> RetentionRequest {
    RetentionRequest::new(
        RequestKey {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        },
        prior,
    )
    .unwrap()
}

fn seal(
    f: &Fixture,
    session: &mut CleanupSession,
    request: &RetentionRequest,
    backend: &mut Backend,
) -> Result<DurableRetentionSeal, RecoveryError> {
    let cancel = backend.cancel.clone();
    session.seal_retention(&f.store, request, backend, &cancel)
}

fn stopped_without_move(f: &Fixture) {
    let mut writer = f.create().unwrap();
    writer.stop().unwrap();
    drop(writer);
}

fn restore_every_candidate(f: &Fixture) {
    let entries = move_all(f);
    complete_first(f, &entries);
    for (index, entry) in entries.iter().enumerate().skip(1) {
        let prior = reviewed(f);
        let req = next_request(&prior, index);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(f, req.authorization());
        backend.expected_restore_index = index;
        let pending = session
            .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
            .unwrap()
            .begin()
            .unwrap();
        move_back(&entry.1, &entry.2);
        assert_eq!(pending.finish().unwrap(), RestoreOutcome::ObservedRestored);
    }
}

fn verify_blocked_review(f: &Fixture) {
    let req = RecoveryRequest::new(
        RequestKey {
            session_id: Uuid::new_v4(),
            request_id: Uuid::new_v4(),
        },
        &open_file_sink(private_store(&f.store).unwrap(), filename(f.id))
            .unwrap()
            .read_retained_report(f.id)
            .unwrap(),
    )
    .unwrap();
    let mut session = CleanupSession::new(req.key().session_id).unwrap();
    let mut backend = Backend::new(f, &req);
    assert!(probe(f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());
}

#[test]
fn retention_seals_terminal_no_move_and_restored_history_without_releasing_quota() {
    for restored in [false, true] {
        let f = Fixture::with_count(3);
        if restored {
            restore_every_candidate(&f);
        } else {
            stopped_without_move(&f);
        }
        let before = store_inventory(&f).unwrap();
        let mut paths = vec![f.path()];
        if restored {
            paths.extend([side(&f), continuation_path(&f, 1), continuation_path(&f, 2)]);
        }
        let original: Vec<_> = paths.iter().map(|p| stdfs::read(p).unwrap()).collect();
        let prior = reviewed(&f);
        let req = retention_request(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        let result = seal(&f, &mut session, &req, &mut backend).unwrap();
        assert_eq!(result.operation_id(), f.id);
        assert_eq!(result.item_count(), 3);
        assert_eq!(result.move_sha256(), digest(&original[0]));
        assert_eq!(result.request_key(), req.authorization().key());
        assert_eq!(
            result
                .restore_digests()
                .map(|(i, sha)| (i, sha.to_owned()))
                .collect::<Vec<_>>(),
            original
                .iter()
                .skip(1)
                .enumerate()
                .map(|(i, b)| (i, digest(b)))
                .collect::<Vec<_>>()
        );
        assert!(backend.events().contains(&Action::RetentionReview));
        assert!(!backend.events().contains(&Action::Review));
        assert_eq!(
            backend.released(),
            vec![ScopeRole::Destination, ScopeRole::Source]
        );
        let bytes = stdfs::read(seal_path(&f)).unwrap();
        assert!(bytes.len() <= MAX_RETENTION_BYTES);
        assert_eq!(
            DurableRetentionSeal::inspect_existing(&f.store, f.id).unwrap(),
            result
        );
        assert!(seal(&f, &mut session, &req, &mut backend).is_err());
        let again = retention_request(&prior);
        let mut session = CleanupSession::new(again.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, again.authorization());
        assert!(seal(&f, &mut session, &again, &mut backend).is_err());
        assert!(backend.events().is_empty());
        verify_blocked_review(&f);
        assert!(f.read().is_err());
        assert!(f.create().is_err());
        assert!(DurableRestoreReport::inspect_existing(&f.store, f.id).is_err());
        for (path, bytes) in paths.iter().zip(&original) {
            assert_eq!(stdfs::read(path).unwrap(), *bytes);
        }
        assert_eq!(stdfs::read(seal_path(&f)).unwrap(), bytes);
        let after = store_inventory(&f).unwrap();
        assert_eq!(after.operation_count(), before.operation_count());
        assert_eq!(after.reserved_bytes(), before.reserved_bytes());
        assert_eq!(after.entries().len(), before.entries().len() + 1);
        assert!(after.namespace_consistent() && after.within_quota());
        assert!(
            after
                .entries()
                .iter()
                .any(|entry| entry.kind() == JournalStoreReceiptKind::RetentionSeal)
        );
        assert!(matches!(
            create_file_sink(
                private_store(&f.store).unwrap(),
                format!("{}.restore-next-v2-03", f.id),
                &CancellationToken::new()
            ),
            Err(JournalError::Unavailable)
        ));
    }
}

#[test]
fn retention_rejects_interrupted_unresolved_and_unrestored_operations() {
    let f = Fixture::new();
    drop(f.create().unwrap());
    let prior = reviewed(&f);
    let req = retention_request(&prior);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    assert!(seal(&f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());
    assert!(!seal_path(&f).exists());

    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    writer.begin_move(0).unwrap();
    drop(writer);
    let prior = reviewed(&f);
    let key = RequestKey {
        session_id: Uuid::new_v4(),
        request_id: Uuid::new_v4(),
    };
    assert!(RetentionRequest::new(key, &prior).is_err());
    assert!(!seal_path(&f).exists());

    let f = Fixture::new();
    let _ = move_all(&f);
    let prior = reviewed(&f);
    assert!(RetentionRequest::new(key, &prior).is_err());
    assert!(!seal_path(&f).exists());

    let f = Fixture::with_count(4);
    let (prior, _, _) = v2_uncertain_fixture(&f, 1);
    assert!(RetentionRequest::new(key, &prior).is_err());
    v2_receipt(&f, &prior);
    assert!(RetentionRequest::new(key, &reviewed(&f)).is_err());
    assert!(!seal_path(&f).exists());
}

#[test]
fn retention_requires_distinct_consent_and_unchanged_endpoints() {
    for fault in [
        Fault::Decline,
        Fault::Cancel,
        Fault::ContextChanged,
        Fault::Disconnect,
        Fault::DestinationDenied,
    ] {
        let f = Fixture::new();
        stopped_without_move(&f);
        let prior = reviewed(&f);
        let req = retention_request(&prior);
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        backend.fault = fault;
        assert!(seal(&f, &mut session, &req, &mut backend).is_err());
        assert_eq!(backend.audit.active.get(), 0);
        assert!(!seal_path(&f).exists());
        assert!(seal(&f, &mut session, &req, &mut backend).is_err());
    }
    let f = Fixture::new();
    stopped_without_move(&f);
    let prior = reviewed(&f);
    let req = retention_request(&prior);
    let changed = f.source.join("a/target");
    let replacement = f.source.join("a/replaced");
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.after_review = Some(Box::new(move || {
        stdfs::rename(&changed, &replacement).unwrap();
        stdfs::create_dir(&changed).unwrap();
    }));
    assert!(seal(&f, &mut session, &req, &mut backend).is_err());
    assert_eq!(backend.audit.active.get(), 0);
    assert!(!seal_path(&f).exists());
}

#[test]
fn retention_rejects_reused_historical_ids_and_stale_history() {
    let f = Fixture::with_count(3);
    restore_every_candidate(&f);
    let prior = reviewed(&f);
    let key = RequestKey {
        session_id: Uuid::new_v4(),
        request_id: f.request.key().request_id,
    };
    let req = RetentionRequest::new(key, &prior).unwrap();
    let mut session = CleanupSession::new(key.session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    assert!(seal(&f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());
    let key = inspect(&f).request_key();
    let req = RetentionRequest::new(key, &prior).unwrap();
    let mut session = CleanupSession::new(key.session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    assert!(seal(&f, &mut session, &req, &mut backend).is_err());
    assert!(backend.events().is_empty());
    let req = retention_request(&prior);
    let path = continuation_path(&f, 2);
    let bytes = stdfs::read(&path).unwrap();
    let modified = path.clone();
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.after_review = Some(Box::new(move || {
        stdfs::write(modified, &bytes[..bytes.len() - 1]).unwrap()
    }));
    assert!(seal(&f, &mut session, &req, &mut backend).is_err());
    assert!(!seal_path(&f).exists());
    assert_eq!(backend.audit.active.get(), 0);
}

#[test]
fn seal_detects_missing_tail_replaced_contents_and_orphaned_history() {
    let f = Fixture::with_count(3);
    restore_every_candidate(&f);
    let prior = reviewed(&f);
    let req = retention_request(&prior);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let result = seal(&f, &mut session, &req, &mut backend).unwrap();
    let seal_bytes = stdfs::read(seal_path(&f)).unwrap();
    let tail = continuation_path(&f, 2);
    let tail_bytes = stdfs::read(&tail).unwrap();
    stdfs::remove_file(&tail).unwrap();
    assert!(DurableRetentionSeal::inspect_existing(&f.store, f.id).is_err());
    verify_blocked_review(&f);
    assert!(matches!(
        create_file_sink(
            private_store(&f.store).unwrap(),
            tail.file_name().unwrap().to_str().unwrap().to_owned(),
            &CancellationToken::new()
        ),
        Err(JournalError::Unavailable)
    ));
    make_private_file(&tail, &tail_bytes);
    assert_eq!(
        DurableRetentionSeal::inspect_existing(&f.store, f.id).unwrap(),
        result
    );
    let mut altered = tail_bytes.clone();
    altered[0] ^= 1;
    stdfs::write(&tail, altered).unwrap();
    assert!(DurableRetentionSeal::inspect_existing(&f.store, f.id).is_err());
    stdfs::write(&tail, tail_bytes).unwrap();
    let move_bytes = stdfs::read(f.path()).unwrap();
    // Leave a valid move manifest prefix, not just corrupt JSON.
    let end = move_bytes.iter().position(|b| *b == b'\n').unwrap() + 1;
    stdfs::write(f.path(), &move_bytes[..end]).unwrap();
    assert!(DurableRetentionSeal::inspect_existing(&f.store, f.id).is_err());
    assert!(f.read().is_err());
    // Total loss of history except for its seal must not permit ID reuse.
    for path in [
        f.path(),
        side(&f),
        continuation_path(&f, 1),
        continuation_path(&f, 2),
    ] {
        stdfs::remove_file(path).unwrap();
    }
    let report = store_inventory(&f).unwrap();
    assert_eq!(report.operation_count(), 1);
    assert!(!report.namespace_consistent());
    assert_eq!(
        report.reserved_bytes(),
        JournalStoreInventory::OPERATION_RESERVATION_BYTES
    );
    assert!(f.create().is_err());
    assert!(!f.path().exists());
    assert_eq!(stdfs::read(seal_path(&f)).unwrap(), seal_bytes);
}

#[test]
fn corrupt_or_aliased_seals_are_barriers_not_reclamation_permits() {
    let f = Fixture::new();
    stopped_without_move(&f);
    let req = retention_request(&reviewed(&f));
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let result = seal(&f, &mut session, &req, &mut backend).unwrap();
    let path = seal_path(&f);
    let bytes = stdfs::read(&path).unwrap();
    let payload = std::str::from_utf8(&bytes[65..bytes.len() - 1]).unwrap();
    for changed in [
        payload.replace("\"version\":1", "\"version\":2"),
        payload.replace(result.move_sha256(), &"0".repeat(64)),
        payload.replace("\"item_count\":2", "\"item_count\":1"),
        payload.replace(
            &format!("\"request_id\":\"{}\"", result.request_key().request_id),
            &format!("\"request_id\":\"{}\"", f.request.key().request_id),
        ),
    ] {
        assert_ne!(changed, payload);
        stdfs::write(
            &path,
            format!("{} {}\n", digest(changed.as_bytes()), changed),
        )
        .unwrap();
        assert!(DurableRetentionSeal::inspect_existing(&f.store, f.id).is_err());
        assert!(f.read().is_err());
    }
    for changed in [
        vec![],
        bytes[..bytes.len() - 1].to_vec(),
        vec![0; MAX_RETENTION_BYTES + 1],
    ] {
        stdfs::write(&path, changed).unwrap();
        assert!(DurableRetentionSeal::inspect_existing(&f.store, f.id).is_err());
        assert!(f.read().is_err());
    }
    stdfs::write(&path, &bytes).unwrap();
    let alias = path.with_extension("alias");
    stdfs::hard_link(&path, &alias).unwrap();
    assert!(DurableRetentionSeal::inspect_existing(&f.store, f.id).is_err());
    stdfs::remove_file(&alias).unwrap();
    stdfs::rename(&path, &alias).unwrap();
    symlink(&alias, &path).unwrap();
    assert!(DurableRetentionSeal::inspect_existing(&f.store, f.id).is_err());
    assert!(f.read().is_err());
    stdfs::remove_file(&path).unwrap();
    stdfs::rename(alias, &path).unwrap();
    assert_eq!(
        DurableRetentionSeal::inspect_existing(&f.store, f.id).unwrap(),
        result
    );
}

#[test]
fn unexpected_seal_during_confirmation_or_live_move_never_overwrites_history() {
    let f = Fixture::new();
    stopped_without_move(&f);
    let req = retention_request(&reviewed(&f));
    let path = seal_path(&f);
    let inserted = path.clone();
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    backend.after_review = Some(Box::new(move || {
        make_private_file(&inserted, b"unexpected")
    }));
    assert!(seal(&f, &mut session, &req, &mut backend).is_err());
    assert_eq!(backend.audit.active.get(), 0);
    assert_eq!(stdfs::read(&path).unwrap(), b"unexpected");
    assert!(DurableRetentionSeal::inspect_existing(&f.store, f.id).is_err());

    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    let original = stdfs::read(f.path()).unwrap();
    make_private_file(&seal_path(&f), b"unexpected seal");
    assert!(writer.begin_move(0).is_err());
    assert_eq!(stdfs::read(f.path()).unwrap(), original);
    assert_eq!(stdfs::read(seal_path(&f)).unwrap(), b"unexpected seal");
}

#[test]
fn full_global_reservation_allows_retention_but_does_not_release_a_slot() {
    let f = Fixture::new();
    stopped_without_move(&f);
    fill_store_to_slots(&f, reservation_slots());
    let before = store_inventory(&f).unwrap();
    let prior = reviewed(&f);
    let req = retention_request(&prior);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    seal(&f, &mut session, &req, &mut backend).unwrap();
    let after = store_inventory(&f).unwrap();
    assert_eq!(after.reserved_bytes(), before.reserved_bytes());
    assert_eq!(after.operation_count(), reservation_slots());
    assert!(after.within_quota() && after.namespace_consistent());
    assert!(matches!(
        create_file_sink(
            private_store(&f.store).unwrap(),
            filename(Uuid::new_v4()),
            &CancellationToken::new()
        ),
        Err(JournalError::Budget)
    ));
}

use crate::filesystem::DurableJournalArchive;

fn archive_directory(f: &Fixture) -> PathBuf {
    f.store.with_file_name("archive")
}

fn archive_path(f: &Fixture, archive: &Path) -> PathBuf {
    archive.join(format!("{}.archive-v1", f.id))
}

fn sealed_fixture(f: &Fixture, restored: bool) -> DurableRetentionSeal {
    if restored {
        restore_every_candidate(f);
    } else {
        stopped_without_move(f);
    }
    let req = retention_request(&reviewed(f));
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(f, req.authorization());
    seal(f, &mut session, &req, &mut backend).unwrap()
}

fn archive_create(
    f: &Fixture,
    archive: &Path,
    seal: &DurableRetentionSeal,
) -> Result<DurableJournalArchive, RecoveryError> {
    let config = ConfiguredJournalStore::open(&f.store, archive, &index_directory(f))?;
    DurableJournalArchive::create(&config, seal, &CancellationToken::new())
}

#[test]
fn archive_contains_exact_complete_history_and_reopens_without_active_store() {
    for restored in [false, true] {
        let f = Fixture::with_count(3);
        let seal = sealed_fixture(&f, restored);
        let archive = archive_directory(&f);
        let mut paths = vec![f.path()];
        if restored {
            paths.extend([side(&f), continuation_path(&f, 1), continuation_path(&f, 2)]);
        }
        paths.push(seal_path(&f));
        let original: Vec<_> = paths.iter().map(|p| stdfs::read(p).unwrap()).collect();
        let inventory = store_inventory(&f).unwrap();
        let bundle = archive_create(&f, &archive, &seal).unwrap();
        let path = archive_path(&f, &archive);
        let bytes = stdfs::read(&path).unwrap();
        assert_eq!(bundle.seal(), &seal);
        assert_eq!(bundle.logical_bytes(), bytes.len() as u64);
        assert_eq!(bundle.sha256(), digest(&bytes));
        assert!(bytes.len() <= DurableJournalArchive::MAX_BUNDLE_BYTES);
        let mut data = &bytes[b"VOLSIFT-ARCHIVE-V1\n".len()..];
        assert_eq!(&data[..16], f.id.as_bytes());
        data = &data[16..];
        assert_eq!(
            u32::from_be_bytes(data[..4].try_into().unwrap()) as usize,
            original.len()
        );
        data = &data[4..];
        for part in &original {
            let len = u32::from_be_bytes(data[..4].try_into().unwrap()) as usize;
            assert_eq!(len, part.len());
            assert_eq!(&data[4..4 + len], part);
            data = &data[4 + len..];
        }
        assert_eq!(data, digest(&bytes[..bytes.len() - 64]).as_bytes());
        assert_eq!(store_inventory(&f).unwrap(), inventory);
        for (p, expected) in paths.iter().zip(&original) {
            assert_eq!(stdfs::read(p).unwrap(), *expected);
        }
        assert!(archive_create(&f, &archive, &seal).is_err());
        assert_eq!(stdfs::read(&path).unwrap(), bytes);
        // Simulate disappearance of the active history, inside the fixture.
        // The archive is independently readable using the saved digest.
        stdfs::rename(&f.store, f.store.with_file_name("retained-offline")).unwrap();
        assert_eq!(
            DurableJournalArchive::inspect_existing(
                &archive,
                f.id,
                bundle.sha256(),
                &CancellationToken::new()
            )
            .unwrap(),
            bundle
        );
    }
}

#[test]
fn archive_rejects_stale_seal_and_missing_history_without_destination_creation() {
    let f = Fixture::with_count(3);
    let seal = sealed_fixture(&f, true);
    let archive = archive_directory(&f);
    let tail = continuation_path(&f, 2);
    let original = stdfs::read(&tail).unwrap();
    stdfs::write(&tail, &original[..original.len() - 1]).unwrap();
    assert!(archive_create(&f, &archive, &seal).is_err());
    assert!(!archive_path(&f, &archive).exists());
    stdfs::write(&tail, original).unwrap();
    let path = seal_path(&f);
    let original = stdfs::read(&path).unwrap();
    stdfs::write(&path, b"").unwrap();
    assert!(archive_create(&f, &archive, &seal).is_err());
    assert!(!archive_path(&f, &archive).exists());
    stdfs::write(&path, original).unwrap();
    let wrong = Fixture::new();
    let wrong_seal = sealed_fixture(&wrong, false);
    assert!(archive_create(&f, &archive, &wrong_seal).is_err());
    assert_eq!(stdfs::read_dir(&archive).unwrap().count(), 0);
    assert!(archive_create(&f, &archive, &seal).is_ok());
}

#[test]
fn archive_target_must_be_disjoint_private_and_not_a_link() {
    let f = Fixture::new();
    let seal = sealed_fixture(&f, false);
    let archive = archive_directory(&f);
    for path in [&f.store, &f.source, &f.quarantine] {
        assert!(archive_create(&f, path, &seal).is_err());
    }
    let nested = f.source.join("private-archive");
    stdfs::DirBuilder::new()
        .mode(0o700)
        .create(&nested)
        .unwrap();
    assert!(archive_create(&f, &nested, &seal).is_err());
    assert_eq!(stdfs::read_dir(&nested).unwrap().count(), 0);
    let alias = archive.with_file_name("archive-alias");
    symlink(&archive, &alias).unwrap();
    assert!(archive_create(&f, &alias, &seal).is_err());
    stdfs::set_permissions(&archive, stdfs::Permissions::from_mode(0o755)).unwrap();
    assert!(archive_create(&f, &archive, &seal).is_err());
    stdfs::set_permissions(&archive, stdfs::Permissions::from_mode(0o700)).unwrap();
    assert!(archive_create(&f, &archive, &seal).is_ok());
}

#[test]
fn archive_rejects_corruption_even_with_recomputed_outer_checksum() {
    let f = Fixture::with_count(3);
    let seal = sealed_fixture(&f, true);
    let archive = archive_directory(&f);
    let bundle = archive_create(&f, &archive, &seal).unwrap();
    let path = archive_path(&f, &archive);
    let bytes = stdfs::read(&path).unwrap();
    let check = |expected: &str| {
        DurableJournalArchive::inspect_existing(&archive, f.id, expected, &CancellationToken::new())
    };
    assert!(check(&"0".repeat(64)).is_err());
    let header = b"VOLSIFT-ARCHIVE-V1\n".len() + 16;
    for change in 0..5 {
        let mut altered = bytes[..bytes.len() - 64].to_vec();
        match change {
            0 => altered[0] ^= 1,
            1 => altered[header..header + 4].copy_from_slice(&u32::MAX.to_be_bytes()),
            2 => altered[header + 4..header + 8].copy_from_slice(&u32::MAX.to_be_bytes()),
            3 => altered[header + 8] ^= 1, // exact move journal bytes
            _ => altered.push(0),          // unexpected trailing data
        }
        let checksum = digest(&altered);
        altered.extend_from_slice(checksum.as_bytes());
        stdfs::write(&path, &altered).unwrap();
        assert!(check(&digest(&altered)).is_err());
        assert!(check(bundle.sha256()).is_err());
    }
    stdfs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
    assert!(check(bundle.sha256()).is_err());
    stdfs::write(&path, &bytes).unwrap();
    assert_eq!(check(bundle.sha256()).unwrap(), bundle);
}

#[test]
fn archive_rejects_incomplete_alias_and_busy_destination_without_overwrite() {
    let f = Fixture::new();
    let seal = sealed_fixture(&f, false);
    let archive = archive_directory(&f);
    let path = archive_path(&f, &archive);
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(DurableJournalArchive::create(&f.config().unwrap(), &seal, &cancel).is_err());
    assert!(!path.exists());
    let active = open_file_sink(private_store(&f.store).unwrap(), filename(f.id)).unwrap();
    assert!(archive_create(&f, &archive, &seal).is_err());
    drop(active);
    let root = private_store(&archive).unwrap();
    let guard = inventory::StoreAdmission::lock(&root).unwrap();
    assert!(archive_create(&f, &archive, &seal).is_err());
    drop(guard);
    make_private_file(&path, b"incomplete");
    assert!(archive_create(&f, &archive, &seal).is_err());
    assert_eq!(stdfs::read(&path).unwrap(), b"incomplete");
    assert!(
        DurableJournalArchive::inspect_existing(
            &archive,
            f.id,
            &digest(b"incomplete"),
            &CancellationToken::new()
        )
        .is_err()
    );
    stdfs::remove_file(&path).unwrap();
    symlink(seal_path(&f), &path).unwrap();
    assert!(archive_create(&f, &archive, &seal).is_err());
    assert!(
        DurableJournalArchive::inspect_existing(
            &archive,
            f.id,
            &"0".repeat(64),
            &CancellationToken::new()
        )
        .is_err()
    );
    stdfs::remove_file(&path).unwrap();
    let bundle = archive_create(&f, &archive, &seal).unwrap();
    let alias = archive.join(format!("{}.archive-v1", Uuid::new_v4()));
    stdfs::hard_link(&path, &alias).unwrap();
    assert!(
        DurableJournalArchive::inspect_existing(
            &archive,
            f.id,
            bundle.sha256(),
            &CancellationToken::new()
        )
        .is_err()
    );
    stdfs::remove_file(alias).unwrap();
    assert!(
        DurableJournalArchive::inspect_existing(
            &archive,
            f.id,
            bundle.sha256(),
            &CancellationToken::new()
        )
        .is_ok()
    );
}

#[test]
fn archive_quota_counts_incomplete_bundles_and_does_not_release_active_slots() {
    let f = Fixture::new();
    let seal = sealed_fixture(&f, false);
    let archive = archive_directory(&f);
    assert_eq!(DurableJournalArchive::MAX_BUNDLES, 42);
    let active = store_inventory(&f).unwrap();
    for _ in 0..DurableJournalArchive::MAX_BUNDLES {
        make_private_file(&archive.join(format!("{}.archive-v1", Uuid::new_v4())), b"");
    }
    assert!(matches!(
        archive_create(&f, &archive, &seal),
        Err(RecoveryError::Journal(JournalError::Budget))
    ));
    assert!(!archive_path(&f, &archive).exists());
    let one = stdfs::read_dir(&archive)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    stdfs::remove_file(one).unwrap(); // synthetic quota fixture only
    let bundle = archive_create(&f, &archive, &seal).unwrap();
    assert_eq!(
        stdfs::read_dir(&archive).unwrap().count(),
        DurableJournalArchive::MAX_BUNDLES
    );
    assert_eq!(store_inventory(&f).unwrap(), active);
    assert!(
        DurableJournalArchive::inspect_existing(
            &archive,
            f.id,
            bundle.sha256(),
            &CancellationToken::new()
        )
        .is_ok()
    );
}

use crate::filesystem::DurableArchiveIndex;

fn index_directory(f: &Fixture) -> PathBuf {
    f.store.with_file_name("archive-index")
}

fn index_path(f: &Fixture, index: &Path) -> PathBuf {
    index.join(format!("{}.archive-index-v1", f.id))
}

fn register_index(
    f: &Fixture,
    archive: &Path,
    index: &Path,
    bundle: &DurableJournalArchive,
) -> Result<DurableArchiveIndex, RecoveryError> {
    let config = ConfiguredJournalStore::open(&f.store, archive, index)?;
    DurableArchiveIndex::register(&config, bundle, &CancellationToken::new())
}

fn create_indexed(
    f: &Fixture,
    index: &Path,
    id: Uuid,
) -> Result<DurableCleanupJournal, JournalError> {
    let config = ConfiguredJournalStore::open(&f.store, &archive_directory(f), index)?;
    DurableCleanupJournal::create(
        &config,
        id,
        &f.request,
        &f.prepared,
        &CancellationToken::new(),
    )
}

#[test]
fn archive_index_binds_complete_archive_and_survives_active_history_loss() {
    for restored in [false, true] {
        let f = Fixture::with_count(3);
        let seal = sealed_fixture(&f, restored);
        let archive = archive_directory(&f);
        let index = index_directory(&f);
        let bundle = archive_create(&f, &archive, &seal).unwrap();
        let before = store_inventory(&f).unwrap();
        let archive_bytes = stdfs::read(archive_path(&f, &archive)).unwrap();
        let entry = register_index(&f, &archive, &index, &bundle).unwrap();
        let path = index_path(&f, &index);
        let index_bytes = stdfs::read(&path).unwrap();
        assert_eq!(entry.operation_id(), f.id);
        assert_eq!(entry.archive_sha256(), bundle.sha256());
        assert_eq!(entry.archive_bytes(), bundle.logical_bytes());
        assert_eq!(entry.move_sha256(), seal.move_sha256());
        assert_eq!(
            entry.seal_sha256(),
            digest(&stdfs::read(seal_path(&f)).unwrap())
        );
        assert!(index_bytes.len() <= DurableArchiveIndex::MAX_RECORD_BYTES);
        assert_eq!(
            DurableArchiveIndex::inspect_existing(&index, f.id, &CancellationToken::new()).unwrap(),
            entry
        );
        assert_eq!(
            DurableArchiveIndex::verify_archive(&index, &archive, f.id, &CancellationToken::new())
                .unwrap(),
            bundle
        );
        assert!(register_index(&f, &archive, &index, &bundle).is_err());
        assert_eq!(stdfs::read(&path).unwrap(), index_bytes);
        assert_eq!(
            stdfs::read(archive_path(&f, &archive)).unwrap(),
            archive_bytes
        );
        assert_eq!(store_inventory(&f).unwrap(), before);
        // Isolated fixture: active files become unavailable, not a real
        // reclamation operation. Keep the index and archive intact.
        stdfs::rename(&f.store, f.store.with_file_name("offline-active")).unwrap();
        stdfs::DirBuilder::new()
            .mode(0o700)
            .create(&f.store)
            .unwrap();
        assert_eq!(
            DurableArchiveIndex::verify_archive(&index, &archive, f.id, &CancellationToken::new())
                .unwrap(),
            bundle
        );
        assert!(matches!(
            create_indexed(&f, &index, f.id),
            Err(JournalError::Unavailable)
        ));
        assert!(!f.path().exists());
    }
}

#[test]
fn archive_index_identity_blocks_reuse_even_when_archive_is_missing_or_record_damaged() {
    let f = Fixture::new();
    let seal = sealed_fixture(&f, false);
    let archive = archive_directory(&f);
    let index = index_directory(&f);
    let bundle = archive_create(&f, &archive, &seal).unwrap();
    let entry = register_index(&f, &archive, &index, &bundle).unwrap();
    let path = index_path(&f, &index);
    let bytes = stdfs::read(&path).unwrap();
    stdfs::rename(&f.store, f.store.with_file_name("offline-active")).unwrap();
    stdfs::DirBuilder::new()
        .mode(0o700)
        .create(&f.store)
        .unwrap();
    stdfs::rename(&archive, archive.with_file_name("offline-archive")).unwrap();
    stdfs::DirBuilder::new()
        .mode(0o700)
        .create(&archive)
        .unwrap();
    assert_eq!(
        DurableArchiveIndex::inspect_existing(&index, f.id, &CancellationToken::new()).unwrap(),
        entry
    );
    assert!(
        DurableArchiveIndex::verify_archive(&index, &archive, f.id, &CancellationToken::new())
            .is_err()
    );
    for invalid in [
        vec![],
        bytes[..bytes.len() - 1].to_vec(),
        vec![0; DurableArchiveIndex::MAX_RECORD_BYTES + 1],
    ] {
        stdfs::write(&path, &invalid).unwrap();
        assert!(
            DurableArchiveIndex::inspect_existing(&index, f.id, &CancellationToken::new()).is_err()
        );
        assert!(matches!(
            create_indexed(&f, &index, f.id),
            Err(JournalError::Unavailable)
        ));
        assert_eq!(stdfs::read(&path).unwrap(), invalid);
        assert!(!f.path().exists());
    }
    stdfs::write(&path, &bytes).unwrap();
    let alias = path.with_extension("alias");
    stdfs::rename(&path, &alias).unwrap();
    symlink(&alias, &path).unwrap();
    assert!(matches!(
        create_indexed(&f, &index, f.id),
        Err(JournalError::Unavailable)
    ));
    assert!(
        DurableArchiveIndex::inspect_existing(&index, f.id, &CancellationToken::new()).is_err()
    );
    assert!(!f.path().exists());
    stdfs::remove_file(&path).unwrap();
    stdfs::rename(&alias, &path).unwrap();
    assert_eq!(
        DurableArchiveIndex::inspect_existing(&index, f.id, &CancellationToken::new()).unwrap(),
        entry
    );
}

#[test]
fn archive_index_rejects_valid_frame_with_wrong_binding_or_wrong_archive() {
    let f = Fixture::with_count(3);
    let seal = sealed_fixture(&f, true);
    let archive = archive_directory(&f);
    let index = index_directory(&f);
    let bundle = archive_create(&f, &archive, &seal).unwrap();
    register_index(&f, &archive, &index, &bundle).unwrap();
    let path = index_path(&f, &index);
    let bytes = stdfs::read(&path).unwrap();
    let payload = std::str::from_utf8(&bytes[65..bytes.len() - 1]).unwrap();
    for altered in [
        payload.replace(bundle.sha256(), &"0".repeat(64)),
        payload.replace(seal.move_sha256(), &"0".repeat(64)),
        payload.replace(
            &digest(&stdfs::read(seal_path(&f)).unwrap()),
            &"0".repeat(64),
        ),
        payload.replace(
            &format!("\"archive_bytes\":{}", bundle.logical_bytes()),
            "\"archive_bytes\":1",
        ),
        payload.replace(
            &seal.request_key().request_id.to_string(),
            &Uuid::new_v4().to_string(),
        ),
    ] {
        assert_ne!(altered, payload);
        let frame = format!("{} {}\n", digest(altered.as_bytes()), altered);
        stdfs::write(&path, &frame).unwrap();
        // A canonical local index is not by itself an authenticated archive.
        assert!(
            DurableArchiveIndex::verify_archive(&index, &archive, f.id, &CancellationToken::new())
                .is_err()
        );
    }
    stdfs::write(&path, &bytes).unwrap();
    let archive_path = archive_path(&f, &archive);
    let archive_bytes = stdfs::read(&archive_path).unwrap();
    let mut corrupted = archive_bytes.clone();
    corrupted[0] ^= 1;
    stdfs::write(&archive_path, &corrupted).unwrap();
    assert!(
        DurableArchiveIndex::verify_archive(&index, &archive, f.id, &CancellationToken::new())
            .is_err()
    );
    stdfs::write(archive_path, archive_bytes).unwrap();
    assert_eq!(
        DurableArchiveIndex::verify_archive(&index, &archive, f.id, &CancellationToken::new())
            .unwrap(),
        bundle
    );
}

#[test]
fn archive_index_registration_rejects_missing_active_history_stale_archive_and_unsafe_targets() {
    let f = Fixture::new();
    let seal = sealed_fixture(&f, false);
    let archive = archive_directory(&f);
    let index = index_directory(&f);
    let bundle = archive_create(&f, &archive, &seal).unwrap();
    for wrong in [&f.store, &archive, &f.source, &f.quarantine] {
        assert!(register_index(&f, &archive, wrong, &bundle).is_err());
    }
    let nested = f.source.join("private-index");
    stdfs::DirBuilder::new()
        .mode(0o700)
        .create(&nested)
        .unwrap();
    assert!(register_index(&f, &archive, &nested, &bundle).is_err());
    assert_eq!(stdfs::read_dir(&nested).unwrap().count(), 0);
    let alias = index.with_file_name("index-alias");
    symlink(&index, &alias).unwrap();
    assert!(register_index(&f, &archive, &alias, &bundle).is_err());
    stdfs::set_permissions(&index, stdfs::Permissions::from_mode(0o755)).unwrap();
    assert!(register_index(&f, &archive, &index, &bundle).is_err());
    stdfs::set_permissions(&index, stdfs::Permissions::from_mode(0o700)).unwrap();
    let path = archive_path(&f, &archive);
    let bytes = stdfs::read(&path).unwrap();
    stdfs::write(&path, &bytes[..bytes.len() - 1]).unwrap();
    assert!(register_index(&f, &archive, &index, &bundle).is_err());
    stdfs::write(&path, bytes).unwrap();
    let original = stdfs::read(f.path()).unwrap();
    stdfs::write(f.path(), b"").unwrap();
    assert!(register_index(&f, &archive, &index, &bundle).is_err());
    assert_eq!(stdfs::read_dir(&index).unwrap().count(), 0);
    stdfs::write(f.path(), original).unwrap();
    assert!(register_index(&f, &archive, &index, &bundle).is_ok());
}

#[test]
fn indexed_creation_and_registration_respect_independent_index_lock_and_partial_name() {
    let f = Fixture::new();
    let index = index_directory(&f);
    let pinned = private_store(&index).unwrap();
    let lock = inventory::StoreAdmission::lock(&pinned).unwrap();
    assert!(matches!(
        create_indexed(&f, &index, f.id),
        Err(JournalError::Unavailable)
    ));
    assert!(!f.path().exists());
    drop(lock);
    let mut writer = create_indexed(&f, &index, f.id).unwrap();
    writer.stop().unwrap();
    drop(writer);
    let req = retention_request(&reviewed(&f));
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let seal = seal(&f, &mut session, &req, &mut backend).unwrap();
    let archive = archive_directory(&f);
    let bundle = archive_create(&f, &archive, &seal).unwrap();
    let lock = inventory::StoreAdmission::lock(&pinned).unwrap();
    assert!(register_index(&f, &archive, &index, &bundle).is_err());
    drop(lock);
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(DurableArchiveIndex::register(&f.config().unwrap(), &bundle, &cancel).is_err());
    assert!(!index_path(&f, &index).exists());
    let path = index_path(&f, &index);
    make_private_file(&path, b"partial");
    assert!(register_index(&f, &archive, &index, &bundle).is_err());
    assert_eq!(stdfs::read(&path).unwrap(), b"partial");
    stdfs::remove_file(&path).unwrap();
    assert!(register_index(&f, &archive, &index, &bundle).is_ok());
}

#[test]
fn archive_index_namespace_and_size_budget_are_fail_closed() {
    let f = Fixture::new();
    let seal = sealed_fixture(&f, false);
    let archive = archive_directory(&f);
    let index = index_directory(&f);
    let bundle = archive_create(&f, &archive, &seal).unwrap();
    let unknown = index.join("not-an-index-record");
    make_private_file(&unknown, b"");
    assert!(register_index(&f, &archive, &index, &bundle).is_err());
    stdfs::remove_file(unknown).unwrap();
    let large = index.join(format!("{}.archive-index-v1", Uuid::new_v4()));
    make_private_file(&large, &vec![0; DurableArchiveIndex::MAX_RECORD_BYTES + 1]);
    assert!(register_index(&f, &archive, &index, &bundle).is_err());
    assert!(!index_path(&f, &index).exists());
    stdfs::remove_file(large).unwrap();
    let entry = register_index(&f, &archive, &index, &bundle).unwrap();
    let path = index_path(&f, &index);
    let alias = index.join(format!("{}.archive-index-v1", Uuid::new_v4()));
    stdfs::hard_link(&path, &alias).unwrap();
    assert!(
        DurableArchiveIndex::inspect_existing(&index, f.id, &CancellationToken::new()).is_err()
    );
    stdfs::remove_file(alias).unwrap();
    assert_eq!(
        DurableArchiveIndex::inspect_existing(&index, f.id, &CancellationToken::new()).unwrap(),
        entry
    );
}

#[test]
fn one_config_binds_creation_archive_registration_and_replay_barrier() {
    let f = Fixture::new();
    let config = f.config().unwrap();
    let cancel = CancellationToken::new();
    let mut writer =
        DurableCleanupJournal::create(&config, f.id, &f.request, &f.prepared, &cancel).unwrap();
    writer.stop().unwrap();
    drop(writer);
    let req = retention_request(&reviewed(&f));
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let seal = seal(&f, &mut session, &req, &mut backend).unwrap();
    let bundle = DurableJournalArchive::create(&config, &seal, &cancel).unwrap();
    let record = DurableArchiveIndex::register(&config, &bundle, &cancel).unwrap();
    let archive = archive_directory(&f);
    let index = index_directory(&f);
    assert_eq!(
        DurableArchiveIndex::verify_archive(&index, &archive, f.id, &cancel).unwrap(),
        bundle
    );

    // Simulate loss of the active history while keeping the configured
    // directory identity. No production reclamation operation is called.
    let offline = f.store.with_file_name("offline-history");
    stdfs::create_dir(&offline).unwrap();
    for entry in stdfs::read_dir(&f.store).unwrap() {
        let entry = entry.unwrap();
        stdfs::rename(entry.path(), offline.join(entry.file_name())).unwrap();
    }
    assert!(config.revalidate().is_ok());
    assert!(matches!(
        DurableCleanupJournal::create(&config, f.id, &f.request, &f.prepared, &cancel),
        Err(JournalError::Unavailable)
    ));
    assert!(!f.path().exists());
    assert_eq!(
        DurableArchiveIndex::inspect_existing(&index, f.id, &cancel).unwrap(),
        record
    );
    // Reopening the same trusted configuration after restart also consults
    // the independently retained UUID. It is not a persistent root anchor.
    let reopened = f.config().unwrap();
    assert!(matches!(
        DurableCleanupJournal::create(&reopened, f.id, &f.request, &f.prepared, &cancel),
        Err(JournalError::Unavailable)
    ));
}

#[test]
fn configured_archive_and_index_creation_reject_replaced_directory() {
    let f = Fixture::new();
    let seal = sealed_fixture(&f, false);
    let config = f.config().unwrap();
    let archive = archive_directory(&f);
    let index = index_directory(&f);
    let saved = archive.with_file_name("archive-original");
    stdfs::rename(&archive, &saved).unwrap();
    stdfs::DirBuilder::new()
        .mode(0o700)
        .create(&archive)
        .unwrap();
    let cancel = CancellationToken::new();
    assert!(DurableJournalArchive::create(&config, &seal, &cancel).is_err());
    assert!(!archive_path(&f, &archive).exists());
    stdfs::remove_dir(&archive).unwrap();
    stdfs::rename(&saved, &archive).unwrap();
    let bundle = DurableJournalArchive::create(&config, &seal, &cancel).unwrap();
    let saved_index = index.with_file_name("index-original");
    stdfs::rename(&index, &saved_index).unwrap();
    stdfs::DirBuilder::new().mode(0o700).create(&index).unwrap();
    assert!(DurableArchiveIndex::register(&config, &bundle, &cancel).is_err());
    assert!(!index_path(&f, &index).exists());
    stdfs::remove_dir(&index).unwrap();
    stdfs::rename(&saved_index, &index).unwrap();
    assert!(DurableArchiveIndex::register(&config, &bundle, &cancel).is_ok());
}

#[test]
fn bound_configuration_controls_archive_and_index_and_preserves_replay_barrier() {
    let f = Fixture::new();
    let anchor = binding_anchor(&f);
    let trusted = enroll_binding(&f, &anchor).unwrap();
    let config = open_bound(&f, &anchor, &trusted).unwrap();
    let cancel = CancellationToken::new();
    let mut writer =
        DurableCleanupJournal::create(&config, f.id, &f.request, &f.prepared, &cancel).unwrap();
    writer.stop().unwrap();
    drop(writer);
    let req = retention_request(&reviewed(&f));
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let seal = seal(&f, &mut session, &req, &mut backend).unwrap();
    let path = anchor.join("store-binding-v1");
    let bytes = stdfs::read(&path).unwrap();
    stdfs::write(&path, b"damaged").unwrap();
    assert!(DurableJournalArchive::create(&config, &seal, &cancel).is_err());
    stdfs::write(&path, &bytes).unwrap();
    let archive = DurableJournalArchive::create(&config, &seal, &cancel).unwrap();
    stdfs::write(&path, b"damaged").unwrap();
    assert!(DurableArchiveIndex::register(&config, &archive, &cancel).is_err());
    stdfs::write(&path, &bytes).unwrap();
    DurableArchiveIndex::register(&config, &archive, &cancel).unwrap();
    let offline = f.store.with_file_name("offline-history");
    stdfs::create_dir(&offline).unwrap();
    for entry in stdfs::read_dir(&f.store).unwrap() {
        let entry = entry.unwrap();
        stdfs::rename(entry.path(), offline.join(entry.file_name())).unwrap();
    }
    drop(config);
    let reopened = open_bound(&f, &anchor, &trusted).unwrap();
    assert!(matches!(
        DurableCleanupJournal::create(&reopened, f.id, &f.request, &f.prepared, &cancel),
        Err(JournalError::Unavailable)
    ));
    assert!(!f.path().exists());
    assert_eq!(stdfs::read(&path).unwrap(), bytes);
}

#[test]
fn actual_direct_restore_executes_v1_and_v2_without_test_only_move() {
    let f = Fixture::with_count(3);
    let anchor = binding_anchor(&f);
    let trusted = enroll_binding(&f, &anchor).unwrap();
    let config = open_bound(&f, &anchor, &trusted).unwrap();
    let moved = super::super::direct_execution_tests::execute_fixture(&f, &config);
    assert_eq!(moved.status(), JournalStatus::Completed);
    let entries: Vec<_> = moved.entries().collect();
    for (index, source, quarantine, _) in &entries {
        let prior = reviewed(&f);
        let req = if prior.restore_history().is_none() {
            RestoreRequest::new(
                RequestKey {
                    session_id: Uuid::new_v4(),
                    request_id: Uuid::new_v4(),
                },
                &prior,
                *index,
            )
            .unwrap()
        } else {
            next_request(&prior, *index)
        };
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        backend.expected_restore_index = *index;
        let original = stdfs::read(quarantine.join("artifact")).unwrap();
        assert_eq!(
            session
                .execute_restore(&config, &req, &mut backend, &CancellationToken::new())
                .unwrap(),
            RestoreOutcome::ObservedRestored
        );
        assert_eq!(stdfs::read(source.join("artifact")).unwrap(), original);
        assert!(!quarantine.exists());
        assert_eq!(backend.audit.active.get(), 0);
    }
    assert!(reviewed(&f).continuation_indices().next().is_none());
}

#[test]
fn actual_direct_restore_rejects_final_decline_and_conflicting_original() {
    for fault in [false, true] {
        let f = Fixture::new();
        let (source, quarantine) = attempted_fixture(&f, true);
        let prior = reviewed(&f);
        let req = restore_request(&prior);
        let anchor = binding_anchor(&f);
        let trusted = enroll_binding(&f, &anchor).unwrap();
        let config = open_bound(&f, &anchor, &trusted).unwrap();
        let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
        let mut backend = Backend::new(&f, req.authorization());
        if fault {
            let path = source.clone();
            backend.after_review = Some(Box::new(move || {
                stdfs::create_dir(&path).unwrap();
                stdfs::write(path.join("protected"), b"protected").unwrap();
            }));
        } else {
            backend.fault = Fault::Decline;
        }
        assert!(
            session
                .execute_restore(&config, &req, &mut backend, &CancellationToken::new())
                .is_err()
        );
        assert!(quarantine.exists());
        assert_eq!(backend.audit.active.get(), 0);
        assert!(!side(&f).exists());
        if fault {
            assert_eq!(stdfs::read(source.join("protected")).unwrap(), b"protected");
        } else {
            assert!(!source.exists());
        }
    }
}
