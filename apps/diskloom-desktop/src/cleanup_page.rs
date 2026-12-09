//! Two-step, read-only cleanup planning. No control here executes file operations.

use diskloom_core::cleanup::{CleanupDestination, CleanupIssue};
use gpui_kit::component::{
    Disableable as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px};

use super::finding_list::{copy_path_button, finding_card, selectable_text};
use super::overview::format_logical_bytes;
use super::pages::SIZE_LIMITATION;
use super::path_text::PathText;
use super::{DiskloomApp, border, muted, success, surface, surface_raised, warning};

fn destination_label(destination: CleanupDestination) -> &'static str {
    match destination {
        CleanupDestination::SystemTrash => "系统回收站（规划）",
        CleanupDestination::Quarantine => "隔离区（规划）",
    }
}

fn issue_label(issue: CleanupIssue) -> &'static str {
    match issue {
        CleanupIssue::ReportUnavailable => "尚无完整扫描报告，或当前目录授权不可用。",
        CleanupIssue::ReportBusy => "扫描或目录操作尚未结束，请等待任务退出。",
        CleanupIssue::ReportFailed => "上次扫描失败，请重新扫描。",
        CleanupIssue::ReportPartial => "扫描报告不完整，请调整条件后重新扫描。",
        CleanupIssue::EmptySelection => "请选择至少一个候选目录。",
        CleanupIssue::InvalidRoot => "扫描根目录缺失或路径无效。",
        CleanupIssue::StaleSelection => "清单引用了不存在的发现项，请重新选择。",
        CleanupIssue::DuplicateSelection => "同一个发现项被重复选择。",
        CleanupIssue::InvalidPath => "存在相对路径或包含父级遍历的路径。",
        CleanupIssue::RootSelected => "扫描根目录本身不能进入可复核清单。",
        CleanupIssue::OutsideRoot => "存在不属于当前扫描范围的候选目录。",
        CleanupIssue::DuplicatePath => "多个发现项指向相同目录路径。",
        CleanupIssue::OverlappingPaths => "所选目录存在父子包含关系，请移除重叠项。",
        CleanupIssue::PartialFinding => "存在尚未完整统计的候选目录。",
        CleanupIssue::LowConfidence => "低可信度候选目录不能进入可复核清单。",
        CleanupIssue::UserManaged => "用户管理的目录不能进入可复核清单。",
    }
}

impl DiskloomApp {
    pub(super) fn cleanup_page(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.cleanup_review.plan.is_some() && !self.cleanup_review.confirmed {
            return self.cleanup_review_page(cx);
        }
        let assessment = self.cleanup_assessment();
        let confirmed = self.cleanup_review.confirmed && self.cleanup_plan_is_current();
        let can_review = assessment.can_confirm() && self.cleanup_review.revision.is_some();
        let status = if confirmed {
            "已复核本次清单 · 仅预览"
        } else if can_review {
            "清单一致性检查通过 · 等待复核"
        } else {
            "当前清单尚不能复核"
        };
        let mut summary = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(8.0))
            .p(px(16.0))
            .rounded(px(12.0))
            .bg(surface())
            .border_1()
            .border_color(border())
            .child(
                div()
                    .text_lg()
                    .whitespace_normal()
                    .text_color(if can_review { success() } else { warning() })
                    .child(status),
            )
            .child(div().whitespace_normal().child(format!(
                "已选择 {} 项 · 逻辑长度之和 {} · {} 字节 · 部分统计 {} 项",
                assessment.selected_count,
                format_logical_bytes(assessment.logical_bytes),
                assessment.logical_bytes,
                assessment.partial_count,
            )))
            .child(div().text_color(muted()).whitespace_normal().child(
                "复核仅确认当前报告中的清单。改变选择、规划目标、报告或目录授权后，需要重新复核。",
            ));
        for issue in &assessment.issues {
            summary = summary.child(
                div()
                    .text_color(warning())
                    .whitespace_normal()
                    .child(issue_label(*issue)),
            );
        }
        if self.cleanup_review.revision.is_none() {
            summary = summary.child(
                div()
                    .text_color(warning())
                    .whitespace_normal()
                    .child("本会话的清单版本已用尽，请重启应用后重新扫描。"),
            );
        }
        if let Some(execution_status) = self.cleanup_execution.status_label() {
            summary = summary.child(
                div()
                    .text_color(if self.cleanup_execution.running {
                        warning()
                    } else {
                        success()
                    })
                    .whitespace_normal()
                    .child(execution_status),
            );
        }
        let destination = self.cleanup_review.destination;
        let target_controls = h_flex().flex_wrap().gap(px(8.0)).children(
            [
                CleanupDestination::SystemTrash,
                CleanupDestination::Quarantine,
            ]
            .into_iter()
            .enumerate()
            .map(|(index, target)| {
                Button::new(format!("cleanup-destination-{index}"))
                    .ghost()
                    .selected(destination == target)
                    .label(destination_label(target))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_cleanup_destination(target);
                        cx.notify();
                    }))
            }),
        );
        let mut body = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(14.0))
            .child(summary)
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(div().child("规划目标"))
                    .child(target_controls)
                    .child(div().whitespace_normal().text_color(muted()).child(
                        match destination {
                            CleanupDestination::SystemTrash => {
                                "执行时会再次检查目录身份，并在当前用户系统回收站所在卷内隔离移动。"
                            }
                            CleanupDestination::Quarantine => {
                                "计划先隔离，再复核。隔离位置将在执行阶段选择，当前不会创建隔离区。"
                            }
                        },
                    )),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        Button::new("cleanup-show-all")
                            .ghost()
                            .selected(!self.cleanup_review.selected_only)
                            .label(format!("全部候选 {} 项", self.findings.len()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_cleanup_selected_only(false);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cleanup-show-selected")
                            .ghost()
                            .selected(self.cleanup_review.selected_only)
                            .label(format!("仅已选 {} 项", assessment.selected_count))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.set_cleanup_selected_only(true);
                                cx.notify();
                            })),
                    ),
            );
        if self.cleanup_visible_count() == 0 {
            body = body.child(
                div()
                    .p(px(16.0))
                    .bg(surface_raised())
                    .text_color(muted())
                    .whitespace_normal()
                    .child(if self.findings.is_empty() {
                        self.empty_findings_message()
                    } else {
                        "尚未选择候选目录。切换到全部候选，或在发现项页加入预览。"
                    }),
            );
        } else {
            body = body.children(self.cleanup_page_indices().into_iter().filter_map(|index| {
                let finding = self.findings.get(index)?;
                let selected = self.cleanup_selected.contains(&index);
                Some(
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
                    ),
                )
            }));
        }
        body = body.child(
            div()
                .whitespace_normal()
                .text_color(muted())
                .child(SIZE_LIMITATION),
        );
        let execution_control = if self.cleanup_execution.running {
            Button::new("cancel-cleanup-execution")
                .ghost()
                .label("取消清理")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.cancel_cleanup_execution();
                    cx.notify();
                }))
        } else if self.cleanup_execution.rescan_required {
            Button::new("rescan-after-cleanup")
                .primary()
                .label("重新扫描已清理目录")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.request_cleanup_rescan(window, cx);
                }))
        } else {
            Button::new("execute-cleanup")
                .primary()
                .disabled(!self.cleanup_execution_can_start())
                .label("确认执行清理")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.begin_cleanup_execution(cx);
                }))
        };
        let controls = v_flex()
            .flex_shrink_0()
            .gap(px(8.0))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        Button::new("begin-cleanup-review")
                            .primary()
                            .disabled(!can_review)
                            .label(if confirmed {
                                "重新复核"
                            } else {
                                "复核所选清单"
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.begin_cleanup_review();
                                cx.notify();
                            })),
                    )
                    .children(confirmed.then(|| {
                        Button::new("revoke-cleanup-review")
                            .ghost()
                            .label("撤销复核")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_cleanup_review();
                                cx.notify();
                            }))
                    }))
                    .child(
                        Button::new("clear-cleanup-selection")
                            .ghost()
                            .disabled(self.cleanup_selected.is_empty())
                            .label("清空选择")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.clear_cleanup_selection();
                                cx.notify();
                            })),
                    )
                    .child(execution_control),
            )
            .child(self.cleanup_pagination(cx));
        self.panel(
            "清理预览",
            "选择候选目录并复核后，执行按钮会再次检查实时身份。成功移动的条目会保存收据，并要求重新扫描。",
            body,
            Some(controls.into_any_element()),
        )
    }

    fn cleanup_review_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let plan = self
            .cleanup_review
            .plan
            .as_ref()
            .expect("review requires a plan");
        let token = plan.report_revision();
        let current = self.cleanup_plan_is_current();
        let assessment = plan.assessment();
        let mut body = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(14.0))
            .child(
                v_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .p(px(16.0))
                    .gap(px(8.0))
                    .rounded(px(12.0))
                    .bg(surface())
                    .border_1()
                    .border_color(border())
                    .child(div().whitespace_normal().child(format!(
                        "本次复核 {} 项 · 逻辑长度之和 {} · {} 字节",
                        assessment.selected_count,
                        format_logical_bytes(assessment.logical_bytes),
                        assessment.logical_bytes,
                    )))
                    .child(div().child("报告的扫描范围"))
                    .child(selectable_text("cleanup-review-root".to_owned(), PathText::new(plan.root()).text))
                    .child(div().whitespace_normal().child(format!("规划目标：{}", destination_label(plan.destination()))))
                    .child(div().whitespace_normal().text_color(muted()).child(
                        "以下清单已冻结。请检查每一项的完整路径、规则原因和统计范围。返回修改后，需要重新复核。",
                    ))
                    .child(div().whitespace_normal().text_color(muted()).child(
                        "确认只记录本会话的清单复核状态。此报告不是实时文件快照，也不授予写权限。",
                    ))
                    .child(div().whitespace_normal().text_color(muted()).child(SIZE_LIMITATION)),
            );
        if !current {
            body = body.child(
                div()
                    .whitespace_normal()
                    .text_color(warning())
                    .child("报告或授权已变化。请返回修改清单，然后重新复核。"),
            );
        }
        body = body.children(
            plan.entries()
                .iter()
                .skip((self.cleanup_page_number() - 1) * 20)
                .take(20)
                .map(|entry| {
                    let index = entry.source_index();
                    finding_card(entry.finding(), "cleanup-review", index, true).child(
                        copy_path_button(format!("cleanup-review-copy-{index}"), entry.finding()),
                    )
                }),
        );
        let controls = v_flex()
            .flex_shrink_0()
            .gap(px(8.0))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        Button::new("cancel-cleanup-review")
                            .ghost()
                            .label("返回修改清单")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.cancel_cleanup_review();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("confirm-cleanup-review")
                            .primary()
                            .disabled(!current)
                            .label("确认已复核（仅预览）")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirm_cleanup_review(token);
                                cx.notify();
                            })),
                    ),
            )
            .child(self.cleanup_pagination(cx));
        self.panel(
            "复核清单",
            "第 2 步：复核冻结清单。确认后返回清理预览，不执行文件操作。",
            body,
            Some(controls.into_any_element()),
        )
    }

    fn cleanup_pagination(&self, cx: &mut Context<Self>) -> AnyElement {
        h_flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(div().whitespace_normal().text_color(muted()).child(format!(
                "第 {} / {} 页 · 当前视图 {} 项 · 每页最多 20 项",
                self.cleanup_page_number(),
                self.cleanup_page_count(),
                self.cleanup_visible_count(),
            )))
            .child(
                Button::new("cleanup-prev")
                    .ghost()
                    .label("上一页")
                    .disabled(self.cleanup_page_number() == 1)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.move_cleanup_page(-1);
                        cx.notify();
                    })),
            )
            .child(
                Button::new("cleanup-next")
                    .ghost()
                    .label("下一页")
                    .disabled(self.cleanup_page_number() == self.cleanup_page_count())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.move_cleanup_page(1);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }
}
