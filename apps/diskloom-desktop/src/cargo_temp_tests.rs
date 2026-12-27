use std::path::PathBuf;

use diskloom_core::cleanup::CleanupDestination;

use super::CargoTempState;
use crate::DiskloomApp;

#[test]
fn cargo_controls_follow_the_report_when_a_directory_tree_is_available() {
    use super::CargoTempPlacement;

    assert_eq!(
        CargoTempPlacement::for_report(false),
        CargoTempPlacement::BeforeReport
    );
    assert_eq!(
        CargoTempPlacement::for_report(true),
        CargoTempPlacement::AfterReport
    );
}

#[test]
fn regular_selection_clears_cargo_mode_even_for_the_same_path() {
    let root = PathBuf::from("/private/tmp/keylo-example/target");
    let mut app = DiskloomApp::new();
    app.select_root(root.clone());
    app.cargo_temp
        .set_selected(root.clone(), app.cleanup_review.destination);
    app.set_cleanup_destination(CleanupDestination::SystemTrash);
    assert!(app.cargo_temp.matches(&root));
    app.select_root(root.clone());
    assert!(!app.cargo_temp.matches(&root));
    assert_eq!(app.root_path.as_ref(), Some(&root));
    assert_eq!(
        app.cleanup_review.destination,
        CleanupDestination::Quarantine
    );
}

#[test]
fn cargo_mode_never_applies_to_a_different_root() {
    let mut state = CargoTempState::default();
    let root = PathBuf::from("/private/tmp/keylo-example/target");
    state.set_selected(root.clone(), CleanupDestination::Quarantine);
    assert!(state.matches(&root));
    assert!(!state.matches(&root.join("debug")));
    assert_eq!(state.clear_selected(), Some(CleanupDestination::Quarantine));
    assert!(!state.matches(&root));
}

#[test]
fn result_pages_are_bounded_and_cannot_select_an_absent_page() {
    let mut state = CargoTempState {
        roots: (0..23)
            .map(|i| PathBuf::from(format!("/tmp/{i}")))
            .collect(),
        ..CargoTempState::default()
    };
    assert_eq!(state.page_bounds(), 0..10);
    assert!(state.set_page(2));
    assert_eq!(state.page_bounds(), 20..23);
    assert!(!state.set_page(3));
    assert_eq!(state.page_bounds(), 20..23);
}

#[test]
fn cargo_scan_includes_hidden_cache_entries_without_changing_normal_settings() {
    let root = PathBuf::from("/private/tmp/keylo-example/target");
    let mut app = DiskloomApp::new();
    app.select_root(root.clone());
    app.include_hidden = false;
    app.cargo_temp
        .set_selected(root, CleanupDestination::Quarantine);
    assert!(
        app.prepare_artifact_scan(diskloom_scanner::ArtifactScan::Quick)
            .is_none()
    );
    assert!(!app.scanning);
    let (request, _) = app.prepare_scan().unwrap();
    assert!(request.include_hidden);
    assert!(app.frozen_limits.unwrap().include_hidden);
    assert!(!app.include_hidden);
}
