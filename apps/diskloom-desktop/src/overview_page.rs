//! 概览页布局与扫描入口。

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{
    Disableable as _, Icon,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, IntoElement, ParentElement, Styled, div, px, relative,
};

use super::overview::{OverviewSummary, candidate_legend, space_chart};
use super::path_text::PathText;
use super::visual::{
    border, brand_cyan, capacity_gradient, muted, success, surface, surface_raised, warning,
};
use super::volume::{VolumeInfo, format_bytes, used_fraction};
use super::{DiskloomApp, completeness_label};

impl DiskloomApp {
    /// 页面标题和主要操作固定；较短窗口把图表、容量与结果放入滚动区。
    pub(super) fn overview_page(&self, side_by_side: bool, cx: &mut Context<Self>) -> AnyElement {
        let overview = OverviewSummary::from_findings(&self.findings);
        let volume = self
            .selected_volume
            .and_then(|index| self.volumes.get(index));
        let hero = if side_by_side {
            self.wide_hero(volume, &overview, cx)
        } else {
            self.compact_hero(volume, &overview, cx)
        };
        let mut page = v_flex()
            .flex_1()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .gap(px(if side_by_side { 0.0 } else { 12.0 }))
            .px(px(if side_by_side { 32.0 } else { 24.0 }))
            .py(px(20.0))
            .child(self.overview_heading());
        if !side_by_side {
            page = page.child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(self.directory_picker(cx)),
                    )
                    .child(self.scan_action(cx).min_w(px(168.0))),
            );
        }
        let mut scroll = v_flex()
            .flex_1()
            .w_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .gap(px(16.0));
        if side_by_side {
            page = page.child(hero);
            scroll = scroll.mt(px(4.0));
        } else {
            scroll = scroll.child(hero);
        }
        scroll = scroll
            .child(self.finding_list(&overview.top_indices, side_by_side, cx))
            .child(candidate_legend(&overview))
            .child(self.scan_report());
        page.child(
            scroll
                .pr(px(8.0))
                .pb(px(16.0))
                .overflow_y_scrollbar()
                .id("page-scroll-overview"),
        )
        .into_any_element()
    }

    fn overview_heading(&self) -> AnyElement {
        h_flex()
            .w_full()
            .min_w(px(0.0))
            .items_start()
            .gap(px(16.0))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .text_size(px(32.0))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("磁盘概览"),
                    )
                    .child(
                        div()
                            .text_color(muted())
                            .whitespace_normal()
                            .child("了解磁盘空间使用情况，开始一次只读扫描发现可清理的内容。"),
                    ),
            )
            .child(super::render::safety_badge(self))
            .into_any_element()
    }

    fn wide_hero(
        &self,
        volume: Option<&VolumeInfo>,
        overview: &OverviewSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .w_full()
            .min_h(px(360.0))
            .min_w(px(0.0))
            .flex_shrink_0()
            .items_start()
            .gap(px(20.0))
            .child(
                div()
                    .flex_1()
                    .h(px(360.0))
                    .min_w(px(0.0))
                    .mt(px(12.0))
                    .child(space_chart(volume, overview)),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .child(self.volume_summary(volume, cx))
                    .child(div().mt(px(12.0)).child("扫描范围"))
                    .child(div().mt(px(14.0)).child(self.directory_picker(cx)))
                    .child(div().mt(px(14.0)).child(self.scan_action(cx).w_full()))
                    .child(div().mt(px(14.0)).child(self.scan_state_line())),
            )
            .into_any_element()
    }

    fn compact_hero(
        &self,
        volume: Option<&VolumeInfo>,
        overview: &OverviewSummary,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(12.0))
            .child(
                div()
                    .w_full()
                    .h(px(300.0))
                    .min_w(px(0.0))
                    .child(space_chart(volume, overview)),
            )
            .child(
                v_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .gap(px(12.0))
                    .p(px(16.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(border())
                    .bg(surface())
                    .child(self.volume_summary(volume, cx))
                    .child(self.scan_state_line()),
            )
            .into_any_element()
    }

    /// 容量刷新、卷切换和图例均使用当前显示卷，扫描范围由独立控件设置。
    fn volume_summary(&self, volume: Option<&VolumeInfo>, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(8.0))
            .child(self.volume_heading(volume, cx))
            .child(volume_usage(volume))
            .child(
                div()
                    .text_color(muted())
                    .whitespace_normal()
                    .child(self.volume_snapshot_label()),
            )
            .into_any_element()
    }

    fn volume_heading(&self, volume: Option<&VolumeInfo>, cx: &mut Context<Self>) -> Div {
        let total = volume
            .filter(|item| item.total_space > 0)
            .map(|item| format_bytes(item.total_space))
            .unwrap_or_else(|| "未知".to_owned());
        h_flex()
            .w_full()
            .min_w(px(0.0))
            .items_center()
            .gap(px(8.0))
            .child(
                Icon::new(IconName::HardDrive)
                    .size(px(34.0))
                    .text_color(muted()),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_lg()
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .truncate()
                            .child(
                                volume.map_or_else(
                                    || "未选择卷".to_owned(),
                                    |item| item.name.clone(),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .text_color(muted())
                            .text_sm()
                            .truncate()
                            .child(format!(
                                "{} · {total}",
                                volume
                                    .map_or("文件系统未知", |item| item.filesystem.as_str())
                            )),
                    ),
            )
            .child(
                Button::new("overview-cycle-volume")
                    .accessibility_id("overview-cycle-volume")
                    .ghost()
                    .disabled(!self.can_cycle_volume())
                    .h(px(40.0))
                    .w(px(40.0))
                    .justify_center()
                    .icon(Icon::new(IconName::ArrowRightLeft))
                    .accessibility_label("切换容量显示卷")
                    .tooltip("切换容量显示卷")
                    .on_click(cx.listener(|this, _, _, cx| this.cycle_volume(cx))),
            )
            .child(
                Button::new("overview-refresh-volumes")
                    .accessibility_id("overview-refresh-volumes")
                    .ghost()
                    .disabled(!self.can_refresh_volumes())
                    .h(px(40.0))
                    .w(px(40.0))
                    .justify_center()
                    .icon(Icon::new(IconName::RefreshCw))
                    .tooltip("刷新卷容量")
                    .accessibility_label(if self.volume_loading {
                        "正在刷新卷容量"
                    } else {
                        "刷新卷容量"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.refresh_volumes(cx))),
            )
    }

    /// 宽屏和紧凑窗口使用同一个目录选择入口，并可复制完整原生路径。
    fn directory_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let path_text = self.root_path.as_deref().map(PathText::new);
        let label = if self.choosing_directory {
            "等待目录选择…".to_owned()
        } else {
            path_text.as_ref().map_or_else(
                || {
                    if cfg!(feature = "mas-sandbox") {
                        "添加授权目录".to_owned()
                    } else {
                        "选择扫描目录".to_owned()
                    }
                },
                |path| path.text.clone(),
            )
        };
        let spoken = match &path_text {
            Some(path) => format!("更改扫描目录。当前路径 {}", path.text),
            None => label.clone(),
        };
        let selector = Button::new("overview-choose-directory")
            .accessibility_id("overview-choose-directory")
            .ghost()
            .h(px(44.0))
            .flex_1()
            .min_w(px(0.0))
            .border_1()
            .border_color(border())
            .bg(surface_raised())
            .px(px(12.0))
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        Icon::new(IconName::FolderOpen)
                            .size(px(17.0))
                            .text_color(muted()),
                    )
                    .child(div().flex_1().min_w(px(0.0)).truncate().child(label))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .size(px(15.0))
                            .text_color(muted()),
                    ),
            )
            .accessibility_label(spoken)
            .disabled(!self.can_choose_directory())
            .on_click(cx.listener(|this, _, _, cx| this.choose_directory(cx)));
        let mut row = h_flex()
            .w_full()
            .min_w(px(0.0))
            .items_center()
            .gap(px(6.0))
            .child(selector);
        if let Some(path) = path_text {
            let label = path.copy_label();
            row = row.child(
                Button::new("overview-copy-root-path")
                    .accessibility_id("overview-copy-root-path")
                    .ghost()
                    .h(px(40.0))
                    .w(px(40.0))
                    .justify_center()
                    .icon(IconName::Copy)
                    .accessibility_label(label)
                    .tooltip(label)
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(path.text.clone()))
                    }),
            );
        }
        row.into_any_element()
    }

    /// 扫描期间在同一位置提供取消或等待退出状态。
    fn scan_action(&self, cx: &mut Context<Self>) -> Button {
        if self.scanning {
            Button::new("overview-cancel-scan")
                .accessibility_id("overview-cancel-scan")
                .secondary()
                .h(px(44.0))
                .disabled(!self.can_request_cancel())
                .label(self.scan_cancel_label())
                .on_click(cx.listener(|this, _, _, cx| this.cancel_scan(cx)))
        } else {
            Button::new("overview-start-scan")
                .accessibility_id("overview-start-scan")
                .primary()
                .h(px(44.0))
                .icon(IconName::Play)
                .disabled(!self.can_start_scan())
                .label(self.scan_start_label())
                .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx)))
        }
    }

    fn scan_state_line(&self) -> AnyElement {
        let phase = self.scan_phase();
        let color = if phase.is_problem() {
            warning()
        } else if self.scanning {
            brand_cyan()
        } else if phase == super::ScanPhase::Completed {
            success()
        } else {
            muted()
        };
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(4.0))
            .child(
                div()
                    .text_color(color)
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .whitespace_normal()
                    .child(phase.label()),
            )
            .child(
                div()
                    .text_color(muted())
                    .whitespace_normal()
                    .line_clamp(2)
                    .child(self.status.clone()),
            )
            .child(
                div()
                    .text_color(muted())
                    .text_sm()
                    .whitespace_normal()
                    .child("只读取目录元数据。不会修改、移动或删除文件。"),
            )
            .into_any_element()
    }

    fn scan_report(&self) -> AnyElement {
        let mut report = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(6.0))
            .pt(px(12.0))
            .border_t_1()
            .border_color(border());
        if self.entries > 0 || self.warnings > 0 {
            report = report.child(div().text_color(muted()).child(format!(
                "已检查 {} 项 · 警告 {} 条",
                self.entries, self.warnings
            )));
        }
        report = report.children(
            self.scan_timing_labels()
                .into_iter()
                .map(|line| div().text_color(muted()).whitespace_normal().child(line)),
        );
        if let Some(completeness) = &self.scan_completeness {
            report = report.child(
                div()
                    .text_color(if completeness.is_complete() {
                        success()
                    } else {
                        warning()
                    })
                    .whitespace_normal()
                    .child(completeness_label(completeness)),
            );
        } else if self.scan_failed {
            report = report.child(
                div()
                    .text_color(warning())
                    .whitespace_normal()
                    .child("扫描未正常完成。候选列表只包含已收到的结果。"),
            );
        }
        report.into_any_element()
    }
}

/// 已用和可用比例使用同一份系统快照。总量未知时仅显示说明。
fn volume_usage(volume: Option<&VolumeInfo>) -> Div {
    let Some((volume, fraction)) = volume.and_then(|volume| Some((volume, used_fraction(volume)?)))
    else {
        return div()
            .text_color(muted())
            .whitespace_normal()
            .child("系统尚未提供总容量，无法计算占用比例。");
    };
    let available = volume.available_space.min(volume.total_space);
    let used = volume.total_space - available;
    v_flex()
        .gap(px(8.0))
        .child(
            div()
                .relative()
                .w_full()
                .h(px(18.0))
                .rounded(px(9.0))
                .overflow_hidden()
                .bg(surface_raised())
                .child(
                    div()
                        .absolute()
                        .left(px(0.0))
                        .top(px(0.0))
                        .w(relative(fraction))
                        .h_full()
                        .rounded(px(9.0))
                        .bg(capacity_gradient(90.0)),
                ),
        )
        .child(
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(12.0))
                .child(capacity_legend(
                    brand_cyan(),
                    format!("已用 {}（{:.1}%）", format_bytes(used), fraction * 100.0),
                ))
                .child(capacity_legend(
                    muted(),
                    format!(
                        "可用 {}（{:.1}%）",
                        format_bytes(available),
                        100.0 - fraction * 100.0
                    ),
                )),
        )
}

/// 容量条图例同时用文字和色块解释比例，避免只依赖颜色。
fn capacity_legend(color: gpui_kit::Rgba, label: String) -> AnyElement {
    h_flex()
        .items_center()
        .gap(px(6.0))
        .child(div().size(px(10.0)).rounded(px(2.0)).bg(color))
        .child(
            div()
                .text_color(muted())
                .text_sm()
                .whitespace_normal()
                .child(label),
        )
        .into_any_element()
}
