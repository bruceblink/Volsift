use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

use diskloom_core::{ScanEvent, ScanRequest};

use super::{discover, scan};
use crate::ScanControl;

fn age_tree(path: &Path) {
    if path.is_dir() {
        for child in fs::read_dir(path).unwrap() {
            age_tree(&child.unwrap().path());
        }
    }
    let old = SystemTime::now() - Duration::from_secs(48 * 3600);
    fs::File::open(path)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(old))
        .unwrap();
}

fn fixture(root: &Path) {
    fs::create_dir_all(root.join("debug/incremental/project")).unwrap();
    fs::write(root.join("debug/incremental/project/data"), b"abcd").unwrap();
    fs::create_dir_all(root.join("debug/build")).unwrap();
    fs::write(root.join("debug/build/data"), b"build").unwrap();
    fs::write(root.join("CACHEDIR.TAG"), b"Signature: 8a477f597d28d172789f06886806bc55\n# This file is a cache directory tag created by cargo.\n").unwrap();
    fs::write(root.join(".rustc_info.json"), b"{}").unwrap();
    fs::write(root.join("debug/.cargo-lock"), b"").unwrap();
    age_tree(root);
}

#[test]
fn discovers_nested_custom_cargo_roots_without_reporting_whole_target() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("nested/custom-output");
    fixture(&root);
    fs::create_dir(base.join("target")).unwrap();
    let control = ScanControl::new();
    let discovery = discover(&base, &control).unwrap();
    assert_eq!(
        discovery.roots,
        vec![root.clone()],
        "skipped={}, limited={}, root={:?}, idle={:?}",
        discovery.skipped,
        discovery.limited,
        diskloom_rules::cargo_temp::check_root(&root),
        diskloom_rules::cargo_temp::check_idle(&root)
    );
    let mut events = Vec::new();
    scan(&ScanRequest::new(vec![root.clone()]), &control, |event| {
        events.push(event)
    })
    .unwrap();
    let findings: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            ScanEvent::Finding(finding) => Some(finding),
            _ => None,
        })
        .collect();
    assert_eq!(findings.len(), 2);
    assert!(
        findings
            .iter()
            .all(|f| f.rule_id == "rust.temp_cache" && f.path != root)
    );
    assert!(
        findings
            .iter()
            .any(|f| f.path == root.join("debug/incremental") && f.bytes == 4)
    );
}

#[test]
fn recent_or_linked_data_is_never_an_executable_finding() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("target");
    fixture(&root);
    fs::write(root.join("debug/incremental/new"), b"recent").unwrap();
    std::os::unix::fs::symlink("/tmp", root.join("debug/build/link")).unwrap();
    let mut findings = Vec::new();
    scan(
        &ScanRequest::new(vec![root]),
        &ScanControl::new(),
        |event| {
            if let ScanEvent::Finding(finding) = event {
                findings.push(finding);
            }
        },
    )
    .unwrap();
    assert!(findings.is_empty());
}

#[test]
fn cancelled_discovery_and_scan_do_not_find_candidates() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("target");
    fixture(&root);
    let control = ScanControl::new();
    control.cancel();
    assert!(discover(&base, &control).unwrap().roots.is_empty());
    let mut count = 0;
    scan(&ScanRequest::new(vec![root]), &control, |event| {
        if matches!(event, ScanEvent::Finding(_)) {
            count += 1;
        }
    })
    .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn empty_roots_and_incomplete_measurements_are_not_candidates() {
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path().canonicalize().unwrap();
    let root = base.join("target");
    fixture(&root);
    fs::remove_dir_all(root.join("debug/incremental")).unwrap();
    fs::remove_dir_all(root.join("debug/build")).unwrap();
    age_tree(&root);
    assert!(
        discover(&base, &ScanControl::new())
            .unwrap()
            .roots
            .is_empty()
    );

    fixture(&root);
    let mut request = ScanRequest::new(vec![root]);
    request.max_entries = 1;
    let mut count = 0;
    scan(&request, &ScanControl::new(), |event| {
        if matches!(event, ScanEvent::Finding(_)) {
            count += 1;
        }
    })
    .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn hidden_directories_depth_and_git_are_respected() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("target");
    fixture(&root);
    fs::create_dir_all(root.join("debug/incremental/.hidden")).unwrap();
    fs::write(root.join("debug/incremental/.hidden/file"), b"data").unwrap();
    fs::create_dir_all(root.join("debug/build/.GIT")).unwrap();
    age_tree(&root);
    let mut request = ScanRequest::new(vec![root.clone()]);
    let mut paths = Vec::new();
    scan(&request, &ScanControl::new(), |event| {
        if let ScanEvent::Finding(finding) = event {
            paths.push(finding.path);
        }
    })
    .unwrap();
    assert_eq!(paths, vec![root.join("debug/incremental")]);
    request.include_hidden = false;
    let mut count = 0;
    scan(&request, &ScanControl::new(), |event| {
        if matches!(event, ScanEvent::Finding(_)) {
            count += 1;
        }
    })
    .unwrap();
    assert_eq!(count, 0);
    request.include_hidden = true;
    request.max_depth = 1;
    scan(&request, &ScanControl::new(), |event| {
        if matches!(event, ScanEvent::Finding(_)) {
            count += 1;
        }
    })
    .unwrap();
    assert_eq!(count, 0);
}

#[test]
fn discovery_does_not_follow_directory_links() {
    let base = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let root = outside.path().canonicalize().unwrap().join("target");
    fixture(&root);
    std::os::unix::fs::symlink(outside.path(), base.path().join("link")).unwrap();
    let discovery = discover(&base.path().canonicalize().unwrap(), &ScanControl::new()).unwrap();
    assert!(discovery.roots.is_empty());
}
