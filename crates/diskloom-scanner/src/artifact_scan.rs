//! Project artifact discovery and on-demand, index-free measurement.

use super::*;
use diskloom_rules::RuleMatch;

/// Select which recognized project artifacts should be measured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtifactScan {
    /// Discover artifacts without enumerating their contents.
    Quick,
    /// Measure only the artifact at this native report path.
    One(PathBuf),
    /// Measure every recognized artifact without retaining its descendants.
    All,
}

/// Only an ordinary sibling file provides project evidence. A symlink or a
/// directory named like a manifest must not cause a subtree to be skipped.
pub(super) fn is_project_marker(entry: &fs::DirEntry, scope: Option<&ArtifactScope>) -> bool {
    let name = entry.file_name();
    if ![
        "package.json",
        "Cargo.toml",
        "settings.gradle",
        "settings.gradle.kts",
    ]
    .iter()
    .any(|marker| name == *marker)
    {
        return false;
    }
    is_marker(&entry.path(), scope)
}

fn is_marker(path: &Path, scope: Option<&ArtifactScope>) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| {
        metadata.is_file()
            && !is_link(&metadata)
            && scope.is_none_or(|scope| scope.contains(path, &metadata).is_ok_and(|same| same))
    })
}

/// Check only known artifact names while traversing a generic candidate.
pub(super) fn nested_rule(path: &Path, scope: Option<&ArtifactScope>) -> Option<RuleMatch> {
    let markers: &[&str] = match path.file_name()?.to_str()? {
        "node_modules" => &["package.json"],
        "target" => &["Cargo.toml"],
        ".gradle" => &["settings.gradle", "settings.gradle.kts"],
        _ => return None,
    };
    let parent = path.parent()?;
    let names = markers
        .iter()
        .filter(|name| is_marker(&parent.join(name), scope))
        .map(|name| (*name).to_owned())
        .collect::<Vec<_>>();
    classify_directory(path, &names)
}

/// Filesystem scope for artifact scans. Linux also checks the kernel mount
/// table because bind mounts can share a device ID with the selected root.
pub(super) struct ArtifactScope {
    #[cfg(unix)]
    device: u64,
    #[cfg(windows)]
    volume: u64,
    #[cfg(target_os = "linux")]
    mounts: HashSet<PathBuf>,
}

impl ArtifactScope {
    pub(super) fn new(root: &Path) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(root)?;
        Ok(Self {
            #[cfg(unix)]
            device: {
                use std::os::unix::fs::MetadataExt;
                metadata.dev()
            },
            #[cfg(windows)]
            volume: volume(root, &metadata)?,
            #[cfg(target_os = "linux")]
            mounts: mount_boundaries::read(root)?,
        })
    }

    fn contains(&self, path: &Path, metadata: &fs::Metadata) -> io::Result<bool> {
        // Windows mount points are reparse points, which are skipped before
        // this call. Ordinary files cannot cross their verified parent volume.
        #[cfg(windows)]
        if metadata.is_file() {
            return Ok(true);
        }
        #[cfg(unix)]
        let same_device = {
            use std::os::unix::fs::MetadataExt;
            metadata.dev() == self.device
        };
        #[cfg(windows)]
        let same_device = volume(path, metadata)? == self.volume;
        #[cfg(not(any(unix, windows)))]
        let same_device = false;
        #[cfg(target_os = "linux")]
        let same_device = same_device && !self.mounts.contains(path);
        let _ = (path, metadata);
        Ok(same_device)
    }
}

#[cfg(windows)]
fn volume(path: &Path, metadata: &fs::Metadata) -> io::Result<u64> {
    match file_identity(path, metadata)? {
        file_id::FileId::HighRes {
            volume_serial_number,
            ..
        } => Ok(volume_serial_number),
        _ => Err(io::Error::other("文件系统未提供可靠的卷身份")),
    }
}

pub(super) fn is_summary_rule(rule: RuleMatch) -> bool {
    matches!(
        rule.rule_id,
        "js.node_modules" | "rust.target" | "gradle.cache"
    )
}

impl<F: FnMut(ScanEvent)> ScanState<'_, F> {
    /// Reject mount boundaries before scheduling or counting an entry.
    pub(super) fn check_scope(
        &mut self,
        path: &Path,
        metadata: &fs::Metadata,
        node: Option<UsageNodeId>,
    ) -> Result<(), IncompleteReason> {
        let Some(scope) = &self.artifact_scope else {
            return Ok(());
        };
        match scope.contains(path, metadata) {
            Ok(true) => Ok(()),
            Ok(false) => {
                let reason = IncompleteReason::MountBoundary;
                self.completeness.mark(reason);
                self.tree_mark(node, reason);
                Err(reason)
            }
            Err(error) => {
                self.warning(path, error, IncompleteReason::IdentityUnavailable);
                self.tree_mark(node, IncompleteReason::IoError);
                Err(IncompleteReason::IdentityUnavailable)
            }
        }
    }

    pub(super) fn handle_artifact(
        &mut self,
        path: &Path,
        depth: usize,
        node: Option<UsageNodeId>,
        rule: RuleMatch,
        mode: &ArtifactScan,
    ) {
        let measure = match mode {
            ArtifactScan::Quick => false,
            ArtifactScan::One(selected) => selected == path,
            ArtifactScan::All => true,
        };
        let measurement = if measure {
            // No tree node is passed into the traversal: only metadata and
            // file identities are retained until this summary is complete.
            self.measure_tree(path, depth, None, None)
        } else {
            let mut measurement = Measurement::default();
            measurement
                .completeness
                .mark(IncompleteReason::ArtifactPending);
            measurement
        };
        if let ScanCompleteness::Partial { reasons } = &measurement.completeness {
            for reason in reasons {
                self.completeness.mark(*reason);
            }
        }
        if let Some(capture) = &mut self.capture {
            capture.associate(node, self.findings);
            capture.artifact_summary(node, measurement.path_bytes, &measurement.completeness);
        }
        self.emit_finding(path.to_owned(), rule, measurement);
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn same_device_mounts_are_not_counted_or_visited() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let artifact = root.join("target");
        let mounted_dir = artifact.join("mount");
        let mounted_file = artifact.join("file");
        fs::create_dir_all(&mounted_dir).unwrap();
        fs::write(mounted_dir.join("outside"), b"outside").unwrap();
        fs::write(&mounted_file, b"outside").unwrap();
        fs::write(artifact.join("inside"), b"abc").unwrap();
        let mut scope = ArtifactScope::new(&root).unwrap();
        // Simulate bind mounts without requiring mount privileges.
        scope.mounts.extend([mounted_dir, mounted_file]);
        let request = ScanRequest::new(vec![root]);
        let control = ScanControl::new();
        let mut emit = |_| {};
        let mut state = ScanState {
            entries: 0,
            findings: 0,
            completeness: ScanCompleteness::default(),
            request: &request,
            control: &control,
            emit: &mut emit,
            capture: None,
            artifact_mode: Some(&ArtifactScan::All),
            artifact_scope: Some(scope),
        };
        let result = state.measure_tree(&artifact, 1, None, None);
        assert_eq!((result.bytes, result.path_bytes, result.count), (3, 3, 1));
        assert!(
            matches!(result.completeness, ScanCompleteness::Partial { reasons }
            if reasons.contains(&IncompleteReason::MountBoundary))
        );
    }
}
