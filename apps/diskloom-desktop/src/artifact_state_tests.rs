//! Report scope, historical values, and cleanup isolation.
use super::{DiskloomApp, ScanCompleteness, ScanEvent};
use diskloom_core::cleanup::CleanupReportState;
use diskloom_core::{
    CleanupDisposition, Confidence, Finding, FindingCategory, IncompleteReason, SafetyClass,
};
use diskloom_scanner::ArtifactScan;
use std::path::PathBuf;

fn root() -> PathBuf {
    #[cfg(windows)]
    {
        PathBuf::from(r"C:\fixture")
    }
    #[cfg(not(windows))]
    {
        PathBuf::from("/fixture")
    }
}

fn artifact(name: &str, pending: bool) -> Finding {
    let mut completeness = ScanCompleteness::Complete;
    if pending {
        completeness.mark(IncompleteReason::ArtifactPending);
    }
    Finding {
        rule_id: if name == "target" {
            "rust.target"
        } else {
            "js.node_modules"
        }
        .into(),
        path: root().join(name),
        category: FindingCategory::GeneratedArtifact,
        bytes: if pending { 0 } else { 4096 },
        item_count: 1,
        completeness,
        confidence: Confidence::High,
        reason: "fixture".into(),
        safety_class: SafetyClass::ReviewRequired,
        cleanup_disposition: CleanupDisposition::ReportOnly,
    }
}

fn finish(app: &mut DiskloomApp, findings: Vec<Finding>, pending: bool) {
    app.apply_event(ScanEvent::Started { root: root() });
    let count = findings.len();
    for finding in findings {
        app.apply_event(ScanEvent::Finding(finding));
    }
    let mut completeness = ScanCompleteness::Complete;
    if pending {
        completeness.mark(IncompleteReason::ArtifactPending);
    }
    app.apply_event(ScanEvent::Completed {
        entries: 5,
        findings: count as u64,
        completeness,
    });
    app.finish_scan(Ok(()));
}

#[test]
fn quick_and_one_never_authorize_review_and_retain_only_same_scope_history() {
    let mut app = DiskloomApp::new();
    app.select_root(root());
    app.prepare_scan().unwrap();
    finish(
        &mut app,
        vec![artifact("target", false), artifact("node_modules", false)],
        false,
    );
    app.update_cleanup_selection(0);
    assert!(app.begin_cleanup_review().is_some());

    app.prepare_artifact_scan(ArtifactScan::Quick).unwrap();
    finish(
        &mut app,
        vec![artifact("target", true), artifact("node_modules", true)],
        true,
    );
    assert!(app.summary_report());
    assert!(app.cleanup_selected.is_empty());
    assert_eq!(app.cleanup_report_state(), CleanupReportState::Unavailable);
    app.update_cleanup_selection(0);
    assert!(app.cleanup_selected.is_empty());
    assert!(app.begin_cleanup_review().is_none());
    assert!(app.previous_artifact_size(0).unwrap().contains("待核验"));

    app.prepare_artifact_scan(ArtifactScan::One(root().join("target")))
        .unwrap();
    finish(
        &mut app,
        vec![artifact("target", false), artifact("node_modules", true)],
        true,
    );
    assert!(app.summary_report());
    assert!(app.previous_artifact_size(0).is_none());
    assert!(app.previous_artifact_size(1).is_some());
    assert!(app.begin_cleanup_review().is_none());
    app.select_root(root().join("other"));
    assert!(app.previous_artifact_size(1).is_none());
}

#[test]
fn failures_cancellation_and_settings_changes_discard_history() {
    let mut app = DiskloomApp::new();
    app.select_root(root());
    app.prepare_scan().unwrap();
    finish(&mut app, vec![artifact("target", false)], false);
    app.prepare_artifact_scan(ArtifactScan::Quick).unwrap();
    app.fail_scan("failed".into());
    assert!(app.previous_artifact_size(0).is_none());
    app.invalidate_artifact_history();
    assert!(app.previous_artifact_size(0).is_none());
}

#[test]
fn skipped_unrelated_directories_do_not_block_single_artifact_measurement() {
    let mut app = DiskloomApp::new();
    app.select_root(root());
    app.prepare_scan().unwrap();
    finish(&mut app, vec![artifact("target", false)], false);
    app.prepare_artifact_scan(ArtifactScan::Quick).unwrap();
    app.apply_event(ScanEvent::Started { root: root() });
    app.apply_event(ScanEvent::Finding(artifact("target", true)));
    let mut completeness = ScanCompleteness::Complete;
    completeness.mark(IncompleteReason::ArtifactPending);
    completeness.mark(IncompleteReason::IoError);
    app.apply_event(ScanEvent::Completed {
        entries: 5,
        findings: 1,
        completeness,
    });
    app.finish_scan(Ok(()));
    assert!(app.artifact_measurement_allowed());
    assert!(app.previous_artifact_size(0).is_none());
    assert!(app.begin_cleanup_review().is_none());
    assert!(
        app.prepare_artifact_scan(ArtifactScan::One(root().join("target")))
            .is_some()
    );
}

fn scan_report(app: &mut DiskloomApp, purpose: ArtifactScan, cancel: bool) {
    use diskloom_core::usage::TreeLimits;
    use diskloom_scanner::scan_artifacts_with_tree;

    let (request, control) = app.prepare_artifact_scan(purpose.clone()).unwrap();
    let token = app.artifact_report_token();
    if cancel {
        control.cancel();
    }
    let tree = scan_artifacts_with_tree(
        &request,
        &control,
        TreeLimits::default(),
        &purpose,
        |event| {
            app.apply_event(event);
        },
    );
    app.finish_scan_with_tree(token, tree.map_err(|error| error.to_string()));
}

#[test]
fn real_quick_one_and_full_reports_require_fresh_cleanup_selection() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let project = root.join("project");
    let target = project.join("target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(project.join("Cargo.toml"), b"[package]\n").unwrap();
    std::fs::write(target.join("artifact"), b"123456").unwrap();

    let mut app = DiskloomApp::new();
    app.select_root(root.clone());
    scan_report(&mut app, ArtifactScan::Quick, false);
    assert_eq!(app.findings.len(), 1);
    assert!(app.findings[0].artifact_pending());
    assert!(app.previous_artifact_size(0).is_none());
    let quick_token = app.artifact_report_token();
    assert!(quick_token.is_some());

    scan_report(&mut app, ArtifactScan::One(target.clone()), false);
    assert_ne!(app.artifact_report_token(), quick_token);
    assert_eq!(app.findings[0].bytes, 6);
    assert!(!app.findings[0].artifact_pending());
    assert!(app.summary_report());
    app.update_cleanup_selection(0);
    assert!(app.cleanup_selected.is_empty());
    assert!(app.begin_cleanup_review().is_none());

    scan_report(&mut app, ArtifactScan::All, false);
    assert!(!app.summary_report());
    assert!(app.cleanup_selected.is_empty());
    app.update_cleanup_selection(0);
    assert!(app.begin_cleanup_review().is_some());
    scan_report(&mut app, ArtifactScan::Quick, false);
    assert!(app.cleanup_selected.is_empty());
    assert!(app.cleanup_review.plan.is_none());
    assert!(app.previous_artifact_size(0).is_some());

    app.set_hidden_policy(false);
    app.set_hidden_policy(true);
    assert!(app.previous_artifact_size(0).is_none());
    assert!(!app.artifact_measurement_allowed());
    assert!(app.can_start_scan());
    assert!(
        app.artifact_report_token().is_none(),
        "stale scope is still actionable"
    );
    scan_report(&mut app, ArtifactScan::Quick, false);
    assert!(app.artifact_report_token().is_some());
    assert_ne!(app.artifact_report_token(), quick_token);
    scan_report(&mut app, ArtifactScan::One(target), false);
    scan_report(&mut app, ArtifactScan::Quick, false);
    assert!(app.previous_artifact_size(0).is_some());
    scan_report(&mut app, ArtifactScan::Quick, true);
    assert!(app.previous_artifact_size(0).is_none());
    app.select_root(root.join("other"));
    assert!(app.previous_artifact_size(0).is_none());
}

#[test]
fn quick_scan_does_not_revive_a_removed_projects_old_size() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let marker = root.join("Cargo.toml");
    let target = root.join("target");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(&marker, b"[package]\n").unwrap();
    std::fs::write(target.join("payload"), b"data").unwrap();
    let mut app = DiskloomApp::new();
    app.select_root(root);
    scan_report(&mut app, ArtifactScan::Quick, false);
    scan_report(&mut app, ArtifactScan::One(target.clone()), false);
    assert_eq!(app.findings[0].bytes, 4);
    scan_report(&mut app, ArtifactScan::Quick, false);
    assert!(app.previous_artifact_size(0).unwrap().contains("待核验"));

    // The same path becomes ordinary, then a project again in this session.
    std::fs::remove_file(&marker).unwrap();
    scan_report(&mut app, ArtifactScan::Quick, false);
    assert!(app.findings.is_empty());
    std::fs::remove_file(target.join("payload")).unwrap();
    std::fs::write(marker, b"[package]\n").unwrap();
    scan_report(&mut app, ArtifactScan::Quick, false);
    assert_eq!(app.findings.len(), 1);
    assert!(app.previous_artifact_size(0).is_none());
    assert_eq!(DiskloomApp::finding_size_label(&app.findings[0]), "待统计");
    assert!(app.begin_cleanup_review().is_none());

    scan_report(&mut app, ArtifactScan::One(target), false);
    assert_eq!(app.findings[0].bytes, 0);
    assert!(!app.findings[0].artifact_pending());
    assert_ne!(DiskloomApp::finding_size_label(&app.findings[0]), "待统计");
    assert!(app.begin_cleanup_review().is_none());
}

#[cfg(unix)]
#[test]
#[ignore = "requires an unprivileged Unix account and a permission-enforcing temporary filesystem"]
fn restricted_rescan_revokes_previous_review_until_fresh_selection() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let target = root.join("target");
    let restricted = root.join("restricted");
    fs::create_dir(&target).unwrap();
    fs::create_dir(&restricted).unwrap();
    fs::write(root.join("Cargo.toml"), b"[package]\n").unwrap();
    fs::write(target.join("payload"), b"data").unwrap();

    let mut app = DiskloomApp::new();
    app.select_root(root);
    scan_report(&mut app, ArtifactScan::All, false);
    app.update_cleanup_selection(0);
    let old = app.begin_cleanup_review().expect("initial review");

    let original = fs::metadata(&restricted).unwrap().permissions();
    fs::set_permissions(&restricted, fs::Permissions::from_mode(0o000)).unwrap();
    let denied = fs::read_dir(&restricted).unwrap_err();
    assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
    scan_report(&mut app, ArtifactScan::All, false);
    assert_eq!(app.cleanup_report_state(), CleanupReportState::Partial);
    assert!(app.cleanup_selected.is_empty());
    assert!(!app.findings[0].artifact_pending());
    assert!(!app.confirm_cleanup_review(old));
    app.update_cleanup_selection(0);
    assert!(!app.cleanup_assessment().can_confirm());
    assert!(app.begin_cleanup_review().is_none());

    // Only a pending artifact offers single-item measurement.
    scan_report(&mut app, ArtifactScan::Quick, false);
    assert!(
        matches!(&app.scan_completeness, Some(ScanCompleteness::Partial { reasons })
        if reasons.contains(&IncompleteReason::IoError))
    );
    assert!(app.findings[0].artifact_pending());
    assert!(app.artifact_measurement_allowed());
    assert!(app.previous_artifact_size(0).is_none());
    scan_report(&mut app, ArtifactScan::One(target.clone()), false);
    fs::set_permissions(&restricted, original).unwrap();
    assert_eq!(app.findings[0].bytes, 4);
    assert!(!app.cleanup_assessment().can_confirm());
    scan_report(&mut app, ArtifactScan::All, false);
    assert!(app.cleanup_selected.is_empty());
    assert!(!app.confirm_cleanup_review(old));
    app.update_cleanup_selection(0);
    assert!(app.begin_cleanup_review().is_some_and(|new| new != old));
    assert_eq!(fs::read(target.join("payload")).unwrap(), b"data");
}
