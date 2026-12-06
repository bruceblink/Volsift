//! Snapshot ownership and report-version checks, independent of cleanup review.
use std::{path::Path, sync::Arc};

use diskloom_core::usage::DiskUsageTree;

/// A finalized read-only tree bound to a desktop report version.
#[derive(Debug)]
pub struct UsageSnapshot {
    /// Monotonic task/report identity within this desktop instance.
    pub report_version: u64,
    /// Final usage tree, with report-local node IDs.
    pub tree: Arc<DiskUsageTree>,
    /// Authorized broker job (MAS builds only).
    #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
    pub job: diskloom_access::JobId,
    /// Effective generation, including a successful stale-bookmark refresh.
    #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
    pub grant: diskloom_access::GrantRef,
}

pub(super) struct SnapshotSlot {
    revision: Option<u64>,
    current: Option<UsageSnapshot>,
}

impl Default for SnapshotSlot {
    fn default() -> Self {
        Self {
            revision: Some(0),
            current: None,
        }
    }
}

impl SnapshotSlot {
    pub(super) fn token(&self) -> Option<u64> {
        self.revision
    }

    pub(super) fn invalidate(&mut self) {
        self.revision = self.revision.and_then(|value| value.checked_add(1));
        self.current = None;
    }

    #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
    pub(super) fn discard(&mut self) {
        self.current = None;
    }

    // Caller must already have joined the worker and validated its terminal
    // outcome. This method checks report identity and native root bytes.
    pub(super) fn commit(&mut self, report: UsageSnapshot, root: Option<&Path>) {
        if self.revision != Some(report.report_version)
            || !root.is_some_and(|root| root.as_os_str() == report.tree.root().as_os_str())
        {
            return;
        }
        self.current = Some(report);
    }

    pub(super) fn current(&self, root: Option<&Path>) -> Option<&UsageSnapshot> {
        let report = self.current.as_ref()?;
        (self.revision == Some(report.report_version)
            && root.is_some_and(|root| root.as_os_str() == report.tree.root().as_os_str()))
        .then_some(report)
    }
}

#[cfg(all(test, not(all(feature = "mas-sandbox", target_os = "macos"))))]
mod tests {
    use super::*;
    use crate::DiskloomApp;
    use diskloom_core::{
        ScanCompleteness, ScanEvent,
        usage::{TreeLimits, UsageBuilder},
    };
    use std::path::PathBuf;

    fn tree(root: &Path) -> DiskUsageTree {
        let mut builder = UsageBuilder::new(root, 1, TreeLimits::default()).unwrap();
        builder.enumerated(builder.root_id());
        builder.finish()
    }

    #[test]
    fn report_slot_rejects_old_versions_wrong_roots_and_counter_exhaustion() {
        let mut slot = SnapshotSlot::default();
        let root = Path::new("/fixture/current");
        let stale = slot.token().unwrap();
        slot.invalidate();
        slot.commit(
            UsageSnapshot {
                report_version: stale,
                tree: tree(root).into(),
            },
            Some(root),
        );
        assert!(slot.current(Some(root)).is_none());
        let token = slot.token().unwrap();
        slot.commit(
            UsageSnapshot {
                report_version: token,
                tree: tree(root).into(),
            },
            Some(Path::new("/fixture/other")),
        );
        assert!(slot.current(Some(root)).is_none());
        slot.commit(
            UsageSnapshot {
                report_version: token,
                tree: tree(root).into(),
            },
            Some(root),
        );
        assert!(slot.current(Some(root)).is_some());
        slot.invalidate();
        assert!(slot.current(Some(root)).is_none());
        slot.revision = Some(u64::MAX);
        slot.invalidate();
        slot.commit(
            UsageSnapshot {
                report_version: u64::MAX,
                tree: tree(root).into(),
            },
            Some(root),
        );
        assert!(slot.current(Some(root)).is_none());
        assert_eq!(slot.token(), None);
    }

    #[test]
    fn terminal_event_is_not_worker_completion_and_cleanup_hides_snapshot() {
        let mut app = DiskloomApp::new();
        let root = PathBuf::from("/fixture/current");
        app.select_root(root.clone());
        app.prepare_scan().unwrap();
        let token = app.usage_snapshot.token();
        app.apply_event(ScanEvent::Started { root: root.clone() });
        app.apply_event(ScanEvent::Completed {
            entries: 0,
            findings: 0,
            completeness: ScanCompleteness::Complete,
        });
        assert!(app.usage_snapshot().is_none());
        app.finish_scan_with_tree(token, Ok(Some(tree(&root))));
        assert!(app.usage_snapshot().is_some());
        // Existing cleanup-operation state invalidates visibility even if a
        // receipt is not available (failure after a partial execution).
        app.cleanup_execution.operation_id = Some(uuid::Uuid::new_v4());
        assert!(app.usage_snapshot().is_none());
        app.select_root(PathBuf::from("/fixture/new"));
        app.prepare_scan().unwrap();
        app.finish_scan_with_tree(token, Ok(Some(tree(&root))));
        assert!(app.scanning);
        assert!(app.usage_snapshot().is_none());
        let current = app.usage_snapshot.token();
        app.finish_scan_with_tree(current, Err("worker failed".to_owned()));
        assert!(!app.scanning);
        assert!(app.usage_snapshot().is_none());
    }
}
