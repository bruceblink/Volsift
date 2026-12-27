use super::*;
use crate::access::{
    CleanupAccessError, CleanupSession, FinalDecision, LiveContext, ScopeEvidence, ScopeRole,
    WriteScopeBackend,
};
use std::{cell::Cell, rc::Rc};

#[cfg(target_os = "macos")]
#[path = "filesystem_cargo_temp_execution_tests.rs"]
mod cargo_tests;

struct Lease {
    evidence: ScopeEvidence,
    active: Rc<Cell<usize>>,
}
impl Drop for Lease {
    fn drop(&mut self) {
        self.active.set(self.active.get() - 1);
    }
}
struct LocalBackend {
    request: CleanupRequest,
    source: ScopeEvidence,
    destination: ScopeEvidence,
    active: Rc<Cell<usize>>,
    consent: FinalDecision,
    after_confirmation: Option<Box<dyn FnOnce()>>,
    cancel_after_first: Option<(PathBuf, CancellationToken)>,
    deny_destination: bool,
    on_intent: Option<(PathBuf, Box<dyn FnOnce()>)>,
}
impl LocalBackend {
    fn new(f: &Fixture, request: &CleanupRequest) -> Self {
        let scope = |role, path: &Path| {
            let m = stdfs::metadata(path).unwrap();
            ScopeEvidence {
                key: request.key(),
                role,
                path: path.to_owned(),
                device: m.dev(),
                inode: m.ino(),
            }
        };
        Self {
            request: request.clone(),
            source: scope(ScopeRole::Source, &f.source),
            destination: scope(ScopeRole::Destination, &f.quarantine),
            active: Rc::new(Cell::new(0)),
            consent: FinalDecision::Approve,
            after_confirmation: None,
            cancel_after_first: None,
            deny_destination: false,
            on_intent: None,
        }
    }
}
impl WriteScopeBackend for LocalBackend {
    type Selection = ScopeEvidence;
    type Lease = Lease;
    fn live_context(&mut self) -> Result<LiveContext<'_>, CleanupAccessError> {
        if let Some((moved, token)) = &self.cancel_after_first
            && !moved.exists()
        {
            token.cancel();
        }
        if self.on_intent.as_ref().is_some_and(|(path, _)| {
            stdfs::read(path).is_ok_and(|bytes| {
                bytes
                    .windows(b"\"type\":\"move_intent\"".len())
                    .any(|window| window == b"\"type\":\"move_intent\"")
            })
        }) {
            let (_, action) = self.on_intent.take().unwrap();
            action();
        }
        Ok(LiveContext {
            session_id: self.request.key().session_id,
            plan: self.request.plan(),
            scan_grant: self.request.scan_grant(),
            scan_idle: true,
            reviewed: true,
            connected: true,
        })
    }
    fn select(
        &mut self,
        request: &CleanupRequest,
        role: ScopeRole,
    ) -> Result<Self::Selection, CleanupAccessError> {
        assert_eq!(request, &self.request);
        Ok(match role {
            ScopeRole::Source => self.source.clone(),
            ScopeRole::Destination => self.destination.clone(),
        })
    }
    fn inspect_selection(
        &mut self,
        selection: &Self::Selection,
    ) -> Result<ScopeEvidence, CleanupAccessError> {
        let m = stdfs::metadata(&selection.path).map_err(|_| CleanupAccessError::ScopeDenied)?;
        let mut observed = selection.clone();
        observed.device = m.dev();
        observed.inode = m.ino();
        Ok(observed)
    }
    fn acquire(&mut self, selection: Self::Selection) -> Result<Self::Lease, CleanupAccessError> {
        if self.deny_destination && selection.role == ScopeRole::Destination {
            return Err(CleanupAccessError::ScopeDenied);
        }
        self.active.set(self.active.get() + 1);
        Ok(Lease {
            evidence: selection,
            active: self.active.clone(),
        })
    }
    fn inspect_active(&mut self, lease: &Self::Lease) -> Result<ScopeEvidence, CleanupAccessError> {
        self.inspect_selection(&lease.evidence)
    }
    fn final_confirmation(
        &mut self,
        request: &CleanupRequest,
        source: &ScopeEvidence,
        destination: &ScopeEvidence,
    ) -> Result<FinalDecision, CleanupAccessError> {
        assert_eq!(self.active.get(), 2);
        assert_eq!(request, &self.request);
        assert_eq!(source, &self.source);
        assert_eq!(destination, &self.destination);
        if let Some(action) = self.after_confirmation.take() {
            action();
        }
        Ok(self.consent)
    }
}

fn configured(f: &Fixture) -> ConfiguredJournalStore {
    let anchor = binding_anchor(f);
    let trusted = enroll_binding(f, &anchor).unwrap();
    open_bound(f, &anchor, &trusted).unwrap()
}

#[test]
fn actual_direct_quarantine_preserves_bytes_and_identity_and_durable_results() {
    let f = Fixture::with_count(3);
    let config = configured(&f);
    let mut session = CleanupSession::new(f.request.key().session_id).unwrap();
    let mut backend = LocalBackend::new(&f, &f.request);
    let manifest = f.manifest();
    let originals: Vec<_> = manifest
        .items
        .iter()
        .map(|i| stdfs::read(i.source.to_path().join("artifact")).unwrap())
        .collect();
    let result = session
        .execute_quarantine(
            &config,
            f.id,
            &f.request,
            &mut backend,
            &CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(result.status(), JournalStatus::Completed);
    assert_eq!(backend.active.get(), 0);
    for (i, bytes) in manifest.items.iter().zip(originals) {
        assert!(!i.source.to_path().exists());
        let path = i.destination.to_path();
        let m = stdfs::metadata(&path).unwrap();
        assert_eq!((m.dev(), m.ino()), i.object);
        assert_eq!(stdfs::read(path.join("artifact")).unwrap(), bytes);
    }
    let history = f.read().unwrap();
    assert_eq!(history.status(), JournalStatus::Completed);
    assert!(
        history
            .entries()
            .all(|(_, _, _, state)| state == JournalItemState::Moved)
    );
    assert!(matches!(
        session.execute_quarantine(
            &config,
            Uuid::new_v4(),
            &f.request,
            &mut backend,
            &CancellationToken::new()
        ),
        Err(DirectExecutionError::Access(CleanupAccessError::Replay))
    ));
}

#[test]
fn actual_direct_quarantine_denial_cancellation_and_changed_review_do_not_move() {
    for fault in 0..4 {
        let f = Fixture::new();
        let config = configured(&f);
        let cancel = CancellationToken::new();
        let mut session = CleanupSession::new(f.request.key().session_id).unwrap();
        let mut backend = LocalBackend::new(&f, &f.request);
        match fault {
            0 => backend.consent = FinalDecision::Cancel,
            1 => backend.deny_destination = true,
            2 => {
                let token = cancel.clone();
                backend.after_confirmation = Some(Box::new(move || token.cancel()));
            }
            _ => {
                let path = f.source.join("a/target/artifact");
                backend.after_confirmation = Some(Box::new(move || {
                    stdfs::write(path, b"changed statistics").unwrap()
                }));
            }
        }
        assert!(
            session
                .execute_quarantine(&config, f.id, &f.request, &mut backend, &cancel)
                .is_err()
        );
        assert_eq!(backend.active.get(), 0);
        assert!(!f.path().exists());
        assert_eq!(stdfs::read_dir(&f.quarantine).unwrap().count(), 0);
        assert!(f.source.join("a/target/artifact").exists());
        assert!(f.source.join("b/target/artifact").exists());
    }
}

#[test]
fn actual_direct_quarantine_stops_next_item_after_cancel_and_keeps_receipt() {
    let f = Fixture::new();
    let config = configured(&f);
    let cancel = CancellationToken::new();
    let mut session = CleanupSession::new(f.request.key().session_id).unwrap();
    let mut backend = LocalBackend::new(&f, &f.request);
    let manifest = f.manifest();
    backend.cancel_after_first = Some((manifest.items[0].source.to_path(), cancel.clone()));
    assert!(matches!(
        session.execute_quarantine(&config, f.id, &f.request, &mut backend, &cancel),
        Err(DirectExecutionError::Access(CleanupAccessError::Cancelled))
    ));
    assert_eq!(backend.active.get(), 0);
    let history = f.read().unwrap();
    assert_eq!(history.status(), JournalStatus::Stopped);
    assert_eq!(
        history
            .entries()
            .map(|(_, _, _, state)| state)
            .collect::<Vec<_>>(),
        vec![JournalItemState::Moved, JournalItemState::Pending]
    );
    assert!(manifest.items[0].destination.to_path().exists());
    assert!(manifest.items[1].source.to_path().exists());
    assert!(!manifest.items[1].destination.to_path().exists());
}

#[test]
fn actual_direct_quarantine_refuses_existing_operation_directory() {
    let f = Fixture::new();
    let config = configured(&f);
    let occupied = f.quarantine.join(f.id.to_string());
    stdfs::create_dir(&occupied).unwrap();
    stdfs::write(occupied.join("protected"), b"protected").unwrap();
    let mut session = CleanupSession::new(f.request.key().session_id).unwrap();
    let mut backend = LocalBackend::new(&f, &f.request);
    assert!(
        session
            .execute_quarantine(
                &config,
                f.id,
                &f.request,
                &mut backend,
                &CancellationToken::new()
            )
            .is_err()
    );
    assert_eq!(backend.active.get(), 0);
    assert_eq!(
        stdfs::read(occupied.join("protected")).unwrap(),
        b"protected"
    );
    assert_eq!(f.read().unwrap().status(), JournalStatus::Stopped);
    assert_eq!(
        stdfs::read(f.source.join("a/target/artifact")).unwrap(),
        b"alpha"
    );
    assert_eq!(
        stdfs::read(f.source.join("b/target/artifact")).unwrap(),
        b"beta"
    );
    assert_eq!(stdfs::read_dir(&f.quarantine).unwrap().count(), 1);
}

#[test]
fn actual_direct_quarantine_caps_items_to_restore_history_capacity() {
    let f = Fixture::with_count(MAX_DIRECT_CLEANUP_ITEMS + 1);
    let config = configured(&f);
    let mut session = CleanupSession::new(f.request.key().session_id).unwrap();
    let mut backend = LocalBackend::new(&f, &f.request);
    assert!(matches!(
        session.execute_quarantine(
            &config,
            f.id,
            &f.request,
            &mut backend,
            &CancellationToken::new()
        ),
        Err(DirectExecutionError::Access(
            CleanupAccessError::InvalidRequest
        ))
    ));
    assert_eq!(backend.active.get(), 0);
    assert!(!f.path().exists());
    assert_eq!(stdfs::read_dir(&f.quarantine).unwrap().count(), 0);
}

pub(super) fn execute_fixture(f: &Fixture, config: &ConfiguredJournalStore) -> JournalReport {
    let mut session = CleanupSession::new(f.request.key().session_id).unwrap();
    let mut backend = LocalBackend::new(f, &f.request);
    let report = session
        .execute_quarantine(
            config,
            f.id,
            &f.request,
            &mut backend,
            &CancellationToken::new(),
        )
        .unwrap();
    assert_eq!(backend.active.get(), 0);
    report
}

#[test]
fn actual_direct_quarantine_late_destination_conflict_records_unknown_and_stops() {
    let f = Fixture::new();
    let config = configured(&f);
    let manifest = f.manifest();
    let destination = manifest.items[0].destination.to_path();
    let collision = destination.clone();
    let mut backend = LocalBackend::new(&f, &f.request);
    backend.on_intent = Some((
        f.path(),
        Box::new(move || {
            stdfs::create_dir(&collision).unwrap();
            stdfs::write(collision.join("protected"), b"protected").unwrap();
        }),
    ));
    let mut session = CleanupSession::new(f.request.key().session_id).unwrap();
    assert!(matches!(
        session.execute_quarantine(
            &config,
            f.id,
            &f.request,
            &mut backend,
            &CancellationToken::new()
        ),
        Err(DirectExecutionError::OutcomeUncertain)
    ));
    assert_eq!(backend.active.get(), 0);
    assert_eq!(
        stdfs::read(destination.join("protected")).unwrap(),
        b"protected"
    );
    assert!(
        manifest
            .items
            .iter()
            .all(|item| item.source.to_path().exists())
    );
    let report = f.read().unwrap();
    assert_eq!(report.status(), JournalStatus::NeedsReconciliation);
    assert_eq!(
        states(&report),
        vec![JournalItemState::Uncertain, JournalItemState::Pending]
    );
}

#[test]
fn actual_direct_quarantine_modified_intent_never_authorizes_rename_or_append() {
    let f = Fixture::new();
    let config = configured(&f);
    let journal = f.path();
    let changed = journal.clone();
    let mut backend = LocalBackend::new(&f, &f.request);
    let tampered = Rc::new(std::cell::RefCell::new(Vec::new()));
    let saved = tampered.clone();
    backend.on_intent = Some((
        journal.clone(),
        Box::new(move || {
            let mut bytes = stdfs::read(&changed).unwrap();
            bytes[0] ^= 1;
            stdfs::write(&changed, &bytes).unwrap();
            *saved.borrow_mut() = bytes;
        }),
    ));
    let mut session = CleanupSession::new(f.request.key().session_id).unwrap();
    assert!(
        session
            .execute_quarantine(
                &config,
                f.id,
                &f.request,
                &mut backend,
                &CancellationToken::new()
            )
            .is_err()
    );
    assert_eq!(backend.active.get(), 0);
    assert!(!tampered.borrow().is_empty());
    assert_eq!(stdfs::read(&journal).unwrap(), *tampered.borrow());
    let manifest = f.manifest();
    assert!(
        manifest
            .items
            .iter()
            .all(|item| item.source.to_path().exists() && !item.destination.to_path().exists())
    );
    assert!(f.read().is_err());
}

#[test]
#[ignore = "requires a dedicated non-root process without DAC-bypass privileges"]
fn actual_direct_quarantine_respects_native_unprivileged_write_denial() {
    assert_ne!(rustix::process::geteuid().as_raw(), 0);
    for deny_source in [true, false] {
        let f = Fixture::new();
        let config = configured(&f);
        let first = f.manifest().items[0].source.to_path();
        let denied = if deny_source {
            first.parent().unwrap().to_owned()
        } else {
            f.quarantine.clone()
        };
        let old = stdfs::metadata(&denied).unwrap().permissions();
        stdfs::set_permissions(&denied, stdfs::Permissions::from_mode(0o500)).unwrap();
        let mut session = CleanupSession::new(f.request.key().session_id).unwrap();
        let mut backend = LocalBackend::new(&f, &f.request);
        let result = session.execute_quarantine(
            &config,
            f.id,
            &f.request,
            &mut backend,
            &CancellationToken::new(),
        );
        stdfs::set_permissions(&denied, old).unwrap();
        assert!(matches!(result, Err(DirectExecutionError::Syscall(_))));
        assert_eq!(backend.active.get(), 0);
        let history = f.read().unwrap();
        assert_eq!(history.status(), JournalStatus::Stopped);
        let expected = if deny_source {
            JournalItemState::NotMoved
        } else {
            JournalItemState::Pending
        };
        assert_eq!(states(&history), vec![expected, JournalItemState::Pending]);
        assert_eq!(
            stdfs::read(f.source.join("a/target/artifact")).unwrap(),
            b"alpha"
        );
        assert_eq!(
            stdfs::read(f.source.join("b/target/artifact")).unwrap(),
            b"beta"
        );
        assert!(
            f.manifest()
                .items
                .iter()
                .all(|i| !i.destination.to_path().exists())
        );
    }
}
