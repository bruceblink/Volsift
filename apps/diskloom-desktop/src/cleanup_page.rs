//! Frozen review, separate local execution confirmation and durable recovery UI.

use super::semantic_button::SemanticClick;
use diskloom_core::cleanup::{CleanupDestination, CleanupIssue};
use gpui_kit::component::{
    Disableable as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, div, px,
};

use super::finding_list::{copy_path_button, finding_card, selectable_text};
use super::overview::format_logical_bytes;
use super::pages::SIZE_LIMITATION;
use super::path_text::PathText;
use super::visual::TextRole;
use super::{DiskloomApp, border, muted, success, surface, surface_raised, warning};

fn destination_label(destination: CleanupDestination) -> &'static str {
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
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        ))]
        if self.cleanup_execution.direct.confirmation.is_some() {
            return self.direct_confirmation_page(cx);
        }
        if self.cleanup_review.plan.is_some() && !self.cleanup_review.confirmed {
            return self.cleanup_review_page(cx);
        }
        let assessment = self.cleanup_assessment();
        let confirmed = self.cleanup_review.confirmed && self.cleanup_plan_is_current();
        let can_review = !self.cleanup_execution.running
            && assessment.can_confirm()
            && self.cleanup_review.revision.is_some();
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
                TextRole::Section
                    .element()
                    .text_color(if can_review { success() } else { warning() })
                    .child(status),
            )
            .child(TextRole::Value.element().child(format!(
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
                    .id("cleanup-execution-status")
                    .role(Role::Label)
                    .accessibility_id("cleanup-execution-status")
                    .aria_label(execution_status.clone())
                    .aria_value(execution_status.clone())
                    .text_color(warning())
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
                    .accessibility_id(format!("cleanup-destination-{index}"))
                    .secondary()
                    .selected(destination == target)
                    .disabled(self.cleanup_execution.running)
                    .label(destination_label(target))
                    .semantic_click(
                        !self.cleanup_execution.running,
                        cx.listener(move |this, _, _, cx| {
                            this.set_cleanup_destination(target);
                            cx.notify();
                        }),
                    )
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
                    .child(TextRole::Section.element().child("规划目标"))
                    .child(target_controls)
                    .child(div().whitespace_normal().text_color(muted()).child(
                        match destination {
                            CleanupDestination::SystemTrash if cfg!(all(target_os = "macos", not(feature = "mas-sandbox"), not(feature = "ui-acceptance"))) => {
                                "仅支持一项。重新选择源目录并独立确认，系统决定实际回收站位置。不会立即释放空间；应用不自动恢复或清空回收站。"
                            }
                            CleanupDestination::SystemTrash => {
                                "当前构建不支持原生系统回收站，不使用普通路径模拟回收站。"
                            }
                            CleanupDestination::Quarantine => {
                                "单次最多 17 项。复核后重新选择源目录和独立同卷隔离目录，再单独确认。隔离不会立即释放磁盘空间。"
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
                    .accessibility_id("cleanup-show-all")
                            .ghost()
                            .selected(!self.cleanup_review.selected_only)
                            .label(format!("全部候选 {} 项", self.findings.len()))
                            .semantic_click(true, cx.listener(|this, _, _, cx| {
                                this.set_cleanup_selected_only(false);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("cleanup-show-selected")
                    .accessibility_id("cleanup-show-selected")
                            .ghost()
                            .selected(self.cleanup_review.selected_only)
                            .label(format!("仅已选 {} 项", assessment.selected_count))
                            .semantic_click(true, cx.listener(|this, _, _, cx| {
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
                                    .accessibility_id(format!("cleanup-item-{index}"))
                                    .ghost()
                                    .h(super::visual::control_height(40.0))
                                    .disabled(self.cleanup_execution.running)
                                    .label(if selected {
                                        "移出预览"
                                    } else {
                                        "加入预览"
                                    })
                                    .semantic_click(
                                        !self.cleanup_execution.running,
                                        cx.listener(move |this, _, _, cx| {
                                            this.toggle_cleanup_item(index, cx);
                                        }),
                                    ),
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
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        ))]
        {
            body = body.child(self.direct_history_panel(cx));
        }
        #[cfg(not(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        )))]
        {
            body = body.child(
                div()
                    .whitespace_normal()
                    .text_color(muted())
                    .child("当前构建仅支持只读清理预览，尚未启用安全隔离执行器。"),
            );
        }
        let execution_control = if self.cleanup_execution.running {
            Button::new("cancel-cleanup-execution")
                .accessibility_id("cancel-cleanup-execution")
                .ghost()
                .label("取消清理")
                .semantic_click(
                    self.cleanup_execution.running,
                    cx.listener(|this, _, _, cx| {
                        this.cancel_cleanup_execution();
                        cx.notify();
                    }),
                )
        } else if self.cleanup_execution.rescan_required {
            Button::new("rescan-after-cleanup")
                .accessibility_id("rescan-after-cleanup")
                .primary()
                .label("重新扫描已清理目录")
                .semantic_click(
                    !self.cleanup_execution.running && self.cleanup_execution.rescan_required,
                    cx.listener(|this, _, window, cx| {
                        this.request_cleanup_rescan(window, cx);
                    }),
                )
        } else {
            Button::new("execute-cleanup")
                .accessibility_id("execute-cleanup")
                .primary()
                .disabled(!self.cleanup_execution_can_start())
                .label(match destination {
                    CleanupDestination::Quarantine => "选择目录并准备隔离",
                    CleanupDestination::SystemTrash => "选择目录并准备移入回收站",
                })
                .semantic_click(
                    self.cleanup_execution_can_start(),
                    cx.listener(|this, _, window, cx| {
                        this.begin_cleanup_execution(window, cx);
                    }),
                )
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
                            .accessibility_id("begin-cleanup-review")
                            .primary()
                            .disabled(!can_review)
                            .label(if confirmed {
                                "重新复核"
                            } else {
                                "复核所选清单"
                            })
                            .semantic_click(
                                can_review,
                                cx.listener(|this, _, _, cx| {
                                    this.begin_cleanup_review();
                                    cx.notify();
                                }),
                            ),
                    )
                    .children(confirmed.then(|| {
                        Button::new("revoke-cleanup-review")
                            .accessibility_id("revoke-cleanup-review")
                            .ghost()
                            .disabled(self.cleanup_execution.running)
                            .label("撤销复核")
                            .semantic_click(
                                !self.cleanup_execution.running,
                                cx.listener(|this, _, _, cx| {
                                    this.cancel_cleanup_review();
                                    cx.notify();
                                }),
                            )
                    }))
                    .child(
                        Button::new("clear-cleanup-selection")
                            .accessibility_id("clear-cleanup-selection")
                            .ghost()
                            .disabled(
                                self.cleanup_execution.running || self.cleanup_selected.is_empty(),
                            )
                            .label("清空选择")
                            .semantic_click(
                                !self.cleanup_execution.running
                                    && !self.cleanup_selected.is_empty(),
                                cx.listener(|this, _, _, cx| {
                                    this.clear_cleanup_selection();
                                    cx.notify();
                                }),
                            ),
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
            )
            .child(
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
            )
            .into_any_element()
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    not(feature = "mas-sandbox")
))]
impl DiskloomApp {
    fn direct_confirmation_page(&self, cx: &mut Context<Self>) -> AnyElement {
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

    fn direct_history_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        use super::cleanup_direct::{disposition, item_status, journal_status, trash_status};
        use diskloom_cleanup::filesystem::{RecoveryCoordination, RecoveryDisposition};
        let state = &self.cleanup_execution.direct;
        let available = self.direct_action_available();
        let mut history = v_flex().w_full().min_w(px(0.0)).gap(px(8.0))
            .p(px(12.0)).rounded(px(12.0)).border_1().border_color(border()).bg(surface())
            .child(TextRole::Section.element().child("持久清理收据与恢复"))
            .child(div().whitespace_normal().text_color(muted())
                .child("读取历史不会移动文件。恢复需要重新选择两个原始目录、复核实际位置，再独立确认单项恢复。"))
            .child(Button::new("load-direct-history")
                    .accessibility_id("load-direct-history").ghost().label("读取历史收据")
                .disabled(!available).semantic_click(available, cx.listener(|this, _, window, cx| this.load_cleanup_history(window, cx))));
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
        history.into_any_element()
    }
}
