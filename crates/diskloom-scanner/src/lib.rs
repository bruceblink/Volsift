//! Diskloom 的受控只读扫描器。
//!
//! 扫描只读取文件元数据。它默认不跟随符号链接，不读取文件内容，不修改文件，
//! 并通过目录深度与目录项上限控制资源使用。

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use diskloom_core::{CleanupDisposition, Finding, SafetyClass, ScanEvent, ScanRequest};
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
        request,
        control,
        emit: &mut emit,
    };

    for root in &request.roots {
        let root = root.canonicalize().unwrap_or_else(|_| root.clone());
        if !root.is_dir() {
            return Err(ScanError::RootNotDirectory(root));
        }
        (state.emit)(ScanEvent::Started { root: root.clone() });
        state.walk_dir(&root, 0);
        if control.is_cancelled() {
            (state.emit)(ScanEvent::Cancelled {
                entries: state.entries,
                findings: state.findings,
            });
            return Ok(());
        }
    }

    (state.emit)(ScanEvent::Completed {
        entries: state.entries,
        findings: state.findings,
    });
    Ok(())
}

struct ScanState<'a, F> {
    entries: u64,
    findings: u64,
    request: &'a ScanRequest,
    control: &'a ScanControl,
    emit: &'a mut F,
}

impl<'a, F> ScanState<'a, F>
where
    F: FnMut(ScanEvent),
{
    fn walk_dir(&mut self, path: &Path, depth: usize) {
        if self.control.is_cancelled() || depth > self.request.max_depth {
            return;
        }

        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(error) => {
                (self.emit)(ScanEvent::Warning {
                    path: path.to_owned(),
                    message: error.to_string(),
                });
                return;
            }
        };

        let mut names = Vec::new();
        let mut children = Vec::new();
        for entry in entries {
            if self.entries >= self.request.max_entries as u64 || self.control.is_cancelled() {
                return;
            }
            match entry {
                Ok(entry) => {
                    self.entries += 1;
                    names.push(entry.file_name().to_string_lossy().into_owned());
                    children.push(entry.path());
                }
                Err(error) => (self.emit)(ScanEvent::Warning {
                    path: path.to_owned(),
                    message: error.to_string(),
                }),
            }
        }

        for child in children {
            if self.control.is_cancelled() {
                return;
            }
            let metadata = match fs::symlink_metadata(&child) {
                Ok(metadata) => metadata,
                Err(error) => {
                    (self.emit)(ScanEvent::Warning {
                        path: child,
                        message: error.to_string(),
                    });
                    continue;
                }
            };
            if metadata.file_type().is_symlink() || !metadata.is_dir() {
                continue;
            }
            if let Some(rule) = classify_directory(&child, &names) {
                let (bytes, item_count) =
                    measure_tree(&child, self.request.max_entries, self.control);
                let finding = Finding {
                    rule_id: rule.rule_id.to_owned(),
                    path: child,
                    category: rule.category,
                    bytes,
                    item_count,
                    confidence: rule.confidence,
                    reason: rule.reason.to_owned(),
                    safety_class: SafetyClass::ReviewRequired,
                    cleanup_disposition: CleanupDisposition::ReportOnly,
                };
                self.findings += 1;
                (self.emit)(ScanEvent::Finding(finding));
                continue;
            }
            self.walk_dir(&child, depth + 1);
        }
    }
}

fn measure_tree(path: &Path, max_entries: usize, control: &ScanControl) -> (u64, u64) {
    let mut stack = vec![path.to_owned()];
    let mut bytes: u64 = 0;
    let mut count = 0;
    let mut seen = HashSet::new();
    while let Some(current) = stack.pop() {
        if count >= max_entries as u64 || control.is_cancelled() {
            break;
        }
        let Ok(entries) = fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            if count >= max_entries as u64 || control.is_cancelled() {
                break;
            }
            let child = entry.path();
            let Ok(metadata) = fs::symlink_metadata(&child) else {
                continue;
            };
            if metadata.file_type().is_symlink() {
                continue;
            }
            count += 1;
            if metadata.is_dir() {
                stack.push(child);
            } else if metadata.is_file() {
                let key = (metadata.len(), metadata.modified().ok());
                if seen.insert(key) {
                    bytes = bytes.saturating_add(metadata.len());
                }
            }
        }
    }
    (bytes, count)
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
}
