use super::*;
use crate::access::RequestKey;
use diskloom_core::{
    ScanEvent, ScanRequest,
    cleanup::{CleanupDestination, CleanupPlan, CleanupReportState},
};
use diskloom_scanner::{ScanControl, scan};
use std::{
    fs as stdfs,
    os::unix::fs::{DirBuilderExt, PermissionsExt, symlink},
};

#[cfg(target_os = "macos")]
#[path = "filesystem_cargo_temp_journal_fixture.rs"]
mod cargo_fixture;

pub(super) struct Fixture {
    _temp: tempfile::TempDir,
    source: PathBuf,
    quarantine: PathBuf,
    store: PathBuf,
    prepared: PreparedCleanupPlan,
    request: CleanupRequest,
    id: Uuid,
}

impl Fixture {
    pub(super) fn new() -> Self {
        Self::from_temp(tempfile::tempdir().unwrap())
    }

    fn from_temp(temp: tempfile::TempDir) -> Self {
        Self::from_temp_count(temp, 2)
    }

    fn with_count(count: usize) -> Self {
        Self::from_temp_count(tempfile::tempdir().unwrap(), count)
    }

    fn from_temp_count(temp: tempfile::TempDir, count: usize) -> Self {
        let base = temp.path().canonicalize().unwrap();
        let source = base.join("source");
        let quarantine = base.join("quarantine");
        let store = base.join("journal");
        for index in 0..count {
            let (name, data) = match index {
                0 => ("a".to_owned(), b"alpha".as_slice()),
                1 => ("b".to_owned(), b"beta".as_slice()),
                _ => (format!("extra-{index:02}"), b"additional".as_slice()),
            };
            let parent = source.join(name);
            stdfs::create_dir_all(parent.join("target")).unwrap();
            stdfs::write(parent.join("Cargo.toml"), b"[package]\nname='fixture'\n").unwrap();
            stdfs::write(parent.join("target/artifact"), data).unwrap();
        }
        stdfs::create_dir(&quarantine).unwrap();
        for dir in [&store, &base.join("archive"), &base.join("archive-index")] {
            stdfs::DirBuilder::new().mode(0o700).create(dir).unwrap();
        }
        let mut findings = Vec::new();
        let mut complete = false;
        scan(
            &ScanRequest::new(vec![source.clone()]),
            &ScanControl::new(),
            |event| match event {
                ScanEvent::Finding(finding) => findings.push(finding),
                ScanEvent::Completed { completeness, .. } => complete = completeness.is_complete(),
                _ => {}
            },
        )
        .unwrap();
        assert!(complete);
        assert_eq!(findings.len(), count);
        let selected: Vec<_> = (0..count).collect();
        let plan = CleanupPlan::build(
            Some(&source),
            15,
            CleanupReportState::Complete,
            &findings,
            &selected,
            CleanupDestination::Quarantine,
        )
        .unwrap();
        let prepared = PreparedCleanupPlan::inspect(
            plan.clone(),
            &quarantine,
            super::super::PlanLimits::default(),
            &CancellationToken::new(),
        )
        .unwrap();
        let grant: GrantRef = serde_json::from_value(serde_json::json!({
            "id": "f47ac10b-58cc-4372-a567-0e02b2c3d479", "generation": 1
        }))
        .unwrap();
        let request = CleanupRequest::new(
            RequestKey {
                session_id: Uuid::new_v4(),
                request_id: Uuid::new_v4(),
            },
            grant,
            plan,
        )
        .unwrap();
        Self {
            _temp: temp,
            source,
            quarantine,
            store,
            prepared,
            request,
            id: Uuid::new_v4(),
        }
    }

    fn config(&self) -> Result<ConfiguredJournalStore, JournalError> {
        self.config_at(&self.store)
    }

    fn config_at(&self, active: &Path) -> Result<ConfiguredJournalStore, JournalError> {
        ConfiguredJournalStore::open(
            active,
            &self.store.with_file_name("archive"),
            &self.store.with_file_name("archive-index"),
        )
    }

    pub(super) fn create(&self) -> Result<DurableCleanupJournal, JournalError> {
        DurableCleanupJournal::create(
            &self.config()?,
            self.id,
            &self.request,
            &self.prepared,
            &CancellationToken::new(),
        )
    }

    fn manifest(&self) -> Manifest {
        Manifest::from_prepared(&self.prepared, &self.request, self.id).unwrap()
    }

    pub(super) fn read(&self) -> Result<JournalReport, JournalError> {
        DurableCleanupJournal::inspect_existing(&self.store, self.id)
    }

    fn path(&self) -> PathBuf {
        self.store.join(filename(self.id))
    }

    fn unchanged(&self) {
        assert_eq!(
            stdfs::read(self.source.join("a/target/artifact")).unwrap(),
            b"alpha"
        );
        assert_eq!(
            stdfs::read(self.source.join("b/target/artifact")).unwrap(),
            b"beta"
        );
        assert_eq!(stdfs::read_dir(&self.quarantine).unwrap().count(), 0);
    }
}

fn states(report: &JournalReport) -> Vec<JournalItemState> {
    report.entries().map(|(_, _, _, state)| state).collect()
}

#[test]
fn durable_intents_and_results_survive_read_only_reopen() {
    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    assert_eq!(writer.report().unwrap().status(), JournalStatus::Pending);
    assert!(matches!(f.read(), Err(JournalError::Unavailable)));
    assert!(matches!(f.create(), Err(JournalError::Unavailable)));
    for index in 0..2 {
        writer.begin_move(index).unwrap();
        assert_eq!(
            writer.report().unwrap().status(),
            JournalStatus::NeedsReconciliation
        );
        // These are synthetic acknowledgements only, not real moves.
        writer
            .record_move_result(index, MoveOutcome::VerifiedMoved)
            .unwrap();
    }
    assert_eq!(writer.report().unwrap().status(), JournalStatus::Completed);
    assert!(matches!(
        writer.stop(),
        Err(JournalError::InvalidTransition)
    ));
    let bytes = stdfs::read(f.path()).unwrap();
    drop(writer);
    let report = f.read().unwrap();
    assert_eq!(report.operation_id(), f.id);
    assert_eq!(report.report_revision(), 15);
    assert_eq!(report.roots(), (f.source.clone(), f.quarantine.clone()));
    assert_eq!(states(&report), vec![JournalItemState::Moved; 2]);
    assert_eq!(report.status(), JournalStatus::Completed);
    assert_eq!(stdfs::read(f.path()).unwrap(), bytes);
    f.unchanged();
}

#[test]
fn journal_owner_drop_releases_lock_even_with_duplicated_descriptor() {
    let f = Fixture::new();
    let writer = f.create().unwrap();
    // A Unix fork temporarily shares the same open file description until
    // exec closes CLOEXEC descriptors. A duplicate models that lifetime
    // deterministically, without unsafe fork or scheduler-dependent sleeps.
    let inherited_writer_fd = writer.0.sink.file.try_clone().unwrap();
    assert!(matches!(f.read(), Err(JournalError::Unavailable)));
    drop(writer);
    assert_eq!(f.read().unwrap().status(), JournalStatus::Interrupted);
    assert!(inherited_writer_fd.metadata().unwrap().is_file());
    drop(inherited_writer_fd);

    let reader = open_historical(f.id, &f.store).unwrap();
    let inherited_reader_fd = reader.file.try_clone().unwrap();
    assert!(matches!(f.read(), Err(JournalError::Unavailable)));
    drop(reader);
    assert_eq!(f.read().unwrap().status(), JournalStatus::Interrupted);
    assert!(inherited_reader_fd.metadata().unwrap().is_file());
    drop(inherited_reader_fd);
    f.unchanged();
}

#[test]
fn restart_never_resumes_pending_or_in_flight_records() {
    let f = Fixture::new();
    drop(f.create().unwrap());
    assert_eq!(f.read().unwrap().status(), JournalStatus::Interrupted);
    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    writer.begin_move(0).unwrap();
    drop(writer);
    let report = f.read().unwrap();
    assert_eq!(report.status(), JournalStatus::NeedsReconciliation);
    assert_eq!(
        states(&report),
        vec![JournalItemState::Uncertain, JournalItemState::Pending]
    );
    assert!(matches!(f.create(), Err(JournalError::Unavailable)));
    f.unchanged();
}

#[test]
fn partial_execution_and_explicit_stop_remain_distinct() {
    for stop in [false, true] {
        let f = Fixture::new();
        let mut writer = f.create().unwrap();
        writer.begin_move(0).unwrap();
        writer
            .record_move_result(0, MoveOutcome::VerifiedMoved)
            .unwrap();
        if stop {
            writer.stop().unwrap();
        }
        drop(writer);
        let report = f.read().unwrap();
        assert_eq!(
            report.status(),
            if stop {
                JournalStatus::Stopped
            } else {
                JournalStatus::Interrupted
            }
        );
        assert_eq!(
            states(&report),
            vec![JournalItemState::Moved, JournalItemState::Pending]
        );
        f.unchanged();
    }
}

#[test]
fn uncertainty_or_known_failure_stops_every_later_entry() {
    for (outcome, status, state) in [
        (
            MoveOutcome::Unknown,
            JournalStatus::NeedsReconciliation,
            JournalItemState::Uncertain,
        ),
        (
            MoveOutcome::VerifiedNotMoved,
            JournalStatus::Stopped,
            JournalItemState::NotMoved,
        ),
    ] {
        let f = Fixture::new();
        let mut writer = f.create().unwrap();
        writer.begin_move(0).unwrap();
        writer.record_move_result(0, outcome).unwrap();
        assert!(matches!(
            writer.begin_move(1),
            Err(JournalError::InvalidTransition)
        ));
        assert!(matches!(
            writer.begin_move(0),
            Err(JournalError::InvalidTransition)
        ));
        drop(writer);
        let report = f.read().unwrap();
        assert_eq!(report.status(), status);
        assert_eq!(states(&report), vec![state, JournalItemState::Pending]);
        f.unchanged();
    }
}

#[test]
fn no_out_of_order_repeated_or_unrecorded_move_result() {
    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    let initial = stdfs::read(f.path()).unwrap();
    assert!(matches!(
        writer.begin_move(1),
        Err(JournalError::InvalidTransition)
    ));
    assert!(matches!(
        writer.record_move_result(0, MoveOutcome::VerifiedMoved),
        Err(JournalError::InvalidTransition)
    ));
    assert_eq!(stdfs::read(f.path()).unwrap(), initial);
    writer.begin_move(0).unwrap();
    for index in [0, 1] {
        assert!(matches!(
            writer.begin_move(index),
            Err(JournalError::InvalidTransition)
        ));
    }
    assert!(matches!(
        writer.record_move_result(1, MoveOutcome::VerifiedMoved),
        Err(JournalError::InvalidTransition)
    ));
    assert!(matches!(
        writer.stop(),
        Err(JournalError::InvalidTransition)
    ));
    writer
        .record_move_result(0, MoveOutcome::VerifiedMoved)
        .unwrap();
    assert!(matches!(
        writer.record_move_result(0, MoveOutcome::VerifiedMoved),
        Err(JournalError::InvalidTransition)
    ));
    f.unchanged();
}

#[derive(Default)]
struct FaultSink {
    bytes: Vec<u8>,
    failure: Option<usize>,
    writes: usize,
}

impl Sink for FaultSink {
    fn append(&mut self, bytes: &[u8]) -> Result<(), JournalError> {
        self.writes += 1;
        if let Some(count) = self.failure.take() {
            self.bytes
                .extend_from_slice(&bytes[..count.min(bytes.len())]);
            return Err(JournalError::PersistenceUncertain);
        }
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }
}

#[test]
fn persistence_error_during_intent_poisoned_even_if_all_bytes_written() {
    let f = Fixture::new();
    for count in [0, 7, usize::MAX] {
        let mut writer = Recorder::start(FaultSink::default(), f.manifest()).unwrap();
        writer.sink.failure = Some(count);
        assert!(matches!(
            writer.record(Event::MoveIntent { index: 0 }),
            Err(JournalError::PersistenceUncertain)
        ));
        assert!(matches!(
            writer.report(),
            Err(JournalError::PersistenceUncertain)
        ));
        assert!(matches!(
            writer.record(Event::MoveIntent { index: 0 }),
            Err(JournalError::PersistenceUncertain)
        ));
        assert!(matches!(
            writer.record(Event::Stop),
            Err(JournalError::PersistenceUncertain)
        ));
        assert_eq!(writer.sink.writes, 2);
        match count {
            0 => assert_eq!(
                replay(&writer.sink.bytes, f.id).unwrap().status(),
                JournalStatus::Interrupted
            ),
            usize::MAX => assert_eq!(
                replay(&writer.sink.bytes, f.id).unwrap().status(),
                JournalStatus::NeedsReconciliation
            ),
            _ => assert!(matches!(
                replay(&writer.sink.bytes, f.id),
                Err(JournalError::InvalidLog)
            )),
        }
    }
}

#[test]
fn persistence_error_after_intent_never_permits_next_move() {
    let f = Fixture::new();
    for count in [0, 7, usize::MAX] {
        let mut writer = Recorder::start(FaultSink::default(), f.manifest()).unwrap();
        writer.record(Event::MoveIntent { index: 0 }).unwrap();
        writer.sink.failure = Some(count);
        assert!(matches!(
            writer.record(Event::MoveResult {
                index: 0,
                outcome: MoveOutcome::VerifiedMoved
            }),
            Err(JournalError::PersistenceUncertain)
        ));
        assert!(matches!(
            writer.record(Event::MoveIntent { index: 1 }),
            Err(JournalError::PersistenceUncertain)
        ));
        assert!(matches!(
            writer.report(),
            Err(JournalError::PersistenceUncertain)
        ));
        assert_eq!(writer.sink.writes, 3);
        if count == 0 {
            let report = replay(&writer.sink.bytes, f.id).unwrap();
            assert_eq!(report.status(), JournalStatus::NeedsReconciliation);
            assert_eq!(states(&report)[0], JournalItemState::Uncertain);
        }
    }
}

#[test]
fn truncated_corrupt_or_reordered_records_do_not_replay() {
    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    writer.begin_move(0).unwrap();
    writer
        .record_move_result(0, MoveOutcome::VerifiedMoved)
        .unwrap();
    drop(writer);
    let valid = stdfs::read(f.path()).unwrap();
    let mut corrupt = valid.clone();
    corrupt[0] = if corrupt[0] == b'a' { b'b' } else { b'a' };
    let mut repeated = valid.clone();
    repeated.extend_from_slice(valid.split_inclusive(|&b| b == b'\n').nth(1).unwrap());
    for bad in [
        valid[..valid.len() - 1].to_vec(),
        corrupt,
        repeated,
        vec![0; MAX_JOURNAL_BYTES + 1],
    ] {
        assert!(matches!(replay(&bad, f.id), Err(JournalError::InvalidLog)));
    }
    assert!(matches!(
        replay(&valid, Uuid::new_v4()),
        Err(JournalError::InvalidLog)
    ));
    stdfs::write(f.path(), &valid[..valid.len() - 1]).unwrap();
    assert!(f.read().is_err());
    assert_eq!(stdfs::read(f.path()).unwrap(), valid[..valid.len() - 1]);
    f.unchanged();
}

#[test]
fn checksum_valid_but_invalid_manifest_or_transition_is_rejected() {
    let f = Fixture::new();
    let mut manifest = f.manifest();
    manifest.items[0].destination = NativePath::from_path(&f.source.join("outside"));
    let (invalid, _) = frame(&Record {
        version: VERSION,
        sequence: 0,
        previous: None,
        event: Event::Create { manifest },
    })
    .unwrap();
    assert!(matches!(
        replay(&invalid, f.id),
        Err(JournalError::InvalidLog)
    ));
    let mut writer = Recorder::start(FaultSink::default(), f.manifest()).unwrap();
    let (invalid, _) = frame(&Record {
        version: VERSION,
        sequence: 1,
        previous: Some(writer.previous.clone()),
        event: Event::MoveResult {
            index: 0,
            outcome: MoveOutcome::VerifiedMoved,
        },
    })
    .unwrap();
    writer.sink.bytes.extend_from_slice(&invalid);
    assert!(matches!(
        replay(&writer.sink.bytes, f.id),
        Err(JournalError::InvalidLog)
    ));
    let (wrong_version, _) = frame(&Record {
        version: VERSION + 1,
        sequence: 0,
        previous: None,
        event: Event::Create {
            manifest: f.manifest(),
        },
    })
    .unwrap();
    assert!(matches!(
        replay(&wrong_version, f.id),
        Err(JournalError::InvalidLog)
    ));
}

#[test]
fn private_store_refuses_overlap_symlinks_and_permissive_directories() {
    let f = Fixture::new();
    for root in [&f.source, &f.quarantine] {
        let nested = root.join("private-journal");
        stdfs::DirBuilder::new()
            .mode(0o700)
            .create(&nested)
            .unwrap();
        assert!(matches!(
            DurableCleanupJournal::create(
                &f.config_at(&nested).unwrap(),
                f.id,
                &f.request,
                &f.prepared,
                &CancellationToken::new()
            ),
            Err(JournalError::InvalidStore)
        ));
        assert_eq!(stdfs::read_dir(&nested).unwrap().count(), 0);
        stdfs::remove_dir(&nested).unwrap();
    }
    let alias = f.store.with_file_name("alias");
    symlink(&f.store, &alias).unwrap();
    assert!(f.config_at(&alias).is_err());
    stdfs::set_permissions(&f.store, stdfs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(f.create(), Err(JournalError::InvalidStore)));
    f.unchanged();
}

#[test]
fn existing_log_links_and_insecure_modes_fail_closed() {
    let f = Fixture::new();
    drop(f.create().unwrap());
    let path = f.path();
    stdfs::set_permissions(&path, stdfs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(f.read(), Err(JournalError::InvalidStore)));
    stdfs::set_permissions(&path, stdfs::Permissions::from_mode(0o600)).unwrap();
    let alias = f.store.join("hardlink");
    stdfs::hard_link(&path, &alias).unwrap();
    assert!(matches!(f.read(), Err(JournalError::InvalidStore)));
    stdfs::remove_file(alias).unwrap();
    let saved = f.store.join("saved");
    stdfs::rename(&path, &saved).unwrap();
    symlink(&saved, &path).unwrap();
    assert!(f.read().is_err());
    assert!(f.create().is_err());
    f.unchanged();
}

#[test]
fn replaced_live_log_never_appends_to_the_new_path() {
    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    let old = f.store.join("old");
    stdfs::rename(f.path(), &old).unwrap();
    stdfs::write(f.path(), b"protected replacement").unwrap();
    let initial = stdfs::read(&old).unwrap();
    assert!(matches!(
        writer.begin_move(0),
        Err(JournalError::PersistenceUncertain)
    ));
    assert!(matches!(
        writer.report(),
        Err(JournalError::PersistenceUncertain)
    ));
    assert_eq!(stdfs::read(f.path()).unwrap(), b"protected replacement");
    assert_eq!(stdfs::read(&old).unwrap(), initial);
    f.unchanged();
}

#[test]
fn cancelled_or_stale_preparation_creates_no_log() {
    let f = Fixture::new();
    let cancellation = CancellationToken::new();
    cancellation.cancel();
    assert!(
        DurableCleanupJournal::create(
            &f.config().unwrap(),
            f.id,
            &f.request,
            &f.prepared,
            &cancellation
        )
        .is_err()
    );
    stdfs::write(f.source.join("a/target/artifact"), b"changed length").unwrap();
    assert!(f.create().is_err());
    assert!(!f.path().exists());
}

#[test]
fn truncated_live_log_poisoned_without_appending_to_it() {
    let f = Fixture::new();
    let mut writer = f.create().unwrap();
    writer.begin_move(0).unwrap();
    let original = stdfs::read(f.path()).unwrap();
    let header = original.split_inclusive(|&b| b == b'\n').next().unwrap();
    stdfs::write(f.path(), header).unwrap();
    assert!(matches!(
        writer.record_move_result(0, MoveOutcome::Unknown),
        Err(JournalError::PersistenceUncertain)
    ));
    assert!(matches!(
        writer.report(),
        Err(JournalError::PersistenceUncertain)
    ));
    assert_eq!(stdfs::read(f.path()).unwrap(), header);
    f.unchanged();
}

#[test]
fn abrupt_subprocess_exit_leaves_durable_uncertain_intent() {
    for after_move in [false, true] {
        // Both processes operate only inside a parent-owned disposable fixture.
        let temp = tempfile::tempdir().unwrap();
        let output = temp.path().join("child.json");
        let fixture_parent = temp.path().canonicalize().unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "filesystem::plan::journal::tests::interruption_child",
                "--nocapture",
            ])
            .env("DISKLOOM_TEST_JOURNAL_HANDOFF", &output)
            .env("DISKLOOM_TEST_JOURNAL_FIXTURE_PARENT", &fixture_parent)
            .env(
                "DISKLOOM_TEST_JOURNAL_AFTER_MOVE",
                if after_move { "1" } else { "0" },
            )
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                child.kill().unwrap();
                let _ = child.wait();
                panic!("journal interruption child timed out");
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(status.code(), Some(73));
        let handoff: serde_json::Value =
            serde_json::from_slice(&stdfs::read(&output).unwrap()).unwrap();
        let store = PathBuf::from(handoff["store"].as_str().unwrap());
        let root = PathBuf::from(handoff["root"].as_str().unwrap());
        let id: Uuid = handoff["id"].as_str().unwrap().parse().unwrap();
        assert_eq!(root.parent(), Some(fixture_parent.as_path()));
        assert_eq!(store.parent(), Some(root.as_path()));
        assert_eq!(store.file_name().unwrap(), "journal");
        let report = DurableCleanupJournal::inspect_existing(&store, id).unwrap();
        assert_eq!(report.status(), JournalStatus::NeedsReconciliation);
        assert_eq!(
            states(&report),
            vec![JournalItemState::Uncertain, JournalItemState::Pending]
        );
        let entries: Vec<_> = report.entries().collect();
        for (position, (_, source, destination, _)) in entries.iter().enumerate() {
            assert!(source.starts_with(root.join("source")));
            assert!(destination.starts_with(root.join("quarantine")));
            let expected: &[u8] = match source.parent().unwrap().file_name().unwrap().to_str() {
                Some("a") => b"alpha",
                Some("b") => b"beta",
                _ => panic!("unexpected synthetic candidate"),
            };
            if after_move && position == 0 {
                assert!(!source.exists());
                assert_eq!(stdfs::read(destination.join("artifact")).unwrap(), expected);
            } else {
                assert_eq!(stdfs::read(source.join("artifact")).unwrap(), expected);
                assert!(!destination.exists());
            }
        }
        if !after_move {
            assert_eq!(stdfs::read_dir(root.join("quarantine")).unwrap().count(), 0);
        }
        // Reading the historical report never moves, retries or restores.
        // The parent-owned TempDir reclaims exactly the synthetic fixtures.
        eprintln!(
            "P4_B1_JOURNAL_INTERRUPTION after_fixture_move={after_move} status=needs_reconciliation"
        );
    }
}

#[test]
#[ignore = "internal process-interruption helper; executed by parent test"]
fn interruption_child() {
    let output =
        PathBuf::from(std::env::var_os("DISKLOOM_TEST_JOURNAL_HANDOFF").expect("parent handoff"));
    let parent = PathBuf::from(
        std::env::var_os("DISKLOOM_TEST_JOURNAL_FIXTURE_PARENT").expect("parent fixture"),
    );
    let fixture = Fixture::from_temp(tempfile::tempdir_in(parent).unwrap());
    let mut writer = fixture.create().unwrap();
    writer.begin_move(0).unwrap();
    if std::env::var("DISKLOOM_TEST_JOURNAL_AFTER_MOVE").as_deref() == Ok("1") {
        let (_, source, destination, _) = writer.report().unwrap().entries().next().unwrap();
        assert!(source.starts_with(&fixture.source));
        assert!(destination.starts_with(&fixture.quarantine));
        // Test only: move one synthetic object without recording a result.
        // Never connect this sequence to the production executor.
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
    let root = fixture.store.parent().unwrap().to_path_buf();
    stdfs::write(
        &output,
        serde_json::to_vec(&serde_json::json!({
            "store":fixture.store, "root":root, "id":fixture.id
        }))
        .unwrap(),
    )
    .unwrap();
    // No Rust destructors run. This is process termination, not a power-loss test.
    std::process::exit(73);
}

#[path = "filesystem_recovery_tests.rs"]
mod recovery_tests;

fn store_inventory(f: &Fixture) -> Result<JournalStoreInventory, JournalError> {
    JournalStoreInventory::inspect_existing(&f.store, &CancellationToken::new())
}

fn make_private_file(path: &Path, bytes: &[u8]) {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = stdfs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .unwrap();
    file.write_all(bytes).unwrap();
}

fn reservation_slots() -> usize {
    (JournalStoreInventory::RESERVED_BYTES_LIMIT
        / JournalStoreInventory::OPERATION_RESERVATION_BYTES) as usize
}

fn fill_store_to_slots(f: &Fixture, slots: usize) {
    let existing = store_inventory(f).unwrap().operation_count();
    for _ in existing..slots {
        let path = f.store.join(filename(Uuid::new_v4()));
        // Incomplete but canonical move journal names consume full capacity.
        make_private_file(&path, b"");
    }
}

#[test]
fn store_discovery_is_sorted_bounded_metadata_only_and_counts_live_writers() {
    use JournalStoreReceiptKind::{Move, ObservationV2, RestoreV1, RestoreV2};
    let f = Fixture::new();
    let empty = store_inventory(&f).unwrap();
    assert_eq!(empty.operation_count(), 0);
    assert!(empty.entries().is_empty());
    assert_eq!(empty.logical_bytes(), 0);
    assert!(empty.namespace_consistent() && empty.within_quota());
    let mut writer = f.create().unwrap();
    let original = stdfs::read(f.path()).unwrap();
    let another = Uuid::new_v4();
    make_private_file(&f.store.join(filename(another)), b"not a validated journal");
    make_private_file(&f.store.join(format!("{another}.restore-v1")), b"");
    make_private_file(
        &f.store.join(format!("{another}.restore-next-v2-01")),
        b"abc",
    );
    make_private_file(
        &f.store.join(format!("{another}.reconcile-next-v2-01")),
        b"xy",
    );
    let snapshot = store_inventory(&f).unwrap();
    assert_eq!(snapshot.operation_count(), 2);
    assert_eq!(snapshot.entries().len(), 5);
    assert_eq!(
        snapshot.reserved_bytes(),
        2 * JournalStoreInventory::OPERATION_RESERVATION_BYTES
    );
    assert_eq!(
        snapshot.logical_bytes(),
        original.len() as u64 + b"not a validated journal".len() as u64 + 3 + 2
    );
    assert!(snapshot.namespace_consistent() && snapshot.within_quota());
    assert!(
        snapshot
            .entries()
            .windows(2)
            .all(|w| (w[0].operation_id(), w[0].kind()) < (w[1].operation_id(), w[1].kind()))
    );
    let entries: Vec<_> = snapshot
        .entries()
        .iter()
        .filter(|entry| entry.operation_id() == another)
        .map(|entry| (entry.kind(), entry.logical_bytes()))
        .collect();
    assert_eq!(
        entries,
        vec![
            (Move, b"not a validated journal".len() as u64),
            (RestoreV1, 0),
            (RestoreV2(1), 3),
            (ObservationV2(1), 2)
        ]
    );
    assert!(matches!(f.read(), Err(JournalError::Unavailable)));
    assert!(matches!(
        DurableCleanupJournal::inspect_existing(&f.store, another),
        Err(JournalError::InvalidLog)
    ));
    writer.begin_move(0).unwrap();
    writer
        .record_move_result(0, MoveOutcome::VerifiedNotMoved)
        .unwrap();
    drop(writer);
    let after = store_inventory(&f).unwrap();
    assert_eq!(after.reserved_bytes(), snapshot.reserved_bytes());
    assert!(after.logical_bytes() > snapshot.logical_bytes());
    f.unchanged();
}

#[test]
fn store_discovery_reports_orphans_gaps_and_aggregate_restore_overflow() {
    let f = Fixture::new();
    let orphan = f.store.join(format!("{}.restore-next-v2-02", f.id));
    make_private_file(&orphan, b"");
    let report = store_inventory(&f).unwrap();
    assert_eq!(report.operation_count(), 1);
    assert!(!report.namespace_consistent());
    assert!(matches!(f.create(), Err(JournalError::InvalidLog)));
    assert!(!f.path().exists());
    stdfs::remove_file(orphan).unwrap();
    drop(f.create().unwrap());
    let first = f.store.join(format!("{}.restore-v1", f.id));
    make_private_file(&first, b"");
    let second = f.store.join(format!("{}.restore-next-v2-02", f.id));
    make_private_file(&second, b"");
    assert!(!store_inventory(&f).unwrap().namespace_consistent());
    let middle = f.store.join(format!("{}.restore-next-v2-01", f.id));
    make_private_file(&middle, b"");
    assert!(store_inventory(&f).unwrap().namespace_consistent());
    let wrong_observation = f.store.join(format!("{}.reconcile-next-v2-01", f.id));
    make_private_file(&wrong_observation, b"");
    assert!(!store_inventory(&f).unwrap().namespace_consistent());
    stdfs::remove_file(wrong_observation).unwrap();
    // Sparse test-only files exercise the logical-byte budget without
    // allocating large physical files.
    for path in [&first, &middle, &second] {
        stdfs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_len(MAX_JOURNAL_BYTES as u64)
            .unwrap();
    }
    let report = store_inventory(&f).unwrap();
    assert!(!report.namespace_consistent());
    assert!(report.logical_bytes() > MAX_RESTORE_HISTORY_BYTES as u64);
    assert!(matches!(
        create_file_sink(
            private_store(&f.store).unwrap(),
            filename(Uuid::new_v4()),
            &CancellationToken::new()
        ),
        Err(JournalError::InvalidLog)
    ));
    // Per-operation historical reads do not depend on global admission.
    assert!(f.read().is_ok());
}

#[test]
fn store_discovery_rejects_unknown_noncanonical_and_insecure_objects_without_following() {
    let f = Fixture::new();
    for name in [
        "unknown".to_owned(),
        format!("{}.restore-next-v2-00", f.id),
        format!("{}.restore-next-v2-17", f.id),
        format!("{}.restore-next-v2-1", f.id),
        format!("{}.journal-v1", f.id.to_string().to_uppercase()),
        format!("{}.journal-v1", Uuid::nil()),
    ] {
        let path = f.store.join(name);
        make_private_file(&path, b"protected");
        assert!(store_inventory(&f).is_err());
        assert!(f.create().is_err());
        assert_eq!(stdfs::read(&path).unwrap(), b"protected");
        stdfs::remove_file(path).unwrap();
    }
    let external = f.source.join("a/target/artifact");
    symlink(&external, f.path()).unwrap();
    assert!(store_inventory(&f).is_err());
    assert!(f.create().is_err());
    assert_eq!(stdfs::read(&external).unwrap(), b"alpha");
    stdfs::remove_file(f.path()).unwrap();
    stdfs::create_dir(f.path()).unwrap();
    assert!(store_inventory(&f).is_err());
    stdfs::remove_dir(f.path()).unwrap();
    make_private_file(&f.path(), b"protected");
    stdfs::set_permissions(f.path(), stdfs::Permissions::from_mode(0o644)).unwrap();
    assert!(store_inventory(&f).is_err());
    stdfs::set_permissions(f.path(), stdfs::Permissions::from_mode(0o600)).unwrap();
    let alias = f.store.join(filename(Uuid::new_v4()));
    stdfs::hard_link(f.path(), &alias).unwrap();
    assert!(store_inventory(&f).is_err());
    stdfs::remove_file(alias).unwrap();
    stdfs::OpenOptions::new()
        .write(true)
        .open(f.path())
        .unwrap()
        .set_len(MAX_JOURNAL_BYTES as u64 + 1)
        .unwrap();
    assert!(store_inventory(&f).is_err());
    f.unchanged();
}

#[test]
fn store_admission_reserves_full_operation_and_refuses_new_operations_at_capacity() {
    let f = Fixture::new();
    let slots = reservation_slots();
    assert_eq!(slots, 42);
    fill_store_to_slots(&f, slots - 1);
    let before = store_inventory(&f).unwrap();
    assert!(before.within_quota() && before.namespace_consistent());
    assert_eq!(before.logical_bytes(), 0);
    let mut writer = f.create().unwrap();
    let full = store_inventory(&f).unwrap();
    assert_eq!(full.operation_count(), slots);
    assert!(full.within_quota());
    let other = Uuid::new_v4();
    assert!(matches!(
        create_file_sink(
            private_store(&f.store).unwrap(),
            filename(other),
            &CancellationToken::new()
        ),
        Err(JournalError::Budget)
    ));
    assert!(!f.store.join(filename(other)).exists());
    // The last accepted operation can finish its durable log even after
    // the global reservation budget is full.
    writer.begin_move(0).unwrap();
    writer
        .record_move_result(0, MoveOutcome::VerifiedNotMoved)
        .unwrap();
    drop(writer);
    assert!(f.read().is_ok());
    assert_eq!(
        store_inventory(&f).unwrap().reserved_bytes(),
        full.reserved_bytes()
    );
    // Legacy over-budget stores remain discoverable and existing logs
    // inspectable; no new file creation is admitted.
    make_private_file(&f.store.join(filename(other)), b"");
    assert!(!store_inventory(&f).unwrap().within_quota());
    assert!(matches!(
        create_file_sink(
            private_store(&f.store).unwrap(),
            filename(Uuid::new_v4()),
            &CancellationToken::new()
        ),
        Err(JournalError::Budget)
    ));
    assert!(f.read().is_ok());
    f.unchanged();
}

#[test]
fn concurrent_store_admissions_never_overbook_the_last_operation_slot() {
    use std::sync::{Arc, Barrier};
    let f = Fixture::new();
    let slots = reservation_slots();
    fill_store_to_slots(&f, slots - 1);
    let barrier = Arc::new(Barrier::new(2));
    let results = std::thread::scope(|scope| {
        let mut tasks = Vec::new();
        for _ in 0..2 {
            let barrier = Arc::clone(&barrier);
            let store = &f.store;
            tasks.push(scope.spawn(move || {
                let chain = private_store(store).unwrap();
                let name = filename(Uuid::new_v4());
                barrier.wait();
                let result = create_file_sink(chain, name, &CancellationToken::new());
                match result {
                    Ok(sink) => {
                        drop(sink);
                        true
                    }
                    Err(JournalError::Budget | JournalError::Unavailable) => false,
                    Err(other) => panic!("unexpected admission result: {other}"),
                }
            }));
        }
        tasks
            .into_iter()
            .map(|task| task.join().unwrap())
            .collect::<Vec<_>>()
    });
    assert_eq!(results.iter().filter(|&&ok| ok).count(), 1);
    assert_eq!(store_inventory(&f).unwrap().operation_count(), slots);
    assert!(store_inventory(&f).unwrap().within_quota());
    assert_eq!(stdfs::read_dir(&f.store).unwrap().count(), slots);
}

#[test]
fn store_discovery_and_admission_cancel_and_respect_independent_directory_lock() {
    let f = Fixture::new();
    let cancel = CancellationToken::new();
    cancel.cancel();
    assert!(matches!(
        JournalStoreInventory::inspect_existing(&f.store, &cancel),
        Err(JournalError::Preflight(PlanPreflightError::Cancelled))
    ));
    let store = private_store(&f.store).unwrap();
    let guard = inventory::StoreAdmission::lock(&store).unwrap();
    assert!(matches!(
        store_inventory(&f),
        Err(JournalError::Unavailable)
    ));
    assert!(matches!(f.create(), Err(JournalError::Unavailable)));
    assert_eq!(stdfs::read_dir(&f.store).unwrap().count(), 0);
    drop(guard);
    assert!(store_inventory(&f).is_ok());
    drop(f.create().unwrap());
}

#[test]
fn store_discovery_entry_budget_is_bounded_and_never_creates_a_file() {
    let f = Fixture::new();
    for _ in 0..=JournalStoreInventory::DISCOVERY_ENTRY_LIMIT {
        make_private_file(&f.store.join(filename(Uuid::new_v4())), b"");
    }
    assert!(matches!(store_inventory(&f), Err(JournalError::Budget)));
    assert!(matches!(f.create(), Err(JournalError::Budget)));
    assert!(!f.path().exists());
    assert_eq!(
        stdfs::read_dir(&f.store).unwrap().count(),
        JournalStoreInventory::DISCOVERY_ENTRY_LIMIT + 1
    );
}

#[test]
fn configured_store_requires_three_existing_disjoint_private_roots() {
    let f = Fixture::new();
    let archive = f.store.with_file_name("archive");
    let index = f.store.with_file_name("archive-index");
    assert!(f.config().is_ok());
    for (active, archive, index) in [
        (&f.store, &f.store, &index),
        (&f.store, &archive, &f.store),
        (&f.store, &archive, &archive),
    ] {
        assert!(matches!(
            ConfiguredJournalStore::open(active, archive, index),
            Err(JournalError::InvalidStore)
        ));
    }
    let missing = f.store.with_file_name("missing-index");
    assert!(ConfiguredJournalStore::open(&f.store, &archive, &missing).is_err());
    assert!(!missing.exists());
    let nested = archive.join("nested-index");
    stdfs::DirBuilder::new()
        .mode(0o700)
        .create(&nested)
        .unwrap();
    assert!(matches!(
        ConfiguredJournalStore::open(&f.store, &archive, &nested),
        Err(JournalError::InvalidStore)
    ));
    let alias = index.with_file_name("index-alias");
    symlink(&index, &alias).unwrap();
    assert!(ConfiguredJournalStore::open(&f.store, &archive, &alias).is_err());
    assert!(!f.path().exists());
}

#[test]
fn configured_store_rejects_replaced_root_even_when_new_directory_is_private() {
    for name in ["journal", "archive", "archive-index"] {
        let f = Fixture::new();
        let config = f.config().unwrap();
        let root = f.store.with_file_name(name);
        let saved = root.with_file_name(format!("{name}-original"));
        stdfs::rename(&root, &saved).unwrap();
        stdfs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        assert!(config.revalidate().is_err());
        assert!(
            DurableCleanupJournal::create(
                &config,
                f.id,
                &f.request,
                &f.prepared,
                &CancellationToken::new()
            )
            .is_err()
        );
        assert!(!f.path().exists());
        assert_eq!(stdfs::read_dir(&saved).unwrap().count(), 0);
        assert_eq!(stdfs::read_dir(&root).unwrap().count(), 0);
        stdfs::remove_dir(&root).unwrap();
        stdfs::rename(&saved, &root).unwrap();
        assert!(config.revalidate().is_ok());
        drop(
            DurableCleanupJournal::create(
                &config,
                f.id,
                &f.request,
                &f.prepared,
                &CancellationToken::new(),
            )
            .unwrap(),
        );
    }
}

#[test]
fn configured_store_checks_every_private_root_again_before_admission() {
    for name in ["journal", "archive", "archive-index"] {
        let f = Fixture::new();
        let config = f.config().unwrap();
        let root = f.store.with_file_name(name);
        stdfs::set_permissions(&root, stdfs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            config.revalidate(),
            Err(JournalError::InvalidStore)
        ));
        assert!(matches!(
            DurableCleanupJournal::create(
                &config,
                f.id,
                &f.request,
                &f.prepared,
                &CancellationToken::new()
            ),
            Err(JournalError::InvalidStore)
        ));
        assert!(!f.path().exists());
        stdfs::set_permissions(&root, stdfs::Permissions::from_mode(0o700)).unwrap();
        drop(
            DurableCleanupJournal::create(
                &config,
                f.id,
                &f.request,
                &f.prepared,
                &CancellationToken::new(),
            )
            .unwrap(),
        );
    }
}

#[test]
fn configured_admission_rejects_archive_or_index_inside_any_selected_tree() {
    let f = Fixture::new();
    for root in [&f.source, &f.quarantine] {
        let nested = root.join("private-domain");
        stdfs::DirBuilder::new()
            .mode(0o700)
            .create(&nested)
            .unwrap();
        let archive = f.store.with_file_name("archive");
        let index = f.store.with_file_name("archive-index");
        for (archive, index) in [(&nested, &index), (&archive, &nested)] {
            let config = ConfiguredJournalStore::open(&f.store, archive, index).unwrap();
            assert!(matches!(
                DurableCleanupJournal::create(
                    &config,
                    f.id,
                    &f.request,
                    &f.prepared,
                    &CancellationToken::new()
                ),
                Err(JournalError::InvalidStore)
            ));
            assert!(!f.path().exists());
            assert_eq!(stdfs::read_dir(&nested).unwrap().count(), 0);
        }
        stdfs::remove_dir(&nested).unwrap();
    }
    f.unchanged();
}

fn binding_anchor(f: &Fixture) -> PathBuf {
    let anchor = f.store.with_file_name("binding-anchor");
    stdfs::DirBuilder::new()
        .mode(0o700)
        .create(&anchor)
        .unwrap();
    anchor
}

fn enroll_binding(f: &Fixture, anchor: &Path) -> Result<String, JournalError> {
    ConfiguredJournalStore::enroll(
        &f.store,
        &f.store.with_file_name("archive"),
        &f.store.with_file_name("archive-index"),
        anchor,
    )
}

fn open_bound(
    f: &Fixture,
    anchor: &Path,
    digest: &str,
) -> Result<ConfiguredJournalStore, JournalError> {
    ConfiguredJournalStore::open_bound(
        &f.store,
        &f.store.with_file_name("archive"),
        &f.store.with_file_name("archive-index"),
        anchor,
        digest,
    )
}

#[test]
fn store_binding_enrollment_is_immutable_and_reopen_requires_independent_digest() {
    let f = Fixture::new();
    let anchor = binding_anchor(&f);
    let path = anchor.join("store-binding-v1");
    assert!(open_bound(&f, &anchor, &"0".repeat(64)).is_err());
    assert!(!path.exists());
    let trusted = enroll_binding(&f, &anchor).unwrap();
    let bytes = stdfs::read(&path).unwrap();
    assert_eq!(trusted, digest(&bytes));
    assert!(bytes.len() <= 2048);
    assert!(enroll_binding(&f, &anchor).is_err());
    assert!(open_bound(&f, &anchor, &"0".repeat(64)).is_err());
    let config = open_bound(&f, &anchor, &trusted).unwrap();
    assert!(config.revalidate().is_ok());
    drop(config);
    let reopened = open_bound(&f, &anchor, &trusted).unwrap();
    drop(
        DurableCleanupJournal::create(
            &reopened,
            f.id,
            &f.request,
            &f.prepared,
            &CancellationToken::new(),
        )
        .unwrap(),
    );
    assert_eq!(stdfs::read(&path).unwrap(), bytes);
    assert!(f.path().exists());
}

#[test]
fn store_binding_rejects_root_substitution_across_reopen_and_role_swap() {
    let f = Fixture::new();
    let anchor = binding_anchor(&f);
    let trusted = enroll_binding(&f, &anchor).unwrap();
    let archive = f.store.with_file_name("archive");
    let index = f.store.with_file_name("archive-index");
    assert!(
        ConfiguredJournalStore::open_bound(&f.store, &index, &archive, &anchor, &trusted).is_err()
    );
    for root in [&f.store, &archive, &index, &anchor] {
        let backup = root.with_extension("original");
        stdfs::rename(root, &backup).unwrap();
        stdfs::DirBuilder::new().mode(0o700).create(root).unwrap();
        if root == &anchor {
            stdfs::copy(
                backup.join("store-binding-v1"),
                root.join("store-binding-v1"),
            )
            .unwrap();
        }
        assert!(open_bound(&f, &anchor, &trusted).is_err());
        if root == &anchor {
            stdfs::remove_file(root.join("store-binding-v1")).unwrap();
        }
        stdfs::remove_dir(root).unwrap();
        stdfs::rename(backup, root).unwrap();
        assert!(open_bound(&f, &anchor, &trusted).is_ok());
    }
    assert!(!f.path().exists());
}

#[test]
fn store_binding_loss_corruption_or_link_never_silently_reenrolls() {
    let f = Fixture::new();
    let anchor = binding_anchor(&f);
    let trusted = enroll_binding(&f, &anchor).unwrap();
    let config = open_bound(&f, &anchor, &trusted).unwrap();
    let path = anchor.join("store-binding-v1");
    let bytes = stdfs::read(&path).unwrap();
    for altered in [vec![], bytes[..bytes.len() - 1].to_vec(), vec![0; 2049]] {
        stdfs::write(&path, &altered).unwrap();
        assert!(config.revalidate().is_err());
        assert!(open_bound(&f, &anchor, &trusted).is_err());
        assert!(enroll_binding(&f, &anchor).is_err());
        assert!(
            DurableCleanupJournal::create(
                &config,
                f.id,
                &f.request,
                &f.prepared,
                &CancellationToken::new()
            )
            .is_err()
        );
        assert_eq!(stdfs::read(&path).unwrap(), altered);
    }
    stdfs::write(&path, &bytes).unwrap();
    let alias = anchor.join("alias");
    stdfs::hard_link(&path, &alias).unwrap();
    assert!(open_bound(&f, &anchor, &trusted).is_err());
    stdfs::remove_file(&alias).unwrap();
    stdfs::rename(&path, &alias).unwrap();
    assert!(open_bound(&f, &anchor, &trusted).is_err());
    assert!(!path.exists());
    symlink(&alias, &path).unwrap();
    assert!(open_bound(&f, &anchor, &trusted).is_err());
    assert!(enroll_binding(&f, &anchor).is_err());
    stdfs::remove_file(&path).unwrap();
    stdfs::rename(alias, &path).unwrap();
    assert!(config.revalidate().is_ok());
    assert!(!f.path().exists());
}

#[test]
fn store_binding_checks_private_anchor_separation_and_lock() {
    let f = Fixture::new();
    let anchor = binding_anchor(&f);
    for root in [
        &f.store,
        &f.store.with_file_name("archive"),
        &f.store.with_file_name("archive-index"),
    ] {
        assert!(enroll_binding(&f, root).is_err());
    }
    let nested = f.source.join("private-anchor");
    stdfs::DirBuilder::new()
        .mode(0o700)
        .create(&nested)
        .unwrap();
    let nested_digest = enroll_binding(&f, &nested).unwrap();
    let config = open_bound(&f, &nested, &nested_digest).unwrap();
    assert!(matches!(
        DurableCleanupJournal::create(
            &config,
            f.id,
            &f.request,
            &f.prepared,
            &CancellationToken::new()
        ),
        Err(JournalError::InvalidStore)
    ));
    let pinned = private_store(&anchor).unwrap();
    let guard = inventory::StoreAdmission::lock(&pinned).unwrap();
    assert!(enroll_binding(&f, &anchor).is_err());
    drop(guard);
    let trusted = enroll_binding(&f, &anchor).unwrap();
    let config = open_bound(&f, &anchor, &trusted).unwrap();
    stdfs::set_permissions(&anchor, stdfs::Permissions::from_mode(0o755)).unwrap();
    assert!(config.revalidate().is_err());
    assert!(open_bound(&f, &anchor, &trusted).is_err());
    stdfs::set_permissions(&anchor, stdfs::Permissions::from_mode(0o700)).unwrap();
    assert!(config.revalidate().is_ok());
    assert!(!f.path().exists());
}

#[test]
fn store_binding_reopens_in_independent_child_process() {
    let f = Fixture::new();
    let anchor = binding_anchor(&f);
    let trusted = enroll_binding(&f, &anchor).unwrap();
    let name = "filesystem::plan::journal::tests::store_binding_child";
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", name, "--nocapture"])
        .env("VOLSIFT_BINDING_TEST_ROOT", f.store.parent().unwrap())
        .env("VOLSIFT_BINDING_TEST_DIGEST", &trusted)
        .spawn()
        .unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            let _ = child.wait();
            panic!("binding child timeout");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    assert!(status.success());
}

#[test]
#[ignore = "internal bound configuration process helper; executed by parent"]
fn store_binding_child() {
    let root = PathBuf::from(std::env::var_os("VOLSIFT_BINDING_TEST_ROOT").expect("fixture root"));
    let trusted = std::env::var("VOLSIFT_BINDING_TEST_DIGEST").expect("trusted test digest");
    let config = ConfiguredJournalStore::open_bound(
        &root.join("journal"),
        &root.join("archive"),
        &root.join("archive-index"),
        &root.join("binding-anchor"),
        &trusted,
    )
    .unwrap();
    config.revalidate().unwrap();
}

#[path = "filesystem_direct_execution_tests.rs"]
mod direct_execution_tests;
