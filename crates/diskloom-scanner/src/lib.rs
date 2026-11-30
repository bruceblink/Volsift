//! Diskloom 的受控只读扫描器。
//!
//! 扫描只读取文件元数据。它默认不跟随符号链接，不读取文件内容，不修改文件，
//! 并通过目录深度与目录项上限控制资源使用。

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use diskloom_core::{
    CleanupDisposition, Finding, IncompleteReason, SafetyClass, ScanCompleteness, ScanEvent,
    ScanRequest,
};
use diskloom_rules::classify_directory;
use thiserror::Error;

/// 扫描失败的入口错误。
#[derive(Debug, Error)]
pub enum ScanError {
    /// 没有提供扫描根目录。
    #[error("至少需要一个扫描根目录")]
    EmptyRoots,
    /// 根目录不是目录。
    #[error("扫描根目录不是目录：{0}")]
    RootNotDirectory(PathBuf),
}

/// 可取消的扫描控制器。
#[derive(Clone, Default)]
pub struct ScanControl {
    cancelled: Arc<AtomicBool>,
}

impl ScanControl {
    /// 创建控制器。
    pub fn new() -> Self {
        Self::default()
    }

    /// 请求停止扫描。
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

/// 执行一次同步、可取消的只读扫描。
pub fn scan<F>(request: &ScanRequest, control: &ScanControl, mut emit: F) -> Result<(), ScanError>
where
    F: FnMut(ScanEvent),
{
    if request.roots.is_empty() {
        return Err(ScanError::EmptyRoots);
    }

    let mut state = ScanState {
        entries: 0,
        findings: 0,
        completeness: ScanCompleteness::default(),
        request,
        control,
        emit: &mut emit,
    };
    for root in &request.roots {
        if state.stop_reason().is_some() {
            break;
        }
        let root = root.canonicalize().unwrap_or_else(|_| root.clone());
        if !root.is_dir() {
            return Err(ScanError::RootNotDirectory(root));
        }
        (state.emit)(ScanEvent::Started { root: root.clone() });
        state.walk_dir(&root, 0);
    }
    if control.is_cancelled() {
        state.completeness.mark(IncompleteReason::Cancelled);
        (state.emit)(ScanEvent::Cancelled {
            entries: state.entries,
            findings: state.findings,
            completeness: state.completeness,
        });
    } else {
        (state.emit)(ScanEvent::Completed {
            entries: state.entries,
            findings: state.findings,
            completeness: state.completeness,
        });
    }
    Ok(())
}

struct ScanState<'a, F> {
    entries: u64,
    findings: u64,
    completeness: ScanCompleteness,
    request: &'a ScanRequest,
    control: &'a ScanControl,
    emit: &'a mut F,
}

#[derive(Default)]
struct Measurement {
    bytes: u64,
    count: u64,
    completeness: ScanCompleteness,
}

impl<'a, F> ScanState<'a, F>
where
    F: FnMut(ScanEvent),
{
    fn stop_reason(&mut self) -> Option<IncompleteReason> {
        let reason = if self.control.is_cancelled() {
            IncompleteReason::Cancelled
        } else if self.entries >= self.request.max_entries as u64 {
            IncompleteReason::EntryLimit
        } else {
            return None;
        };
        self.completeness.mark(reason);
        Some(reason)
    }

    fn directory_stop(&mut self, depth: usize) -> Option<IncompleteReason> {
        if let Some(reason) = self.stop_reason() {
            return Some(reason);
        }
        if depth > self.request.max_depth {
            self.completeness.mark(IncompleteReason::DepthLimit);
            return Some(IncompleteReason::DepthLimit);
        }
        None
    }

    // Both discovery and measurement debit this budget before processing an item.
    // Check before next(): at an exact boundary, completeness is conservative.
    fn next_entry(
        &mut self,
        entries: &mut fs::ReadDir,
    ) -> Result<Option<io::Result<fs::DirEntry>>, IncompleteReason> {
        if let Some(reason) = self.stop_reason() {
            return Err(reason);
        }
        let entry = entries.next();
        if entry.is_some() {
            self.entries += 1;
        }
        Ok(entry)
    }

    fn warning(&mut self, path: &Path, error: io::Error, reason: IncompleteReason) {
        self.completeness.mark(reason);
        (self.emit)(ScanEvent::Warning {
            path: path.to_owned(),
            message: error.to_string(),
        });
    }

    fn walk_dir(&mut self, path: &Path, depth: usize) {
        if self.directory_stop(depth).is_some() {
            return;
        }
        let mut entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(error) => {
                self.warning(path, error, IncompleteReason::IoError);
                return;
            }
        };
        let mut names = Vec::new();
        let mut children = Vec::new();
        while let Ok(Some(entry)) = self.next_entry(&mut entries) {
            match entry {
                Ok(entry) => {
                    names.push(entry.file_name().to_string_lossy().into_owned());
                    children.push(entry.path());
                }
                Err(error) => self.warning(path, error, IncompleteReason::IoError),
            }
        }
        drop(entries);

        // These entries are already charged. Known candidates can still be
        // reported after budget exhaustion, with partial measurements.
        for child in children {
            if self.control.is_cancelled() {
                self.completeness.mark(IncompleteReason::Cancelled);
                return;
            }
            let metadata = match fs::symlink_metadata(&child) {
                Ok(metadata) => metadata,
                Err(error) => {
                    self.warning(&child, error, IncompleteReason::IoError);
                    continue;
                }
            };
            if is_link(&metadata) || !metadata.is_dir() {
                continue;
            }
            if let Some(rule) = classify_directory(&child, &names) {
                let measurement = self.measure_tree(&child, depth.saturating_add(1));
                let finding = Finding {
                    rule_id: rule.rule_id.to_owned(),
                    path: child,
                    category: rule.category,
                    bytes: measurement.bytes,
                    item_count: measurement.count,
                    completeness: measurement.completeness,
                    confidence: rule.confidence,
                    reason: rule.reason.to_owned(),
                    safety_class: SafetyClass::ReviewRequired,
                    cleanup_disposition: CleanupDisposition::ReportOnly,
                };
                self.findings += 1;
                (self.emit)(ScanEvent::Finding(finding));
            } else {
                self.walk_dir(&child, depth.saturating_add(1));
            }
        }
    }

    fn measure_tree(&mut self, path: &Path, depth: usize) -> Measurement {
        let mut stack = vec![(path.to_owned(), depth)];
        let mut measurement = Measurement::default();
        let mut seen = HashSet::new();

        'tree: while let Some((current, depth)) = stack.pop() {
            if let Some(reason) = self.directory_stop(depth) {
                measurement.completeness.mark(reason);
                if reason != IncompleteReason::DepthLimit {
                    break;
                }
                continue;
            }
            let mut entries = match fs::read_dir(&current) {
                Ok(entries) => entries,
                Err(error) => {
                    measurement.completeness.mark(IncompleteReason::IoError);
                    self.warning(&current, error, IncompleteReason::IoError);
                    continue;
                }
            };
            loop {
                let entry = match self.next_entry(&mut entries) {
                    Ok(Some(Ok(entry))) => entry,
                    Ok(Some(Err(error))) => {
                        measurement.completeness.mark(IncompleteReason::IoError);
                        self.warning(&current, error, IncompleteReason::IoError);
                        continue;
                    }
                    Ok(None) => break,
                    Err(reason) => {
                        measurement.completeness.mark(reason);
                        break 'tree;
                    }
                };
                let child = entry.path();
                let metadata = match fs::symlink_metadata(&child) {
                    Ok(metadata) => metadata,
                    Err(error) => {
                        measurement.completeness.mark(IncompleteReason::IoError);
                        self.warning(&child, error, IncompleteReason::IoError);
                        continue;
                    }
                };
                if is_link(&metadata) {
                    continue;
                }
                measurement.count += 1;
                if metadata.is_dir() {
                    stack.push((child, depth.saturating_add(1)));
                } else if metadata.is_file() {
                    let unique = match file_identity(&child, &metadata) {
                        Ok(key) => seen.insert(key),
                        Err(error) => {
                            // Never merge two files on weak or missing identity.
                            measurement
                                .completeness
                                .mark(IncompleteReason::IdentityUnavailable);
                            self.warning(&child, error, IncompleteReason::IdentityUnavailable);
                            true
                        }
                    };
                    if unique {
                        measurement.bytes = measurement.bytes.saturating_add(metadata.len());
                    }
                }
            }
        }
        if self.control.is_cancelled() {
            measurement.completeness.mark(IncompleteReason::Cancelled);
            self.completeness.mark(IncompleteReason::Cancelled);
        }
        measurement
    }
}

fn is_link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT includes junctions and other redirects.
        metadata.file_attributes() & 0x400 != 0 || metadata.file_type().is_symlink()
    }
    #[cfg(not(windows))]
    {
        metadata.file_type().is_symlink()
    }
}

#[cfg(unix)]
type FileIdentity = (u64, u64);
#[cfg(windows)]
type FileIdentity = file_id::FileId;
#[cfg(not(any(unix, windows)))]
type FileIdentity = ();

#[cfg(unix)]
fn file_identity(_path: &Path, metadata: &fs::Metadata) -> io::Result<FileIdentity> {
    use std::os::unix::fs::MetadataExt;
    if metadata.ino() == 0 {
        return Err(io::Error::other("文件系统未提供有效 inode"));
    }
    Ok((metadata.dev(), metadata.ino()))
}

#[cfg(windows)]
fn file_identity(path: &Path, _metadata: &fs::Metadata) -> io::Result<FileIdentity> {
    // A 64-bit index is not sufficient on all Windows filesystems.
    // The wrapper opens a metadata-only handle without following reparse points.
    let id = file_id::get_high_res_file_id_no_follow(path)?;
    match id {
        file_id::FileId::HighRes { file_id: 0, .. } => {
            Err(io::Error::other("文件系统未提供有效文件 ID"))
        }
        file_id::FileId::HighRes { .. } => Ok(id),
        _ => Err(io::Error::other("文件系统未提供可靠的 128 位文件 ID")),
    }
}

#[cfg(not(any(unix, windows)))]
fn file_identity(_path: &Path, _metadata: &fs::Metadata) -> io::Result<FileIdentity> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "平台不支持可靠的文件身份",
    ))
}

#[cfg(test)]
mod tests {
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
        assert!(
            events
                .iter()
                .any(|event| matches!(event, ScanEvent::Warning { path, .. } if path == &expected_warning_path))
        );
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
}
