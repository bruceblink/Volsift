use super::*;

#[test]
fn cargo_cache_restores_after_a_sibling_move() {
    let f = super::super::super::cargo_fixture::fixture();
    let (source, destination) = attempted_fixture(&f, true);
    let review = reviewed(&f);
    let req = restore_request(&review);
    let mut session = CleanupSession::new(req.authorization().key().session_id).unwrap();
    let mut backend = Backend::new(&f, req.authorization());
    let attempt = session
        .prepare_restore(&f.store, &req, &mut backend, &CancellationToken::new())
        .unwrap();
    let pending = attempt.begin().unwrap();
    move_back(&source, &destination);
    assert_eq!(pending.finish().unwrap(), RestoreOutcome::ObservedRestored);
    assert!(source.is_dir() && !destination.exists());
}
