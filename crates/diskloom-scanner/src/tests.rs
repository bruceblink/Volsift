use std::{fs, path::PathBuf};

use super::*;

#[test]
fn finds_project_artifacts_without_modifying_files() {
    let temp = tempfile::tempdir().expect("temporary directory");
    let project = temp.path().join("project");
    fs::create_dir_all(project.join("target/debug")).expect("target");
    fs::write(project.join("Cargo.toml"), "[package]\n").expect("manifest");
    fs::write(project.join("target/debug/output.bin"), b"test").expect("artifact");
    let before = fs::metadata(project.join("target/debug/output.bin"))
        .expect("metadata")
        .len();
    let mut findings = Vec::new();
    scan(
        &ScanRequest::new(vec![PathBuf::from(temp.path())]),
        &ScanControl::new(),
        |event| {
            if let ScanEvent::Finding(finding) = event {
                findings.push(finding);
            }
        },
    )
    .expect("scan");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].rule_id, "rust.target");
    assert_eq!(
        fs::metadata(project.join("target/debug/output.bin"))
            .expect("metadata")
            .len(),
        before
    );
}

fn collect(request: &ScanRequest) -> Vec<ScanEvent> {
    let mut events = Vec::new();
    scan(request, &ScanControl::new(), |event| events.push(event)).unwrap();
    events
}

fn finding(events: &[ScanEvent]) -> &Finding {
    events
        .iter()
        .find_map(|event| match event {
            ScanEvent::Finding(finding) => Some(finding),
            _ => None,
        })
        .expect("finding")
}

fn partial(reason: IncompleteReason) -> ScanCompleteness {
    let mut result = ScanCompleteness::default();
    result.mark(reason);
    result
}

#[test]
fn independent_equal_size_and_mtime_files_are_counted_separately() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path().join(".cache");
    fs::create_dir(&cache).unwrap();
    let stamp = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    for name in ["a", "b"] {
        let path = cache.join(name);
        fs::write(&path, b"abcd").unwrap();
        fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(stamp))
            .unwrap();
    }
    assert_eq!(
        fs::metadata(cache.join("a")).unwrap().modified().unwrap(),
        fs::metadata(cache.join("b")).unwrap().modified().unwrap()
    );
    let events = collect(&ScanRequest::new(vec![temp.path().to_owned()]));
    let f = finding(&events);
    assert_eq!((f.bytes, f.item_count), (8, 2));
    #[cfg(any(unix, windows))]
    assert!(f.completeness.is_complete());
    assert_eq!(fs::read(cache.join("a")).unwrap(), b"abcd");
    assert_eq!(fs::read(cache.join("b")).unwrap(), b"abcd");
}

#[cfg(any(unix, windows))]
#[test]
fn hard_links_count_once_inside_a_finding() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path().join(".cache");
    fs::create_dir_all(cache.join("nested")).unwrap();
    fs::write(cache.join("a"), b"abcd").unwrap();
    fs::hard_link(cache.join("a"), cache.join("nested/b")).unwrap();
    let events = collect(&ScanRequest::new(vec![temp.path().to_owned()]));
    let f = finding(&events);
    assert_eq!((f.bytes, f.item_count), (4, 3));
    assert!(f.completeness.is_complete());
    assert!(matches!(
        events.last(),
        Some(ScanEvent::Completed {
            entries: 4,
            findings: 1,
            completeness: ScanCompleteness::Complete
        })
    ));
}

#[test]
fn candidate_trees_and_roots_share_one_budget() {
    let temp = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    for name in [".cache", "Cache"] {
        let cache = temp.path().join(name);
        fs::create_dir(&cache).unwrap();
        for file in ["a", "b", "c"] {
            fs::write(cache.join(file), b"abcd").unwrap();
        }
    }
    fs::create_dir(second.path().join(".cache")).unwrap();
    let mut request = ScanRequest::new(vec![temp.path().to_owned(), second.path().to_owned()]);
    request.max_entries = 5;
    let events = collect(&request);
    let results: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            ScanEvent::Finding(f) => Some(f),
            _ => None,
        })
        .collect();
    assert_eq!(results.len(), 2);
    assert_eq!(results.iter().map(|f| f.item_count).sum::<u64>(), 3);
    assert_eq!(results.iter().map(|f| f.bytes).sum::<u64>(), 12);
    assert!(
        results
            .iter()
            .all(|f| f.completeness == partial(IncompleteReason::EntryLimit))
    );
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e, ScanEvent::Started { .. }))
            .count(),
        1
    );
    assert!(
        matches!(events.last(), Some(ScanEvent::Completed { entries: 5, findings: 2, completeness }) if *completeness == partial(IncompleteReason::EntryLimit))
    );
}

#[test]
fn depth_limit_applies_inside_candidates() {
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path().join(".cache");
    fs::create_dir_all(cache.join("nested")).unwrap();
    fs::write(cache.join("a"), b"a").unwrap();
    fs::write(cache.join("nested/b"), b"bbbb").unwrap();
    let mut request = ScanRequest::new(vec![temp.path().to_owned()]);
    request.max_depth = 1;
    let events = collect(&request);
    let f = finding(&events);
    assert_eq!((f.bytes, f.item_count), (1, 2));
    assert_eq!(f.completeness, partial(IncompleteReason::DepthLimit));
    assert!(
        matches!(events.last(), Some(ScanEvent::Completed { entries: 3, completeness, .. }) if *completeness == partial(IncompleteReason::DepthLimit))
    );
}

#[cfg(unix)]
#[test]
fn symlinks_are_not_followed_but_debit_the_budget() {
    use std::os::unix::fs::symlink;
    let temp = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let cache = temp.path().join(".cache");
    fs::create_dir(&cache).unwrap();
    fs::write(outside.path().join("outside"), b"never count me").unwrap();
    fs::write(cache.join("local"), b"abc").unwrap();
    symlink(outside.path(), cache.join("directory-link")).unwrap();
    symlink(outside.path().join("outside"), cache.join("file-link")).unwrap();
    symlink(cache.join("missing"), cache.join("broken-link")).unwrap();
    symlink(outside.path(), temp.path().join("Cache")).unwrap();

    let events = collect(&ScanRequest::new(vec![temp.path().to_owned()]));
    let f = finding(&events);
    assert_eq!((f.bytes, f.item_count), (3, 1));
    assert!(f.completeness.is_complete());
    assert!(matches!(
        events.last(),
        Some(ScanEvent::Completed {
            entries: 6,
            findings: 1,
            completeness: ScanCompleteness::Complete
        })
    ));
}

#[test]
fn zero_budget_does_not_enumerate() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join(".cache")).unwrap();
    let mut request = ScanRequest::new(vec![temp.path().to_owned()]);
    request.max_entries = 0;
    let events = collect(&request);
    assert_eq!(events.len(), 1);
    assert!(
        matches!(events.last(), Some(ScanEvent::Completed { entries: 0, findings: 0, completeness }) if *completeness == partial(IncompleteReason::EntryLimit))
    );
}

#[test]
fn cancel_on_started_prevents_enumeration_and_completed_event() {
    let temp = tempfile::tempdir().unwrap();
    fs::create_dir(temp.path().join(".cache")).unwrap();
    let control = ScanControl::new();
    let mut events = Vec::new();
    scan(
        &ScanRequest::new(vec![temp.path().to_owned()]),
        &control,
        |event| {
            if matches!(event, ScanEvent::Started { .. }) {
                control.cancel();
            }
            events.push(event);
        },
    )
    .unwrap();
    assert_eq!(events.len(), 2);
    assert!(
        matches!(events.last(), Some(ScanEvent::Cancelled { entries: 0, findings: 0, completeness }) if *completeness == partial(IncompleteReason::Cancelled))
    );
}

#[cfg(unix)]
fn permission_fixture(cancel_on_warning: bool) {
    use std::os::unix::fs::PermissionsExt;
    let temp = tempfile::tempdir().unwrap();
    let cache = temp.path().join(".cache");
    let denied = cache.join("denied");
    fs::create_dir_all(&denied).unwrap();
    fs::write(cache.join("readable"), b"abc").unwrap();
    fs::write(denied.join("secret"), b"never count").unwrap();
    let expected_warning_path = denied.canonicalize().unwrap();
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o000)).unwrap();
    let probe = fs::read_dir(&denied);
    let control = ScanControl::new();
    let mut events = Vec::new();
    let result = scan(
        &ScanRequest::new(vec![temp.path().to_owned()]),
        &control,
        |event| {
            if cancel_on_warning && matches!(event, ScanEvent::Warning { .. }) {
                control.cancel();
            }
            events.push(event);
        },
    );
    fs::set_permissions(&denied, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(
        probe.unwrap_err().kind(),
        io::ErrorKind::PermissionDenied,
        "test must run without privilege to bypass file permissions"
    );
    result.unwrap();
    assert!(events.iter().any(
        |event| matches!(event, ScanEvent::Warning { path, .. } if path == &expected_warning_path)
    ));
    let f = finding(&events);
    assert_eq!((f.bytes, f.item_count), (3, 2));
    let mut expected = partial(IncompleteReason::IoError);
    if cancel_on_warning {
        expected.mark(IncompleteReason::Cancelled);
        assert!(
            matches!(events.last(), Some(ScanEvent::Cancelled { entries: 3, findings: 1, completeness }) if *completeness == expected)
        );
    } else {
        assert!(
            matches!(events.last(), Some(ScanEvent::Completed { entries: 3, findings: 1, completeness }) if *completeness == expected)
        );
    }
    assert_eq!(f.completeness, expected);
}

#[cfg(unix)]
#[test]
#[ignore = "requires unprivileged filesystem access; run explicitly as non-root"]
fn permission_error_marks_finding_and_scan_partial() {
    permission_fixture(false);
}

#[cfg(unix)]
#[test]
#[ignore = "requires unprivileged filesystem access; run explicitly as non-root"]
fn cancel_during_measurement_marks_partial_finding() {
    permission_fixture(true);
}
