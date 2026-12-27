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

#[test]
fn measured_artifact_navigation_keeps_summary_leaf_and_ordinary_file_distinct() {
    use diskloom_core::ScanRequest;
    use diskloom_scanner::{ArtifactScan, ScanControl, scan_artifacts_with_tree};
    use std::fs;

    // The native acceptance fixture follows the same real scanner contract.
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let project = root.join("project");
    let secondary = project.join("z-secondary");
    fs::create_dir_all(project.join("target")).unwrap();
    fs::create_dir_all(secondary.join("target")).unwrap();
    fs::write(project.join("Cargo.toml"), "[package]\nname='fixture'\n").unwrap();
    fs::write(
        secondary.join("Cargo.toml"),
        "[package]\nname='secondary'\n",
    )
    .unwrap();
    fs::write(project.join("target/artifact.bin"), vec![b'x'; 8192]).unwrap();
    fs::write(secondary.join("target/artifact.bin"), vec![b'y'; 1024]).unwrap();
    fs::write(secondary.join("navigation.bin"), vec![b'z'; 3072]).unwrap();
    for index in 0..120 {
        fs::write(root.join(format!("small-{index:03}")), b"x").unwrap();
    }
    let tree = scan_artifacts_with_tree(
        &ScanRequest::new(vec![root]),
        &ScanControl::new(),
        TreeLimits::default(),
        &ArtifactScan::All,
        |_| {},
    )
    .unwrap()
    .unwrap();

    let mut browser = super::super::usage_browser::UsageBrowser::default();
    browser.sync(1, &tree, 280.0);
    let select_down = |browser: &mut super::super::usage_browser::UsageBrowser, name| {
        assert!(browser.move_selection(&tree, true));
        let selected = browser.selected().unwrap();
        assert_eq!(target_name(&tree, selected), name);
        selected
    };

    let project = select_down(&mut browser, "project");
    assert!(browser.activate(&tree, project));
    let target = select_down(&mut browser, "target");
    assert!(browser.activate(&tree, target));
    let summary = browser.focus().unwrap();
    assert!(tree.node(summary).unwrap().is_artifact_summary());
    assert_eq!(browser.row_count(), 0);
    assert!(tree.children(summary).next().is_none());
    assert!(!browser.move_selection(&tree, true));
    assert_eq!(browser.selected(), None);
    assert!(browser.back(&tree));

    select_down(&mut browser, "target");
    let secondary = select_down(&mut browser, "z-secondary");
    assert_eq!(browser.selected_page_row(&tree), Some(1));
    assert!(browser.activate(&tree, secondary));
    assert!(
        !tree
            .node(browser.focus().unwrap())
            .unwrap()
            .is_artifact_summary()
    );
    let file = select_down(&mut browser, "navigation.bin");
    assert_eq!(browser.selected_page_row(&tree), Some(0));
    assert!(matches!(file, Target::Node(id) if tree.node(id).unwrap().kind() == UsageKind::File));
    assert!(browser.back(&tree));
    select_down(&mut browser, "target");
    assert!(browser.back(&tree));
    assert_eq!(browser.focus(), Some(tree.root_id()));
}
