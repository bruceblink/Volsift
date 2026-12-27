//! 概览页布局与扫描入口。

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{
    Disableable as _, Icon,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, ClipboardItem, Context, Div, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, div, px, relative,
};

use super::overview::{OverviewSummary, candidate_legend};
use super::path_text::PathText;
use super::semantic_button::SemanticClick;
use super::visual::{
    TextRole, border, brand_cyan, capacity_gradient, muted, success, surface, surface_raised,
    warning,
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
        let page = v_flex()
            .flex_1()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .gap(px(12.0))
            .px(px(if side_by_side { 32.0 } else { 24.0 }))
            .py(px(20.0));
        let heading = self.overview_heading();
        let scan_action = self.scan_action(cx);
        let scan_action = if self.scanning {
            scan_action
        } else {
            scan_action.secondary()
        };
        let actions = h_flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .gap(px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(self.directory_picker(cx)),
            );
        let scale = self.settings.text_scale.factor();
        #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
        let actions = actions.child(
            self.overview_reveal
                .button(
                    "overview-quick-scan",
                    self.quick_scan_button(cx)
                        .w(px(96.0 + 48.0 * (scale - 1.0))),
                    self.settings.text_scale.is_enlarged(),
                    cx,
                )
                .flex_shrink_0(),
        );
        let actions = actions.child(
            self.overview_reveal
                .button(
                    if self.scanning {
                        "overview-cancel-scan"
                    } else {
                        "overview-start-scan"
                    },
                    scan_action.w(px(168.0 + 80.0 * (scale - 1.0))),
                    self.settings.text_scale.is_enlarged(),
                    cx,
                )
                .flex_shrink_0(),
        );

        let volume_card = v_flex()
            .id("overview-volume-summary")
            .role(Role::Group)
            .accessibility_id("overview-volume-summary")
            .aria_label("卷容量")
            .w_full()
            .min_w(px(0.0))
            .gap(px(8.0))
            .p(px(10.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(border())
            .bg(surface())
            .child(self.volume_summary(volume, cx))
            .child(self.scan_state_line());
        let browser = self.usage_panel(!side_by_side, cx);
        let mut scroll = v_flex()
            .flex_shrink_0()
            .w_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .gap(px(12.0));
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        let cargo_placement =
            super::cargo_temp::CargoTempPlacement::for_report(self.usage_snapshot().is_some());
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        if cargo_placement == super::cargo_temp::CargoTempPlacement::BeforeReport {
            scroll = scroll.child(self.cargo_temp_controls(cx));
            if self.cargo_temp.open {
                scroll = scroll.child(self.cargo_temp_panel(cx));
            }
        }
        // The directory chart and list share a row in wide windows; volume
        // capacity is a separate metric. Scan controls are outside the scroll.
        scroll = scroll.children(self.artifact_scope_panel(cx));
        scroll = if self.usage_snapshot().is_some() {
            scroll.child(browser).child(volume_card)
        } else {
            // Without a tree there is no chart to reserve space for. Show
            // actual volume information first, not a misleading empty chart.
            scroll.child(volume_card).child(browser)
        };
        scroll = scroll
            .child(self.finding_list(&overview.top_indices, side_by_side, cx))
            .child(candidate_legend(&overview));
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        if cargo_placement == super::cargo_temp::CargoTempPlacement::AfterReport {
            scroll = scroll.child(self.cargo_temp_controls(cx));
            if self.cargo_temp.open {
                scroll = scroll.child(self.cargo_temp_panel(cx));
            }
        }
        scroll = scroll.child(self.scan_report());
        if self.settings.text_scale.is_enlarged() {
            let content = v_flex()
                .w_full()
                .min_w(px(0.0))
                .flex_shrink_0()
                .gap(px(12.0))
                .child(heading)
                .child(actions)
                .child(scroll)
                .into_any_element();
            page.child(self.overview_viewport(content))
                .into_any_element()
        } else {
            page.child(heading)
                .child(actions)
                .child(self.overview_viewport(scroll.into_any_element()))
                .into_any_element()
        }
    }

    /// 可访问性标识绑定滚动区域，内容保留独立的测量边界。
    fn overview_viewport(&self, content: AnyElement) -> AnyElement {
        v_flex()
            .id("overview-scroll-viewport")
            .role(Role::Group)
            .accessibility_id("overview-scroll-viewport")
            .aria_label("概览滚动区域")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .min_w(px(0.0))
            .pr(px(8.0))
            .pb(px(16.0))
            .overflow_y_scroll()
            .track_scroll(&self.overview_reveal.scroll)
            .child(
                v_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_shrink_0()
                    .pl(px(12.0))
                    .child(content),
            )
            .vertical_scrollbar(&self.overview_reveal.scroll)
            .into_any_element()
    }

    fn overview_heading(&self) -> AnyElement {
        let heading = h_flex().w_full().min_w(px(0.0)).items_start().gap(px(16.0));
        let heading = if self.settings.text_scale.is_enlarged() {
            heading.flex_wrap()
        } else {
            heading
        };
        let heading =
            heading.child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .gap(px(4.0))
                    .child(
                        TextRole::Page
                            .element()
                            .id("overview-heading")
                            .role(Role::Label)
                            .accessibility_id("overview-heading")
                            .aria_label("磁盘概览")
                            .child("磁盘概览"),
                    )
                    .child(TextRole::Description.element().child(
                        "快速检查跳过开发产物内部。要统计全部目录或准备清理，请开始只读扫描。",
                    )),
            );
        heading
            .child(super::render::safety_badge(self))
            .into_any_element()
    }

    pub(super) fn usage_chart_unavailable(&self) -> &'static str {
        if self.scanning {
            "正在扫描；等待后台任务退出后显示目录空间。"
        } else if self.scan_failed {
            "本次扫描失败，目录空间快照不可用。"
        } else if self.cleanup_execution.running
            || self.cleanup_execution.rescan_required
            || self.cleanup_execution.operation_id.is_some()
        {
            "目录空间已失效；请在操作完成后重新只读扫描。"
        } else if self.scan_terminal.is_some() {
            "本次没有可用的目录树快照；候选统计仍独立保留。"
        } else {
            "选择目录并扫描后查看空间分布。"
        }
    }

    /// 容量刷新、卷切换和图例均使用当前显示卷，扫描范围由独立控件设置。
    fn volume_summary(&self, volume: Option<&VolumeInfo>, cx: &mut Context<Self>) -> AnyElement {
        let snapshot_label = self.volume_snapshot_label();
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
                    .id("overview-volume-snapshot")
                    .role(Role::Label)
                    .accessibility_id("overview-volume-snapshot")
                    .aria_label(snapshot_label.clone())
                    .child(snapshot_label),
            )
            .into_any_element()
    }

    fn volume_heading(&self, volume: Option<&VolumeInfo>, cx: &mut Context<Self>) -> Div {
        let total = volume
            .filter(|item| item.total_space > 0)
            .map(|item| format_bytes(item.total_space))
            .unwrap_or_else(|| "未知".to_owned());
        let name = volume.map_or_else(|| "未选择卷".to_owned(), |item| item.name.clone());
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
                        TextRole::Section
                            .element()
                            .id("overview-volume-name")
                            .role(Role::Label)
                            .accessibility_id("overview-volume-name")
                            .aria_label(name.clone())
                            .child(name),
                    )
                    .child(
                        div()
                            .text_color(muted())
                            .text_sm()
                            .whitespace_normal()
                            .child(format!(
                                "{} · {total}",
                                volume
                                    .map_or("文件系统未知", |item| item.filesystem.as_str())
                            )),
                    ),
            )
            .child(
                self.overview_reveal
                    .button(
                        "overview-cycle-volume",
                        Button::new("overview-cycle-volume")
                            .accessibility_id("overview-cycle-volume")
                            .ghost()
                            .disabled(!self.can_cycle_volume())
                            .h(super::visual::control_height(40.0))
                            .w(super::visual::control_height(40.0))
                            .justify_center()
                            .icon(Icon::new(IconName::ArrowRightLeft))
                            .accessibility_label("切换容量显示卷")
                            .tooltip("切换容量显示卷")
                            .semantic_click(
                                self.can_cycle_volume(),
                                cx.listener(|this, _, _, cx| this.cycle_volume(cx)),
                            ),
                        true,
                        cx,
                    )
                    .flex_shrink_0(),
            )
            .child(
                self.overview_reveal
                    .button(
                        "overview-refresh-volumes",
                        Button::new("overview-refresh-volumes")
                            .accessibility_id("overview-refresh-volumes")
                            .ghost()
                            .disabled(!self.can_refresh_volumes())
                            .h(super::visual::control_height(40.0))
                            .w(super::visual::control_height(40.0))
                            .justify_center()
                            .icon(Icon::new(IconName::RefreshCw))
                            .tooltip("刷新卷容量")
                            .accessibility_label(if self.volume_loading {
                                "正在刷新卷容量"
                            } else {
                                "刷新卷容量"
                            })
                            .semantic_click(
                                self.can_refresh_volumes(),
                                cx.listener(|this, _, _, cx| this.refresh_volumes(cx)),
                            ),
                        true,
                        cx,
                    )
                    .flex_shrink_0(),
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
            .h(super::visual::control_height(44.0))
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
            .semantic_click(
                self.can_choose_directory(),
                cx.listener(|this, _, _, cx| this.choose_directory(cx)),
            );
        let in_scroll = self.settings.text_scale.is_enlarged();
        let mut row = h_flex()
            .w_full()
            .min_w(px(0.0))
            .items_center()
            .gap(px(6.0))
            .child(
                self.overview_reveal
                    .button(
                        "overview-choose-directory",
                        selector.w_full(),
                        in_scroll,
                        cx,
                    )
                    .flex_1(),
            );
        if let Some(path) = path_text {
            let label = path.copy_label();
            row = row.child(
                self.overview_reveal
                    .button(
                        "overview-copy-root-path",
                        Button::new("overview-copy-root-path")
                            .accessibility_id("overview-copy-root-path")
                            .ghost()
                            .h(super::visual::control_height(40.0))
                            .w(super::visual::control_height(40.0))
                            .justify_center()
                            .icon(IconName::Copy)
                            .accessibility_label(label)
                            .tooltip(label)
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(path.text.clone()))
                            }),
                        in_scroll,
                        cx,
                    )
                    .flex_shrink_0(),
            );
        }
        row.into_any_element()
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
            .id("overview-scan-report")
            .role(Role::Group)
            .accessibility_id("overview-scan-report")
            .aria_label("扫描报告")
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
