//! Read-only cleanup review lifecycle and bounded list presentation.
//!
//! A review token identifies one immutable source snapshot. It is not a grant,
//! a filesystem identity, or permission to execute a cleanup operation.

use diskloom_core::cleanup::{
    CleanupAssessment, CleanupDestination, CleanupPlan, CleanupReportState, assess_cleanup,
};

use super::DiskloomApp;

const PAGE_SIZE: usize = 20;

pub(super) struct CleanupReview {
    // Exhaustion fails closed. No wrapping counter may revive an old callback.
    pub(super) revision: Option<u64>,
    pub(super) plan: Option<CleanupPlan>,
    pub(super) confirmed: bool,
    pub(super) destination: CleanupDestination,
    pub(super) page: usize,
    pub(super) selected_only: bool,
}

impl Default for CleanupReview {
    fn default() -> Self {
        Self {
            revision: Some(0),
            plan: None,
            confirmed: false,
            destination: CleanupDestination::Quarantine,
            page: 0,
            selected_only: false,
        }
    }
}

impl DiskloomApp {
    /// Invalidate on each accepted report or authorization-context change.
    /// Browsing, capacity snapshots, and view-only filters must not call this.
    pub(super) fn invalidate_cleanup_review(&mut self) {
        if self.cleanup_execution.running {
            self.cleanup_execution.cancel_pending();
        }
        self.cleanup_review.revision = self
            .cleanup_review
            .revision
            .and_then(|revision| revision.checked_add(1));
        self.cleanup_review.plan = None;
        self.cleanup_review.confirmed = false;
    }

    pub(super) fn cleanup_report_state(&self) -> CleanupReportState {
        if self.scanning || self.choosing_directory || self.cleanup_execution.running {
            CleanupReportState::Busy
        } else if self.summary_report() || self.cleanup_execution.rescan_required {
            CleanupReportState::Unavailable
        } else if self.scan_failed {
            CleanupReportState::Failed
        } else if self.cleanup_review.revision.is_none() || !self.can_start_scan() {
            CleanupReportState::Unavailable
        } else {
            match &self.scan_completeness {
                None => CleanupReportState::Unavailable,
                Some(completeness) if completeness.is_complete() => CleanupReportState::Complete,
                Some(_) => CleanupReportState::Partial,
            }
        }
    }

    pub(super) fn cleanup_assessment(&self) -> CleanupAssessment {
        assess_cleanup(
            self.root_path.as_deref(),
            self.cleanup_report_state(),
            &self.findings,
            &self.cleanup_selected,
        )
    }

    /// Open a new snapshot review. Calling this again never reuses its token.
    pub(super) fn begin_cleanup_review(&mut self) -> Option<u64> {
        if self.cleanup_execution.running {
            return None;
        }
        self.invalidate_cleanup_review();
        self.cleanup_review.page = 0;
        let token = self.cleanup_review.revision?;
        let plan = CleanupPlan::build(
            self.root_path.as_deref(),
            token,
            self.cleanup_report_state(),
            &self.findings,
            &self.cleanup_selected,
            self.cleanup_review.destination,
        )
        .ok()?;
        self.cleanup_review.plan = Some(plan);
        Some(token)
    }

    pub(super) fn cleanup_plan_is_current(&self) -> bool {
        let Some(token) = self.cleanup_review.revision else {
            return false;
        };
        self.cleanup_review.plan.as_ref().is_some_and(|plan| {
            plan.matches_source(
                self.root_path.as_deref(),
                token,
                self.cleanup_report_state(),
                &self.findings,
                &self.cleanup_selected,
                self.cleanup_review.destination,
            )
        })
    }

    /// Acknowledge only the exact review the caller saw. This executes no I/O.
    pub(super) fn confirm_cleanup_review(&mut self, token: u64) -> bool {
        if self.cleanup_execution.running
            || self.cleanup_review.confirmed
            || self.cleanup_review.revision != Some(token)
        {
            return false;
        }
        if !self.cleanup_plan_is_current() {
            self.invalidate_cleanup_review();
            return false;
        }
        self.cleanup_review.confirmed = true;
        let count = self
            .cleanup_review
            .plan
            .as_ref()
            .map_or(0, |plan| plan.entries().len());
        self.record_activity(
            super::ActivityKind::ReviewConfirmed,
            format!("已确认清单复核 · {count} 项 · 仅预览，未执行文件清理"),
            None,
            None,
        );
        true
    }

    pub(super) fn cancel_cleanup_review(&mut self) {
        if self.cleanup_execution.running {
            return;
        }
        let had_plan = self.cleanup_review.plan.is_some();
        self.invalidate_cleanup_review();
        if had_plan {
            self.record_activity(
                super::ActivityKind::ReviewCancelled,
                "已取消清单复核 · 仅预览，未执行文件清理".to_owned(),
                None,
                None,
            );
        }
    }

    pub(super) fn set_cleanup_destination(&mut self, destination: CleanupDestination) {
        if self.cleanup_execution.running {
            return;
        }
        if self.cleanup_review.destination != destination {
            self.cleanup_review.destination = destination;
            self.invalidate_cleanup_review();
        }
    }

    pub(super) fn clear_cleanup_selection(&mut self) {
        if self.cleanup_execution.running {
            return;
        }
        if !self.cleanup_selected.is_empty() {
            self.cleanup_selected.clear();
            self.invalidate_cleanup_review();
            self.cleanup_review.page = 0;
        }
    }

    pub(super) fn set_cleanup_selected_only(&mut self, selected_only: bool) {
        if self.cleanup_review.selected_only != selected_only {
            self.cleanup_review.selected_only = selected_only;
            self.cleanup_review.page = 0;
        }
    }

    pub(super) fn move_cleanup_page(&mut self, delta: isize) {
        self.cleanup_review.page = self
            .cleanup_review
            .page
            .saturating_add_signed(delta)
            .min(self.cleanup_page_count() - 1);
    }

    /// A pending review pages through its frozen entries. After confirmation,
    /// normal browsing resumes and can show all findings or selected findings.
    pub(super) fn cleanup_page_indices(&self) -> Vec<usize> {
        if let Some(plan) = self.pending_cleanup_plan() {
            let start = self.cleanup_page_start(plan.entries().len());
            return plan
                .entries()
                .iter()
                .skip(start)
                .take(PAGE_SIZE)
                .map(|entry| entry.source_index())
                .collect();
        }
        if self.cleanup_review.selected_only {
            let indices = self.valid_cleanup_indices();
            let start = self.cleanup_page_start(indices.len());
            return indices.into_iter().skip(start).take(PAGE_SIZE).collect();
        }
        let start = self.cleanup_page_start(self.findings.len());
        (start..self.findings.len()).take(PAGE_SIZE).collect()
    }

    pub(super) fn cleanup_page_count(&self) -> usize {
        self.cleanup_visible_count().div_ceil(PAGE_SIZE).max(1)
    }

    pub(super) fn cleanup_page_number(&self) -> usize {
        self.cleanup_review.page.min(self.cleanup_page_count() - 1) + 1
    }

    pub(super) fn cleanup_visible_count(&self) -> usize {
        if let Some(plan) = self.pending_cleanup_plan() {
            plan.entries().len()
        } else if self.cleanup_review.selected_only {
            self.valid_cleanup_indices().len()
        } else {
            self.findings.len()
        }
    }

    fn pending_cleanup_plan(&self) -> Option<&CleanupPlan> {
        self.cleanup_review
            .plan
            .as_ref()
            .filter(|_| !self.cleanup_review.confirmed)
    }

    fn cleanup_page_start(&self, count: usize) -> usize {
        self.cleanup_review
            .page
            .min(count.div_ceil(PAGE_SIZE).max(1) - 1)
            * PAGE_SIZE
    }

    fn valid_cleanup_indices(&self) -> Vec<usize> {
        let mut indices: Vec<_> = self
            .cleanup_selected
            .iter()
            .copied()
            .filter(|index| *index < self.findings.len())
            .collect();
        indices.sort_unstable();
        indices.dedup();
        indices
    }
}

#[cfg(all(test, not(all(feature = "mas-sandbox", target_os = "macos"))))]
mod tests {
    use super::*;
    use crate::{Finding, FindingCategory, ScanCompleteness, ScanEvent, ScanTerminal};
    use diskloom_core::{CleanupDisposition, Confidence, IncompleteReason, SafetyClass};
    use std::{path::PathBuf, time::UNIX_EPOCH};

    fn root() -> PathBuf {
        #[cfg(windows)]
        {
            PathBuf::from(r"C:\fixture")
        }
        #[cfg(not(windows))]
        {
            PathBuf::from("/fixture")
        }
    }

    fn finding(index: usize) -> Finding {
        Finding {
            rule_id: "fixture.artifact".to_owned(),
            path: root().join(format!("project-{index}/target")),
            category: FindingCategory::GeneratedArtifact,
            bytes: index as u64 + 1,
            item_count: 1,
            completeness: ScanCompleteness::Complete,
            confidence: Confidence::High,
            reason: "fixture".to_owned(),
            safety_class: SafetyClass::ReviewRequired,
            cleanup_disposition: CleanupDisposition::ReportOnly,
        }
    }

    fn draining_report() -> DiskloomApp {
        let mut app = DiskloomApp::new();
        app.select_root(root());
        app.prepare_scan().unwrap();
        app.apply_event(ScanEvent::Started { root: root() });
        app.apply_event(ScanEvent::Finding(finding(0)));
        app.apply_event(ScanEvent::Finding(finding(1)));
        app.apply_event(ScanEvent::Completed {
            entries: 8,
            findings: 2,
            completeness: ScanCompleteness::Complete,
        });
        app.update_cleanup_selection(0);
        app
    }

    fn complete_report() -> DiskloomApp {
        let mut app = draining_report();
        app.finish_scan(Ok(()));
        app
    }

    #[test]
    fn revision_exhaustion_never_reuses_an_old_token() {
        let mut app = complete_report();
        let token = app.begin_cleanup_review().unwrap();
        app.cleanup_review.revision = Some(u64::MAX);
        app.invalidate_cleanup_review();
        assert_eq!(app.cleanup_review.revision, None);
        assert!(app.cleanup_review.plan.is_none());
        assert!(!app.confirm_cleanup_review(token));
        assert!(app.begin_cleanup_review().is_none());
        app.invalidate_cleanup_review();
        assert_eq!(app.cleanup_review.revision, None);
        assert!(!app.cleanup_assessment().can_confirm());
    }

    #[test]
    fn opening_a_review_does_not_confirm_and_old_callbacks_cannot_confirm_a_new_one() {
        let mut app = complete_report();
        let old_token = app.begin_cleanup_review().unwrap();
        assert!(!app.cleanup_review.confirmed);
        let current_token = app.begin_cleanup_review().unwrap();
        assert!(current_token > old_token);
        assert!(!app.confirm_cleanup_review(old_token));
        assert!(app.cleanup_plan_is_current());
        let before = app.activity.len();
        assert!(app.confirm_cleanup_review(current_token));
        assert!(app.cleanup_review.confirmed);
        assert_eq!(app.activity.len(), before + 1);
        assert!(
            app.activity
                .last()
                .unwrap()
                .message
                .contains("未执行文件清理")
        );
        assert!(!app.confirm_cleanup_review(current_token));
        assert_eq!(app.activity.len(), before + 1);
    }

    #[test]
    fn cancelling_then_reopening_requires_a_new_confirmation() {
        let mut app = complete_report();
        let old_token = app.begin_cleanup_review().unwrap();
        let before = app.activity.len();
        app.cancel_cleanup_review();
        assert!(app.cleanup_review.plan.is_none());
        assert_eq!(app.activity.len(), before + 1);
        app.cancel_cleanup_review();
        assert_eq!(app.activity.len(), before + 1);
        let token = app.begin_cleanup_review().unwrap();
        assert!(token > old_token);
        assert!(!app.confirm_cleanup_review(old_token));
        assert!(!app.cleanup_review.confirmed);
        assert!(app.confirm_cleanup_review(token));
        app.cancel_cleanup_review();
        assert!(!app.cleanup_review.confirmed);
        assert!(!app.cleanup_plan_is_current());
    }

    #[test]
    fn completed_event_is_not_enough_while_the_worker_is_draining() {
        let mut app = draining_report();
        assert!(app.scanning);
        assert_eq!(app.scan_terminal, Some(ScanTerminal::Completed));
        assert_eq!(app.cleanup_report_state(), CleanupReportState::Busy);
        assert!(app.begin_cleanup_review().is_none());
        app.finish_scan(Ok(()));
        assert_eq!(app.cleanup_report_state(), CleanupReportState::Complete);
        assert!(app.begin_cleanup_review().is_some());
    }

    #[test]
    fn worker_failure_partial_reports_and_directory_prompts_block_review() {
        let mut failed = draining_report();
        failed.finish_scan(Err("fixture worker failure".to_owned()));
        assert_eq!(failed.cleanup_report_state(), CleanupReportState::Failed);
        assert!(failed.begin_cleanup_review().is_none());

        let mut partial = complete_report();
        let mut completeness = ScanCompleteness::Complete;
        completeness.mark(IncompleteReason::EntryLimit);
        partial.scan_completeness = Some(completeness);
        assert_eq!(partial.cleanup_report_state(), CleanupReportState::Partial);
        assert!(partial.begin_cleanup_review().is_none());

        let mut choosing = complete_report();
        let token = choosing.begin_cleanup_review().unwrap();
        choosing.choosing_directory = true;
        assert_eq!(choosing.cleanup_report_state(), CleanupReportState::Busy);
        assert!(!choosing.confirm_cleanup_review(token));
        assert!(choosing.cleanup_review.plan.is_none());
    }

    #[test]
    fn selection_and_destination_changes_invalidate_even_if_changed_back() {
        let mut app = complete_report();
        let old_token = app.begin_cleanup_review().unwrap();
        assert!(app.confirm_cleanup_review(old_token));
        app.update_cleanup_selection(1);
        assert!(app.cleanup_review.plan.is_none());
        assert!(!app.cleanup_review.confirmed);
        app.update_cleanup_selection(1);
        assert_eq!(app.cleanup_selected, vec![0]);
        assert!(!app.confirm_cleanup_review(old_token));

        app.set_cleanup_destination(CleanupDestination::SystemTrash);
        let token = app.begin_cleanup_review().unwrap();
        app.set_cleanup_destination(CleanupDestination::SystemTrash);
        assert_eq!(app.cleanup_review.revision, Some(token));
        assert!(app.cleanup_plan_is_current());
        app.set_cleanup_destination(CleanupDestination::Quarantine);
        app.set_cleanup_destination(CleanupDestination::SystemTrash);
        assert!(!app.confirm_cleanup_review(token));
        let token = app.begin_cleanup_review().unwrap();
        assert!(app.confirm_cleanup_review(token));
        app.clear_cleanup_selection();
        assert!(app.cleanup_selected.is_empty());
        assert!(app.cleanup_review.plan.is_none());
        assert!(!app.cleanup_review.confirmed);
        assert_eq!(app.cleanup_review.page, 0);
    }

    #[test]
    fn root_report_reset_and_failure_discard_the_snapshot() {
        let mut app = complete_report();
        let token = app.begin_cleanup_review().unwrap();
        app.reset_report();
        assert!(app.cleanup_review.plan.is_none());
        assert!(!app.confirm_cleanup_review(token));

        let mut app = complete_report();
        let token = app.begin_cleanup_review().unwrap();
        app.select_root(root().join("different"));
        assert!(app.cleanup_review.plan.is_none());
        assert!(!app.confirm_cleanup_review(token));

        let mut app = complete_report();
        let token = app.begin_cleanup_review().unwrap();
        app.fail_scan("fixture failed".to_owned());
        assert!(app.cleanup_review.plan.is_none());
        assert!(!app.confirm_cleanup_review(token));
    }

    #[test]
    fn finding_browsing_and_capacity_refresh_preserve_a_current_review() {
        let mut app = complete_report();
        let token = app.begin_cleanup_review().unwrap();
        assert!(app.confirm_cleanup_review(token));
        app.findings_browser
            .set_query("a query that hides the selected finding");
        app.findings_browser.cycle_sort();
        app.findings_browser.cycle_completeness();
        app.findings_browser.cycle_confidence();
        app.refresh_findings_view();
        app.findings_browser.move_page(1);
        app.set_cleanup_selected_only(true);
        app.move_cleanup_page(1);
        app.apply_volume_snapshot(vec![], UNIX_EPOCH);
        assert_eq!(app.cleanup_review.revision, Some(token));
        assert!(app.cleanup_review.confirmed);
        assert!(app.cleanup_plan_is_current());
        assert_eq!(app.cleanup_selected, vec![0]);
    }

    #[test]
    fn ignored_late_scanner_events_do_not_mutate_a_reviewed_report() {
        let mut app = complete_report();
        let token = app.begin_cleanup_review().unwrap();
        assert!(app.confirm_cleanup_review(token));
        app.apply_event(ScanEvent::Progress {
            entries: 999,
            findings: 999,
        });
        app.apply_event(ScanEvent::Finding(finding(99)));
        app.apply_event(ScanEvent::Warning {
            path: root().join("late"),
            message: "late".to_owned(),
        });
        assert_eq!(app.cleanup_review.revision, Some(token));
        assert!(app.cleanup_review.confirmed);
        assert!(app.cleanup_plan_is_current());
        assert_eq!(app.findings.len(), 2);
    }

    #[test]
    fn changed_finding_content_is_rejected_even_without_a_revision_update() {
        let mut app = complete_report();
        let token = app.begin_cleanup_review().unwrap();
        app.findings[0].reason = "new evidence".to_owned();
        assert!(!app.cleanup_plan_is_current());
        assert!(!app.confirm_cleanup_review(token));
        assert!(app.cleanup_review.plan.is_none());
        assert!(!app.cleanup_review.confirmed);
    }

    #[test]
    fn hundred_thousand_findings_render_only_one_bounded_page() {
        let mut app = complete_report();
        app.findings = (0..100_003).map(finding).collect();
        app.invalidate_cleanup_review();
        assert_eq!(app.cleanup_visible_count(), 100_003);
        assert_eq!(app.cleanup_page_count(), 5_001);
        assert_eq!(app.cleanup_page_indices(), (0..20).collect::<Vec<_>>());
        app.move_cleanup_page(isize::MAX);
        assert_eq!(app.cleanup_page_number(), 5_001);
        assert_eq!(app.cleanup_page_indices(), vec![100_000, 100_001, 100_002]);
        app.move_cleanup_page(isize::MIN);
        assert_eq!(app.cleanup_page_number(), 1);

        app.cleanup_selected = vec![100_002, 19, 0, 100_003, 19];
        app.set_cleanup_selected_only(true);
        assert_eq!(app.cleanup_visible_count(), 3);
        assert_eq!(app.cleanup_page_indices(), vec![0, 19, 100_002]);
        app.move_cleanup_page(isize::MAX);
        assert_eq!(app.cleanup_page_number(), 1);
        assert!(!app.cleanup_assessment().can_confirm());

        app.clear_cleanup_selection();
        assert_eq!(app.cleanup_visible_count(), 0);
        assert_eq!(app.cleanup_page_count(), 1);
        assert_eq!(app.cleanup_page_number(), 1);
        assert!(app.cleanup_page_indices().is_empty());
    }

    #[test]
    fn pending_review_pagination_uses_frozen_entries_then_returns_to_normal_browsing() {
        let mut app = complete_report();
        app.findings = (0..45).map(finding).collect();
        app.cleanup_selected = (0..45).step_by(2).rev().collect();
        app.invalidate_cleanup_review();
        let token = app.begin_cleanup_review().unwrap();
        assert_eq!(app.cleanup_visible_count(), 23);
        assert_eq!(app.cleanup_page_count(), 2);
        assert_eq!(
            app.cleanup_page_indices(),
            (0..40).step_by(2).collect::<Vec<_>>()
        );
        app.move_cleanup_page(1);
        assert_eq!(app.cleanup_page_indices(), vec![40, 42, 44]);
        assert!(app.cleanup_plan_is_current());
        assert!(app.confirm_cleanup_review(token));
        assert_eq!(app.cleanup_visible_count(), 45);
        assert_eq!(app.cleanup_page_count(), 3);
        assert!(app.cleanup_review.confirmed);
    }
}
