//! Prototype overview: volume capacity and independent candidate composition.
//!
//! The volume ring uses OS-reported capacity. The outer two rings use only
//! reported candidate logical lengths, not used volume bytes. Unknown data
//! never creates synthetic segments. Bounded top-N selection keeps rendering
//! cost independent of the number of paths drawn.

use std::{cmp::Ordering, f32::consts::TAU};

use diskloom_core::{Finding, FindingCategory};
use gpui_kit::{
    AnyElement, Background, IntoElement, ParentElement, PathBuilder, Pixels, Point, Rgba, Styled,
    Window, canvas, component::v_flex, div, point, px, rgb,
};

use super::visual::capacity_gradient;
use super::volume::{VolumeInfo, format_bytes, used_fraction};
use super::{canvas as canvas_color, category_label, muted};

const CATEGORY_COUNT: usize = 4;
const TOP_LIMIT: usize = 6;
const PER_CATEGORY_LIMIT: usize = 6;
const CAPACITY_INNER_RADIUS: f32 = 0.40;
const CAPACITY_OUTER_RADIUS: f32 = 0.72;
const CATEGORY_RING_RADII: (f32, f32) = (0.75, 0.83);
const DIRECTORY_RING_RADII: (f32, f32) = (0.86, 0.99);
const CHART_EDGE_INSET: f32 = 3.0;
const AVAILABLE_CAPACITY_COLOR: u32 = 0x343A45;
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
    largest: Vec<Ranked>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ranked {
    index: usize,
    bytes: u64,
}

fn ranking(a: &Ranked, b: &Ranked) -> Ordering {
    b.bytes.cmp(&a.bytes).then(a.index.cmp(&b.index))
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
    pub(super) top_indices: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Segment {
    category: usize,
    bytes: u128,
    count: usize,
}

impl OverviewSummary {
    pub(super) fn from_findings(findings: &[Finding]) -> Self {
        let mut categories: [CategorySummary; CATEGORY_COUNT] =
            std::array::from_fn(|_| CategorySummary::default());
        let mut top = Vec::with_capacity(TOP_LIMIT + 1);
        let mut partial_count = 0;
        let mut bytes = 0_u128;
        for (index, finding) in findings.iter().enumerate() {
            let category = &mut categories[category_index(finding.category)];
            let logical = u128::from(finding.bytes);
            bytes += logical;
            category.bytes += logical;
            category.count += 1;
            partial_count += usize::from(!finding.completeness.is_complete());
            let ranked = Ranked {
                index,
                bytes: finding.bytes,
            };
            insert_ranked(&mut top, ranked, TOP_LIMIT);
            insert_ranked(&mut category.largest, ranked, PER_CATEGORY_LIMIT);
        }
        Self {
            categories,
            bytes,
            count: findings.len(),
            partial_count,
            top_indices: top.into_iter().map(|item| item.index).collect(),
        }
    }

    fn directory_segments(&self) -> Vec<Segment> {
        let mut segments = Vec::new();
        for (category, summary) in self.categories.iter().enumerate() {
            let mut individually_shown = 0_u128;
            for item in &summary.largest {
                let bytes = u128::from(item.bytes);
                individually_shown += bytes;
                if bytes != 0 {
                    segments.push(Segment {
                        category,
                        bytes,
                        count: 1,
                    });
                }
            }
            let remainder = summary.bytes - individually_shown;
            if remainder != 0 {
                segments.push(Segment {
                    category,
                    bytes: remainder,
                    count: summary.count - summary.largest.len(),
                });
            }
        }
        segments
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

fn polar(center: Point<Pixels>, radius: f32, angle: f32) -> Point<Pixels> {
    point(
        center.x + px(radius * angle.cos()),
        center.y + px(radius * angle.sin()),
    )
}

fn sector(
    window: &mut Window,
    center: Point<Pixels>,
    inner: f32,
    outer: f32,
    start: f32,
    span: f32,
    color: impl Into<Background>,
) {
    if !span.is_finite() || span <= 0.0 || inner <= 0.0 || outer <= inner {
        return;
    }
    // Do not exaggerate tiny segments by imposing a minimum angular size.
    let steps = ((span / TAU * 160.0).ceil() as usize).clamp(2, 160);
    let mut shape = PathBuilder::fill();
    shape.move_to(polar(center, outer, start));
    for i in 1..=steps {
        shape.line_to(polar(center, outer, start + span * i as f32 / steps as f32));
    }
    for i in (0..=steps).rev() {
        shape.line_to(polar(center, inner, start + span * i as f32 / steps as f32));
    }
    shape.close();
    if let Ok(path) = shape.build() {
        window.paint_path(path, color);
    }
}

/// 微调同一类别内的色调，使相邻实际目录易于区分。
fn mix_color(from: Rgba, to: Rgba, amount: f32) -> Rgba {
    Rgba {
        r: from.r + (to.r - from.r) * amount,
        g: from.g + (to.g - from.g) * amount,
        b: from.b + (to.b - from.b) * amount,
        a: from.a + (to.a - from.a) * amount,
    }
}

fn directory_tint(color: Rgba, index: usize) -> Rgba {
    // 按真实候选的绘制顺序微调色调，帮助读者看清目录边界。
    match index % 3 {
        0 => color,
        1 => mix_color(color, rgb(0xF4F6FA), 0.16),
        _ => mix_color(color, canvas_color(), 0.16),
    }
}

fn ring_segments(
    window: &mut Window,
    center: Point<Pixels>,
    radii: (f32, f32),
    segments: &[(u128, Rgba)],
) {
    let total: u128 = segments.iter().map(|(bytes, _)| *bytes).sum();
    if total == 0 {
        return;
    }
    let mut start = -TAU / 4.0;
    for &(bytes, color) in segments {
        if bytes == 0 {
            continue;
        }
        let span = (bytes as f64 / total as f64 * f64::from(TAU)) as f32;
        // A small proportional gap preserves separation without assigning a
        // minimum width to zero-byte directories or artificially inflating them.
        let gap = (span * 0.12).min(0.018);
        sector(
            window,
            center,
            radii.0,
            radii.1,
            start + gap / 2.0,
            span - gap,
            color,
        );
        start += span;
    }
}

/// 原生三层空间图只显示传入快照，不访问文件系统，也不播放动画。
pub(super) fn space_chart(volume: Option<&VolumeInfo>, summary: &OverviewSummary) -> AnyElement {
    let capacity = volume.and_then(used_fraction);
    let capacity_text = volume
        .filter(|v| v.total_space > 0)
        .map(|v| format_bytes(v.total_space))
        .unwrap_or_else(|| "未知".to_owned());
    let volume_name = volume
        .map(|v| v.name.clone())
        .unwrap_or_else(|| "未选择卷".to_owned());
    let category_segments: Vec<_> = summary
        .categories
        .iter()
        .enumerate()
        .map(|(i, category)| (category.bytes, category_color(i)))
        .collect();
    let directory_segments: Vec<_> = summary
        .directory_segments()
        .into_iter()
        .enumerate()
        .map(|(index, segment)| {
            (
                segment.bytes,
                directory_tint(category_color(segment.category), index),
            )
        })
        .collect();
    div()
        .relative()
        .w_full()
        .min_w(px(0.0))
        .size_full()
        .child(
            div()
                .relative()
                .w_full()
                .h_full()
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let radius = f32::from(bounds.size.width.min(bounds.size.height)) / 2.0
                                - CHART_EDGE_INSET;
                            if radius <= 20.0 {
                                return;
                            }
                            let center = point(
                                bounds.origin.x + bounds.size.width / 2.0,
                                bounds.origin.y + bounds.size.height / 2.0,
                            );
                            if let Some(fraction) = capacity {
                                // 页面提供 360/300 pt 高画布。容量环外径约 255/212 pt，
                                // 环厚约 57/47 pt；总容量未知时只省略卷容量环。
                                sector(
                                    window,
                                    center,
                                    radius * CAPACITY_INNER_RADIUS,
                                    radius * CAPACITY_OUTER_RADIUS,
                                    -TAU / 4.0,
                                    TAU,
                                    rgb(AVAILABLE_CAPACITY_COLOR),
                                );
                                // 单个扇区覆盖真实占比，保留样式图从左至右的连续渐变。
                                sector(
                                    window,
                                    center,
                                    radius * CAPACITY_INNER_RADIUS,
                                    radius * CAPACITY_OUTER_RADIUS,
                                    -TAU / 4.0,
                                    TAU * fraction,
                                    capacity_gradient(90.0),
                                );
                            }
                            // 候选环使用自己的报告分母；容量未知时仍显示真实候选比例。
                            ring_segments(
                                window,
                                center,
                                (
                                    radius * CATEGORY_RING_RADII.0,
                                    radius * CATEGORY_RING_RADII.1,
                                ),
                                &category_segments,
                            );
                            ring_segments(
                                window,
                                center,
                                (
                                    radius * DIRECTORY_RING_RADII.0,
                                    radius * DIRECTORY_RING_RADII.1,
                                ),
                                &directory_segments,
                            );
                        },
                    )
                    .size_full(),
                )
                .child(
                    v_flex()
                        .absolute()
                        .top(px(0.0))
                        .left(px(0.0))
                        .size_full()
                        .items_center()
                        .justify_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(capacity_text),
                        )
                        .child(
                            div()
                                .text_color(muted())
                                .text_xs()
                                .max_w(px(110.0))
                                .truncate()
                                .child(volume_name),
                        ),
                ),
        )
        .into_any_element()
}

/// Text legend remains meaningful without colors or chart rendering.
pub(super) fn candidate_legend(summary: &OverviewSummary) -> AnyElement {
    let mut legend = v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap(px(8.0))
        .child(div().text_lg().child("已识别候选"))
        .child(div().whitespace_normal().child(format!(
            "{} 项 · 逻辑长度合计 {} · 部分统计 {} 项",
            summary.count,
            format_logical_bytes(summary.bytes),
            summary.partial_count
        )));
    legend = legend.child(
        div()
            .text_color(muted())
            .text_sm()
            .whitespace_normal()
            .child("图表外两环按候选逻辑长度归一化，与卷容量分母不同；每类最多单列 6 个目录，其余合并。"),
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
                .child(div().child(format!(
                    "{} 项 · {}",
                    category.count,
                    format_logical_bytes(category.bytes)
                ))),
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
        assert!(empty.directory_segments().is_empty());
        let zero = OverviewSummary::from_findings(&[finding(0, 0, CATEGORIES[0])]);
        assert_eq!((zero.count, zero.bytes), (1, 0));
        assert!(zero.directory_segments().is_empty());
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
    fn bounded_directory_segments_preserve_all_category_bytes() {
        let findings: Vec<_> = (0..100)
            .map(|i| finding(i, i as u64 + 1, CATEGORIES[i % 4]))
            .collect();
        let result = OverviewSummary::from_findings(&findings);
        assert_eq!(result.top_indices, [99, 98, 97, 96, 95, 94]);
        let segments = result.directory_segments();
        assert!(segments.len() <= CATEGORY_COUNT * (PER_CATEGORY_LIMIT + 1));
        for (i, category) in result.categories.iter().enumerate().take(CATEGORY_COUNT) {
            let bytes: u128 = segments
                .iter()
                .filter(|s| s.category == i)
                .map(|s| s.bytes)
                .sum();
            let count: usize = segments
                .iter()
                .filter(|s| s.category == i)
                .map(|s| s.count)
                .sum();
            assert_eq!(bytes, category.bytes);
            assert_eq!(count, category.count);
        }
    }

    #[test]
    fn aggregate_uses_wide_counters_without_u64_saturation() {
        let result = OverviewSummary::from_findings(&[
            finding(0, u64::MAX, CATEGORIES[0]),
            finding(1, u64::MAX, CATEGORIES[0]),
        ]);
        assert_eq!(result.bytes, u128::from(u64::MAX) * 2);
        assert_eq!(
            result
                .directory_segments()
                .iter()
                .map(|s| s.bytes)
                .sum::<u128>(),
            result.bytes
        );
        assert_eq!(
            format_logical_bytes(result.bytes),
            format!("{} B", result.bytes)
        );
    }
}
