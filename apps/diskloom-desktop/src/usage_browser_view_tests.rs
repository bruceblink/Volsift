use super::*;
use diskloom_core::{
    CleanupDisposition, Confidence, Finding, FindingCategory, SafetyClass, ScanCompleteness,
    usage::{TreeLimits, TreeReason, UsageBuilder},
};
use std::{ffi::OsStr, path::PathBuf};

#[test]
fn pending_artifact_size_is_not_an_empty_directory() {
    let info = TargetInfo {
        name: "node_modules".into(),
        kind: "目录",
        bytes: 0,
        partial: true,
        artifact_pending: true,
        detail: String::new(),
        path: None,
        candidate: None,
    };
    assert_eq!(info.size(), "待统计");
}

#[test]
fn current_report_guard_rejects_replaced_roots_and_preserves_cleanup_review() {
    let mut app = DiskloomApp::new();
    let root = PathBuf::from("/fixture/tree");
    app.select_root(root.clone());
    let mut b = UsageBuilder::new(&root, 10, TreeLimits::default()).unwrap();
    let rid = b.root_id();
    b.enumerated(rid);
    let dir = b
        .push(rid, OsStr::new(".cache"), UsageKind::Directory, None)
        .unwrap();
    b.enumerated(dir);
    b.associate(dir, 0);
    b.push(dir, OsStr::new("artifact"), UsageKind::File, Some(12))
        .unwrap();
    let missing = b
        .push(rid, OsStr::new("unknown"), UsageKind::Directory, None)
        .unwrap();
    b.mark(missing, TreeReason::IoError);
    let tree = Arc::new(b.finish());
    app.findings.push(Finding {
        rule_id: "fixture".into(),
        path: root.join(".cache"),
        category: FindingCategory::ToolCache,
        bytes: 12,
        item_count: 1,
        completeness: ScanCompleteness::Complete,
        confidence: Confidence::High,
        reason: "fixture".into(),
        safety_class: SafetyClass::ReviewRequired,
        cleanup_disposition: CleanupDisposition::ReportOnly,
    });
    let version = app.usage_snapshot.token().unwrap();
    app.usage_snapshot.commit(
        super::super::UsageSnapshot {
            report_version: version,
            tree: tree.clone(),
        },
        Some(&root),
    );
    app.usage_browser.sync(version, &tree, 300.0);
    let token = app.usage_browser.token().unwrap();
    assert!(app.usage_context(token).is_some());
    assert_eq!(
        app.usage_browser
            .candidate_index(&tree, &app.findings, Target::Node(dir)),
        Some(0)
    );
    assert_eq!(
        app.usage_browser
            .candidate_index(&tree, &app.findings, Target::Node(missing)),
        None
    );
    assert_eq!(
        app.usage_browser
            .candidate_index(&tree, &app.findings, Target::Other(rid)),
        None
    );
    let info = app.target_info(&tree, Target::Node(missing)).unwrap();
    assert_eq!(info.size(), "未知");
    assert_eq!(
        app.target_share(&tree, info.bytes, info.partial),
        "占比不可用"
    );

    app.scan_completeness = Some(ScanCompleteness::Complete);
    app.update_cleanup_selection(0);
    let selected = app.cleanup_selected.clone();
    let review = app.begin_cleanup_review().unwrap();
    assert!(app.confirm_cleanup_review(review));
    app.usage_browser.activate(&tree, Target::Node(dir));
    assert_eq!(app.cleanup_selected, selected);
    assert!(app.cleanup_plan_is_current());
    assert!(app.cleanup_review.confirmed);
    assert_eq!(app.cleanup_review.revision, Some(review));
    assert!(app.usage_context(token).is_none());
    let next = app.usage_browser.token().unwrap();
    assert!(app.usage_context(next).is_some());
    app.findings[0].path = root.join("other");
    assert_eq!(
        app.usage_browser
            .candidate_index(&tree, &app.findings, Target::Node(dir)),
        None
    );
    app.active_page = "findings".into();
    assert!(app.usage_context(next).is_none());
    app.active_page = "overview".into();
    app.select_root(PathBuf::from("/fixture/replacement"));
    assert!(app.usage_context(next).is_none());
    assert!(app.usage_browser.token().is_none());
}
