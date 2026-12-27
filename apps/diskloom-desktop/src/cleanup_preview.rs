//! 清理预览中的候选选择和独立复核入口。

use diskloom_core::cleanup::{CleanupAssessment, CleanupDestination};
use gpui_kit::component::{
    Disableable as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Div, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, div, px,
};

use super::cleanup_page::{destination_label, issue_label};
use super::finding_list::{copy_path_button, finding_card};
use super::overview::format_logical_bytes;
use super::pages::SIZE_LIMITATION;
use super::semantic_button::SemanticClick;
use super::visual::TextRole;
use super::{DiskloomApp, border, muted, success, surface, surface_raised, warning};

impl DiskloomApp {
    pub(super) fn cleanup_page(&self, cx: &mut Context<Self>) -> AnyElement {
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        ))]
        if self.cleanup_execution.direct.confirmation.is_some() {
            return self.direct_confirmation_page(cx);
        }
        if self.summary_report() {
            let body =
                v_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .gap(px(12.0))
                    .child(
                        TextRole::Section
                            .element()
                            .text_color(warning())
                            .child("目录汇总仅供浏览"),
                    )
                    .child(div().whitespace_normal().text_color(muted()).child(
                        "清理前须重新完整扫描，选择项目后再独立复核。重新扫描会清除旧选择。",
                    ));
            #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
            let body = if self.scanning {
                body.child(
                    self.cleanup_preview_button(
                        "cleanup-cancel-scan",
                        Button::new("cleanup-cancel-scan")
                            .accessibility_id("cleanup-cancel-scan")
                            .secondary()
                            .label(self.scan_cancel_label())
                            .disabled(!self.can_request_cancel())
                            .semantic_click(
                                self.can_request_cancel(),
                                cx.listener(|this, _, _, cx| this.cancel_scan(cx)),
                            ),
                        true,
                        cx,
                    ),
                )
            } else {
                body
            };
            #[cfg(not(all(feature = "mas-sandbox", target_os = "macos")))]
            let body = body.children(self.artifact_scope_button(cx).map(|button| {
                self.cleanup_preview_button("artifact-measure-scope", button, true, cx)
            }));
            #[cfg(all(
                any(target_os = "linux", target_os = "macos"),
                not(feature = "mas-sandbox")
            ))]
            let body = body.child(self.direct_history_panel(cx));
            let mut controls = v_flex()
                .flex_shrink_0()
                .gap(px(8.0))
                .children(self.cleanup_execution_status());
            if self.cleanup_execution.running {
                let button = self.cancel_cleanup_execution_button(cx);
                controls = controls.child(self.cleanup_preview_button(
                    "cancel-cleanup-execution",
                    button,
                    false,
                    cx,
                ));
            }
            return self.cleanup_preview_panel(body, controls);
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
        let destination = self.cleanup_review.destination;
        let mut body = v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(14.0))
            .child(self.cleanup_preview_summary(&assessment, status, can_review))
            .child(self.cleanup_preview_filters(destination, assessment.selected_count, cx));
        body = self.cleanup_preview_rows_and_history(body, cx);
        let controls = self.cleanup_preview_controls(destination, can_review, confirmed, cx);
        if self.cleanup_preview_active() {
            self.cleanup_preview_panel(body, controls)
        } else {
            self.panel(
                "清理预览",
                "选择候选目录并复核后，执行按钮会再次检查实时身份。成功移动的条目会保存收据，并要求重新扫描。",
                body,
                Some(controls.into_any_element()),
            )
        }
    }

    fn cleanup_preview_summary(
        &self,
        assessment: &CleanupAssessment,
        status: &'static str,
        can_review: bool,
    ) -> Div {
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
        summary.children(self.cleanup_execution_status())
    }

    fn cleanup_execution_status(&self) -> Option<AnyElement> {
        self.cleanup_execution
            .status_label()
            .map(|execution_status| {
                div()
                    .id("cleanup-execution-status")
                    .role(Role::Label)
                    .accessibility_id("cleanup-execution-status")
                    .aria_label(execution_status.clone())
                    .aria_value(execution_status.clone())
                    .text_color(warning())
                    .whitespace_normal()
                    .child(execution_status)
                    .into_any_element()
            })
    }

    fn cleanup_preview_filters(
        &self,
        destination: CleanupDestination,
        selected_count: usize,
        cx: &mut Context<Self>,
    ) -> Div {
        let target_controls = h_flex().flex_wrap().gap(px(8.0)).children(
            [
                CleanupDestination::SystemTrash,
                CleanupDestination::Quarantine,
            ]
            .into_iter()
            .enumerate()
            .map(|(index, target)| {
                let id = format!("cleanup-destination-{index}");
                let button = Button::new(id.clone())
                    .accessibility_id(id.clone())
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
                    );
                self.cleanup_preview_button(&id, button, true, cx)
            }),
        );
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(14.0))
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
                        self.cleanup_preview_button(
                            "cleanup-show-all",
                            Button::new("cleanup-show-all")
                                .accessibility_id("cleanup-show-all")
                            .ghost()
                            .selected(!self.cleanup_review.selected_only)
                            .label(format!("全部候选 {} 项", self.findings.len()))
                            .semantic_click(true, cx.listener(|this, _, _, cx| {
                                this.set_cleanup_selected_only(false);
                                cx.notify();
                            })),
                            true,
                            cx,
                        ),
                    )
                    .child(
                        self.cleanup_preview_button(
                            "cleanup-show-selected",
                            Button::new("cleanup-show-selected")
                                .accessibility_id("cleanup-show-selected")
                            .ghost()
                            .selected(self.cleanup_review.selected_only)
                            .label(format!("仅已选 {} 项", selected_count))
                            .semantic_click(true, cx.listener(|this, _, _, cx| {
                                this.set_cleanup_selected_only(true);
                                cx.notify();
                            })),
                            true,
                            cx,
                        ),
                    ),
            )
    }

    fn cleanup_preview_rows_and_history(&self, mut body: Div, cx: &mut Context<Self>) -> Div {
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
                let item_id = format!("cleanup-item-{index}");
                let copy_id = format!("cleanup-copy-{index}");
                Some(
                    finding_card(finding, "cleanup", index, selected).child(
                        h_flex()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                self.cleanup_preview_button(
                                    &item_id,
                                    Button::new(item_id.clone())
                                        .accessibility_id(item_id.clone())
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
                                    true,
                                    cx,
                                ),
                            )
                            .child(self.cleanup_preview_button(
                                &copy_id,
                                copy_path_button(copy_id.clone(), finding),
                                true,
                                cx,
                            )),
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
        body
    }

    fn cleanup_preview_controls(
        &self,
        destination: CleanupDestination,
        can_review: bool,
        confirmed: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let execution_control = if self.cleanup_execution.running {
            self.cancel_cleanup_execution_button(cx)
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
        v_flex()
            .flex_shrink_0()
            .gap(px(8.0))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        self.cleanup_preview_button(
                            "begin-cleanup-review",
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
                            self.settings.text_scale.is_enlarged(),
                            cx,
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
                        self.cleanup_preview_button(
                            "clear-cleanup-selection",
                            Button::new("clear-cleanup-selection")
                                .accessibility_id("clear-cleanup-selection")
                                .ghost()
                                .disabled(
                                    self.cleanup_execution.running
                                        || self.cleanup_selected.is_empty(),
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
                            self.settings.text_scale.is_enlarged(),
                            cx,
                        ),
                    )
                    .child(execution_control),
            )
            .child(self.cleanup_pagination(cx))
    }

    fn cancel_cleanup_execution_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("cancel-cleanup-execution")
            .accessibility_id("cancel-cleanup-execution")
            .ghost()
            .label(if self.summary_report() {
                "取消当前收据或恢复任务"
            } else {
                "取消清理"
            })
            .semantic_click(
                self.cleanup_execution.running,
                cx.listener(|this, _, _, cx| {
                    this.cancel_cleanup_execution();
                    cx.notify();
                }),
            )
    }
}
