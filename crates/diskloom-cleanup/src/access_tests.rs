use super::*;
use diskloom_core::{
    CleanupDisposition, Confidence, Finding, FindingCategory, SafetyClass, ScanCompleteness,
    cleanup::CleanupReportState,
};
use std::{
    cell::{Cell, RefCell},
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
};

fn root() -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(r"C:\fixture\selected")
    } else {
        PathBuf::from("/fixture/selected")
    }
}

fn quarantine() -> PathBuf {
    root().parent().unwrap().join("quarantine")
}

fn plan(revision: u64, bytes: u64, intent: CleanupDestination) -> CleanupPlan {
    let root = root();
    let finding = Finding {
        rule_id: "fixture.cleanup".into(),
        path: root.join("target"),
        category: FindingCategory::GeneratedArtifact,
        bytes,
        item_count: 1,
        completeness: ScanCompleteness::Complete,
        confidence: Confidence::High,
        reason: "fake backend only".into(),
        safety_class: SafetyClass::ReviewRequired,
        cleanup_disposition: CleanupDisposition::ReportOnly,
    };
    CleanupPlan::build(
        Some(&root),
        revision,
        CleanupReportState::Complete,
        &[finding],
        &[0],
        intent,
    )
    .unwrap()
}

fn grant(generation: u64) -> GrantRef {
    // Descriptive test ID only. No real scan or write scope is created.
    serde_json::from_value(serde_json::json!({
        "id": "f47ac10b-58cc-4372-a567-0e02b2c3d479",
        "generation": generation,
    }))
    .unwrap()
}

fn request(session_id: Uuid) -> CleanupRequest {
    CleanupRequest::new(
        RequestKey {
            session_id,
            request_id: Uuid::new_v4(),
        },
        grant(1),
        plan(7, 4, CleanupDestination::Quarantine),
    )
    .unwrap()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Select(ScopeRole),
    Confirm,
    Acquire(ScopeRole),
    Release(ScopeRole),
    Inspect(ScopeRole),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Fault {
    #[default]
    None,
    SourceDenied,
    DestinationSelectionCancelled,
    Declined,
    CancelOnConfirmation,
    RevokeOnConfirmation,
    ChangePlanOnConfirmation,
    DestinationDenied,
    DisconnectOnDestination,
    StaleDestination,
    PanicOnDestination,
}

#[derive(Default)]
struct Audit {
    events: RefCell<Vec<Event>>,
    active: Cell<usize>,
    max_active: Cell<usize>,
}

struct FakeLease {
    evidence: ScopeEvidence,
    audit: Rc<Audit>,
}

impl Drop for FakeLease {
    fn drop(&mut self) {
        self.audit
            .events
            .borrow_mut()
            .push(Event::Release(self.evidence.role));
        self.audit
            .active
            .set(self.audit.active.get().checked_sub(1).unwrap());
    }
}

struct FakeBackend {
    live_plan: CleanupPlan,
    live_grant: GrantRef,
    session: Uuid,
    reviewed: bool,
    scan_idle: bool,
    connected: bool,
    source: ScopeEvidence,
    destination: ScopeEvidence,
    cancel: CancellationToken,
    fault: Fault,
    audit: Rc<Audit>,
}

impl FakeBackend {
    fn new(request: &CleanupRequest) -> Self {
        let key = request.key();
        Self {
            live_plan: request.plan().clone(),
            live_grant: request.scan_grant(),
            session: key.session_id,
            reviewed: true,
            scan_idle: true,
            connected: true,
            source: ScopeEvidence {
                key,
                role: ScopeRole::Source,
                path: root(),
                device: 10,
                inode: 20,
            },
            destination: ScopeEvidence {
                key,
                role: ScopeRole::Destination,
                path: quarantine(),
                device: 10,
                inode: 21,
            },
            cancel: CancellationToken::new(),
            fault: Fault::None,
            audit: Rc::new(Audit::default()),
        }
    }

    fn events(&self) -> Vec<Event> {
        self.audit.events.borrow().clone()
    }

    fn assert_released(&self, expected: &[ScopeRole]) {
        assert_eq!(self.audit.active.get(), 0);
        let released: Vec<_> = self
            .events()
            .into_iter()
            .filter_map(|e| match e {
                Event::Release(role) => Some(role),
                _ => None,
            })
            .collect();
        assert_eq!(released, expected);
    }
}

impl WriteScopeBackend for FakeBackend {
    type Selection = ScopeEvidence;
    type Lease = FakeLease;

    fn live_context(&mut self) -> Result<LiveContext<'_>, CleanupAccessError> {
        Ok(LiveContext {
            session_id: self.session,
            plan: &self.live_plan,
            scan_grant: self.live_grant,
            scan_idle: self.scan_idle,
            reviewed: self.reviewed,
            connected: self.connected,
        })
    }

    fn select(
        &mut self,
        _request: &CleanupRequest,
        role: ScopeRole,
    ) -> Result<Self::Selection, CleanupAccessError> {
        self.audit.events.borrow_mut().push(Event::Select(role));
        match (role, self.fault) {
            (ScopeRole::Source, Fault::SourceDenied) => Err(CleanupAccessError::ScopeDenied),
            (ScopeRole::Destination, Fault::DestinationSelectionCancelled) => {
                Err(CleanupAccessError::Cancelled)
            }
            (ScopeRole::Source, _) => Ok(self.source.clone()),
            (ScopeRole::Destination, _) => Ok(self.destination.clone()),
        }
    }

    fn inspect_selection(
        &mut self,
        selection: &Self::Selection,
    ) -> Result<ScopeEvidence, CleanupAccessError> {
        Ok(selection.clone())
    }

    fn final_confirmation(
        &mut self,
        request: &CleanupRequest,
        source: &ScopeEvidence,
        destination: &ScopeEvidence,
    ) -> Result<FinalDecision, CleanupAccessError> {
        assert_eq!(request.plan(), &self.live_plan);
        assert_eq!(source, &self.source);
        assert_eq!(destination, &self.destination);
        self.audit.events.borrow_mut().push(Event::Confirm);
        assert_eq!(self.audit.active.get(), 0);
        match self.fault {
            Fault::Declined => return Ok(FinalDecision::Cancel),
            Fault::CancelOnConfirmation => self.cancel.cancel(),
            Fault::RevokeOnConfirmation => self.live_grant = grant(2),
            Fault::ChangePlanOnConfirmation => {
                self.live_plan = plan(7, 5, CleanupDestination::Quarantine);
            }
            _ => {}
        }
        Ok(FinalDecision::Approve)
    }

    fn acquire(&mut self, selection: Self::Selection) -> Result<Self::Lease, CleanupAccessError> {
        self.audit
            .events
            .borrow_mut()
            .push(Event::Acquire(selection.role));
        if selection.role == ScopeRole::Destination {
            assert_eq!(self.audit.active.get(), 1);
            match self.fault {
                Fault::DestinationDenied => return Err(CleanupAccessError::ScopeDenied),
                Fault::PanicOnDestination => panic!("injected acquisition panic"),
                Fault::DisconnectOnDestination => self.connected = false,
                _ => {}
            }
        }
        let n = self.audit.active.get() + 1;
        self.audit.active.set(n);
        self.audit
            .max_active
            .set(self.audit.max_active.get().max(n));
        Ok(FakeLease {
            evidence: selection,
            audit: self.audit.clone(),
        })
    }

    fn inspect_active(&mut self, lease: &Self::Lease) -> Result<ScopeEvidence, CleanupAccessError> {
        self.audit
            .events
            .borrow_mut()
            .push(Event::Inspect(lease.evidence.role));
        let mut observed = lease.evidence.clone();
        if observed.role == ScopeRole::Destination && self.fault == Fault::StaleDestination {
            observed.inode += 1;
        }
        Ok(observed)
    }
}

fn run(
    session: &mut CleanupSession,
    request: &CleanupRequest,
    backend: &mut FakeBackend,
) -> Result<AuthorizationProbe, CleanupAccessError> {
    let cancellation = backend.cancel.clone();
    session.probe(request, backend, &cancellation)
}

#[test]
fn explicit_selections_confirmation_then_two_scopes_and_reverse_release() {
    let id = Uuid::new_v4();
    let request = request(id);
    let mut session = CleanupSession::new(id).unwrap();
    let mut backend = FakeBackend::new(&request);
    let result = run(&mut session, &request, &mut backend).unwrap();
    assert_eq!(result.key(), request.key());
    assert_eq!(backend.audit.max_active.get(), 2);
    assert_eq!(
        backend.events(),
        vec![
            Event::Select(ScopeRole::Source),
            Event::Select(ScopeRole::Destination),
            Event::Confirm,
            Event::Acquire(ScopeRole::Source),
            Event::Inspect(ScopeRole::Source),
            Event::Acquire(ScopeRole::Destination),
            Event::Inspect(ScopeRole::Source),
            Event::Inspect(ScopeRole::Destination),
            Event::Release(ScopeRole::Destination),
            Event::Release(ScopeRole::Source),
        ]
    );
    backend.assert_released(&[ScopeRole::Destination, ScopeRole::Source]);
    let events = backend.events();
    assert_eq!(
        run(&mut session, &request, &mut backend),
        Err(CleanupAccessError::Replay)
    );
    assert_eq!(backend.events(), events);
}

#[test]
fn absent_live_review_or_idle_scan_is_rejected_before_selection() {
    for case in 0..5 {
        let id = Uuid::new_v4();
        let request = request(id);
        let mut session = CleanupSession::new(id).unwrap();
        let mut backend = FakeBackend::new(&request);
        let expected = match case {
            0 => {
                backend.reviewed = false;
                CleanupAccessError::ScanContextChanged
            }
            1 => {
                backend.scan_idle = false;
                CleanupAccessError::ScanContextChanged
            }
            2 => {
                backend.connected = false;
                CleanupAccessError::Disconnected
            }
            3 => {
                backend.live_grant = grant(2);
                CleanupAccessError::ScanContextChanged
            }
            _ => {
                backend.live_plan = plan(7, 8, CleanupDestination::Quarantine);
                CleanupAccessError::ScanContextChanged
            }
        };
        assert_eq!(run(&mut session, &request, &mut backend), Err(expected));
        assert!(backend.events().is_empty());
        assert_eq!(
            run(&mut session, &request, &mut backend),
            Err(if case == 2 {
                CleanupAccessError::SessionClosed
            } else {
                CleanupAccessError::Replay
            })
        );
    }
}

#[test]
fn wrong_connection_cannot_consume_or_replay_another_connections_request() {
    let id = Uuid::new_v4();
    let request = request(id);
    let mut session = CleanupSession::new(Uuid::new_v4()).unwrap();
    let mut backend = FakeBackend::new(&request);
    assert_eq!(
        run(&mut session, &request, &mut backend),
        Err(CleanupAccessError::SessionMismatch)
    );
    assert!(session.used.is_empty());
    assert!(backend.events().is_empty());
    let mut correct = CleanupSession::new(id).unwrap();
    assert!(run(&mut correct, &request, &mut backend).is_ok());
}

#[test]
fn both_roles_exact_request_and_disjoint_same_device_roots_are_required() {
    for case in 0..8 {
        let id = Uuid::new_v4();
        let request = request(id);
        let mut session = CleanupSession::new(id).unwrap();
        let mut backend = FakeBackend::new(&request);
        let expected = match case {
            0 => {
                backend.source.path = root().parent().unwrap().to_path_buf();
                CleanupAccessError::ScopeMismatch
            }
            1 => {
                backend.destination.role = ScopeRole::Source;
                CleanupAccessError::ScopeMismatch
            }
            2 => {
                backend.destination.key.request_id = Uuid::new_v4();
                CleanupAccessError::ScopeMismatch
            }
            3 => {
                backend.destination.path = root().join("quarantine");
                CleanupAccessError::InvalidRoots
            }
            4 => {
                backend.destination.path = root().parent().unwrap().to_path_buf();
                CleanupAccessError::InvalidRoots
            }
            5 => {
                backend.destination.inode = backend.source.inode;
                CleanupAccessError::InvalidRoots
            }
            6 => {
                backend.destination.device += 1;
                CleanupAccessError::CrossDevice
            }
            _ => {
                backend.destination.path = PathBuf::from("relative");
                CleanupAccessError::InvalidRoots
            }
        };
        assert_eq!(run(&mut session, &request, &mut backend), Err(expected));
        assert!(!backend.events().contains(&Event::Confirm));
        backend.assert_released(&[]);
    }
}

#[test]
fn selection_denial_cancellation_and_changed_context_never_acquire() {
    for (fault, expected) in [
        (Fault::SourceDenied, CleanupAccessError::ScopeDenied),
        (
            Fault::DestinationSelectionCancelled,
            CleanupAccessError::Cancelled,
        ),
        (Fault::Declined, CleanupAccessError::Cancelled),
        (Fault::CancelOnConfirmation, CleanupAccessError::Cancelled),
        (
            Fault::RevokeOnConfirmation,
            CleanupAccessError::ScanContextChanged,
        ),
        (
            Fault::ChangePlanOnConfirmation,
            CleanupAccessError::ScanContextChanged,
        ),
    ] {
        let id = Uuid::new_v4();
        let request = request(id);
        let mut session = CleanupSession::new(id).unwrap();
        let mut backend = FakeBackend::new(&request);
        backend.fault = fault;
        assert_eq!(
            run(&mut session, &request, &mut backend),
            Err(expected),
            "{fault:?}"
        );
        assert!(
            !backend
                .events()
                .iter()
                .any(|e| matches!(e, Event::Acquire(_)))
        );
        backend.assert_released(&[]);
        assert_eq!(
            run(&mut session, &request, &mut backend),
            Err(CleanupAccessError::Replay)
        );
    }
}

#[test]
fn second_acquisition_failure_releases_first_and_consumes_request() {
    let id = Uuid::new_v4();
    let request = request(id);
    let mut session = CleanupSession::new(id).unwrap();
    let mut backend = FakeBackend::new(&request);
    backend.fault = Fault::DestinationDenied;
    assert_eq!(
        run(&mut session, &request, &mut backend),
        Err(CleanupAccessError::ScopeDenied)
    );
    backend.assert_released(&[ScopeRole::Source]);
    assert_eq!(
        run(&mut session, &request, &mut backend),
        Err(CleanupAccessError::Replay)
    );
}

#[test]
fn disconnect_and_stale_identity_with_both_scopes_release_both() {
    for (fault, expected) in [
        (
            Fault::DisconnectOnDestination,
            CleanupAccessError::Disconnected,
        ),
        (Fault::StaleDestination, CleanupAccessError::IdentityChanged),
    ] {
        let id = Uuid::new_v4();
        let request = request(id);
        let mut session = CleanupSession::new(id).unwrap();
        let mut backend = FakeBackend::new(&request);
        backend.fault = fault;
        assert_eq!(run(&mut session, &request, &mut backend), Err(expected));
        assert_eq!(backend.audit.max_active.get(), 2);
        backend.assert_released(&[ScopeRole::Destination, ScopeRole::Source]);
        assert_eq!(
            run(&mut session, &request, &mut backend),
            Err(if fault == Fault::DisconnectOnDestination {
                CleanupAccessError::SessionClosed
            } else {
                CleanupAccessError::Replay
            })
        );
    }
}

#[test]
fn panic_during_second_acquisition_releases_first_and_prevents_retry() {
    let id = Uuid::new_v4();
    let request = request(id);
    let mut session = CleanupSession::new(id).unwrap();
    let mut backend = FakeBackend::new(&request);
    backend.fault = Fault::PanicOnDestination;
    let result = catch_unwind(AssertUnwindSafe(|| {
        run(&mut session, &request, &mut backend)
    }));
    assert!(result.is_err());
    backend.assert_released(&[ScopeRole::Source]);
    assert_eq!(
        run(&mut session, &request, &mut backend),
        Err(CleanupAccessError::Replay)
    );
}

#[test]
fn repeated_probes_release_every_scope_and_reject_every_consumed_id() {
    let id = Uuid::new_v4();
    let mut session = CleanupSession::new(id).unwrap();
    let mut keys = HashSet::new();
    for _ in 0..100 {
        let request = request(id);
        let mut backend = FakeBackend::new(&request);
        assert!(keys.insert(request.key().request_id));
        assert!(run(&mut session, &request, &mut backend).is_ok());
        backend.assert_released(&[ScopeRole::Destination, ScopeRole::Source]);
        assert_eq!(
            run(&mut session, &request, &mut backend),
            Err(CleanupAccessError::Replay)
        );
    }
    assert_eq!(session.used, keys);
}

#[test]
fn bounded_replay_history_fails_closed_without_eviction() {
    let id = Uuid::new_v4();
    let first = request(id);
    let mut session = CleanupSession::new(id).unwrap();
    let mut backend = FakeBackend::new(&first);
    assert!(run(&mut session, &first, &mut backend).is_ok());
    while session.used.len() < MAX_SESSION_REQUESTS {
        session.used.insert(Uuid::new_v4());
    }
    let next = request(id);
    let mut backend = FakeBackend::new(&next);
    assert_eq!(
        run(&mut session, &next, &mut backend),
        Err(CleanupAccessError::SessionExhausted)
    );
    assert!(backend.events().is_empty());
    let mut backend = FakeBackend::new(&first);
    assert_eq!(
        run(&mut session, &first, &mut backend),
        Err(CleanupAccessError::Replay)
    );
    assert_eq!(session.used.len(), MAX_SESSION_REQUESTS);
}

#[test]
fn nil_ids_zero_generation_and_system_trash_are_rejected() {
    let key = RequestKey {
        session_id: Uuid::new_v4(),
        request_id: Uuid::new_v4(),
    };
    assert_eq!(
        CleanupRequest::new(key, grant(1), plan(7, 4, CleanupDestination::SystemTrash)),
        Err(CleanupAccessError::UnsupportedIntent)
    );
    assert_eq!(
        CleanupRequest::new(key, grant(0), plan(7, 4, CleanupDestination::Quarantine)),
        Err(CleanupAccessError::InvalidRequest)
    );
    for key in [
        RequestKey {
            session_id: Uuid::nil(),
            ..key
        },
        RequestKey {
            request_id: Uuid::nil(),
            ..key
        },
    ] {
        assert_eq!(
            CleanupRequest::new(key, grant(1), plan(7, 4, CleanupDestination::Quarantine)),
            Err(CleanupAccessError::InvalidRequest)
        );
    }
}

#[test]
fn disconnected_session_stays_closed_even_if_backend_reports_connected_again() {
    let id = Uuid::new_v4();
    let first = request(id);
    let mut session = CleanupSession::new(id).unwrap();
    let mut backend = FakeBackend::new(&first);
    backend.fault = Fault::DisconnectOnDestination;
    assert_eq!(
        run(&mut session, &first, &mut backend),
        Err(CleanupAccessError::Disconnected)
    );
    backend.assert_released(&[ScopeRole::Destination, ScopeRole::Source]);

    let second = request(id);
    let mut reconnected = FakeBackend::new(&second);
    assert_eq!(
        run(&mut session, &second, &mut reconnected),
        Err(CleanupAccessError::SessionClosed)
    );
    assert!(reconnected.events().is_empty());

    let new_id = Uuid::new_v4();
    let third = request(new_id);
    let mut fresh = CleanupSession::new(new_id).unwrap();
    let mut backend = FakeBackend::new(&third);
    assert!(run(&mut fresh, &third, &mut backend).is_ok());
    fresh.close();
    assert_eq!(
        run(&mut fresh, &third, &mut backend),
        Err(CleanupAccessError::SessionClosed)
    );
}

#[test]
fn oversized_plan_rejected_before_backend_interaction() {
    let root = root();
    let sample = plan(7, 4, CleanupDestination::Quarantine).entries()[0]
        .finding()
        .clone();
    let findings: Vec<_> = (0..=MAX_REQUEST_ENTRIES)
        .map(|i| {
            let mut finding = sample.clone();
            finding.path = root.join(format!("target-{i}"));
            finding
        })
        .collect();
    let indices: Vec<_> = (0..findings.len()).collect();
    let oversized = CleanupPlan::build(
        Some(&root),
        7,
        CleanupReportState::Complete,
        &findings,
        &indices,
        CleanupDestination::Quarantine,
    )
    .unwrap();
    assert_eq!(
        CleanupRequest::new(
            RequestKey {
                session_id: Uuid::new_v4(),
                request_id: Uuid::new_v4()
            },
            grant(1),
            oversized,
        ),
        Err(CleanupAccessError::InvalidRequest)
    );
}
