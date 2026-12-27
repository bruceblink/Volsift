//! Independent candidate summary. Never use candidate weights as directory usage.
use std::cmp::Ordering;

use diskloom_core::{Finding, FindingCategory};
use gpui_kit::{
    AnyElement, IntoElement, ParentElement, Rgba, Styled, component::v_flex, div, px, rgb,
};

use super::volume::format_bytes;
use super::{category_label, muted};

const CATEGORY_COUNT: usize = 4;
const TOP_LIMIT: usize = 6;
const CATEGORIES: [FindingCategory; CATEGORY_COUNT] = [
    FindingCategory::DependencyInstall,
    FindingCategory::GeneratedArtifact,
    FindingCategory::ToolCache,
    FindingCategory::ModelCache,
];

fn category_index(category: FindingCategory) -> usize {
    match category {
        FindingCategory::DependencyInstall => 0,
        FindingCategory::GeneratedArtifact => 1,
        FindingCategory::ToolCache => 2,
        FindingCategory::ModelCache => 3,
    }
}

fn category_color(index: usize) -> Rgba {
    rgb([0x31D7E9, 0x51CBAA, 0xB7F34A, 0x68A9F7][index])
}

#[derive(Debug, Default, Clone)]
pub(super) struct CategorySummary {
    pub(super) bytes: u128,
    pub(super) count: usize,
    pub(super) pending_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ranked {
    index: usize,
    bytes: u64,
    pending: bool,
}

fn ranking(a: &Ranked, b: &Ranked) -> Ordering {
    a.pending
        .cmp(&b.pending)
        .then(b.bytes.cmp(&a.bytes))
        .then(a.index.cmp(&b.index))
}

fn insert_ranked(items: &mut Vec<Ranked>, entry: Ranked, limit: usize) {
    if items.len() == limit && ranking(&entry, &items[limit - 1]) != Ordering::Less {
        return;
    }
    let position = items
        .binary_search_by(|item| ranking(item, &entry))
        .unwrap_or_else(|i| i);
    items.insert(position, entry);
    items.truncate(limit);
}

/// The report composition uses wide counters; it is not a physical-space estimate.
#[derive(Debug, Clone)]
pub(super) struct OverviewSummary {
    pub(super) categories: [CategorySummary; CATEGORY_COUNT],
    pub(super) bytes: u128,
    pub(super) count: usize,
    pub(super) partial_count: usize,
    pub(super) pending_count: usize,
    pub(super) top_indices: Vec<usize>,
}

impl OverviewSummary {
    pub(super) fn from_findings(findings: &[Finding]) -> Self {
        let mut categories: [CategorySummary; CATEGORY_COUNT] =
            std::array::from_fn(|_| CategorySummary::default());
        let mut top = Vec::with_capacity(TOP_LIMIT + 1);
        let mut partial_count = 0;
        let mut pending_count = 0;
        let mut bytes = 0_u128;
        for (index, finding) in findings.iter().enumerate() {
            let category = &mut categories[category_index(finding.category)];
            let pending = finding.artifact_pending();
            let logical = if pending {
                0
            } else {
                u128::from(finding.bytes)
            };
            bytes += logical;
            category.bytes += logical;
            category.count += 1;
            category.pending_count += usize::from(pending);
            pending_count += usize::from(pending);
            partial_count += usize::from(!finding.completeness.is_complete());
            let ranked = Ranked {
                index,
                bytes: finding.bytes,
                pending,
            };
            insert_ranked(&mut top, ranked, TOP_LIMIT);
        }
        Self {
            categories,
            bytes,
            count: findings.len(),
            partial_count,
            pending_count,
            top_indices: top.into_iter().map(|item| item.index).collect(),
        }
    }
}

pub(super) fn format_logical_bytes(bytes: u128) -> String {
    if let Ok(bytes) = u64::try_from(bytes) {
        format_bytes(bytes)
    } else {
        // Avoid silently saturating a report containing overlapping/hard-linked data.
        format!("{bytes} B")
    }
}

/// Text legend remains meaningful without colors or chart rendering.
pub(super) fn candidate_legend(summary: &OverviewSummary) -> AnyElement {
    let mut legend = v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap(px(8.0))
        .child(div().text_lg().child("已识别候选"))
        .child(
            div()
                .whitespace_normal()
                .child(if summary.pending_count == 0 {
                    format!(
                        "{} 项 · 逻辑长度合计 {} · 部分统计 {} 项",
                        summary.count,
                        format_logical_bytes(summary.bytes),
                        summary.partial_count
                    )
                } else {
                    format!(
                        "{} 项 · 已统计 {} · 待统计 {} 项 · 部分统计 {} 项",
                        summary.count,
                        if summary.count == summary.pending_count {
                            "未知".to_owned()
                        } else {
                            format_logical_bytes(summary.bytes)
                        },
                        summary.pending_count,
                        summary.partial_count - summary.pending_count
                    )
                }),
        );
    legend = legend.child(
        div()
            .text_color(muted())
            .text_sm()
            .whitespace_normal()
            .child("候选目录内按文件身份去重；与卷容量和按路径统计的目录旭日图独立，不代表可释放空间。"),
    );
    if summary.count == 0 {
        legend = legend.child(
            div()
                .text_color(muted())
                .whitespace_normal()
                .child("暂无扫描候选结果。"),
        );
    }
    for (index, category) in summary.categories.iter().enumerate() {
        if category.count == 0 {
            continue;
        }
        legend = legend.child(
            gpui_kit::component::h_flex()
                .gap(px(8.0))
                .items_center()
                .flex_wrap()
                .child(
                    div()
                        .size(px(10.0))
                        .rounded(px(2.0))
                        .bg(category_color(index))
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .text_color(muted())
                        .child(category_label(CATEGORIES[index])),
                )
                .child(div().child(if category.pending_count == 0 {
                    format!(
                        "{} 项 · {}",
                        category.count,
                        format_logical_bytes(category.bytes)
                    )
                } else {
                    format!(
                        "{} 项 · {} 项待统计 · 已统计 {}",
                        category.count,
                        category.pending_count,
                        if category.count == category.pending_count {
                            "未知".to_owned()
                        } else {
                            format_logical_bytes(category.bytes)
                        }
                    )
                })),
        );
    }
    legend.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use diskloom_core::{
        CleanupDisposition, Confidence, IncompleteReason, SafetyClass, ScanCompleteness,
    };
    use std::path::PathBuf;

    fn finding(index: usize, bytes: u64, category: FindingCategory) -> Finding {
        Finding {
            rule_id: "fixture".into(),
            path: PathBuf::from(format!("/fixture/{index}")),
            category,
            bytes,
            item_count: 1,
            completeness: ScanCompleteness::Complete,
            confidence: Confidence::High,
            reason: "fixture".into(),
            safety_class: SafetyClass::ReviewRequired,
            cleanup_disposition: CleanupDisposition::ReportOnly,
        }
    }

    #[test]
    fn empty_and_zero_byte_reports_do_not_invent_segments() {
        let empty = OverviewSummary::from_findings(&[]);
        assert_eq!((empty.count, empty.bytes), (0, 0));
        let zero = OverviewSummary::from_findings(&[finding(0, 0, CATEGORIES[0])]);
        assert_eq!((zero.count, zero.bytes), (1, 0));
        assert_eq!(zero.top_indices, vec![0]);
    }

    #[test]
    fn ranking_and_category_totals_use_real_report_values() {
        let mut findings = vec![
            finding(0, 1, CATEGORIES[0]),
            finding(1, 9, CATEGORIES[1]),
            finding(2, 9, CATEGORIES[0]),
            finding(3, 5, CATEGORIES[3]),
        ];
        findings[3].completeness.mark(IncompleteReason::EntryLimit);
        let result = OverviewSummary::from_findings(&findings);
        assert_eq!(
            (result.bytes, result.count, result.partial_count),
            (24, 4, 1)
        );
        assert_eq!(result.top_indices, [1, 2, 3, 0]);
        assert_eq!(result.categories[0].bytes, 10);
        assert_eq!(result.categories[1].bytes, 9);
        assert_eq!(result.categories[3].bytes, 5);
    }

    #[test]
    fn category_totals_preserve_all_candidate_bytes() {
        let findings: Vec<_> = (0..100)
            .map(|i| finding(i, i as u64 + 1, CATEGORIES[i % 4]))
            .collect();
        let result = OverviewSummary::from_findings(&findings);
        assert_eq!(result.top_indices, [99, 98, 97, 96, 95, 94]);
        assert_eq!(
            result.categories.iter().map(|c| c.bytes).sum::<u128>(),
            result.bytes
        );
        assert_eq!(
            result.categories.iter().map(|c| c.count).sum::<usize>(),
            result.count
        );
    }

    #[test]
    fn aggregate_uses_wide_counters_without_u64_saturation() {
        let result = OverviewSummary::from_findings(&[
            finding(0, u64::MAX, CATEGORIES[0]),
            finding(1, u64::MAX, CATEGORIES[0]),
        ]);
        assert_eq!(result.bytes, u128::from(u64::MAX) * 2);
        assert_eq!(
            result.categories.iter().map(|s| s.bytes).sum::<u128>(),
            result.bytes
        );
        assert_eq!(
            format_logical_bytes(result.bytes),
            format!("{} B", result.bytes)
        );
    }

    #[test]
    fn pending_artifacts_do_not_count_as_measured_zero() {
        let mut pending = finding(0, 0, CATEGORIES[0]);
        pending.completeness.mark(IncompleteReason::ArtifactPending);
        let result = OverviewSummary::from_findings(&[pending, finding(1, 0, CATEGORIES[0])]);
        assert_eq!(result.pending_count, 1);
        assert_eq!(result.categories[0].pending_count, 1);
        assert_eq!(result.top_indices, [1, 0]);
    }
}
