//! Report-local filtering and bounded presentation. Original report indices
//! are the only row identities; filtering never mutates findings or selection.

use super::{category_label, confidence_label, path_text::PathText};
use diskloom_core::{Confidence, Finding, FindingCategory};

pub(super) const PAGE_SIZE: usize = 20;
const MAX_QUERY_BYTES: usize = 4096;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum CompletenessFilter {
    #[default]
    All,
    Complete,
    Partial,
}

impl CompletenessFilter {
    pub(super) fn next(self) -> Self {
        match self {
            Self::All => Self::Complete,
            Self::Complete => Self::Partial,
            Self::Partial => Self::All,
        }
    }
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::All => "全部",
            Self::Complete => "完整",
            Self::Partial => "部分",
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum FindingSort {
    #[default]
    SizeDescending,
    SizeAscending,
    PathAscending,
    Received,
}

impl FindingSort {
    pub(super) fn next(self) -> Self {
        match self {
            Self::SizeDescending => Self::SizeAscending,
            Self::SizeAscending => Self::PathAscending,
            Self::PathAscending => Self::Received,
            Self::Received => Self::SizeDescending,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::SizeDescending => "容量降序",
            Self::SizeAscending => "容量升序",
            Self::PathAscending => "原生路径顺序",
            Self::Received => "接收顺序",
        }
    }
}

pub(super) const CATEGORIES: [FindingCategory; 4] = [
    FindingCategory::DependencyInstall,
    FindingCategory::GeneratedArtifact,
    FindingCategory::ToolCache,
    FindingCategory::ModelCache,
];

pub(super) fn next_confidence(current: Option<Confidence>) -> Option<Confidence> {
    match current {
        None => Some(Confidence::High),
        Some(Confidence::High) => Some(Confidence::Medium),
        Some(Confidence::Medium) => Some(Confidence::Low),
        Some(Confidence::Low) => None,
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct FindingFilter {
    pub(super) query: String,
    pub(super) category: Option<FindingCategory>,
    pub(super) confidence: Option<Confidence>,
    pub(super) completeness: CompletenessFilter,
    pub(super) sort: FindingSort,
}

impl FindingFilter {
    fn accepts(&self, finding: &Finding, terms: &[String]) -> bool {
        if self
            .category
            .is_some_and(|category| category != finding.category)
            || self
                .confidence
                .is_some_and(|confidence| confidence != finding.confidence)
            || match self.completeness {
                CompletenessFilter::All => false,
                CompletenessFilter::Complete => !finding.completeness.is_complete(),
                CompletenessFilter::Partial => finding.completeness.is_complete(),
            }
        {
            return false;
        }
        if terms.is_empty() {
            return true;
        }
        // The displayed lossless path is searchable, not a lossy replacement
        // string. This is a textual search, not a native path identity check.
        let fields = [
            PathText::new(&finding.path).text.to_lowercase(),
            finding.rule_id.to_lowercase(),
            finding.reason.to_lowercase(),
            category_label(finding.category).to_lowercase(),
        ];
        terms
            .iter()
            .all(|term| fields.iter().any(|field| field.contains(term)))
    }
}

#[derive(Debug, Default)]
pub(super) struct FindingsBrowser {
    filter: FindingFilter,
    matches: Vec<usize>,
    category_counts: [usize; 4],
    cached_len: Option<usize>,
    page: usize,
    pub(super) scroll_revision: u64,
    pub(super) query_error: bool,
}

impl FindingsBrowser {
    pub(super) fn filter(&self) -> &FindingFilter {
        &self.filter
    }

    pub(super) fn set_query(&mut self, query: &str) {
        if query.len() > MAX_QUERY_BYTES {
            self.query_error = true;
            return;
        }
        self.query_error = false;
        let query = query.trim();
        if self.filter.query != query {
            self.filter.query = query.to_owned();
            self.invalidate_filter();
        }
    }

    pub(super) fn set_category(&mut self, category: Option<FindingCategory>) {
        if self.filter.category != category {
            self.filter.category = category;
            self.invalidate_filter();
        }
    }

    pub(super) fn cycle_confidence(&mut self) {
        self.filter.confidence = next_confidence(self.filter.confidence);
        self.invalidate_filter();
    }

    pub(super) fn cycle_completeness(&mut self) {
        self.filter.completeness = self.filter.completeness.next();
        self.invalidate_filter();
    }

    pub(super) fn cycle_sort(&mut self) {
        self.filter.sort = self.filter.sort.next();
        self.invalidate_filter();
    }

    pub(super) fn reset(&mut self) {
        self.filter = FindingFilter::default();
        self.query_error = false;
        self.matches.clear();
        self.category_counts = [0; 4];
        self.invalidate_filter();
    }

    fn invalidate_filter(&mut self) {
        self.cached_len = None;
        self.page = 0;
        self.scroll_revision = self.scroll_revision.wrapping_add(1);
    }

    /// Findings append until reset_report. No full list is cloned or
    /// re-sorted on unrelated timer ticks/repaints. At most one index per
    /// matching finding is kept, and only PAGE_SIZE cards are rendered.
    pub(super) fn refresh(&mut self, findings: &[Finding]) {
        if self.cached_len == Some(findings.len()) {
            return;
        }
        self.matches.clear();
        self.category_counts = [0; 4];
        let terms: Vec<_> = self
            .filter
            .query
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        for (index, finding) in findings.iter().enumerate() {
            if let Some(category) = CATEGORIES
                .iter()
                .position(|category| *category == finding.category)
            {
                self.category_counts[category] += 1;
            }
            if self.filter.accepts(finding, &terms) {
                self.matches.push(index);
            }
        }
        match self.filter.sort {
            FindingSort::SizeDescending => self.matches.sort_unstable_by(|&a, &b| {
                findings[b].bytes.cmp(&findings[a].bytes).then(a.cmp(&b))
            }),
            FindingSort::SizeAscending => self.matches.sort_unstable_by(|&a, &b| {
                findings[a].bytes.cmp(&findings[b].bytes).then(a.cmp(&b))
            }),
            FindingSort::PathAscending => self
                .matches
                .sort_unstable_by(|&a, &b| findings[a].path.cmp(&findings[b].path).then(a.cmp(&b))),
            FindingSort::Received => {}
        }
        self.cached_len = Some(findings.len());
        self.page = self.page.min(self.page_count() - 1);
    }

    pub(super) fn category_count(&self, index: usize) -> usize {
        self.category_counts[index]
    }

    pub(super) fn match_count(&self) -> usize {
        self.matches.len()
    }

    pub(super) fn page_count(&self) -> usize {
        self.matches.len().div_ceil(PAGE_SIZE).max(1)
    }

    pub(super) fn page_number(&self) -> usize {
        self.page + 1
    }

    pub(super) fn page_indices(&self) -> &[usize] {
        let start = self.page * PAGE_SIZE;
        &self.matches[start..(start + PAGE_SIZE).min(self.matches.len())]
    }

    /// Adjacent row in the current sorted/filtered page. Never wrap to a
    /// different page or reuse a filtered-out original index.
    pub(super) fn adjacent_index(&self, index: usize, down: bool) -> Option<usize> {
        let rows = self.page_indices();
        let position = rows.iter().position(|&row| row == index)?;
        let next = if down {
            position.checked_add(1)?
        } else {
            position.checked_sub(1)?
        };
        rows.get(next).copied()
    }

    /// The scope panel and applied-query banner each precede the cards as
    /// direct children of the findings scroll container when present.
    pub(super) fn scroll_item_index(&self, index: usize, scope_panel: bool) -> Option<usize> {
        let position = self.page_indices().iter().position(|&row| row == index)?;
        Some(position + usize::from(!self.filter.query.is_empty()) + usize::from(scope_panel))
    }

    pub(super) fn move_page(&mut self, delta: isize) {
        let page = self
            .page
            .saturating_add_signed(delta)
            .min(self.page_count() - 1);
        if page != self.page {
            self.page = page;
            self.scroll_revision = self.scroll_revision.wrapping_add(1);
        }
    }

    pub(super) fn confidence_label(&self) -> &'static str {
        self.filter.confidence.map_or("全部", confidence_label)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diskloom_core::{CleanupDisposition, IncompleteReason, SafetyClass, ScanCompleteness};
    use std::path::PathBuf;

    fn finding(path: impl Into<PathBuf>, bytes: u64, category: FindingCategory) -> Finding {
        Finding {
            rule_id: "fixture.rule".to_owned(),
            path: path.into(),
            category,
            bytes,
            item_count: 1,
            completeness: ScanCompleteness::Complete,
            confidence: Confidence::High,
            reason: "项目标记 Example".to_owned(),
            safety_class: SafetyClass::ReviewRequired,
            cleanup_disposition: CleanupDisposition::ReportOnly,
        }
    }

    #[test]
    fn filters_are_conjunctive_and_search_is_case_insensitive() {
        let mut a = finding("/项目/Alpha/target", 90, CATEGORIES[1]);
        a.rule_id = "rust.target".into();
        let mut b = a.clone();
        b.confidence = Confidence::Low;
        let mut c = a.clone();
        c.completeness.mark(IncompleteReason::DepthLimit);
        let mut d = a.clone();
        d.category = CATEGORIES[0];
        let e = finding("/Beta/target", 50, CATEGORIES[1]);
        let report = [a, b, c, d, e];
        let mut browser = FindingsBrowser::default();
        browser.set_query("ALPHA Rust 项目");
        browser.set_category(Some(CATEGORIES[1]));
        browser.cycle_confidence();
        browser.cycle_completeness();
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[0]);
        assert_eq!(browser.category_count(1), 4);
        assert_eq!(browser.category_count(0), 1);
        browser.cycle_completeness();
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[2]);
    }

    #[test]
    fn all_four_sorts_keep_original_indices_and_stable_ties() {
        let report = [
            finding("/b", 20, CATEGORIES[0]),
            finding("/a", 30, CATEGORIES[0]),
            finding("/c", 30, CATEGORIES[0]),
        ];
        let mut browser = FindingsBrowser::default();
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[1, 2, 0]);
        browser.cycle_sort();
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[0, 1, 2]);
        browser.cycle_sort();
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[1, 0, 2]);
        browser.cycle_sort();
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[0, 1, 2]);
        assert_eq!(report[0].path, PathBuf::from("/b"));
    }

    #[test]
    fn large_report_has_bounded_pages_and_no_missing_indices() {
        let report: Vec<_> = (0..100_003)
            .map(|i| finding(format!("/fixture/{i}"), i, CATEGORIES[(i % 4) as usize]))
            .collect();
        let mut browser = FindingsBrowser::default();
        browser.refresh(&report);
        assert_eq!(browser.match_count(), report.len());
        assert_eq!(browser.page_count(), 5001);
        assert_eq!(browser.page_indices().len(), PAGE_SIZE);
        assert_eq!(browser.page_indices()[0], 100_002);
        browser.move_page(isize::MAX);
        assert_eq!(browser.page_indices(), &[2, 1, 0]);
        browser.move_page(1);
        assert_eq!(browser.page_number(), 5001);
        browser.set_query("impossible");
        browser.refresh(&report);
        assert_eq!(browser.match_count(), 0);
        assert_eq!(browser.page_number(), 1);
        assert!(browser.page_indices().is_empty());
        browser.reset();
        browser.refresh(&report);
        assert_eq!(browser.match_count(), report.len());
        assert_eq!(browser.page_number(), 1);
    }

    #[test]
    fn keyboard_neighbors_follow_sort_filter_and_page_boundaries() {
        let report: Vec<_> = (0..23)
            .map(|i| finding(format!("/fixture/{i}"), i, CATEGORIES[i as usize % 2]))
            .collect();
        let mut browser = FindingsBrowser::default();
        browser.refresh(&report);
        assert_eq!(browser.adjacent_index(22, true), Some(21));
        assert_eq!(browser.adjacent_index(22, false), None);
        assert_eq!(browser.adjacent_index(3, true), None);
        assert_eq!(browser.adjacent_index(2, false), None);
        browser.move_page(1);
        assert_eq!(browser.adjacent_index(2, true), Some(1));
        assert_eq!(browser.adjacent_index(0, true), None);
        browser.set_category(Some(CATEGORIES[0]));
        browser.refresh(&report);
        assert_eq!(browser.adjacent_index(22, true), Some(20));
        assert_eq!(browser.adjacent_index(21, true), None);
        browser.cycle_sort();
        browser.refresh(&report);
        assert_eq!(browser.adjacent_index(0, true), Some(2));
    }

    #[test]
    fn scroll_index_uses_current_page_order_and_accounts_for_query_banner() {
        let report: Vec<_> = (0..23)
            .map(|i| finding(format!("/fixture/{i}"), i, CATEGORIES[0]))
            .collect();
        let mut browser = FindingsBrowser::default();
        browser.refresh(&report);
        assert_eq!(browser.scroll_item_index(22, false), Some(0));
        assert_eq!(browser.scroll_item_index(3, false), Some(19));
        assert_eq!(browser.scroll_item_index(2, false), None);
        browser.move_page(1);
        assert_eq!(browser.scroll_item_index(2, false), Some(0));
        browser.set_query("fixture");
        browser.refresh(&report);
        assert_eq!(browser.scroll_item_index(22, false), Some(1));
        assert_eq!(browser.scroll_item_index(3, false), Some(20));
        assert_eq!(browser.scroll_item_index(2, false), None);
        assert_eq!(browser.scroll_item_index(22, true), Some(2));
        assert_eq!(browser.scroll_item_index(3, true), Some(21));
        assert_eq!(browser.scroll_item_index(2, true), None);
        browser.set_query("");
        browser.refresh(&report);
        assert_eq!(browser.scroll_item_index(22, true), Some(1));
        assert_eq!(browser.scroll_item_index(3, true), Some(20));
        browser.set_query("missing");
        browser.refresh(&report);
        assert_eq!(browser.scroll_item_index(22, false), None);
        assert_eq!(browser.scroll_item_index(22, true), None);
    }

    #[test]
    fn appended_results_refresh_and_reset_invalidates_same_length_report() {
        let mut report = vec![finding("/a", 20, CATEGORIES[0])];
        let mut browser = FindingsBrowser::default();
        browser.set_query("a");
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[0]);
        report.push(finding("/a2", 40, CATEGORIES[0]));
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[1, 0]);
        browser.reset();
        report.clear();
        report.extend([
            finding("/b", 10, CATEGORIES[1]),
            finding("/c", 1, CATEGORIES[2]),
        ]);
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[0, 1]);
        assert_eq!(browser.category_count(0), 0);
        assert_eq!(browser.category_count(2), 1);
    }

    #[test]
    fn overlong_query_is_rejected_without_silently_changing_results() {
        let report = [finding("/a", 1, CATEGORIES[0])];
        let mut browser = FindingsBrowser::default();
        browser.set_query("a");
        browser.refresh(&report);
        browser.set_query(&"x".repeat(MAX_QUERY_BYTES + 1));
        assert!(browser.query_error);
        assert_eq!(browser.filter().query, "a");
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[0]);
        browser.set_query("");
        assert!(!browser.query_error);
    }

    #[cfg(unix)]
    #[test]
    fn encoded_paths_can_be_searched_without_unicode_replacement_collisions() {
        use std::os::unix::ffi::OsStringExt;
        let path = |byte| PathBuf::from(std::ffi::OsString::from_vec(vec![b'/', byte]));
        let report = [
            finding(path(0xff), 1, CATEGORIES[0]),
            finding(path(0x80), 1, CATEGORIES[0]),
        ];
        let mut browser = FindingsBrowser::default();
        browser.set_query("unix-bytes-hex:2fff");
        browser.refresh(&report);
        assert_eq!(browser.page_indices(), &[0]);
        browser.set_query("�");
        browser.refresh(&report);
        assert!(browser.page_indices().is_empty());
    }
}
