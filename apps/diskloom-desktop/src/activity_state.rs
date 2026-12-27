//! Session activity and scan outcome bookkeeping.
use super::{
    ACTIVITY_LIMIT, ActivityEntry, ActivityFilter, ActivityKind, DiskloomApp, ScanCompleteness,
    ScanTerminal, Uuid,
};

impl DiskloomApp {
    /// Start a distinct clear confirmation for the current in-memory history.
    pub(super) fn request_clear_activity(&mut self) {
        if !self.activity.is_empty() {
            self.clear_activity_confirm = Some(Uuid::new_v4());
        }
    }

    pub(super) fn confirm_clear_activity(&mut self, token: Uuid) {
        if self.active_page == "activity" && self.clear_activity_confirm == Some(token) {
            self.clear_activity_history();
        }
    }

    pub(super) fn clear_activity_history(&mut self) {
        self.activity.clear();
        self.activity_detail = None;
        self.clear_activity_confirm = None;
    }

    pub(super) fn set_activity_filter(&mut self, filter: ActivityFilter) {
        self.activity_filter = filter;
        self.activity_detail = None;
        self.clear_activity_confirm = None;
    }

    pub(super) fn show_activity_detail(&mut self, id: Uuid) {
        if self
            .activity
            .iter()
            .any(|entry| entry.id == id && self.activity_filter.matches(entry))
        {
            self.activity_detail = Some(id);
        }
    }

    /// Store only bounded local metadata. A new event invalidates any earlier
    /// clear confirmation; a stale detail ID cannot select an unrelated event.
    pub(super) fn record_activity(
        &mut self,
        kind: ActivityKind,
        message: String,
        task: Option<Uuid>,
        operation: Option<Uuid>,
    ) {
        self.clear_activity_confirm = None;
        self.activity
            .push(ActivityEntry::new(kind, message, task, operation));
        if self.activity.len() > ACTIVITY_LIMIT {
            let evicted = self.activity.remove(0);
            if self.activity_detail == Some(evicted.id) {
                self.activity_detail = None;
            }
        }
    }

    pub(super) fn record_scan_activity(&mut self, kind: ActivityKind, message: String) {
        self.record_activity(kind, message, self.scan_activity_id, None);
    }

    pub(super) fn record_scan_exit(&mut self) {
        let Some(task) = self.scan_activity_id.take() else {
            return;
        };
        let kind = match self.scan_terminal {
            Some(ScanTerminal::Completed)
                if self
                    .scan_completeness
                    .as_ref()
                    .is_some_and(ScanCompleteness::is_complete) =>
            {
                ActivityKind::ScanCompleted
            }
            Some(ScanTerminal::Completed) => ActivityKind::ScanPartial,
            Some(ScanTerminal::Cancelled) => ActivityKind::ScanCancelled,
            None => return,
        };
        let detail = format!(
            "{} · 已检查 {} 项 · 候选 {} 项 · 警告 {} 条 · 根目录：{}\n{}",
            self.status,
            self.entries,
            self.findings.len(),
            self.warnings,
            self.root_label(),
            self.scan_timing_labels().join("\n")
        );
        self.record_activity(kind, detail, Some(task), None);
    }
}
