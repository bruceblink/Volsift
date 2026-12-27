use super::*;

#[test]
fn cargo_siblings_move_with_independent_receipts() {
    let f = super::super::cargo_fixture::fixture();
    let config = configured(&f);
    let mut session = CleanupSession::new(f.request.key().session_id).unwrap();
    let mut backend = LocalBackend::new(&f, &f.request);
    let manifest = f.manifest();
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
    for item in manifest.items {
        assert!(!item.source.to_path().exists());
        assert!(item.destination.to_path().is_dir());
    }
}
