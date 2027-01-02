use super::*;
use diskloom_core::usage::{DiskUsageTree, TreeLimits, TreeReason, UsageKind, UsageNodeId};
use std::ffi::OsStr;

fn capture(request: &ScanRequest, limits: TreeLimits) -> (DiskUsageTree, Vec<ScanEvent>) {
    let mut events = Vec::new();
    let tree = scan_with_tree(request, &ScanControl::new(), limits, |event| {
        events.push(event);
    })
    .unwrap()
    .unwrap();
    (tree, events)
}

fn child(tree: &DiskUsageTree, parent: UsageNodeId, name: &OsStr) -> UsageNodeId {
    tree.children(parent)
        .find(|id| tree.node(*id).unwrap().name() == name)
        .unwrap()
}

fn assert_conserved(tree: &DiskUsageTree, id: UsageNodeId) {
    let node = tree.node(id).unwrap();
    if node.kind() == UsageKind::Directory {
        let mut total = 0_u128;
        for child in tree.children(id) {
            let item = tree.node(child).unwrap();
            assert_eq!(item.parent(), Some(id));
            total += item.measured_bytes();
            assert_conserved(tree, child);
        }
        assert_eq!(node.measured_bytes(), total);
    }
}

#[test]
fn ordinary_candidate_zero_sparse_and_hardlink() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::create_dir_all(root.join("ordinary/empty")).unwrap();
    fs::create_dir_all(root.join(".cache/nested")).unwrap();
    fs::write(root.join("ordinary/a"), b"abc").unwrap();
    fs::write(root.join(".cache/a"), b"1234").unwrap();
    fs::hard_link(root.join(".cache/a"), root.join(".cache/nested/b")).unwrap();
    fs::File::create(root.join("ordinary/sparse"))
        .unwrap()
        .set_len(1_000_000)
        .unwrap();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("outside"), b"not included").unwrap();
    symlink(outside.path(), root.join("link")).unwrap();
    let request = ScanRequest::new(vec![root.clone()]);
    let (tree, events) = capture(&request, TreeLimits::default());
    let rid = tree.root_id();
    assert_eq!(tree.root(), root.as_path());
    assert_eq!(tree.node(rid).unwrap().total_bytes(), Some(1_000_011));
    assert_conserved(&tree, rid);
    let ordinary = child(&tree, rid, OsStr::new("ordinary"));
    assert_eq!(
        tree.node(child(&tree, ordinary, OsStr::new("empty")))
            .unwrap()
            .total_bytes(),
        Some(0)
    );
    let cache = child(&tree, rid, OsStr::new(".cache"));
    assert_eq!(tree.node(cache).unwrap().total_bytes(), Some(8));
    assert_eq!(tree.node(cache).unwrap().finding_index(), Some(0));
    let found = events
        .iter()
        .filter_map(|event| match event {
            ScanEvent::Finding(finding) => Some(finding),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].bytes, 4);
    assert_eq!(tree.path(cache).unwrap(), found[0].path);
    assert!(
        !tree
            .children(rid)
            .any(|id| tree.node(id).unwrap().name() == OsStr::new("link"))
    );
    // Exact existing event data, ordering and candidate identity semantics.
    let mut legacy = Vec::new();
    scan(&request, &ScanControl::new(), |event| legacy.push(event)).unwrap();
    assert_eq!(format!("{events:?}"), format!("{legacy:?}"));
}

#[test]
fn independent_tree_limits_preserve_candidate_events() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    fs::create_dir(root.join(".cache")).unwrap();
    fs::write(root.join(".cache/file"), b"abcdef").unwrap();
    let request = ScanRequest::new(vec![root.to_owned()]);
    let (tree, events) = capture(
        &request,
        TreeLimits {
            max_nodes: 1,
            max_index_bytes: 128 * 1024 * 1024,
        },
    );
    assert_eq!(tree.node_count(), 1);
    let node = tree.node(tree.root_id()).unwrap();
    assert!(node.completeness().contains(TreeReason::NodeLimit));
    assert_eq!(node.total_bytes(), None);
    assert_eq!(node.measured_bytes(), 0);
    assert!(events.iter().any(|event| matches!(event, ScanEvent::Finding(f) if f.bytes == 6 && f.completeness.is_complete())));
    assert!(matches!(
        events.last(),
        Some(ScanEvent::Completed {
            entries: 2,
            completeness: ScanCompleteness::Complete,
            ..
        })
    ));
    let budget = tree.accounted_index_bytes();
    let (limited, second) = capture(
        &request,
        TreeLimits {
            max_nodes: usize::MAX,
            max_index_bytes: budget,
        },
    );
    assert!(limited.accounted_index_bytes() <= budget);
    assert!(
        limited
            .node(limited.root_id())
            .unwrap()
            .completeness()
            .contains(TreeReason::IndexLimit)
    );
    assert_eq!(format!("{events:?}"), format!("{second:?}"));
    let mut third = Vec::new();
    let unavailable = scan_with_tree(
        &request,
        &ScanControl::new(),
        TreeLimits {
            max_nodes: 0,
            max_index_bytes: 0,
        },
        |event| third.push(event),
    )
    .unwrap();
    assert!(unavailable.is_none());
    assert_eq!(format!("{events:?}"), format!("{third:?}"));
}

#[test]
fn entry_and_depth_limits_are_partial_not_zero() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir_all(temp.path().join(".cache/nested")).unwrap();
    fs::write(temp.path().join(".cache/nested/file"), b"abcdef").unwrap();
    let mut request = ScanRequest::new(vec![temp.path().to_owned()]);
    request.max_depth = 1;
    let (tree, _) = capture(&request, TreeLimits::default());
    let cache = child(&tree, tree.root_id(), OsStr::new(".cache"));
    let nested = child(&tree, cache, OsStr::new("nested"));
    assert_eq!(tree.node(nested).unwrap().total_bytes(), None);
    assert!(
        tree.node(nested)
            .unwrap()
            .completeness()
            .contains(TreeReason::DepthLimit)
    );
    assert_conserved(&tree, tree.root_id());
    request.max_entries = 1;
    let (tree, events) = capture(&request, TreeLimits::default());
    assert!(
        tree.node(tree.root_id())
            .unwrap()
            .completeness()
            .contains(TreeReason::EntryLimit)
    );
    assert!(matches!(
        events.last(),
        Some(ScanEvent::Completed { entries: 1, .. })
    ));
    assert!(tree.node_count() <= request.max_entries + 1);
    assert_conserved(&tree, tree.root_id());
}

#[test]
fn cancel_on_started_returns_unavailable_and_late_cancel_is_partial() {
    let temp = tempfile::tempdir().unwrap();
    for n in 0..256 {
        fs::write(temp.path().join(format!("file-{n}")), b"x").unwrap();
    }
    let request = ScanRequest::new(vec![temp.path().to_owned()]);
    let control = ScanControl::new();
    let result = scan_with_tree(&request, &control, TreeLimits::default(), |event| {
        if matches!(event, ScanEvent::Started { .. }) {
            control.cancel();
        }
    })
    .unwrap();
    assert!(result.is_none());
    let control = ScanControl::new();
    let mut events = Vec::new();
    let tree = scan_with_tree(&request, &control, TreeLimits::default(), |event| {
        if matches!(event, ScanEvent::Progress { .. }) {
            control.cancel();
        }
        events.push(event);
    })
    .unwrap()
    .unwrap();
    assert!(matches!(events.last(), Some(ScanEvent::Cancelled { .. })));
    let partial = tree.largest_files(3);
    assert!(partial.coverage.contains(TreeReason::Cancelled));
    // The first progress event precedes metadata reads in a wide directory.
    // Enumerated names alone must not become zero-byte ranking entries.
    assert_eq!(tree.node_count(), 1);
    assert!(partial.files.is_empty());
    assert_eq!(partial.omitted, 0);
    assert!(
        tree.node(tree.root_id())
            .unwrap()
            .completeness()
            .contains(TreeReason::Cancelled)
    );
    assert_conserved(&tree, tree.root_id());
}

#[test]
#[ignore = "requires unprivileged filesystem access; run explicitly as non-root"]
fn permission_failure_preserves_unknown_directory() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let denied = temp.path().join("denied");
    fs::create_dir(&denied).unwrap();
    fs::write(denied.join("secret"), b"not counted").unwrap();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
    let probe = fs::read_dir(&denied);
    let result = scan_with_tree(
        &ScanRequest::new(vec![temp.path().to_owned()]),
        &ScanControl::new(),
        TreeLimits::default(),
        |_| {},
    );
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(probe.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    let tree = result.unwrap().unwrap();
    let node = tree
        .node(child(&tree, tree.root_id(), OsStr::new("denied")))
        .unwrap();
    assert_eq!(node.total_bytes(), None);
    assert!(node.completeness().contains(TreeReason::IoError));
}

#[cfg(target_os = "linux")]
#[test]
fn non_unicode_paths_are_not_collapsed_to_lossy_display_names() {
    use std::os::unix::ffi::OsStrExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let a = OsStr::from_bytes(b"invalid-\xff");
    let b = OsStr::from_bytes(b"invalid-\xfe");
    assert_eq!(a.to_string_lossy(), b.to_string_lossy());
    fs::write(root.join(a), b"x").unwrap();
    fs::write(root.join(b), b"yy").unwrap();
    let (tree, _) = capture(&ScanRequest::new(vec![root.clone()]), TreeLimits::default());
    let rid = tree.root_id();
    assert_eq!(tree.node(rid).unwrap().total_bytes(), Some(3));
    let aid = child(&tree, rid, a);
    let bid = child(&tree, rid, b);
    assert_ne!(aid, bid);
    assert_eq!(tree.path(aid).unwrap(), root.join(a));
    assert_eq!(tree.path(bid).unwrap(), root.join(b));
}

#[test]
fn ranking_retains_native_names_after_fixture_is_gone() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let nested = root.join("项目 甲");
    fs::create_dir(&nested).unwrap();
    let big = nested.join("原稿 📝.md");
    let small = root.join("原稿 📝.md");
    fs::write(&big, b"123456").unwrap();
    fs::write(&small, b"12").unwrap();
    symlink(&big, root.join("alias")).unwrap();
    let (tree, _) = capture(&ScanRequest::new(vec![root]), TreeLimits::default());
    // Resolve the actual native directory entries, including filesystem normalization.
    let first = big.canonicalize().unwrap();
    let second = small.canonicalize().unwrap();
    temp.close().unwrap();
    let rank = tree.largest_files(10);
    assert_eq!(rank.omitted, 0);
    let paths: Vec<_> = rank
        .files
        .iter()
        .map(|id| tree.path(*id).unwrap())
        .collect();
    assert_eq!(paths, [first, second]);
}

#[test]
fn cancellation_preserves_ranked_files_from_completed_sibling_only() {
    let temp = tempfile::tempdir().unwrap();
    for dir in ["目录甲", "目录乙"] {
        let folder = temp.path().join(dir);
        fs::create_dir(&folder).unwrap();
        for i in 0..80 {
            fs::write(folder.join(format!("file-{i}")), vec![1; i]).unwrap();
        }
    }
    let request = ScanRequest::new(vec![temp.path().to_owned()]);
    let control = ScanControl::new();
    let tree = scan_with_tree(&request, &control, TreeLimits::default(), |event| {
        if matches!(event, ScanEvent::Progress { .. }) {
            control.cancel();
        }
    })
    .unwrap()
    .unwrap();
    let rank = tree.largest_files(3);
    assert!(rank.coverage.contains(TreeReason::Cancelled));
    assert_eq!(rank.omitted, 77);
    let sizes: Vec<_> = rank
        .files
        .iter()
        .map(|id| tree.node(*id).unwrap().total_bytes())
        .collect();
    assert_eq!(sizes, [Some(79), Some(78), Some(77)]);
}

#[test]
#[ignore = "creates 100,000 synthetic sparse files in a temporary directory"]
fn ranking_scale_and_node_boundary() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let request = ScanRequest::new(vec![root.clone()]);
    let mut existing = 0;
    for count in [10_000_usize, 100_000] {
        for i in existing..count {
            fs::File::create_new(root.join(format!("sample-{i}")))
                .unwrap()
                .set_len(i as u64)
                .unwrap();
        }
        existing = count;
        for max_nodes in [count + 1, count] {
            let started = std::time::Instant::now();
            let mut first_progress = None;
            let mut completed = None;
            let tree = scan_with_tree(
                &request,
                &ScanControl::new(),
                TreeLimits {
                    max_nodes,
                    ..Default::default()
                },
                |event| match event {
                    ScanEvent::Progress { .. } => {
                        first_progress.get_or_insert(started.elapsed());
                    }
                    ScanEvent::Completed { entries, .. } => completed = Some(entries),
                    ScanEvent::Warning { .. } | ScanEvent::Finding(_) => {
                        panic!("unexpected scan output")
                    }
                    _ => {}
                },
            )
            .unwrap()
            .unwrap();
            let elapsed = started.elapsed();
            assert_eq!(completed, Some(count as u64));
            assert_eq!(tree.node_count(), max_nodes);
            let start_rank = std::time::Instant::now();
            let rank = tree.largest_files(usize::MAX);
            let ranked = start_rank.elapsed();
            assert_eq!(rank.files.len(), 1024);
            assert_eq!(rank.omitted, max_nodes - 1 - 1024);
            assert_eq!(
                rank.coverage.contains(TreeReason::NodeLimit),
                max_nodes == count
            );
            let total = tree.node(tree.root_id()).unwrap().total_bytes();
            if max_nodes > count {
                assert_eq!(total, Some((count as u128) * (count as u128 - 1) / 2));
                for (offset, id) in rank.files.iter().enumerate() {
                    assert_eq!(
                        tree.path(*id).unwrap(),
                        root.join(format!("sample-{}", count - 1 - offset))
                    );
                }
            } else {
                assert_eq!(total, None);
            }
            eprintln!(
                "files={count} nodes={max_nodes} first_progress={first_progress:?} scan={elapsed:?} rank={ranked:?} index_bytes={}",
                tree.accounted_index_bytes()
            );
        }
    }
    temp.close().unwrap();
}

#[test]
#[ignore = "creates 100,000 synthetic ordinary files and a cache in a private tempdir"]
fn mixed_serial_scan_preserves_first_finding_and_totals() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::write(root.join("package.json"), b"").unwrap();
    let cache = root.join("node_modules");
    fs::create_dir(&cache).unwrap();
    fs::File::create_new(cache.join("larger-than-any-ranked-file"))
        .unwrap()
        .set_len(1_000_000)
        .unwrap();
    let request = ScanRequest::new(vec![root.clone()]);
    let mut existing = 0;
    for count in [10_000_usize, 100_000] {
        for i in existing..count {
            let dir = root.join(format!("group-{}", i / 1000));
            if i % 1000 == 0 {
                fs::create_dir(&dir).unwrap();
            }
            fs::File::create_new(dir.join(format!("item-{i}")))
                .unwrap()
                .set_len(i as u64)
                .unwrap();
        }
        existing = count;
        let mut baseline = None;
        for mode in ["serial", "tree", "limited"] {
            let mut candidates = Vec::new();
            let mut first = None;
            let mut completed = None;
            let started = std::time::Instant::now();
            let mut collect = |event| match event {
                ScanEvent::Finding(item) => {
                    first.get_or_insert(started.elapsed());
                    candidates.push(item);
                }
                ScanEvent::Completed {
                    entries,
                    findings,
                    completeness,
                    ..
                } => completed = Some((entries, findings, completeness)),
                ScanEvent::Warning { .. } | ScanEvent::Cancelled { .. } => {
                    panic!("unexpected incomplete scan")
                }
                _ => {}
            };
            let control = ScanControl::new();
            let limits = TreeLimits {
                max_nodes: match mode {
                    "serial" => 0,
                    "limited" => 512,
                    _ => usize::MAX,
                },
                ..TreeLimits::default()
            };
            let tree = scan_artifacts_with_tree(
                &request,
                &control,
                limits,
                &ArtifactScan::All,
                &mut collect,
            )
            .unwrap();
            assert_eq!(tree.is_none(), mode == "serial");
            let elapsed = started.elapsed();
            assert_eq!(candidates.len(), 1);
            assert_eq!(candidates[0].path, cache);
            assert_eq!(candidates[0].bytes, 1_000_000);
            let result = (candidates, completed.unwrap());
            if let Some(expected) = &baseline {
                assert_eq!(&result, expected);
            } else {
                baseline = Some(result);
            }
            eprintln!(
                "ordinary={count} mode={mode} first_candidate={:?} elapsed={elapsed:?} index_bytes={:?}",
                first.unwrap(),
                tree.as_ref().map(DiskUsageTree::accounted_index_bytes)
            );
            if mode == "serial" {
                continue;
            }
            let tree = tree.unwrap();
            let rank = tree.largest_files(1024);
            let total = tree.node(tree.root_id()).unwrap().total_bytes();
            if mode == "limited" {
                assert!(rank.coverage.contains(TreeReason::NodeLimit));
                assert_eq!(total, None);
                continue;
            }
            assert_eq!(
                total,
                Some(1_000_000 + (count as u128) * (count as u128 - 1) / 2)
            );
            assert_eq!(rank.files.len(), 1024);
            for (offset, id) in rank.files.iter().enumerate() {
                let i = count - 1 - offset;
                assert_eq!(
                    tree.path(*id).unwrap(),
                    root.join(format!("group-{}/item-{i}", i / 1000))
                );
            }
        }
    }
    temp.close().unwrap();
}

#[test]
#[ignore = "requires a non-root account and a private permission-denied directory"]
fn denied_sibling_keeps_serial_findings_and_warning_under_index_limits() {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let cache = root.join("node_modules");
    let denied = root.join("restricted");
    fs::create_dir(&cache).unwrap();
    fs::create_dir(&denied).unwrap();
    fs::write(root.join("package.json"), b"{}").unwrap();
    fs::write(cache.join("library"), b"12345").unwrap();
    fs::write(denied.join("hidden"), b"must not count").unwrap();
    fs::write(root.join("ordinary"), b"visible").unwrap();
    let request = ScanRequest::new(vec![root]);
    let mut baseline = None;
    for max_nodes in [0, 1, 512] {
        let mut warnings = Vec::new();
        let mut candidates = Vec::new();
        let mut completed = None;
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
        let probe = fs::read_dir(&denied);
        let result = scan_artifacts_with_tree(
            &request,
            &ScanControl::new(),
            TreeLimits {
                max_nodes,
                ..Default::default()
            },
            &ArtifactScan::All,
            &mut |event| match event {
                ScanEvent::Warning { path, message } => warnings.push((path, message)),
                ScanEvent::Finding(item) => candidates.push(item),
                ScanEvent::Completed {
                    entries,
                    findings,
                    completeness,
                } => completed = Some((entries, findings, completeness)),
                _ => {}
            },
        );
        fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(probe.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        let tree = result.unwrap();
        assert_eq!(tree.is_none(), max_nodes == 0);
        if let Some(tree) = tree {
            assert_eq!(tree.node(tree.root_id()).unwrap().total_bytes(), None);
            let rank = tree.largest_files(10);
            assert!(rank.coverage.contains(if max_nodes == 1 {
                TreeReason::NodeLimit
            } else {
                TreeReason::IoError
            }));
        }
        assert_eq!(warnings.len(), 1);
        assert_eq!(warnings[0].0, denied);
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].path, cache);
        assert_eq!(candidates[0].bytes, 5);
        let summary = completed.unwrap();
        assert!(matches!(
            summary.2,
            diskloom_core::ScanCompleteness::Partial { .. }
        ));
        let observed = (warnings, candidates, summary);
        if let Some(expected) = &baseline {
            assert_eq!(expected, &observed);
        } else {
            baseline = Some(observed);
        }
    }
    temp.close().unwrap();
}
