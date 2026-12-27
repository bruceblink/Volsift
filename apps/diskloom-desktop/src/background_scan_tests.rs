use super::*;
use std::fs;

#[test]
fn saved_scope_scan_preserves_report_and_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let project = root.join("project");
    let target = project.join("target");
    fs::create_dir_all(&target).unwrap();
    fs::write(project.join("Cargo.toml"), b"[package]\n").unwrap();
    fs::write(target.join("artifact"), b"test data").unwrap();
    let scope = SavedScope::from_path(&root).unwrap();
    let preferences = Preferences::draft(
        32,
        200_000,
        true,
        Some(scope.clone()),
        Default::default(),
        true,
    );
    let report = scan_saved_scope(scope, preferences, &ScanControl::new()).unwrap();
    assert!(report.completeness.is_complete());
    assert_eq!(report.count, report.findings.len());
    assert!(report.count > 0);
    assert!(report.tree.is_some());
    assert!(!report.timing.is_running());
    assert_eq!(fs::read(target.join("artifact")).unwrap(), b"test data");
}

#[test]
fn cancelled_or_missing_scope_never_produces_a_report() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let scope = SavedScope::from_path(&root).unwrap();
    let preferences = Preferences::draft(
        32,
        200_000,
        true,
        Some(scope.clone()),
        Default::default(),
        true,
    );
    let control = ScanControl::new();
    control.cancel();
    assert!(scan_saved_scope(scope, preferences.clone(), &control).is_err());
    let missing = SavedScope::from_path(&root.join("missing")).unwrap();
    assert!(scan_saved_scope(missing, preferences, &ScanControl::new()).is_err());
}
