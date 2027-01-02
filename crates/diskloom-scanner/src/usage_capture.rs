//! Tree observation adapter. Never performs a second traversal.
use std::{fs, path::Path};

use diskloom_core::{
    IncompleteReason, ScanCompleteness,
    usage::{DiskUsageTree, TreeLimits, TreeReason, UsageBuilder, UsageKind, UsageNodeId},
};

pub(super) struct Capture {
    builder: UsageBuilder,
    device: u64,
    #[cfg(target_os = "linux")]
    mounts: std::collections::HashSet<std::path::PathBuf>,
}

// On non-Unix targets we deliberately return no tree until a reliable
// no-follow volume identity is implemented. Candidate scanning is unchanged.
#[cfg(unix)]
fn device(metadata: &fs::Metadata) -> Option<u64> {
    use std::os::unix::fs::MetadataExt;
    Some(metadata.dev())
}

#[cfg(not(unix))]
fn device(_metadata: &fs::Metadata) -> Option<u64> {
    None
}

impl Capture {
    pub(super) fn new(root: &Path, max_entries: usize, limits: TreeLimits) -> Option<Self> {
        let metadata = fs::symlink_metadata(root).ok()?;
        if super::is_link(&metadata) || !metadata.is_dir() {
            return None;
        }
        Some(Self {
            device: device(&metadata)?,
            // Without the kernel topology snapshot, do not claim that the
            // tree respects same-device mount boundaries. Legacy scan remains.
            #[cfg(target_os = "linux")]
            mounts: super::mount_boundaries::read(root).ok()?,
            builder: UsageBuilder::new(root, max_entries, limits)?,
        })
    }

    pub(super) fn root(&self) -> UsageNodeId {
        self.builder.root_id()
    }

    pub(super) fn observe(
        &mut self,
        parent: Option<UsageNodeId>,
        path: &Path,
        metadata: Option<&fs::Metadata>,
    ) -> Option<UsageNodeId> {
        let parent = parent?;
        let name = path.file_name()?;
        let Some(metadata) = metadata else {
            let _ = self.builder.push(parent, name, UsageKind::Unknown, None);
            return None;
        };
        if super::is_link(metadata) {
            return None;
        }
        let kind = if metadata.is_dir() {
            UsageKind::Directory
        } else if metadata.is_file() {
            UsageKind::File
        } else {
            return None;
        };
        let in_scope = device(metadata) == Some(self.device);
        #[cfg(target_os = "linux")]
        let in_scope = in_scope && (self.mounts.is_empty() || !self.mounts.contains(path));
        let bytes = (in_scope && kind == UsageKind::File).then_some(metadata.len());
        let id = self.builder.push(parent, name, kind, bytes)?;
        if !in_scope {
            self.builder.mark(id, TreeReason::MountBoundary);
            // The existing scanner can continue its legacy traversal; tree
            // capture cannot inherit the parent ID across this boundary.
            return None;
        }
        Some(id)
    }

    pub(super) fn mark(&mut self, id: Option<UsageNodeId>, reason: IncompleteReason) {
        let Some(id) = id else { return };
        let reason = match reason {
            IncompleteReason::EntryLimit => TreeReason::EntryLimit,
            IncompleteReason::DepthLimit => TreeReason::DepthLimit,
            IncompleteReason::IoError => TreeReason::IoError,
            IncompleteReason::Cancelled => TreeReason::Cancelled,
            IncompleteReason::HiddenDirectoryExcluded => TreeReason::HiddenDirectoryExcluded,
            IncompleteReason::ArtifactPending => TreeReason::ArtifactPending,
            IncompleteReason::MountBoundary => TreeReason::MountBoundary,
            // Path-based metric does not require file identity deduplication.
            IncompleteReason::IdentityUnavailable => return,
        };
        self.builder.mark(id, reason);
    }

    pub(super) fn enumerated(&mut self, id: Option<UsageNodeId>) {
        if let Some(id) = id {
            self.builder.enumerated(id);
        }
    }

    pub(super) fn associate(&mut self, id: Option<UsageNodeId>, index: u64) {
        if let (Some(id), Ok(index)) = (id, usize::try_from(index)) {
            self.builder.associate(id, index);
        }
    }

    pub(super) fn artifact_summary(
        &mut self,
        id: Option<UsageNodeId>,
        bytes: u128,
        completeness: &ScanCompleteness,
    ) {
        let Some(id) = id else { return };
        self.builder.artifact_summary(id, bytes);
        if let ScanCompleteness::Partial { reasons } = completeness {
            for reason in reasons {
                self.mark(Some(id), *reason);
            }
        }
    }

    pub(super) fn finish(mut self, scan: &ScanCompleteness) -> DiskUsageTree {
        if let ScanCompleteness::Partial { reasons } = scan {
            let root = Some(self.root());
            for reason in reasons {
                self.mark(root, *reason);
            }
        }
        self.builder.finish()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn injected_same_device_mountpoint_excludes_subtree_and_file_weight() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let dir = root.join("bind space");
        let file = root.join("bind file");
        let normal = root.join("normal");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("outside"), [1; 13]).unwrap();
        fs::write(&file, [2; 19]).unwrap();
        fs::write(&normal, [3; 7]).unwrap();
        let mut capture = Capture::new(&root, 16, TreeLimits::default()).unwrap();
        let rid = capture.root();
        capture.enumerated(Some(rid));
        capture.mounts.extend([dir.clone(), file.clone()]);
        for path in [&dir, &file] {
            let md = fs::symlink_metadata(path).unwrap();
            assert_eq!(device(&md), Some(capture.device));
            assert!(capture.observe(Some(rid), path, Some(&md)).is_none());
        }
        assert!(
            capture
                .observe(
                    Some(rid),
                    &normal,
                    Some(&fs::symlink_metadata(&normal).unwrap())
                )
                .is_some()
        );
        let tree = capture.finish(&ScanCompleteness::Complete);
        assert_eq!(tree.node(rid).unwrap().measured_bytes(), 7);
        assert_eq!(tree.node(rid).unwrap().total_bytes(), None);
        for id in tree.children(rid) {
            let node = tree.node(id).unwrap();
            if node.name() != "normal" {
                assert_eq!(node.measured_bytes(), 0);
                assert!(node.completeness().contains(TreeReason::MountBoundary));
                assert_eq!(tree.children(id).count(), 0);
            }
        }
    }

    #[test]
    fn device_mismatch_retains_unknown_boundary_without_descending() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let child = root.join("boundary");
        fs::create_dir(&child).unwrap();
        let metadata = fs::symlink_metadata(&child).unwrap();
        let mut capture = Capture::new(root, 8, TreeLimits::default()).unwrap();
        let rid = capture.root();
        let normal = root.join("normal");
        fs::write(&normal, b"ok").unwrap();
        let known = capture
            .observe(
                Some(rid),
                &normal,
                Some(&fs::symlink_metadata(&normal).unwrap()),
            )
            .unwrap();
        // Inject a different device identity; no mount or privilege needed.
        capture.device = capture.device.wrapping_add(1);
        capture.enumerated(Some(rid));
        assert!(
            capture
                .observe(Some(rid), &child, Some(&metadata))
                .is_none()
        );
        let tree = capture.finish(&ScanCompleteness::Complete);
        let rank = tree.largest_files(1);
        assert_eq!(rank.files, [known]);
        assert_eq!(rank.omitted, 0);
        assert!(rank.coverage.contains(TreeReason::MountBoundary));
        let id = tree.children(rid).find(|id| *id != known).unwrap();
        let node = tree.node(id).unwrap();
        assert!(node.completeness().contains(TreeReason::MountBoundary));
        assert_eq!(node.total_bytes(), None);
        assert_eq!(tree.children(id).count(), 0);
        assert!(
            tree.node(rid)
                .unwrap()
                .completeness()
                .contains(TreeReason::MountBoundary)
        );
    }
}
