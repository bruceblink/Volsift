//! Diskloom 页面内容和扫描结果组件。

use gpui_kit::assets::IconName;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{
    Disableable as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    v_flex,
};
use gpui_kit::{
    AnyElement, Context, IntoElement, ParentElement, Styled, Window, div, px, relative,
};

use super::category_label;
use super::finding_list::{copy_path_button, finding_card, selectable_text};
use super::findings_browser::CATEGORIES;
use super::overview::{OverviewSummary, candidate_legend, space_chart};
use super::path_text::PathText;
use super::volume::{used_fraction, used_percent};
use super::{
    DiskloomApp, border, brand_cyan, brand_lime, canvas, completeness_label, format_bytes, muted,
    success, surface, surface_raised, warning,
};

const SIZE_LIMITATION: &str = "逻辑长度只表示已统计文件的长度，不等于实际磁盘占用或可释放空间。硬链接、稀疏文件和共享数据块会影响实际占用。";

impl DiskloomApp {
    pub(super) fn page_content(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        match self.active_page.as_str() {
            "scan" => self.scan_page(cx),
            "findings" => self.findings_page(compact, cx),
            "cleanup" => self.cleanup_page(cx),
            "activity" => self.activity_page(cx),
            "settings" => self.settings_page(cx),
            _ => self.overview_page(compact, cx),
        }
    }

    fn overview_page(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let overview = OverviewSummary::from_findings(&self.findings);
        let volume = self
            .selected_volume
            .and_then(|index| self.volumes.get(index));
        // The wide hero is fixed; only its context and the report below
        // scroll. At minimum sizes keep the existing fixed top action strip,
        // so a long path or tall chart cannot push cancellation out of view.
        let context = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(10.0))
            .child(self.disk_summary(cx))
            .child(self.volume_details());
        let cards = if compact {
            v_flex()
                .w_full()
                .min_w(px(0.0))
                .gap(px(12.0))
                .child(space_chart(volume, &overview, true))
                .child(context)
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .h(px(344.0))
                .min_w(px(0.0))
                .flex_shrink_0()
                .items_stretch()
                .gap(px(16.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .h_full()
                        .child(space_chart(volume, &overview, false)),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .min_h(px(0.0))
                        .gap(px(8.0))
                        .p(px(12.0))
                        .rounded(px(12.0))
                        .bg(surface())
                        .border_1()
                        .border_color(border())
                        .child(
                            v_flex()
                                .flex_1()
                                .min_h(px(0.0))
                                .min_w(px(0.0))
                                .pr(px(8.0))
                                .child(context)
                                .overflow_y_scrollbar()
                                .id("overview-context-scroll"),
                        )
                        .child(self.overview_controls(false, cx)),
                )
                .into_any_element()
        };
        let (body, controls) = if compact {
            (
                v_flex().w_full().min_w(px(0.0)).gap(px(12.0)).child(cards),
                self.overview_controls(true, cx),
            )
        } else {
            (v_flex().w_full().min_w(px(0.0)).gap(px(12.0)), cards)
        };
        self.panel(
            "磁盘概览",
            "选择目录后分析开发产物与缓存。只读取元数据，不修改、移动或删除文件。",
            body.child(self.finding_list(&overview.top_indices, cx))
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(8.0))
                        .p(px(16.0))
                        .rounded(px(12.0))
                        .bg(surface())
                        .child(candidate_legend(&overview))
                        .children(
                            self.scan_timing_labels().into_iter().map(|line| {
                                div().text_color(muted()).whitespace_normal().child(line)
                            }),
                        )
                        .child(
                            div()
                                .text_color(muted())
                                .whitespace_normal()
                                .child(if self.scanning {
                                    "扫描进行中：候选构成随报告更新。"
                                } else if self.scan_failed {
                                    "扫描失败：此处仅展示已收到的候选结果。"
                                } else if self
                                    .scan_completeness
                                    .as_ref()
                                    .is_some_and(|c| !c.is_complete())
                                {
                                    "扫描报告不完整，统计仅覆盖已检查范围。"
                                } else if self.scan_completeness.is_some() {
                                    "本次报告已结束；统计仅覆盖用户所选范围。"
                                } else {
                                    "尚未完成扫描，选择目录后手动启动。"
                                }),
                        ),
                ),
            Some(controls),
        )
    }

    fn scan_page(&self, cx: &mut Context<Self>) -> AnyElement {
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
        let mut metrics = h_flex().w_full().min_w(px(0.0)).gap(px(8.0)).flex_wrap();
        for (label, value) in [
            ("已检查目录项", self.entries),
            ("已收到候选目录", self.findings.len() as u64),
            ("路径警告", self.warnings),
        ] {
            metrics = metrics.child(
                v_flex()
                    .min_w(px(128.0))
                    .flex_1()
                    .gap(px(4.0))
                    .p(px(12.0))
                    .rounded(px(8.0))
                    .bg(surface_raised())
                    .child(div().text_color(muted()).whitespace_normal().child(label))
                    .child(div().text_lg().whitespace_normal().child(value.to_string())),
            );
        }
        let mut task = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(8.0))
            .p(px(14.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(border())
            .bg(surface())
            .child(
                div()
                    .text_lg()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(color)
                    .whitespace_normal()
                    .child(phase.label()),
            )
            .child(div().whitespace_normal().child(phase.explanation()))
            .child(metrics)
            .child(
                div()
                    .text_color(muted())
                    .whitespace_normal()
                    .child(self.scan_limits_label()),
            )
            .children(
                self.scan_timing_labels()
                    .into_iter()
                    .map(|line| div().text_color(muted()).whitespace_normal().child(line)),
            )
            .child(
                div()
                    .text_color(muted())
                    .whitespace_normal()
                    .child("目录项预算包含目录枚举和候选测量，不是整个磁盘的工作量。"),
            )
            .child(
                div()
                    .text_color(color)
                    .whitespace_normal()
                    .child(self.status.clone()),
            );
        if let Some(completeness) = &self.scan_completeness {
            task = task.child(
                div()
                    .whitespace_normal()
                    .text_color(if completeness.is_complete() {
                        success()
                    } else {
                        warning()
                    })
                    .child(completeness_label(completeness)),
            );
        }
        let mut recent = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(8.0))
            .p(px(14.0))
            .rounded(px(10.0))
            .bg(surface())
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_lg()
                            .whitespace_normal()
                            .child(format!("最近警告 · 共 {} 条", self.warnings)),
                    )
                    .child(
                        Button::new("view-scan-warnings")
                            .ghost()
                            .disabled(self.warning_log.is_empty())
                            .label("查看当前警告")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_page = "activity".to_owned();
                                this.clear_activity_confirm = false;
                                cx.notify();
                            })),
                    ),
            );
        if self.warning_log.is_empty() {
            recent = recent.child(div().text_color(muted()).child("暂无路径警告"));
        } else {
            recent = recent
                .child(div().text_color(muted()).whitespace_normal().child(format!(
                    "显示最近 {} 条；活动页保留最近 24 条详情。",
                    self.warning_log.len().min(3)
                )))
                .children(self.warning_log.iter().rev().take(3).enumerate().map(
                    |(index, entry)| {
                        selectable_text(format!("scan-warning-{index}"), entry.clone())
                            .p(px(8.0))
                            .rounded(px(6.0))
                            .bg(surface_raised())
                            .text_color(warning())
                    },
                ));
        }
        let mut body = v_flex()
            .gap(px(12.0))
            .child(
                v_flex()
                    .gap(px(6.0))
                    .p(px(12.0))
                    .rounded(px(10.0))
                    .bg(surface())
                    .child(div().text_color(muted()).child("当前扫描范围"))
                    .child(selectable_text("scan-root".to_owned(), self.root_label())),
            )
            .child(task)
            .child(recent);
        if !self.scanning && (self.scan_terminal.is_some() || !self.findings.is_empty()) {
            body = body.child(
                Button::new("view-scan-results")
                    .ghost()
                    .label(if self.scan_failed {
                        "查看已收到的结果"
                    } else {
                        "查看发现项"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.active_page = "findings".to_owned();
                        cx.notify();
                    })),
            );
        }
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        {
            body = body.child(self.authorization_panel(cx));
        }
        self.panel(
            "扫描",
            "实际任务阶段、运行时间与只读统计。取消请求不等于任务已经退出。",
            body,
            Some(self.scan_controls(cx)),
        )
    }

    fn findings_page(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let content = if compact {
            self.finding_browser(cx)
        } else {
            h_flex()
                .w_full()
                .min_w(px(0.0))
                .items_start()
                .gap(px(16.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .child(self.finding_browser(cx)),
                )
                .child(div().flex_1().min_w(px(0.0)).child(self.finding_detail()))
                .into_any_element()
        };
        self.panel(
            "发现项",
            "输入关键词后按 Enter 或搜索；点击筛选、排序按钮切换条件。每页最多 20 项。",
            content,
            Some(self.findings_controls(cx)),
        )
    }

    fn findings_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let browser = &self.findings_browser;
        let filter = browser.filter();
        let mut search = h_flex().w_full().min_w(px(0.0)).gap(px(8.0)).items_center();
        if let Some(input) = &self.findings_search {
            search = search.child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .child(Input::new(input).id("findings-search")),
            );
        }
        search = search
            .child(
                Button::new("apply-findings-search")
                    .primary()
                    .label("搜索")
                    .on_click(cx.listener(|this, _, _, cx| this.submit_findings_search(cx))),
            )
            .child(
                Button::new("reset-findings-filter")
                    .ghost()
                    .label("重置")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.reset_findings_browser();
                        cx.notify();
                    })),
            );
        let mut categories = h_flex().flex_wrap().gap(px(4.0)).child(
            Button::new("category-all")
                .ghost()
                .selected(filter.category.is_none())
                .label(format!("全部 {}", self.findings.len()))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.findings_browser.set_category(None);
                    cx.notify();
                })),
        );
        for (index, category) in CATEGORIES.into_iter().enumerate() {
            categories = categories.child(
                Button::new(format!("category-{index}"))
                    .ghost()
                    .selected(filter.category == Some(category))
                    .label(format!(
                        "{} {}",
                        category_label(category),
                        browser.category_count(index)
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.findings_browser.set_category(Some(category));
                        cx.notify();
                    })),
            );
        }
        let options = h_flex()
            .flex_wrap()
            .gap(px(4.0))
            .child(
                Button::new("filter-confidence")
                    .ghost()
                    .label(format!("可信度：{}", browser.confidence_label()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.findings_browser.cycle_confidence();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("filter-completeness")
                    .ghost()
                    .label(format!("完整性：{}", filter.completeness.label()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.findings_browser.cycle_completeness();
                        cx.notify();
                    })),
            )
            .child(
                Button::new("sort-findings")
                    .ghost()
                    .label(format!("排序：{}", filter.sort.label()))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.findings_browser.cycle_sort();
                        cx.notify();
                    })),
            );
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .flex_shrink_0()
            .gap(px(6.0))
            .child(search)
            .child(categories)
            .child(options)
            .children(browser.query_error.then(|| {
                div()
                    .text_color(warning())
                    .whitespace_normal()
                    .child("搜索词超过 4096 字节，未应用；仍显示上次搜索结果。")
            }))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .whitespace_normal()
                            .text_color(muted())
                            .child(format!(
                                "匹配 {} / {} 项 · 第 {} / {} 页",
                                browser.match_count(),
                                self.findings.len(),
                                browser.page_number(),
                                browser.page_count()
                            )),
                    )
                    .child(
                        Button::new("findings-prev")
                            .ghost()
                            .label("上一页")
                            .disabled(browser.page_number() == 1)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.findings_browser.move_page(-1);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("findings-next")
                            .ghost()
                            .label("下一页")
                            .disabled(browser.page_number() == browser.page_count())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.findings_browser.move_page(1);
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    fn cleanup_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let (selected_count, selected_bytes, partial_count) = self.cleanup_totals();
        let summary = if selected_count == 0 {
            "尚未选择发现项".to_owned()
        } else {
            format!(
                "已选择 {selected_count} 项 · 逻辑长度之和 {} · 其中 {partial_count} 项为部分统计",
                format_bytes(selected_bytes)
            )
        };
        let mut body =
            v_flex().gap(px(16.0)).child(
                v_flex()
                    .gap(px(8.0))
                    .p(px(18.0))
                    .rounded(px(12.0))
                    .bg(surface())
                    .border_1()
                    .border_color(border())
                    .child(div().whitespace_normal().child(summary))
                    .child(div().text_color(muted()).whitespace_normal().child(
                        "多个候选目录可能共享文件。此处为逻辑长度相加，不是可释放空间承诺。",
                    ))
                    .child(
                        div()
                            .text_color(muted())
                            .whitespace_normal()
                            .child(SIZE_LIMITATION),
                    ),
            );
        if self.findings.is_empty() {
            body = body.child(
                div()
                    .p(px(16.0))
                    .bg(surface_raised())
                    .whitespace_normal()
                    .text_color(muted())
                    .child(self.empty_findings_message()),
            );
        } else {
            body = body.children(self.findings.iter().enumerate().map(|(index, finding)| {
                let selected = self.cleanup_selected.contains(&index);
                finding_card(finding, "cleanup", index, selected).child(
                    h_flex()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            Button::new(format!("cleanup-item-{index}"))
                                .ghost()
                                .h(px(40.0))
                                .label(if selected {
                                    "移出预览"
                                } else {
                                    "加入预览"
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_cleanup_item(index, cx);
                                })),
                        )
                        .child(copy_path_button(format!("cleanup-copy-{index}"), finding)),
                )
            }));
        }
        body = body.child(
            v_flex()
                .gap(px(8.0))
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(surface_raised())
                .child("清理功能的后续安全要求")
                .child(div().whitespace_normal().child(
                    "复核路径和规则原因 → 选择回收站或隔离区 → 二次确认 → 重新扫描并核验结果。",
                ))
                .child(
                    div()
                        .text_color(muted())
                        .whitespace_normal()
                        .child("当前版本仅保存界面中的选择，不执行任何清理操作。"),
                ),
        );
        self.panel(
            "清理预览",
            "选择和复核候选目录。当前版本没有删除、移动或清理执行器。",
            body,
            Some(
                Button::new("cleanup-disabled")
                    .primary()
                    .disabled(true)
                    .label("清理执行器尚未启用")
                    .into_any_element(),
            ),
        )
    }

    fn activity_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut controls = h_flex().flex_wrap().gap(px(10.0)).child(
            Button::new("clear-activity")
                .ghost()
                .label(if self.clear_activity_confirm {
                    "确认清除操作历史"
                } else {
                    "清除操作历史"
                })
                .on_click(cx.listener(|this, _, _, cx| this.clear_activity(cx))),
        );
        if self.clear_activity_confirm {
            controls = controls.child(
                Button::new("cancel-clear-activity")
                    .ghost()
                    .label("取消")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.clear_activity_confirm = false;
                        cx.notify();
                    })),
            );
        }
        let mut body = v_flex()
            .gap(px(10.0))
            .child(div().text_lg().child("操作历史"))
            .child(
                div()
                    .text_color(muted())
                    .whitespace_normal()
                    .child("保留最近 24 条操作。清除历史不会改变当前扫描报告与警告。"),
            );
        if self.activity.is_empty() {
            body = body.child(div().text_color(muted()).child("暂无操作历史"));
        } else {
            body = body.children(
                self.activity
                    .iter()
                    .rev()
                    .enumerate()
                    .map(|(index, entry)| {
                        selectable_text(format!("activity-{index}"), entry.clone())
                            .p(px(12.0))
                            .rounded(px(8.0))
                            .bg(surface_raised())
                    }),
            );
        }
        body = body.child(
            div()
                .mt(px(12.0))
                .text_lg()
                .child(format!("当前扫描警告 · {} 条", self.warnings)),
        );
        if self.warning_log.is_empty() {
            body = body.child(div().text_color(muted()).child("暂无路径警告"));
        } else {
            body = body
                .child(
                    div()
                        .text_color(muted())
                        .child("以下保留最近 24 条警告详情。"),
                )
                .children(
                    self.warning_log
                        .iter()
                        .rev()
                        .enumerate()
                        .map(|(index, entry)| {
                            selectable_text(format!("warning-{index}"), entry.clone())
                                .p(px(12.0))
                                .rounded(px(8.0))
                                .bg(surface_raised())
                                .text_color(warning())
                        }),
                );
        }
        self.panel(
            "活动",
            "查看扫描开始、完成、取消与路径警告。记录不包含文件内容。",
            body,
            Some(controls.into_any_element()),
        )
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let body = v_flex()
            .gap(px(16.0))
            .child(
                v_flex()
                    .gap(px(10.0))
                    .p(px(18.0))
                    .rounded(px(12.0))
                    .bg(surface())
                    .child("扫描范围")
                    .child(selectable_text(
                        "settings-root".to_owned(),
                        self.root_label(),
                    ))
                    .child(
                        Button::new("settings-choose-directory")
                            .ghost()
                            .disabled(!self.can_choose_directory())
                            .label(if cfg!(feature = "mas-sandbox") {
                                "添加授权目录"
                            } else {
                                "选择扫描目录"
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.choose_directory(cx))),
                    ),
            )
            .child(self.scan_limits(cx))
            .child(
                v_flex()
                    .gap(px(8.0))
                    .p(px(18.0))
                    .rounded(px(12.0))
                    .bg(surface_raised())
                    .child("本地数据")
                    .child(
                        div()
                            .text_color(muted())
                            .whitespace_normal()
                            .child("扫描内容不会上传。活动与预览选择保存在当前应用会话中。"),
                    )
                    .child(
                        div()
                            .text_color(success())
                            .child("只读扫描 · 清理执行器尚未启用"),
                    ),
            );
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        let body = body.child(self.authorization_panel(cx));
        self.panel(
            "设置",
            "调整下一次扫描的资源上限。扫描进行期间不能修改。",
            body,
            None,
        )
    }

    fn scan_limits(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .gap(px(14.0))
            .p(px(18.0))
            .rounded(px(12.0))
            .bg(surface_raised())
            .child("扫描限制")
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .child(format!("最大深度  {}", self.scan_depth)),
                    )
                    .child(
                        Button::new("depth-down")
                            .ghost()
                            .disabled(self.scanning || self.scan_depth <= 1)
                            .label("减少深度")
                            .on_click(cx.listener(|this, _, _, cx| this.adjust_scan_depth(-1, cx))),
                    )
                    .child(
                        Button::new("depth-up")
                            .ghost()
                            .disabled(self.scanning || self.scan_depth >= 64)
                            .label("增加深度")
                            .on_click(cx.listener(|this, _, _, cx| this.adjust_scan_depth(1, cx))),
                    ),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .child(format!("最大目录项数  {}", self.scan_entry_limit)),
                    )
                    .child(
                        Button::new("entries-down")
                            .ghost()
                            .disabled(self.scanning || self.scan_entry_limit <= 10_000)
                            .label("减少 10,000")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.adjust_entry_limit(-10_000, cx)),
                            ),
                    )
                    .child(
                        Button::new("entries-up")
                            .ghost()
                            .disabled(self.scanning || self.scan_entry_limit >= 1_000_000)
                            .label("增加 10,000")
                            .on_click(
                                cx.listener(|this, _, _, cx| this.adjust_entry_limit(10_000, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// Overview has one main task action. During scanning the same area
    /// presents a cancellation control, not a second scan admission path.
    fn overview_controls(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let choose = Button::new("overview-choose-directory")
            .ghost()
            .icon(IconName::FolderOpen)
            .h(px(44.0))
            .disabled(!self.can_choose_directory())
            .label(if self.choosing_directory {
                "等待目录选择…"
            } else if cfg!(feature = "mas-sandbox") {
                "添加授权目录"
            } else {
                "选择扫描目录"
            })
            .on_click(cx.listener(|this, _, _, cx| this.choose_directory(cx)));
        let task = if self.scanning {
            Button::new("overview-cancel-scan")
                .secondary()
                .h(px(44.0))
                .disabled(!self.can_request_cancel())
                .label(self.scan_cancel_label())
                .on_click(cx.listener(|this, _, _, cx| this.cancel_scan(cx)))
        } else {
            Button::new("overview-start-scan")
                .primary()
                .h(px(44.0))
                .min_w(px(176.0))
                .icon(IconName::Play)
                .disabled(!self.can_start_scan())
                .label(self.scan_start_label())
                .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx)))
        };
        if compact {
            h_flex()
                .w_full()
                .flex_wrap()
                .gap(px(8.0))
                .child(choose)
                .child(task)
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .gap(px(8.0))
                .flex_wrap()
                .child(choose)
                .child(task.flex_1())
                .into_any_element()
        }
    }

    /// 固定在页面滚动区上方，始终可开始或取消扫描。
    fn scan_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .flex_wrap()
            .gap(px(10.0))
            .child(
                Button::new("choose-directory")
                    .ghost()
                    .h(px(44.0))
                    .disabled(!self.can_choose_directory())
                    .label(if self.choosing_directory {
                        "等待目录选择…"
                    } else if cfg!(feature = "mas-sandbox") {
                        "添加授权目录"
                    } else {
                        "选择扫描目录"
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.choose_directory(cx))),
            )
            .child(
                Button::new("start-scan")
                    .primary()
                    .h(px(44.0))
                    .min_w(px(176.0))
                    .disabled(!self.can_start_scan())
                    .label(self.scan_start_label())
                    .on_click(cx.listener(|this, _, _, cx| this.start_scan(cx))),
            )
            .child(
                Button::new("cancel-scan")
                    .ghost()
                    .h(px(44.0))
                    .disabled(!self.can_request_cancel())
                    .label(self.scan_cancel_label())
                    .on_click(cx.listener(|this, _, _, cx| this.cancel_scan(cx))),
            )
            .into_any_element()
    }

    /// 页面标题和操作保持可见，其余内容使用独立的纵向滚动区域。
    fn panel(
        &self,
        title: &'static str,
        description: &'static str,
        body: impl IntoElement,
        controls: Option<AnyElement>,
    ) -> AnyElement {
        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .gap(px(12.0))
            .p(px(24.0))
            .bg(canvas())
            .child(
                div()
                    .flex_shrink_0()
                    .text_2xl()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_normal()
                    .text_color(muted())
                    .child(description),
            )
            .children(controls)
            .child(
                v_flex()
                    .flex_1()
                    .min_h(px(0.0))
                    .w_full()
                    .min_w(px(0.0))
                    .pr(px(10.0))
                    .pb(px(16.0))
                    .child(body)
                    .overflow_y_scrollbar()
                    .id(if self.active_page == "findings" {
                        format!(
                            "page-scroll-findings-{}",
                            self.findings_browser.scroll_revision
                        )
                    } else {
                        format!("page-scroll-{}", self.active_page)
                    }),
            )
            .into_any_element()
    }

    fn disk_summary(&self, cx: &mut Context<Self>) -> AnyElement {
        let volume = self
            .selected_volume
            .and_then(|index| self.volumes.get(index));
        let total = volume
            .map(|v| format_bytes(v.total_space))
            .unwrap_or_else(|| "未知".to_owned());
        let mut summary = v_flex().w_full().min_w(px(0.0)).gap(px(6.0)).child(
            h_flex()
                .w_full()
                .min_w(px(0.0))
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w(px(0.0))
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .whitespace_normal()
                                .child(total),
                        )
                        .child(
                            div()
                                .text_color(muted())
                                .text_sm()
                                .whitespace_normal()
                                .child(self.volume_label()),
                        ),
                )
                .child(
                    Button::new("refresh-volumes")
                        .ghost()
                        .icon(IconName::RefreshCw)
                        .h(px(40.0))
                        .disabled(!self.can_refresh_volumes())
                        .label(if self.volume_loading {
                            "正在刷新容量…"
                        } else {
                            "刷新卷容量"
                        })
                        .on_click(cx.listener(|this, _, _, cx| this.refresh_volumes(cx))),
                ),
        );
        if let Some(volume) = volume
            && let Some(fraction) = used_fraction(volume)
        {
            summary = summary
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(12.0))
                        .rounded(px(6.0))
                        .overflow_hidden()
                        .bg(brand_lime())
                        .child(
                            div()
                                .absolute()
                                .left(px(0.0))
                                .top(px(0.0))
                                .w(relative(fraction))
                                .h_full()
                                .bg(brand_cyan()),
                        ),
                )
                .child(
                    div()
                        .text_color(muted())
                        .text_sm()
                        .whitespace_normal()
                        .child(format!(
                            "已用 {}（{}%） · 可用 {}",
                            format_bytes(volume.total_space.saturating_sub(volume.available_space)),
                            used_percent(volume).unwrap_or(0),
                            format_bytes(volume.available_space.min(volume.total_space))
                        )),
                );
        }
        summary
            .child(
                div()
                    .text_color(muted())
                    .text_sm()
                    .whitespace_normal()
                    .child(self.volume_snapshot_label()),
            )
            .into_any_element()
    }

    fn volume_details(&self) -> AnyElement {
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(4.0))
            .border_t_1()
            .border_color(border())
            .pt(px(8.0))
            .child(div().text_color(muted()).text_sm().child("扫描范围"))
            .child(selectable_text(
                "overview-root".to_owned(),
                self.root_label(),
            ))
            .children(
                self.root_path
                    .as_deref()
                    .is_some_and(|path| PathText::new(path).encoded)
                    .then(|| {
                        div()
                            .text_color(muted())
                            .text_sm()
                            .whitespace_normal()
                            .child("扫描范围使用无损原生路径编码。")
                    }),
            )
            .child(
                div()
                    .text_color(muted())
                    .text_sm()
                    .whitespace_normal()
                    .child("切换容量显示卷不会改变扫描范围。"),
            )
            .into_any_element()
    }

    fn finding_browser(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex().w_full().min_w(px(0.0)).gap(px(12.0));
        if self.findings.is_empty() {
            list = list.child(
                div()
                    .p(px(16.0))
                    .bg(surface_raised())
                    .whitespace_normal()
                    .text_color(muted())
                    .child(self.empty_findings_message()),
            );
        } else if self.findings_browser.match_count() == 0 {
            list = list.child(
                div()
                    .p(px(16.0))
                    .bg(surface_raised())
                    .whitespace_normal()
                    .text_color(muted())
                    .child("没有符合当前条件的发现项。可重置筛选；原始报告没有改变。"),
            );
        } else {
            list = list.children(self.findings_browser.page_indices().iter().filter_map(
                |&index| {
                    let finding = self.findings.get(index)?;
                    let selected = self.cleanup_selected.contains(&index);
                    Some(
                        finding_card(
                            finding,
                            "finding",
                            index,
                            self.selected_finding == Some(index),
                        )
                        .child(
                            h_flex()
                                .flex_wrap()
                                .gap(px(8.0))
                                .child(
                                    Button::new(format!("finding-{index}"))
                                        .ghost()
                                        .h(px(40.0))
                                        .label("查看详情")
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.open_finding_detail(index, window, cx)
                                        })),
                                )
                                .child(copy_path_button(format!("finding-copy-{index}"), finding))
                                .child(
                                    Button::new(format!("finding-preview-{index}"))
                                        .ghost()
                                        .h(px(40.0))
                                        .label(if selected {
                                            "移出预览"
                                        } else {
                                            "加入预览"
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.toggle_cleanup_item(index, cx)
                                        })),
                                ),
                        ),
                    )
                },
            ));
        }
        if !self.findings_browser.filter().query.is_empty() {
            list = v_flex()
                .w_full()
                .min_w(px(0.0))
                .gap(px(8.0))
                .child(
                    div()
                        .text_color(muted())
                        .whitespace_normal()
                        .child("已应用搜索："),
                )
                .child(selectable_text(
                    "applied-query".to_owned(),
                    self.findings_browser.filter().query.clone(),
                ))
                .child(list);
        }
        list.into_any_element()
    }

    pub(super) fn select_finding_for_detail(
        &mut self,
        index: usize,
    ) -> Option<diskloom_core::Finding> {
        let finding = self.findings.get(index)?.clone();
        self.selected_finding = Some(index);
        Some(finding)
    }

    pub(super) fn open_finding_detail(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(finding) = self.select_finding_for_detail(index) else {
            return;
        };
        let timing = self.scan_timing_labels();
        let report_status = self.scan_phase().label();
        window.open_sheet(cx, move |sheet, _, _| {
            sheet
                .title("发现项详情")
                .size(px(480.0))
                .on_close(|_, window, _| window.refresh())
                .child(
                    finding_card(&finding, "sheet", index, false)
                        .child(copy_path_button("sheet-copy-path".to_owned(), &finding))
                        .child(
                            div()
                                .text_color(muted())
                                .whitespace_normal()
                                .child(SIZE_LIMITATION),
                        )
                        .child(
                            div()
                                .text_color(muted())
                                .whitespace_normal()
                                .child(format!("打开详情时的任务状态：{report_status}")),
                        )
                        .children(
                            timing.iter().cloned().map(|line| {
                                div().text_color(muted()).whitespace_normal().child(line)
                            }),
                        )
                        .child(
                            div()
                                .text_color(muted())
                                .whitespace_normal()
                                .child("此处为报告快照，不是实时文件状态。"),
                        ),
                )
        });
        cx.notify();
        window.refresh();
    }

    fn finding_detail(&self) -> AnyElement {
        let Some((index, finding)) = self
            .selected_finding
            .and_then(|index| self.findings.get(index).map(|finding| (index, finding)))
        else {
            return div()
                .p(px(18.0))
                .rounded(px(12.0))
                .bg(surface())
                .text_color(muted())
                .child("选择一条发现项查看详情")
                .into_any_element();
        };
        v_flex()
            .min_w(px(0.0))
            .gap(px(12.0))
            .child(div().text_lg().child("所选发现项"))
            .child(finding_card(finding, "detail", index, true))
            .child(copy_path_button("detail-copy-path".to_owned(), finding))
            .child(
                div()
                    .text_color(muted())
                    .whitespace_normal()
                    .child(SIZE_LIMITATION),
            )
            .children(
                self.scan_timing_labels()
                    .into_iter()
                    .map(|line| div().text_color(muted()).whitespace_normal().child(line)),
            )
            .into_any_element()
    }
}
