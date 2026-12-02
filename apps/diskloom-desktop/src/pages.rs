//! Diskloom 页面内容和扫描结果组件。

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{
    Disableable as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px};

use super::{
    DiskloomApp, border, brand_cyan, brand_lime, canvas, category_label, confidence_label,
    format_bytes, muted, success, surface, surface_raised, warning,
};

impl DiskloomApp {
    pub(super) fn page_content(&self, cx: &mut Context<Self>) -> AnyElement {
        match self.active_page.as_str() {
            "scan" => self.scan_page(cx),
            "findings" => self.findings_page(cx),
            "cleanup" => self.cleanup_page(cx),
            "activity" => self.activity_page(cx),
            "settings" => self.settings_page(cx),
            _ => self.overview_page(cx),
        }
    }

    fn overview_page(&self, cx: &mut Context<Self>) -> AnyElement {
        self.panel(
            "磁盘概览",
            "了解磁盘空间使用情况，发现可解释的开发产物和缓存。",
            v_flex()
                .gap(px(16.0))
                .child(
                    h_flex()
                        .gap(px(16.0))
                        .child(div().flex_1().child(self.disk_summary()))
                        .child(div().flex_1().child(self.volume_details(cx))),
                )
                .child(
                    Button::new("start-scan")
                        .primary()
                        .disabled(self.scanning)
                        .label(if self.scanning {
                            "正在扫描…"
                        } else {
                            "▶  开始只读扫描"
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
                )
                .child(self.scan_action_hint(cx))
                .child(self.finding_list()),
        )
    }

    fn scan_page(&self, cx: &mut Context<Self>) -> AnyElement {
        self.panel(
            "扫描",
            "扫描器读取元数据，并按规则识别开发产物和工具缓存。",
            v_flex()
                .gap(px(12.0))
                .children(["目录", "规则", "结果"].into_iter().map(|stage| {
                    div()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(surface_raised())
                        .child(stage)
                }))
                .child(format!("扫描范围  {}", self.root_path))
                .child(div().text_color(muted()).child(self.status.clone()))
                .child(format!(
                    "已检查 {} 项 · 发现 {} 项 · 警告 {} 条",
                    self.entries,
                    self.findings.len(),
                    self.warnings
                ))
                .child(
                    h_flex()
                        .gap(px(10.0))
                        .child(
                            Button::new("scan-now")
                                .primary()
                                .disabled(self.scanning)
                                .label(if self.scanning {
                                    "正在扫描…"
                                } else {
                                    "开始只读扫描"
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
                        )
                        .child(self.cancel_button(cx)),
                ),
        )
    }

    fn findings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        self.panel(
            "发现项",
            "每条结果都包含规则依据、估算空间和可信度。",
            h_flex()
                .gap(px(16.0))
                .child(div().flex_1().child(self.finding_browser(cx)))
                .child(div().flex_1().child(self.finding_detail())),
        )
    }

    fn cleanup_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let selected_bytes = self
            .cleanup_selected
            .iter()
            .filter_map(|index| self.findings.get(*index))
            .map(|finding| finding.bytes)
            .sum::<u64>();
        let rows = self
            .findings
            .iter()
            .enumerate()
            .map(|(index, finding)| {
                let selected = self.cleanup_selected.contains(&index);
                Button::new(format!("cleanup-item-{index}"))
                    .ghost()
                    .selected(selected)
                    .label(format!(
                        "{} {} · {} · {}",
                        if selected { "✓" } else { "□" },
                        category_label(finding.category),
                        finding.path.display(),
                        format_bytes(finding.bytes)
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_cleanup_item(index, cx);
                    }))
            })
            .collect::<Vec<_>>();
        let selection = if self.cleanup_selected.is_empty() {
            "未选择发现项".to_owned()
        } else {
            format!(
                "已选择 {} 项 · 估算 {}",
                self.cleanup_selected.len(),
                format_bytes(selected_bytes)
            )
        };
        let item_list = v_flex()
            .gap(px(8.0))
            .max_h(px(360.0))
            .overflow_y_scrollbar();
        self.panel(
            "清理预览",
            "清理执行需要清单预览、二次确认、回收站或隔离区，以及完成后的重新扫描。",
            v_flex()
                .gap(px(12.0))
                .child(
                    div()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(surface())
                        .border_1()
                        .border_color(border())
                        .child(selection),
                )
                .child(if rows.is_empty() {
                    item_list
                        .child(
                            div()
                                .p(px(14.0))
                                .bg(surface_raised())
                                .child("扫描后可以在这里选择候选目录"),
                        )
                        .into_any_element()
                } else {
                    item_list.children(rows).into_any_element()
                })
                .child(
                    v_flex()
                        .gap(px(8.0))
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(surface_raised())
                        .child("安全流程")
                        .child("1. 复核原路径和规则原因")
                        .child("2. 选择回收站或隔离区")
                        .child("3. 二次确认后重新扫描并核验结果"),
                )
                .child(
                    Button::new("cleanup-disabled")
                        .primary()
                        .disabled(true)
                        .label("清理执行器尚未启用"),
                ),
        )
    }

    fn activity_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let records = if self.activity.is_empty() {
            vec![
                div()
                    .text_color(muted())
                    .child("完成一次扫描后将在这里显示活动记录"),
            ]
        } else {
            self.activity
                .iter()
                .rev()
                .map(|entry| div().p(px(10.0)).bg(surface_raised()).child(entry.clone()))
                .collect()
        };
        self.panel(
            "活动",
            "查看扫描开始、完成、取消和路径警告。",
            v_flex()
                .gap(px(12.0))
                .child(format!("当前状态  {}", self.status))
                .child(format!("已检查目录项  {}", self.entries))
                .child(format!("路径警告  {}", self.warnings))
                .child(
                    Button::new("clear-activity")
                        .ghost()
                        .label(if self.clear_activity_confirm {
                            "再次点击确认清除"
                        } else {
                            "清除活动记录"
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.clear_activity(cx))),
                )
                .children(records)
                .children(self.warning_log.iter().rev().map(|entry| {
                    div()
                        .p(px(10.0))
                        .text_color(warning())
                        .child(format!("⚠ {entry}"))
                })),
        )
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        self.panel(
            "设置",
            "控制扫描范围和资源上限。",
            v_flex()
                .gap(px(12.0))
                .child(
                    div()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(surface_raised())
                        .child(format!("扫描范围\n{}", self.root_path)),
                )
                .child(self.scan_limits(cx))
                .child(
                    div()
                        .p(px(14.0))
                        .rounded(px(10.0))
                        .bg(surface_raised())
                        .text_color(success())
                        .child("本地数据\n扫描内容不会上传，清理执行器尚未启用"),
                ),
        )
    }

    /// 提供可见且有边界的扫描资源设置。
    fn scan_limits(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap(px(8.0))
            .p(px(14.0))
            .rounded(px(10.0))
            .bg(surface_raised())
            .child("扫描限制")
            .child(
                h_flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .child(format!("最大深度  {}", self.scan_depth)),
                    )
                    .child(
                        Button::new("depth-down")
                            .ghost()
                            .label("−")
                            .on_click(cx.listener(|this, _, _, cx| this.adjust_scan_depth(-1, cx))),
                    )
                    .child(
                        Button::new("depth-up")
                            .ghost()
                            .label("+")
                            .on_click(cx.listener(|this, _, _, cx| this.adjust_scan_depth(1, cx))),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .child(format!("最大目录项数  {}", self.scan_entry_limit)),
                    )
                    .child(Button::new("entries-down").ghost().label("−10k").on_click(
                        cx.listener(|this, _, _, cx| this.adjust_entry_limit(-10_000, cx)),
                    ))
                    .child(Button::new("entries-up").ghost().label("+10k").on_click(
                        cx.listener(|this, _, _, cx| this.adjust_entry_limit(10_000, cx)),
                    )),
            )
            .into_any_element()
    }

    fn scan_action_hint(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .gap(px(12.0))
            .child(
                div()
                    .text_color(muted())
                    .child("✓ 只读安全：只读取文件和目录元数据，不修改文件。"),
            )
            .child(self.cancel_button(cx))
            .into_any_element()
    }

    fn cancel_button(&self, cx: &mut Context<Self>) -> AnyElement {
        Button::new("cancel-scan")
            .ghost()
            .disabled(!self.scanning)
            .label("取消扫描")
            .on_click(cx.listener(|this, _, _, cx| this.cancel_scan(cx)))
            .into_any_element()
    }

    fn panel(
        &self,
        title: &'static str,
        description: &'static str,
        body: impl IntoElement,
    ) -> AnyElement {
        v_flex()
            .size_full()
            .gap(px(14.0))
            .p(px(32.0))
            .bg(canvas())
            .child(
                div()
                    .text_xl()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(div().text_color(muted()).child(description))
            .child(body)
            .into_any_element()
    }

    fn disk_summary(&self) -> AnyElement {
        let volume = self
            .selected_volume
            .and_then(|index| self.volumes.get(index));
        let total_text = volume
            .map(|volume| format!("卷容量  {}", format_bytes(volume.total_space)))
            .unwrap_or_else(|| "卷容量信息读取中".to_owned());
        let used_text = volume
            .map(|volume| {
                let used = volume.total_space.saturating_sub(volume.available_space);
                let percent = used
                    .saturating_mul(100)
                    .checked_div(volume.total_space)
                    .unwrap_or(0);
                format!(
                    "已用 {}% · 可用 {}",
                    percent,
                    format_bytes(volume.available_space)
                )
            })
            .unwrap_or_else(|| "使用率将在卷信息读取后显示".to_owned());
        let used_width = volume
            .map(|volume| {
                let used = volume.total_space.saturating_sub(volume.available_space);
                let percent = used
                    .saturating_mul(100)
                    .checked_div(volume.total_space)
                    .unwrap_or(0);
                220.0 * (percent as f32 / 100.0)
            })
            .unwrap_or(0.0);
        v_flex()
            .gap(px(14.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(surface())
            .border_1()
            .border_color(border())
            .child(
                div()
                    .text_2xl()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(total_text),
            )
            .child(div().text_lg().child(self.volume_label()))
            .child(
                h_flex()
                    .h(px(12.0))
                    .rounded(px(6.0))
                    .bg(surface_raised())
                    .child(
                        div()
                            .w(px(used_width))
                            .h_full()
                            .rounded(px(6.0))
                            .bg(brand_cyan()),
                    )
                    .child(div().flex_1().h_full().rounded(px(6.0)).bg(brand_lime())),
            )
            .child(div().text_color(muted()).child(used_text))
            .child(
                div()
                    .text_color(muted())
                    .child(format!("当前目录  {}", self.root_path)),
            )
            .child(div().text_color(muted()).child(format!(
                "已检查 {} 项 · 警告 {} 条",
                self.entries, self.warnings
            )))
            .into_any_element()
    }

    fn volume_details(&self, cx: &mut Context<Self>) -> AnyElement {
        let volume = self
            .selected_volume
            .and_then(|index| self.volumes.get(index));
        let volume_stats = volume.map(|volume| {
            let used = volume.total_space.saturating_sub(volume.available_space);
            let percent = used
                .saturating_mul(100)
                .checked_div(volume.total_space)
                .unwrap_or(0);
            format!(
                "卷容量  {} · 可用 {} · 已用 {}%",
                format_bytes(volume.total_space),
                format_bytes(volume.available_space),
                percent
            )
        });
        v_flex()
            .gap(px(12.0))
            .p(px(20.0))
            .rounded(px(12.0))
            .bg(surface())
            .border_1()
            .border_color(border())
            .child(
                h_flex()
                    .gap(px(8.0))
                    .child(div().flex_1().text_lg().child("当前磁盘"))
                    .child(
                        Button::new("cycle-volume")
                            .ghost()
                            .disabled(self.scanning || self.volumes.is_empty())
                            .label(self.volume_label())
                            .on_click(cx.listener(|this, _, _, cx| this.cycle_volume(cx))),
                    ),
            )
            .child(
                div()
                    .text_color(muted())
                    .child(volume_stats.unwrap_or_else(|| "卷容量信息读取中".to_owned())),
            )
            .child(
                div()
                    .text_color(muted())
                    .child(format!("扫描目录  {}", self.root_path)),
            )
            .child(
                div()
                    .text_color(success())
                    .child("✓ 本地优先 · 不上传扫描内容"),
            )
            .child(
                Button::new("choose-directory")
                    .ghost()
                    .disabled(self.scanning)
                    .label("选择扫描目录")
                    .on_click(cx.listener(|this, _, _, cx| this.choose_directory(cx))),
            )
            .into_any_element()
    }

    /// 使用可聚焦按钮承载发现项，使鼠标和 Enter 都能打开详情。
    fn finding_browser(&self, cx: &mut Context<Self>) -> AnyElement {
        let rows = self
            .findings
            .iter()
            .enumerate()
            .map(|(index, finding)| {
                Button::new(format!("finding-{index}"))
                    .ghost()
                    .selected(self.selected_finding == Some(index))
                    .label(format!(
                        "{} · {} · {} 字节 · 可信度 {}",
                        category_label(finding.category),
                        finding.path.display(),
                        finding.bytes,
                        confidence_label(finding.confidence)
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.selected_finding = Some(index);
                        if let Some(finding) = this.findings.get(index).cloned() {
                            let category = category_label(finding.category).to_owned();
                            let path = finding.path.display().to_string();
                            let rule_id = finding.rule_id;
                            let bytes = format_bytes(finding.bytes);
                            let item_count = finding.item_count;
                            let confidence = confidence_label(finding.confidence).to_owned();
                            let reason = finding.reason;
                            window.open_sheet(cx, move |sheet, _, _| {
                                sheet.title("发现项详情").size(px(420.0)).child(
                                    v_flex()
                                        .gap(px(10.0))
                                        .p(px(20.0))
                                        .child(category.clone())
                                        .child(path.clone())
                                        .child(format!("规则  {rule_id}"))
                                        .child(format!("估算空间  {bytes}"))
                                        .child(format!("目录项  {item_count}"))
                                        .child(format!("可信度  {confidence}"))
                                        .child(div().text_color(muted()).child(reason.clone()))
                                        .child(
                                            div()
                                                .text_color(success())
                                                .child("仅报告 · 当前不执行清理"),
                                        ),
                                )
                            });
                        }
                        cx.notify();
                    }))
            })
            .collect::<Vec<_>>();
        let list = v_flex()
            .gap(px(8.0))
            .max_h(px(520.0))
            .overflow_y_scrollbar();
        if rows.is_empty() {
            list.child(
                div()
                    .p(px(14.0))
                    .bg(surface_raised())
                    .child("扫描后将在这里显示候选目录"),
            )
            .into_any_element()
        } else {
            list.children(rows).into_any_element()
        }
    }

    /// 展示当前选中发现项的规则依据和只读清理边界。
    fn finding_detail(&self) -> AnyElement {
        let Some(finding) = self
            .selected_finding
            .and_then(|index| self.findings.get(index))
        else {
            return v_flex()
                .gap(px(10.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(surface())
                .child("选择一条发现项查看详情")
                .into_any_element();
        };
        v_flex()
            .gap(px(10.0))
            .p(px(18.0))
            .rounded(px(12.0))
            .bg(surface())
            .border_1()
            .border_color(border())
            .child(div().text_lg().child("发现项详情"))
            .child(
                div()
                    .text_color(brand_cyan())
                    .child(category_label(finding.category)),
            )
            .child(finding.path.display().to_string())
            .child(format!("规则  {}", finding.rule_id))
            .child(format!("估算空间  {}", format_bytes(finding.bytes)))
            .child(format!("目录项  {}", finding.item_count))
            .child(format!("可信度  {}", confidence_label(finding.confidence)))
            .child(div().text_color(muted()).child(finding.reason.clone()))
            .child(div().text_color(success()).child("仅报告 · 当前不执行清理"))
            .into_any_element()
    }

    fn finding_list(&self) -> AnyElement {
        let rows = self
            .findings
            .iter()
            .map(|finding| {
                v_flex()
                    .gap(px(5.0))
                    .p(px(14.0))
                    .border_1()
                    .border_color(border())
                    .bg(surface_raised())
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_color(brand_cyan())
                                    .child(category_label(finding.category)),
                            )
                            .child(div().child(format!("· {}", finding.rule_id)))
                            .child(div().flex_1())
                            .child(div().text_color(success()).child(format!(
                                "可信度 {} · 仅报告",
                                confidence_label(finding.confidence)
                            ))),
                    )
                    .child(div().child(finding.path.display().to_string()))
                    .child(div().text_color(muted()).child(format!(
                        "{} 字节 · {} 项 · {}",
                        finding.bytes, finding.item_count, finding.reason
                    )))
            })
            .collect::<Vec<_>>();
        v_flex()
            .gap(px(8.0))
            .children(if rows.is_empty() {
                vec![
                    div()
                        .p(px(14.0))
                        .bg(surface_raised())
                        .child("扫描后将在这里显示候选目录"),
                ]
            } else {
                rows
            })
            .into_any_element()
    }
}
