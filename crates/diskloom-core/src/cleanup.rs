//! Pure, read-only assessment of a selection from a scan report.
//!
//! These checks establish the consistency of a reviewable preview, not the
//! identity of a filesystem object, authority to modify it, or reclaimable
//! disk space. A future executor must independently revalidate live paths,
//! permissions, identity, and explicit execution confirmation.

use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

use crate::{Confidence, Finding, SafetyClass};

/// Whether the source report can be used for a consistent review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupReportState {
    /// No completed report, or its authorization is unavailable.
    Unavailable,
    /// A scan, directory selection or authorization change is in progress.
    Busy,
    /// The last scan failed.
    Failed,
    /// The report is incomplete, including cancellation.
    Partial,
    /// A completed, fully measured report.
    Complete,
}

/// Reasons a preview cannot be confirmed as reviewed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CleanupIssue {
    /// No complete report is available.
    ReportUnavailable,
    /// A report or authorization is changing.
    ReportBusy,
    /// The source scan failed.
    ReportFailed,
    /// The source scan was partial.
    ReportPartial,
    /// No findings are selected.
    EmptySelection,
    /// The selected root is absent or lexically invalid.
    InvalidRoot,
    /// A selection references an index outside the report.
    StaleSelection,
    /// The same finding index occurs multiple times.
    DuplicateSelection,
    /// A selected finding has a relative or parent-traversing path.
    InvalidPath,
    /// A selected finding is the scan root itself.
    RootSelected,
    /// A selected finding is not lexically below the scan root.
    OutsideRoot,
    /// A directory path occurs in more than one selected finding.
    DuplicatePath,
    /// Selected paths have an ancestor/descendant relationship.
    OverlappingPaths,
    /// A selected finding was not fully measured.
    PartialFinding,
    /// A selected finding has only low-confidence evidence.
    LowConfidence,
    /// A selected finding is marked as user-managed.
    UserManaged,
}

/// Assessment of a particular report and selection, without filesystem I/O.
///
/// Even a confirmable assessment is report-only. Distinct paths may identify
/// the same files (for example via hard links, case-insensitive aliases, or
/// concurrent renames). The sum is not a promise of physical space recovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupAssessment {
    /// Number of distinct, valid finding indices in the selection.
    pub selected_count: usize,
    /// Exact sum of reported logical lengths, once per valid selected index.
    ///
    /// u128 accommodates u64 lengths for every index in an addressable slice.
    /// This is a logical sum, not physical or reclaimable disk space.
    pub logical_bytes: u128,
    /// Number of selected findings with partial measurements.
    pub partial_count: usize,
    /// Distinct consistency blockers, in stable enum order.
    pub issues: BTreeSet<CleanupIssue>,
}

impl CleanupAssessment {
    /// Whether the current preview may be acknowledged as reviewed.
    ///
    /// This grants no authorization and cannot be used to execute cleanup.
    pub fn can_confirm(&self) -> bool {
        self.selected_count > 0 && self.issues.is_empty()
    }
}

/// A proposed destination for a future cleanup operation.
///
/// These are planning choices only. No destination path is resolved, created,
/// reserved, or guaranteed to be available. Neither choice grants write access.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CleanupDestination {
    /// Plan to use the operating system's trash, if a future executor supports it.
    SystemTrash,
    /// Plan to use a separately authorized quarantine, if one becomes available.
    Quarantine,
}

/// An immutable copy of one selected finding and its original report index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFinding {
    source_index: usize,
    finding: Finding,
}

impl PlannedFinding {
    /// The index in the original report, never a display or pagination index.
    pub fn source_index(&self) -> usize {
        self.source_index
    }

    /// The complete finding as it was when the plan was built.
    pub fn finding(&self) -> &Finding {
        &self.finding
    }
}

/// A frozen, consistent report preview. It is never an execution capability.
///
/// A caller may show this snapshot in a separate review step. Acknowledging it
/// must remain a UI state; neither the plan nor its revision grants permission
/// to open, move, delete, or otherwise modify filesystem objects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupPlan {
    root: PathBuf,
    report_revision: u64,
    source_finding_count: usize,
    destination: CleanupDestination,
    entries: Vec<PlannedFinding>,
    assessment: CleanupAssessment,
}

impl CleanupPlan {
    /// Freeze a consistent selection from a completed report.
    ///
    /// `report_revision` is a caller-owned revision for the complete source
    /// context. The caller must replace it for every report, authorization,
    /// selection, or destination change and must never reuse a revision while
    /// a snapshot can still be acknowledged. A report's unselected findings
    /// are not cloned, so the revision contract also covers their changes.
    ///
    /// No filesystem validation or write authorization takes place.
    pub fn build(
        root: Option<&Path>,
        report_revision: u64,
        report: CleanupReportState,
        findings: &[Finding],
        selected: &[usize],
        destination: CleanupDestination,
    ) -> Result<Self, CleanupAssessment> {
        let assessment = assess_cleanup(root, report, findings, selected);
        if !assessment.can_confirm() {
            return Err(assessment);
        }
        // The successful assessment guarantees an absolute root and valid,
        // distinct source indices. Canonical order makes display order irrelevant.
        let root = root
            .expect("a confirmable assessment has a root")
            .to_path_buf();
        let mut indices = selected.to_vec();
        indices.sort_unstable();
        let entries = indices
            .into_iter()
            .map(|source_index| PlannedFinding {
                source_index,
                finding: findings[source_index].clone(),
            })
            .collect();
        Ok(Self {
            root,
            report_revision,
            source_finding_count: findings.len(),
            destination,
            entries,
            assessment,
        })
    }

    /// The explicit scan root copied from the reviewed source.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The caller-owned source-context revision frozen by this plan.
    pub fn report_revision(&self) -> u64 {
        self.report_revision
    }

    /// The proposed destination, without implying implementation or availability.
    pub fn destination(&self) -> CleanupDestination {
        self.destination
    }

    /// Selected findings in original report-index order.
    pub fn entries(&self) -> &[PlannedFinding] {
        &self.entries
    }

    /// The consistency assessment at snapshot creation.
    pub fn assessment(&self) -> &CleanupAssessment {
        &self.assessment
    }

    /// Whether this preview still matches the current source context.
    ///
    /// This check supports rejection of a stale review callback. It requires
    /// the same revision, complete report, root, destination, finding count,
    /// exact selected index set, and complete selected Finding values.
    /// Selection order alone is irrelevant, but duplicate indices are rejected.
    ///
    /// A matching snapshot is still report-only: no live filesystem identity,
    /// authority, symlink, hard-link, or destination availability check is made.
    pub fn matches_source(
        &self,
        root: Option<&Path>,
        report_revision: u64,
        report: CleanupReportState,
        findings: &[Finding],
        selected: &[usize],
        destination: CleanupDestination,
    ) -> bool {
        if report_revision != self.report_revision
            || report != CleanupReportState::Complete
            || root != Some(self.root.as_path())
            || destination != self.destination
            || findings.len() != self.source_finding_count
            || selected.len() != self.entries.len()
        {
            return false;
        }
        let mut indices = selected.to_vec();
        indices.sort_unstable();
        indices.iter().zip(&self.entries).all(|(index, entry)| {
            *index == entry.source_index && findings.get(*index) == Some(&entry.finding)
        })
    }
}

fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|component| component == Component::ParentDir)
}

/// Assess a set of finding indices against one report and one explicit root.
///
/// Path checks are lexical and component-based; the function never resolves
/// symlinks, reads a parent directory, or opens files. Windows comparisons
/// are conservative native path comparisons, not a filesystem identity check.
/// Invalid indices and duplicates are reported, never silently accepted.
/// Overlap detection sorts paths once, avoiding pairwise quadratic scans.
pub fn assess_cleanup(
    root: Option<&Path>,
    report: CleanupReportState,
    findings: &[Finding],
    selected: &[usize],
) -> CleanupAssessment {
    let mut assessment = CleanupAssessment {
        selected_count: 0,
        logical_bytes: 0,
        partial_count: 0,
        issues: BTreeSet::new(),
    };
    let report_issue = match report {
        CleanupReportState::Unavailable => Some(CleanupIssue::ReportUnavailable),
        CleanupReportState::Busy => Some(CleanupIssue::ReportBusy),
        CleanupReportState::Failed => Some(CleanupIssue::ReportFailed),
        CleanupReportState::Partial => Some(CleanupIssue::ReportPartial),
        CleanupReportState::Complete => None,
    };
    if let Some(issue) = report_issue {
        assessment.issues.insert(issue);
    }
    if selected.is_empty() {
        assessment.issues.insert(CleanupIssue::EmptySelection);
    }
    let root = root.filter(|path| valid_path(path));
    if root.is_none() {
        assessment.issues.insert(CleanupIssue::InvalidRoot);
    }
    let mut indices = BTreeSet::new();
    let mut paths = Vec::new();
    for &index in selected {
        if !indices.insert(index) {
            assessment.issues.insert(CleanupIssue::DuplicateSelection);
            continue;
        }
        let Some(finding) = findings.get(index) else {
            assessment.issues.insert(CleanupIssue::StaleSelection);
            continue;
        };
        assessment.selected_count += 1;
        assessment.logical_bytes += u128::from(finding.bytes);
        if !finding.completeness.is_complete() {
            assessment.partial_count += 1;
            assessment.issues.insert(CleanupIssue::PartialFinding);
        }
        if finding.confidence == Confidence::Low {
            assessment.issues.insert(CleanupIssue::LowConfidence);
        }
        if finding.safety_class == SafetyClass::UserManaged {
            assessment.issues.insert(CleanupIssue::UserManaged);
        }
        let path = finding.path.as_path();
        if !valid_path(path) {
            assessment.issues.insert(CleanupIssue::InvalidPath);
            continue;
        }
        if let Some(root) = root {
            if path == root {
                assessment.issues.insert(CleanupIssue::RootSelected);
            } else if !path.starts_with(root) {
                assessment.issues.insert(CleanupIssue::OutsideRoot);
            }
        }
        paths.push(path);
    }
    paths.sort_unstable();
    for pair in paths.windows(2) {
        if pair[0] == pair[1] {
            assessment.issues.insert(CleanupIssue::DuplicatePath);
        } else if pair[1].starts_with(pair[0]) {
            assessment.issues.insert(CleanupIssue::OverlappingPaths);
        }
    }
    assessment
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CleanupDisposition, FindingCategory, IncompleteReason, ScanCompleteness};
    use std::path::PathBuf;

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

    fn candidate(path: PathBuf, bytes: u64) -> Finding {
        Finding {
            rule_id: "test.artifact".to_owned(),
            path,
            category: FindingCategory::GeneratedArtifact,
            bytes,
            item_count: 1,
            completeness: ScanCompleteness::Complete,
            confidence: Confidence::High,
            reason: "fixture".to_owned(),
            safety_class: SafetyClass::ReviewRequired,
            cleanup_disposition: CleanupDisposition::ReportOnly,
        }
    }

    fn complete(findings: &[Finding], selected: &[usize]) -> CleanupAssessment {
        assess_cleanup(
            Some(&root()),
            CleanupReportState::Complete,
            findings,
            selected,
        )
    }

    #[test]
    fn disjoint_complete_findings_allow_review_only() {
        let findings = [
            candidate(root().join("a/target"), 20),
            candidate(root().join("b/target"), 30),
        ];
        let plan = complete(&findings, &[1, 0]);
        assert!(plan.can_confirm());
        assert_eq!(
            (plan.selected_count, plan.logical_bytes, plan.partial_count),
            (2, 50, 0)
        );
        assert!(
            findings
                .iter()
                .all(|finding| finding.cleanup_disposition == CleanupDisposition::ReportOnly)
        );
        assert_eq!(plan, complete(&findings, &[0, 1]));
    }

    #[test]
    fn rejects_unavailable_busy_failed_and_partial_reports() {
        let findings = [candidate(root().join("target"), 1)];
        for (state, issue) in [
            (
                CleanupReportState::Unavailable,
                CleanupIssue::ReportUnavailable,
            ),
            (CleanupReportState::Busy, CleanupIssue::ReportBusy),
            (CleanupReportState::Failed, CleanupIssue::ReportFailed),
            (CleanupReportState::Partial, CleanupIssue::ReportPartial),
        ] {
            let result = assess_cleanup(Some(&root()), state, &findings, &[0]);
            assert_eq!(result.issues, BTreeSet::from([issue]));
            assert!(!result.can_confirm());
        }
    }

    #[test]
    fn rejects_empty_duplicate_and_stale_selection_without_double_counting() {
        let findings = [candidate(root().join("target"), 10)];
        assert_eq!(
            complete(&findings, &[]).issues,
            BTreeSet::from([CleanupIssue::EmptySelection])
        );
        let result = complete(&findings, &[0, 0, 7]);
        assert_eq!(
            result.issues,
            BTreeSet::from([
                CleanupIssue::DuplicateSelection,
                CleanupIssue::StaleSelection
            ])
        );
        assert_eq!((result.selected_count, result.logical_bytes), (1, 10));
        assert!(!result.can_confirm());
    }

    #[test]
    fn scope_is_strict_descendant_by_components_not_text_prefix() {
        let root = root();
        let findings = [
            candidate(root.clone(), 1),
            candidate(root.with_file_name("fixture-other").join("target"), 1),
            candidate(root.join("a/../outside"), 1),
            candidate(PathBuf::from("relative"), 1),
        ];
        let result = assess_cleanup(
            Some(&root),
            CleanupReportState::Complete,
            &findings,
            &[0, 1, 2, 3],
        );
        assert_eq!(
            result.issues,
            BTreeSet::from([
                CleanupIssue::RootSelected,
                CleanupIssue::OutsideRoot,
                CleanupIssue::InvalidPath
            ])
        );
        assert!(!result.can_confirm());
        let invalid = assess_cleanup(None, CleanupReportState::Complete, &findings, &[0]);
        assert!(invalid.issues.contains(&CleanupIssue::InvalidRoot));
        let invalid = assess_cleanup(
            Some(Path::new("relative")),
            CleanupReportState::Complete,
            &findings,
            &[0],
        );
        assert!(invalid.issues.contains(&CleanupIssue::InvalidRoot));
    }

    #[test]
    fn duplicate_and_nested_paths_block_review_but_similar_names_do_not() {
        let findings = [
            candidate(root().join("target"), 10),
            candidate(root().join("target/debug"), 5),
            candidate(root().join("target"), 10),
            candidate(root().join("target-other"), 20),
        ];
        let result = complete(&findings, &[3, 1, 2, 0]);
        assert_eq!(
            result.issues,
            BTreeSet::from([CleanupIssue::DuplicatePath, CleanupIssue::OverlappingPaths])
        );
        assert!(!result.can_confirm());
        assert!(complete(&findings, &[0, 3]).can_confirm());
    }

    #[test]
    fn incomplete_low_confidence_and_user_managed_are_distinct_blockers() {
        let mut finding = candidate(root().join("cache"), 10);
        finding.completeness.mark(IncompleteReason::IoError);
        finding.confidence = Confidence::Low;
        finding.safety_class = SafetyClass::UserManaged;
        let result = complete(&[finding], &[0]);
        assert_eq!(result.partial_count, 1);
        assert_eq!(
            result.issues,
            BTreeSet::from([
                CleanupIssue::PartialFinding,
                CleanupIssue::LowConfidence,
                CleanupIssue::UserManaged
            ])
        );
        assert!(!result.can_confirm());
    }

    #[test]
    fn wide_logical_sum_remains_exact_above_u64() {
        let findings = [
            candidate(root().join("a"), u64::MAX),
            candidate(root().join("b"), 1),
            candidate(root().join("c"), u64::MAX),
        ];
        let result = complete(&findings, &[0, 1, 2]);
        assert_eq!(result.logical_bytes, u128::from(u64::MAX) * 2 + 1);
        assert!(result.issues.is_empty());
        assert!(result.can_confirm());
        let plan = build_plan(&findings, &[2, 0, 1]);
        assert_eq!(plan.assessment().logical_bytes, result.logical_bytes);
    }

    #[cfg(unix)]
    #[test]
    fn native_non_unicode_paths_are_compared_without_lossy_conversion() {
        use std::os::unix::ffi::OsStringExt;
        let a = root().join(std::ffi::OsString::from_vec(vec![b'a', 0xff]));
        let b = root().join(std::ffi::OsString::from_vec(vec![b'a', 0xfe]));
        let findings = [
            candidate(a.clone(), 1),
            candidate(b, 1),
            candidate(a.join("nested"), 1),
        ];
        assert!(complete(&findings, &[0, 1]).can_confirm());
        assert_eq!(
            complete(&findings, &[0, 2]).issues,
            BTreeSet::from([CleanupIssue::OverlappingPaths])
        );
    }

    fn build_plan(findings: &[Finding], selected: &[usize]) -> CleanupPlan {
        CleanupPlan::build(
            Some(&root()),
            7,
            CleanupReportState::Complete,
            findings,
            selected,
            CleanupDestination::SystemTrash,
        )
        .unwrap()
    }

    #[test]
    fn plan_freezes_full_findings_in_original_index_order() {
        let mut findings = [
            candidate(root().join("a/target"), 20),
            candidate(root().join("b/target"), 30),
        ];
        let plan = build_plan(&findings, &[1, 0]);
        assert_eq!(plan.root(), root());
        assert_eq!(plan.report_revision(), 7);
        assert_eq!(plan.destination(), CleanupDestination::SystemTrash);
        assert_eq!(plan.assessment().selected_count, 2);
        assert_eq!(plan.entries()[0].source_index(), 0);
        assert_eq!(plan.entries()[1].source_index(), 1);
        assert_eq!(plan.entries()[0].finding(), &findings[0]);
        assert_eq!(plan.entries()[1].finding(), &findings[1]);
        findings[0].bytes = 100;
        findings[0].reason = "changed after snapshot".to_owned();
        findings[0].path = root().join("elsewhere");
        assert_eq!(plan.entries()[0].finding().bytes, 20);
        assert_eq!(plan.entries()[0].finding().reason, "fixture");
        assert_eq!(plan.entries()[0].finding().path, root().join("a/target"));
        assert_eq!(
            plan.entries()[0].finding().cleanup_disposition,
            CleanupDisposition::ReportOnly
        );
    }

    #[test]
    fn a_blocked_assessment_cannot_become_a_plan() {
        let findings = [candidate(root().join("a"), 1)];
        for (state, selected) in [
            (CleanupReportState::Complete, vec![]),
            (CleanupReportState::Busy, vec![0]),
            (CleanupReportState::Partial, vec![0]),
            (CleanupReportState::Failed, vec![0]),
            (CleanupReportState::Unavailable, vec![0]),
            (CleanupReportState::Complete, vec![0, 0]),
            (CleanupReportState::Complete, vec![5]),
        ] {
            let result = CleanupPlan::build(
                Some(&root()),
                7,
                state,
                &findings,
                &selected,
                CleanupDestination::Quarantine,
            );
            assert_eq!(
                result.unwrap_err(),
                assess_cleanup(Some(&root()), state, &findings, &selected)
            );
        }
    }

    #[test]
    fn plan_matches_selection_set_but_rejects_revisions_states_and_destinations() {
        let findings = [
            candidate(root().join("a"), 20),
            candidate(root().join("b"), 30),
        ];
        let plan = build_plan(&findings, &[1, 0]);
        for selected in [[0, 1], [1, 0]] {
            assert!(plan.matches_source(
                Some(&root()),
                7,
                CleanupReportState::Complete,
                &findings,
                &selected,
                CleanupDestination::SystemTrash,
            ));
        }
        for (revision, state, destination) in [
            (
                8,
                CleanupReportState::Complete,
                CleanupDestination::SystemTrash,
            ),
            (
                6,
                CleanupReportState::Complete,
                CleanupDestination::SystemTrash,
            ),
            (7, CleanupReportState::Busy, CleanupDestination::SystemTrash),
            (
                7,
                CleanupReportState::Failed,
                CleanupDestination::SystemTrash,
            ),
            (
                7,
                CleanupReportState::Partial,
                CleanupDestination::SystemTrash,
            ),
            (
                7,
                CleanupReportState::Unavailable,
                CleanupDestination::SystemTrash,
            ),
            (
                7,
                CleanupReportState::Complete,
                CleanupDestination::Quarantine,
            ),
        ] {
            assert!(!plan.matches_source(
                Some(&root()),
                revision,
                state,
                &findings,
                &[0, 1],
                destination
            ));
        }
    }

    #[test]
    fn plan_rejects_missing_changed_duplicate_or_stale_selection_and_root() {
        let findings = [
            candidate(root().join("a"), 20),
            candidate(root().join("b"), 30),
            candidate(root().join("c"), 40),
        ];
        let plan = build_plan(&findings, &[0, 1]);
        for selected in [vec![], vec![0], vec![1, 2], vec![0, 0], vec![0, 9]] {
            assert!(!plan.matches_source(
                Some(&root()),
                7,
                CleanupReportState::Complete,
                &findings,
                &selected,
                CleanupDestination::SystemTrash,
            ));
        }
        for changed_root in [None, Some(root().join("child"))] {
            assert!(!plan.matches_source(
                changed_root.as_deref(),
                7,
                CleanupReportState::Complete,
                &findings,
                &[0, 1],
                CleanupDestination::SystemTrash,
            ));
        }
        let mut appended = findings.to_vec();
        appended.push(candidate(root().join("d"), 50));
        for changed_report in [&findings[..2], appended.as_slice()] {
            assert!(!plan.matches_source(
                Some(&root()),
                7,
                CleanupReportState::Complete,
                changed_report,
                &[0, 1],
                CleanupDestination::SystemTrash,
            ));
        }
    }

    #[test]
    fn selected_metadata_changes_cannot_match_an_old_snapshot() {
        let original = candidate(root().join("a"), 20);
        let findings = [original.clone()];
        let plan = build_plan(&findings, &[0]);
        let mut changed = Vec::new();
        let mut finding = original.clone();
        finding.path = root().join("b");
        changed.push(finding);
        let mut finding = original.clone();
        finding.bytes += 1;
        changed.push(finding);
        let mut finding = original.clone();
        finding.item_count += 1;
        changed.push(finding);
        let mut finding = original.clone();
        finding.reason = "new evidence".to_owned();
        changed.push(finding);
        let mut finding = original.clone();
        finding.rule_id = "new.rule".to_owned();
        changed.push(finding);
        let mut finding = original.clone();
        finding.confidence = Confidence::Medium;
        changed.push(finding);
        let mut finding = original.clone();
        finding.safety_class = SafetyClass::UserManaged;
        changed.push(finding);
        let mut finding = original.clone();
        finding.category = FindingCategory::ToolCache;
        changed.push(finding);
        let mut finding = original;
        finding.completeness.mark(IncompleteReason::IoError);
        changed.push(finding);
        for finding in changed {
            assert!(!plan.matches_source(
                Some(&root()),
                7,
                CleanupReportState::Complete,
                &[finding],
                &[0],
                CleanupDestination::SystemTrash,
            ));
        }
    }

    #[test]
    fn nested_and_duplicate_paths_are_detected_regardless_of_selection_order() {
        let findings = [
            candidate(root().join("a/target/deep/subdir"), 1),
            candidate(root().join("a/target-other"), 1),
            candidate(root().join("a/target"), 1),
            candidate(root().join("a/target/deep"), 1),
            candidate(root().join("a/target"), 1),
        ];
        for selected in [[0, 1, 2, 3, 4], [4, 3, 2, 1, 0], [1, 3, 4, 0, 2]] {
            assert_eq!(
                complete(&findings, &selected).issues,
                BTreeSet::from([CleanupIssue::DuplicatePath, CleanupIssue::OverlappingPaths])
            );
        }
        assert!(complete(&findings, &[1, 2]).can_confirm());
        assert_eq!(
            complete(&findings, &[0, 2]).issues,
            BTreeSet::from([CleanupIssue::OverlappingPaths])
        );
    }

    #[cfg(windows)]
    #[test]
    fn non_unicode_windows_paths_are_frozen_without_replacement() {
        use std::{ffi::OsString, os::windows::ffi::OsStringExt};
        let a = root().join(OsString::from_wide(&[0x61, 0xd800]));
        let b = root().join(OsString::from_wide(&[0x61, 0xd801]));
        let findings = [
            candidate(a.clone(), 1),
            candidate(b.clone(), 2),
            candidate(a.join("nested"), 1),
        ];
        let plan = build_plan(&findings, &[0, 1]);
        assert_eq!(plan.entries()[0].finding().path, a);
        assert_eq!(plan.entries()[1].finding().path, b);
        assert_eq!(
            complete(&findings, &[0, 2]).issues,
            BTreeSet::from([CleanupIssue::OverlappingPaths])
        );
    }
}
