use super::*;
use diskloom_core::usage::{TreeReason, UsageNodeId};

fn run(root: &Path, mode: ArtifactScan) -> (DiskUsageTree, Vec<ScanEvent>) {
    let mut events = Vec::new();
    let tree = scan_artifacts_with_tree(
        &ScanRequest::new(vec![root.to_owned()]),
        &ScanControl::new(),
        TreeLimits::default(),
        &mode,
        |event| events.push(event),
    )
    .unwrap()
    .unwrap();
    (tree, events)
}

fn findings(events: &[ScanEvent]) -> Vec<&Finding> {
    events
        .iter()
        .filter_map(|event| match event {
            ScanEvent::Finding(finding) => Some(finding),
            _ => None,
        })
        .collect()
}

fn child(tree: &DiskUsageTree, parent: UsageNodeId, name: &str) -> UsageNodeId {
    tree.children(parent)
        .find(|id| tree.node(*id).unwrap().name() == name)
        .unwrap()
}

#[test]
fn quick_one_and_all_keep_only_artifact_summaries() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("project/node_modules/sub")).unwrap();
    fs::create_dir(root.join("project/target")).unwrap();
    fs::write(root.join("project/package.json"), b"").unwrap();
    fs::write(root.join("project/Cargo.toml"), b"").unwrap();
    fs::write(root.join("project/node_modules/sub/file"), b"abc").unwrap();
    let (quick, events) = run(&root, ArtifactScan::Quick);
    let found = findings(&events);
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|f| f.artifact_pending()));
    assert!(
        matches!(events.last(), Some(ScanEvent::Completed { entries: 5, completeness, .. })
        if !completeness.is_complete())
    );
    let project = child(&quick, quick.root_id(), "project");
    let modules = child(&quick, project, "node_modules");
    let node = quick.node(modules).unwrap();
    assert!(node.is_artifact_summary());
    assert!(node.completeness().contains(TreeReason::ArtifactPending));
    assert_eq!(node.total_bytes(), None);
    assert_eq!(quick.children(modules).count(), 0);
    let (one, events) = run(&root, ArtifactScan::One(root.join("project/node_modules")));
    let found = findings(&events);
    assert_eq!(
        found
            .iter()
            .find(|f| f.path.ends_with("node_modules"))
            .unwrap()
            .bytes,
        3
    );
    assert!(
        !found
            .iter()
            .find(|f| f.path.ends_with("node_modules"))
            .unwrap()
            .artifact_pending()
    );
    assert!(
        found
            .iter()
            .find(|f| f.path.ends_with("target"))
            .unwrap()
            .artifact_pending()
    );
    let project = child(&one, one.root_id(), "project");
    assert_eq!(
        one.node(child(&one, project, "node_modules"))
            .unwrap()
            .total_bytes(),
        Some(3)
    );
    let (all, events) = run(&root, ArtifactScan::All);
    assert!(
        findings(&events)
            .iter()
            .all(|f| f.completeness.is_complete())
    );
    assert!(matches!(
        events.last(),
        Some(ScanEvent::Completed {
            completeness: ScanCompleteness::Complete,
            ..
        })
    ));
    let project = child(&all, all.root_id(), "project");
    let modules = child(&all, project, "node_modules");
    assert!(all.node(modules).unwrap().is_artifact_summary());
    assert_eq!(all.children(modules).count(), 0);
    assert_eq!(all.node(all.root_id()).unwrap().total_bytes(), Some(3));
    for tree in [&quick, &one, &all] {
        let ranking = tree.largest_files(10);
        assert_eq!(ranking.omitted, 0);
        let mut paths: Vec<_> = ranking
            .files
            .into_iter()
            .map(|id| tree.path(id).unwrap())
            .collect();
        paths.sort();
        assert_eq!(
            paths,
            [
                root.join("project/Cargo.toml"),
                root.join("project/package.json")
            ]
        );
    }
}

#[test]
fn fake_markers_do_not_hide_ordinary_directories() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("package.json")).unwrap();
    fs::create_dir_all(root.join("node_modules/deep")).unwrap();
    fs::write(root.join("node_modules/deep/file"), b"abc").unwrap();
    let (tree, events) = run(&root, ArtifactScan::Quick);
    assert!(findings(&events).is_empty());
    let modules = child(&tree, tree.root_id(), "node_modules");
    assert!(!tree.node(modules).unwrap().is_artifact_summary());
    assert_eq!(tree.node(tree.root_id()).unwrap().total_bytes(), Some(3));
}

#[test]
fn generic_candidates_do_not_expand_or_duplicate_nested_artifacts() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let project = root.join("Cache/project");
    fs::create_dir_all(project.join("node_modules/deep")).unwrap();
    fs::write(project.join("package.json"), b"").unwrap();
    fs::write(root.join("Cache/ordinary"), b"xy").unwrap();
    fs::write(project.join("node_modules/deep/file"), b"abc").unwrap();
    for mode in [ArtifactScan::Quick, ArtifactScan::All] {
        let (tree, events) = run(&root, mode.clone());
        let found = findings(&events);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, project.join("node_modules"));
        let cache = child(&tree, tree.root_id(), "Cache");
        let project = child(&tree, cache, "project");
        let modules = child(&tree, project, "node_modules");
        assert!(tree.node(modules).unwrap().is_artifact_summary());
        assert_eq!(tree.children(modules).count(), 0);
        assert_eq!(
            tree.node(tree.root_id()).unwrap().measured_bytes(),
            if matches!(mode, ArtifactScan::All) {
                5
            } else {
                2
            }
        );
        assert_eq!(
            tree.node(tree.root_id()).unwrap().total_bytes(),
            matches!(mode, ArtifactScan::All).then_some(5)
        );
    }
}

#[test]
fn symlink_markers_do_not_hide_directories() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("target")).unwrap();
    fs::write(root.join("real"), b"").unwrap();
    symlink(root.join("real"), root.join("Cargo.toml")).unwrap();
    fs::write(root.join("target/output"), b"abc").unwrap();
    let (tree, events) = run(&root, ArtifactScan::Quick);
    assert!(findings(&events).is_empty());
    let target = child(&tree, tree.root_id(), "target");
    assert!(!tree.node(target).unwrap().is_artifact_summary());
    assert_eq!(tree.node(target).unwrap().total_bytes(), Some(3));
}

#[cfg(target_os = "linux")]
#[test]
fn one_matches_native_paths_without_lossy_collisions() {
    use std::{ffi::OsString, os::unix::ffi::OsStringExt};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let first = root.join(OsString::from_vec(vec![b'p', 0xfe]));
    let second = root.join(OsString::from_vec(vec![b'p', 0xff]));
    for project in [&first, &second] {
        fs::create_dir_all(project.join("target")).unwrap();
        fs::write(project.join("Cargo.toml"), b"").unwrap();
        fs::write(project.join("target/file"), b"abc").unwrap();
    }
    let (_, events) = run(&root, ArtifactScan::One(first.join("target")));
    let found = findings(&events);
    assert_eq!(found.len(), 2);
    assert!(
        !found
            .iter()
            .find(|f| f.path == first.join("target"))
            .unwrap()
            .artifact_pending()
    );
    assert!(
        found
            .iter()
            .find(|f| f.path == second.join("target"))
            .unwrap()
            .artifact_pending()
    );
}

#[test]
fn zero_is_known_only_after_measurement_and_hardlinks_use_path_weights_in_tree() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("target")).unwrap();
    fs::write(root.join("Cargo.toml"), b"").unwrap();
    let (quick, _) = run(&root, ArtifactScan::Quick);
    assert_eq!(
        quick
            .node(child(&quick, quick.root_id(), "target"))
            .unwrap()
            .total_bytes(),
        None
    );
    let (empty, events) = run(&root, ArtifactScan::All);
    assert_eq!(
        empty
            .node(child(&empty, empty.root_id(), "target"))
            .unwrap()
            .total_bytes(),
        Some(0)
    );
    assert_eq!(findings(&events)[0].bytes, 0);
    assert!(!findings(&events)[0].artifact_pending());
    fs::write(root.join("target/a"), b"abcd").unwrap();
    fs::hard_link(root.join("target/a"), root.join("target/b")).unwrap();
    let (tree, events) = run(&root, ArtifactScan::All);
    assert_eq!(findings(&events)[0].bytes, 4);
    assert_eq!(findings(&events)[0].item_count, 2);
    let target = child(&tree, tree.root_id(), "target");
    assert_eq!(tree.node(target).unwrap().total_bytes(), Some(8));
    assert_eq!(tree.node(tree.root_id()).unwrap().total_bytes(), Some(8));
    let (_, explicit) = run(&root.join("target"), ArtifactScan::Quick);
    assert!(findings(&explicit).is_empty());
    assert!(matches!(
        explicit.last(),
        Some(ScanEvent::Completed { entries: 2, .. })
    ));
}

#[test]
fn artifact_measurement_respects_depth_entry_hidden_and_cancellation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("node_modules/nested")).unwrap();
    fs::create_dir(root.join("node_modules/.hidden")).unwrap();
    fs::write(root.join("package.json"), b"").unwrap();
    fs::write(root.join("node_modules/nested/file"), b"abc").unwrap();
    fs::write(root.join("node_modules/.hidden/file"), b"hidden").unwrap();
    let mut request = ScanRequest::new(vec![root]);
    request.include_hidden = false;
    request.max_depth = 1;
    let mut events = Vec::new();
    let tree = scan_artifacts_with_tree(
        &request,
        &ScanControl::new(),
        TreeLimits::default(),
        &ArtifactScan::All,
        |e| events.push(e),
    )
    .unwrap()
    .unwrap();
    let found = findings(&events);
    assert!(!found[0].artifact_pending());
    assert!(!found[0].completeness.is_complete());
    let node = tree
        .node(child(&tree, tree.root_id(), "node_modules"))
        .unwrap();
    assert!(node.completeness().contains(TreeReason::DepthLimit));
    assert!(
        node.completeness()
            .contains(TreeReason::HiddenDirectoryExcluded)
    );
    assert_eq!(node.total_bytes(), None);
    request.max_depth = 32;
    request.max_entries = 3;
    let mut limited = Vec::new();
    scan_artifacts_with_tree(
        &request,
        &ScanControl::new(),
        TreeLimits::default(),
        &ArtifactScan::All,
        |e| limited.push(e),
    )
    .unwrap();
    assert!(
        matches!(limited.last(), Some(ScanEvent::Completed { completeness: ScanCompleteness::Partial { reasons }, .. })
        if reasons.contains(&IncompleteReason::EntryLimit))
    );
    let control = ScanControl::new();
    let mut cancelled = Vec::new();
    scan_artifacts_with_tree(
        &request,
        &control,
        TreeLimits::default(),
        &ArtifactScan::Quick,
        |e| {
            if matches!(e, ScanEvent::Started { .. }) {
                control.cancel();
            }
            cancelled.push(e);
        },
    )
    .unwrap();
    assert!(matches!(
        cancelled.last(),
        Some(ScanEvent::Cancelled { .. })
    ));
}

#[test]
fn hundred_thousand_real_files_quick_and_streamed_match_baseline() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let modules = root.join("node_modules");
    fs::create_dir(&modules).unwrap();
    fs::write(root.join("package.json"), b"").unwrap();
    for i in 0..100_000 {
        fs::File::create(modules.join(i.to_string()))
            .unwrap()
            .set_len(4)
            .unwrap();
    }
    let (quick, events) = run(&root, ArtifactScan::Quick);
    assert_eq!(quick.node_count(), 3);
    assert!(matches!(
        events.last(),
        Some(ScanEvent::Completed {
            entries: 2,
            findings: 1,
            ..
        })
    ));
    assert!(findings(&events)[0].artifact_pending());
    let mut baseline = Vec::new();
    scan(
        &ScanRequest::new(vec![root.clone()]),
        &ScanControl::new(),
        |e| baseline.push(e),
    )
    .unwrap();
    let expected = findings(&baseline)[0];
    assert_eq!((expected.bytes, expected.item_count), (400_000, 100_000));
    let (measured, events) = run(&root, ArtifactScan::One(modules));
    let actual = findings(&events)[0];
    assert_eq!(
        (actual.bytes, actual.item_count, &actual.completeness),
        (expected.bytes, expected.item_count, &expected.completeness)
    );
    assert_eq!(measured.node_count(), 3);
    assert_eq!(
        measured.node(measured.root_id()).unwrap().total_bytes(),
        Some(400_000)
    );
}

#[test]
#[ignore = "requires unprivileged filesystem access; run explicitly as non-root"]
fn artifact_permission_denial_preserves_partial_summary() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let denied = root.join("target/denied");
    fs::create_dir_all(&denied).unwrap();
    fs::write(root.join("Cargo.toml"), b"").unwrap();
    fs::write(root.join("target/readable"), b"abc").unwrap();
    fs::write(denied.join("secret"), b"excluded").unwrap();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
    let probe = fs::read_dir(&denied);
    let (tree, events) = run(&root, ArtifactScan::All);
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(probe.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    let found = findings(&events)[0];
    assert_eq!(found.bytes, 3);
    assert!(!found.completeness.is_complete());
    let node = tree.node(child(&tree, tree.root_id(), "target")).unwrap();
    assert_eq!(node.measured_bytes(), 3);
    assert!(node.completeness().contains(TreeReason::IoError));
    assert_eq!(node.total_bytes(), None);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ScanEvent::Warning { path, .. } if path == &denied))
    );
}

#[test]
fn quick_scan_requires_matching_sibling_and_respects_explicit_root() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    for (index, (dir, marker, unrelated)) in [
        ("node_modules", "package.json", "Cargo.toml"),
        ("target", "Cargo.toml", "settings.gradle"),
        (".gradle", "settings.gradle", "package.json"),
        (".gradle", "settings.gradle.kts", "Cargo.toml"),
    ]
    .into_iter()
    .enumerate()
    {
        let project = root.join(index.to_string());
        let artifact = project.join(dir);
        fs::create_dir_all(&artifact).unwrap();
        fs::write(artifact.join("payload"), b"data").unwrap();
        fs::write(project.join(unrelated), b"").unwrap();
        fs::write(root.join(marker), b"").unwrap();

        // Neither a marker one level up nor an unrelated sibling qualifies.
        let (ordinary, events) = run(&project, ArtifactScan::Quick);
        assert!(findings(&events).is_empty());
        let node = child(&ordinary, ordinary.root_id(), dir);
        assert!(!ordinary.node(node).unwrap().is_artifact_summary());
        assert_eq!(ordinary.node(node).unwrap().total_bytes(), Some(4));

        fs::write(project.join(marker), b"").unwrap();
        let (quick, events) = run(&project, ArtifactScan::Quick);
        let summary = child(&quick, quick.root_id(), dir);
        assert!(quick.node(summary).unwrap().is_artifact_summary());
        assert_eq!(quick.children(summary).count(), 0);
        assert_eq!(findings(&events).len(), 1);
        assert!(findings(&events)[0].artifact_pending());

        // An explicit scan of the directory itself must still expose its files.
        let (direct, events) = run(&artifact, ArtifactScan::Quick);
        assert!(findings(&events).is_empty());
        assert_eq!(
            direct.node(direct.root_id()).unwrap().total_bytes(),
            Some(4)
        );
        child(&direct, direct.root_id(), "payload");
    }
}
