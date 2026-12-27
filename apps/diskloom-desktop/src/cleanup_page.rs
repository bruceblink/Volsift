//! Frozen review, separate local execution confirmation and durable recovery UI.

use super::semantic_button::SemanticClick;
use diskloom_core::cleanup::{CleanupDestination, CleanupIssue};
use gpui_kit::component::{
    Disableable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{AnyElement, Context, IntoElement, ParentElement, Styled, div, px};
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
use gpui_kit::{InteractiveElement, Role, StatefulInteractiveElement};

use super::finding_list::{copy_path_button, finding_card, selectable_text};
use super::overview::format_logical_bytes;
use super::pages::SIZE_LIMITATION;
use super::path_text::PathText;
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
use super::surface_raised;
use super::visual::TextRole;
use super::{DiskloomApp, border, muted, surface, warning};

pub(super) fn destination_label(destination: CleanupDestination) -> &'static str {
    match destination {
        CleanupDestination::SystemTrash
            if cfg!(all(
                target_os = "macos",
                not(feature = "mas-sandbox"),
                not(feature = "ui-acceptance")
            )) =>
        {
            "系统回收站（单项）"
        }
        CleanupDestination::SystemTrash => "系统回收站（当前构建不可用）",
        CleanupDestination::Quarantine => "同卷隔离区",
    }
}

pub(super) fn issue_label(issue: CleanupIssue) -> &'static str {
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
    pub(super) fn cleanup_review_page(&self, cx: &mut Context<Self>) -> AnyElement {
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
                    .child(TextRole::Field.element().child("报告的扫描范围"))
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
                            .accessibility_id("cancel-cleanup-review")
                            .ghost()
                            .label("返回修改清单")
                            .semantic_click(
                                !self.cleanup_execution.running,
                                cx.listener(|this, _, _, cx| {
                                    this.cancel_cleanup_review();
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        Button::new("confirm-cleanup-review")
                            .accessibility_id("confirm-cleanup-review")
                            .primary()
                            .disabled(!current)
                            .label("确认已复核（仅预览）")
                            .semantic_click(
                                current,
                                cx.listener(move |this, _, _, cx| {
                                    this.confirm_cleanup_review(token);
                                    cx.notify();
                                }),
                            ),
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

    pub(super) fn cleanup_pagination(&self, cx: &mut Context<Self>) -> AnyElement {
        let in_scroll = self.settings.text_scale.is_enlarged();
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
                self.cleanup_preview_button(
                    "cleanup-prev",
                    Button::new("cleanup-prev")
                        .accessibility_id("cleanup-prev")
                        .ghost()
                        .label("上一页")
                        .disabled(self.cleanup_page_number() == 1)
                        .semantic_click(
                            self.cleanup_page_number() != 1,
                            cx.listener(|this, _, _, cx| {
                                this.move_cleanup_page(-1);
                                cx.notify();
                            }),
                        ),
                    in_scroll,
                    cx,
                ),
            )
            .child(
                self.cleanup_preview_button(
                    "cleanup-next",
                    Button::new("cleanup-next")
                        .accessibility_id("cleanup-next")
                        .ghost()
                        .label("下一页")
                        .disabled(self.cleanup_page_number() == self.cleanup_page_count())
                        .semantic_click(
                            self.cleanup_page_number() != self.cleanup_page_count(),
                            cx.listener(|this, _, _, cx| {
                                this.move_cleanup_page(1);
                                cx.notify();
                            }),
                        ),
                    in_scroll,
                    cx,
                ),
            )
            .into_any_element()
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
impl DiskloomApp {
    pub(super) fn direct_confirmation_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(prompt) = &self.cleanup_execution.direct.confirmation else {
            unreachable!("confirmation page requires prompt");
        };
        let job = self
            .cleanup_execution
            .direct
            .job
            .expect("live confirmation job");
        let body = v_flex().w_full().min_w(px(0.0)).gap(px(12.0)).children(
            prompt.lines.iter().enumerate().map(|(index, line)| {
                div()
                    .id(format!("direct-confirmation-line-{job}-{index}"))
                    .role(Role::Label)
                    .accessibility_id(format!("direct-confirmation-line-{index}"))
                    .aria_label(line.clone())
                    .aria_value(line.clone())
                    .child(selectable_text(
                        format!("direct-confirmation-text-{job}-{index}"),
                        line.clone(),
                    ))
            }),
        );
        let controls = h_flex()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                Button::new("decline-direct-cleanup")
                    .accessibility_id("decline-direct-cleanup")
                    .ghost()
                    .label("取消本次操作")
                    .semantic_click(
                        true,
                        cx.listener(move |this, _, _, cx| {
                            this.answer_cleanup_confirmation(job, false, cx);
                        }),
                    ),
            )
            .child(
                Button::new("approve-direct-cleanup")
                    .accessibility_id("approve-direct-cleanup")
                    .primary()
                    .label(prompt.action)
                    .semantic_click(
                        true,
                        cx.listener(move |this, _, _, cx| {
                            this.answer_cleanup_confirmation(job, true, cx);
                        }),
                    ),
            );
        self.panel(
            prompt.title,
            "请核对完整路径和操作范围。此确认与之前的清单复核独立。",
            body,
            Some(controls.into_any_element()),
        )
    }

    pub(super) fn direct_history_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let state = &self.cleanup_execution.direct;
        let available = self.direct_action_available();
        let mut history = v_flex().w_full().min_w(px(0.0)).gap(px(8.0))
            .p(px(12.0)).rounded(px(12.0)).border_1().border_color(border()).bg(surface())
            .child(TextRole::Section.element().child("持久清理收据与恢复"))
            .child(div().whitespace_normal().text_color(muted())
                .child("读取历史不会移动文件。恢复需要重新选择两个原始目录、复核实际位置，再独立确认单项恢复。"))
            .child(self.cleanup_preview_button("load-direct-history", Button::new("load-direct-history")
                    .accessibility_id("load-direct-history").ghost().label("读取历史收据")
                .disabled(!available).semantic_click(available, cx.listener(|this, _, window, cx| this.load_cleanup_history(window, cx))), true, cx));
        if let Some(path) = state.store_path() {
            let label = format!("私有收据目录：{}", PathText::new(&path).text);
            history = history.child(
                div()
                    .id("direct-store-path")
                    .role(Role::Label)
                    .accessibility_id("direct-store-path")
                    .aria_label(label.clone())
                    .aria_value(label.clone())
                    .whitespace_normal()
                    .text_color(muted())
                    .child(label),
            );
        }
        for id in &state.history_ids {
            let id = *id;
            history = history.child(
                Button::new(format!("inspect-direct-{id}"))
                    .accessibility_id(format!("inspect-direct-{id}"))
                    .ghost()
                    .disabled(!available)
                    .label(format!("查看操作 {id}"))
                    .semantic_click(
                        available,
                        cx.listener(move |this, _, window, cx| {
                            this.inspect_cleanup_history(id, window, cx)
                        }),
                    ),
            );
        }
        for id in &state.trash_ids {
            let id = *id;
            history = history.child(
                Button::new(format!("inspect-trash-{id}"))
                    .accessibility_id(format!("inspect-trash-{id}"))
                    .ghost()
                    .disabled(!available)
                    .label(format!("查看回收站操作 {id}"))
                    .semantic_click(
                        available,
                        cx.listener(move |this, _, window, cx| {
                            this.inspect_trash_history(id, window, cx)
                        }),
                    ),
            );
        }
        history = self.append_direct_receipts(history, cx);
        history = self.append_recovery_review(history, cx);
        history.into_any_element()
    }

    fn append_direct_receipts(
        &self,
        mut history: gpui_kit::Div,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        use super::cleanup_direct::{item_status, journal_status, trash_status};
        let state = &self.cleanup_execution.direct;
        let available = self.direct_action_available();
        if let Some(receipt) = &state.trash_receipt {
            let mut lines = v_flex()
                .gap(px(4.0))
                .child(div().whitespace_normal().child(format!(
                    "回收站操作 {} · {}",
                    receipt.operation_id(),
                    trash_status(receipt.state())
                )))
                .child(selectable_text(
                    "trash-history-source".to_owned(),
                    format!("原位置：{}", PathText::new(&receipt.source()).text),
                ));
            if let Some(location) = receipt.reported_location() {
                lines = lines.child(selectable_text(
                    "trash-history-location".to_owned(),
                    format!(
                        "系统报告的位置（历史记录）：{}",
                        PathText::new(&location).text
                    ),
                ));
            }
            history = history.child(
                lines.child(
                    div()
                        .whitespace_normal()
                        .text_color(muted())
                        .child("收据仅供核对，不证明当前位置。不提供应用内回收站恢复或永久删除。"),
                ),
            );
        }
        if let Some(receipt) = &state.receipt {
            history = history.child(div().whitespace_normal().child(format!(
                "操作 {} · {}",
                receipt.operation_id(),
                journal_status(receipt.status())
            )));
            for (index, source, target, status) in receipt.entries() {
                history = history.child(
                    v_flex()
                        .w_full()
                        .min_w(px(0.0))
                        .gap(px(4.0))
                        .p(px(8.0))
                        .bg(surface_raised())
                        .rounded(px(8.0))
                        .child(
                            div()
                                .whitespace_normal()
                                .child(format!("条目 {index} · {}", item_status(status))),
                        )
                        .child(selectable_text(
                            format!("history-source-{index}"),
                            format!("原位置：{}", PathText::new(&source).text),
                        ))
                        .child(selectable_text(
                            format!("history-target-{index}"),
                            format!("隔离位置：{}", PathText::new(&target).text),
                        )),
                );
            }
            history = history.child(
                Button::new("review-direct-recovery")
                    .accessibility_id("review-direct-recovery")
                    .ghost()
                    .label("重新选择目录并复核恢复位置")
                    .disabled(!available)
                    .semantic_click(
                        available,
                        cx.listener(|this, _, window, cx| this.begin_recovery_review(window, cx)),
                    ),
            );
        }
        history
    }

    fn append_recovery_review(
        &self,
        mut history: gpui_kit::Div,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        use super::cleanup_direct::disposition;
        use diskloom_cleanup::filesystem::{RecoveryCoordination, RecoveryDisposition};
        let state = &self.cleanup_execution.direct;
        let available = self.direct_action_available();
        if let Some(review) = &state.review {
            let next: Vec<usize> = if review.restore_history().is_some() {
                review.continuation_indices().collect()
            } else if review.coordination() == RecoveryCoordination::AwaitingSelection {
                review
                    .entries()
                    .iter()
                    .filter(|entry| entry.disposition == RecoveryDisposition::ObservedInQuarantine)
                    .map(|entry| entry.source_index)
                    .collect()
            } else {
                Vec::new()
            };
            history = history.child(TextRole::Field.element().child("本次实际位置复核结果"));
            for entry in review.entries() {
                let index = entry.source_index;
                let mut row = v_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .gap(px(4.0))
                    .p(px(8.0))
                    .bg(surface_raised())
                    .rounded(px(8.0))
                    .child(
                        div()
                            .whitespace_normal()
                            .child(format!("条目 {index} · {}", disposition(entry.disposition))),
                    )
                    .child(selectable_text(
                        format!("restore-source-{index}"),
                        format!("原位置：{}", PathText::new(&entry.source).text),
                    ))
                    .child(selectable_text(
                        format!("restore-target-{index}"),
                        format!("隔离位置：{}", PathText::new(&entry.quarantine).text),
                    ));
                if next.contains(&index) {
                    row = row.child(
                        Button::new(format!("prepare-direct-restore-{index}"))
                            .accessibility_id(format!("prepare-direct-restore-{index}"))
                            .ghost()
                            .label("准备恢复这一项")
                            .disabled(!available)
                            .semantic_click(
                                available,
                                cx.listener(move |this, _, window, cx| {
                                    this.begin_direct_restore(index, window, cx)
                                }),
                            ),
                    );
                }
                history = history.child(row);
            }
            if next.is_empty() {
                history = history.child(
                    div()
                        .whitespace_normal()
                        .text_color(muted())
                        .child("没有可以开始的新恢复尝试；如有冲突或不确定结果，请人工核对。"),
                );
            }
        }
        history
    }
}
