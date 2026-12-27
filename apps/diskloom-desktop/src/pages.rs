//! Volsift 页面内容和扫描结果组件。

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{
    Disableable as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, div, px, relative,
};

use super::semantic_button::SemanticClick;

use super::finding_list::selectable_text;
use super::text_scale::TextScale;
use super::visual::TextRole;

fn activity_detail_line(id: &'static str, text: String) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Label)
        .accessibility_id(id)
        .aria_label(text.clone())
        .aria_value(text.clone())
        .whitespace_normal()
        .child(selectable_text(format!("{id}-text"), text))
}
pub(super) fn settings_section(title: &'static str) -> gpui_kit::Div {
    v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap(px(10.0))
        .p(px(16.0))
        .rounded(px(12.0))
        .border_1()
        .border_color(border())
        .bg(surface())
        .child(
            TextRole::Section
                .element()
                .pb(px(6.0))
                .border_b_1()
                .border_color(border())
                .child(title),
        )
}

/// Preserve the existing native accessibility label and value contract while
/// giving the visible field name and its current value separate text roles.
pub(super) fn settings_value_line(
    id: &'static str,
    title: &'static str,
    value: String,
    accessible: String,
    role: TextRole,
) -> impl IntoElement {
    v_flex()
        .id(id)
        .role(Role::Label)
        .accessibility_id(id)
        .aria_label(accessible.clone())
        .aria_value(accessible)
        .w_full()
        .min_w(px(0.0))
        .gap(px(3.0))
        .child(TextRole::Field.element().child(title))
        .child(
            role.element()
                .child(selectable_text(format!("{id}-text"), value)),
        )
}

use super::{
    DiskloomApp, border, brand_cyan, canvas, completeness_label, muted, success, surface,
    surface_raised, warning,
};

pub(super) const SIZE_LIMITATION: &str = "逻辑长度只表示已统计文件的长度，不等于实际磁盘占用或可释放空间。硬链接、稀疏文件和共享数据块会影响实际占用。";

impl DiskloomApp {
    pub(super) fn page_content(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        match self.active_page.as_str() {
            "scan" => self.scan_page(cx),
            "findings" => self.findings_page(cx),
            "cleanup" => self.cleanup_page(cx),
            "activity" => self.activity_page(cx),
            "settings" => self.settings_page(cx),
            _ => self.overview_page(!compact, cx),
        }
    }

    fn scan_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let phase = self.scan_phase();
        let task = self.scan_status_card(phase);
        let recent = self.scan_warning_summary(cx);
        let body = self.scan_body(task, recent, cx);
        self.panel(
            "扫描",
            "实际任务阶段、运行时间与只读统计。取消请求不等于任务已经退出。",
            body,
            Some(self.scan_controls(cx)),
        )
    }

    /// 将实时扫描计数和阶段说明组合为状态卡片。
    fn scan_status_card(&self, phase: super::ScanPhase) -> AnyElement {
        let color = if phase.is_problem() {
            warning()
        } else if self.scanning {
            brand_cyan()
        } else if phase == super::ScanPhase::Completed {
            success()
        } else {
            muted()
        };
        let metrics = self.scan_metrics();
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
                    .id("scan-phase")
                    .role(Role::Label)
                    .accessibility_id("scan-phase")
                    .aria_label(phase.label())
                    .aria_value(phase.label())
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
        task.into_any_element()
    }

    /// 展示扫描进度卡片中的三个真实计数。
    fn scan_metrics(&self) -> AnyElement {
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
                    .child(TextRole::Field.element().child(label))
                    .child(TextRole::Metric.element().child(value.to_string())),
            );
        }
        metrics.into_any_element()
    }

    /// 列出最近收到的路径警告，并保留活动页入口。
    fn scan_warning_summary(&self, cx: &mut Context<Self>) -> AnyElement {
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
                        TextRole::Section
                            .element()
                            .flex_1()
                            .child(format!("最近警告 · 共 {} 条", self.warnings)),
                    )
                    .child(
                        self.scan_reveal.button(
                            "view-scan-warnings",
                            Button::new("view-scan-warnings")
                                .accessibility_id("view-scan-warnings")
                                .h(super::visual::control_height(40.0))
                                .ghost()
                                .disabled(self.warning_log.is_empty())
                                .label("查看当前警告")
                                .semantic_click(
                                    !self.warning_log.is_empty(),
                                    cx.listener(|this, _, _, cx| {
                                        this.active_page = "activity".to_owned();
                                        this.set_activity_filter(super::ActivityFilter::Warning);
                                        cx.notify();
                                    }),
                                ),
                            true,
                            cx,
                        ),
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
        recent.into_any_element()
    }

    /// 组合扫描范围、状态、警告和结果入口，并保留沙箱授权区域。
    fn scan_body(
        &self,
        task: AnyElement,
        recent: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = v_flex().gap(px(12.0)).child(task).child(recent);
        if !self.scanning && (self.scan_terminal.is_some() || !self.findings.is_empty()) {
            body = body.child(
                self.scan_reveal.button(
                    "view-scan-results",
                    Button::new("view-scan-results")
                        .accessibility_id("view-scan-results")
                        .h(super::visual::control_height(40.0))
                        .ghost()
                        .label(if self.scan_failed {
                            "查看已收到的结果"
                        } else {
                            "查看发现项"
                        })
                        .semantic_click(
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.active_page = "findings".to_owned();
                                cx.notify();
                            }),
                        ),
                    true,
                    cx,
                ),
            );
        }
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        {
            body = body.child(self.authorization_panel(cx));
        }
        body.into_any_element()
    }

    fn activity_page(&self, cx: &mut Context<Self>) -> AnyElement {
        use super::{ActivityFilter, timing::wall_label};
        let mut actions = h_flex().flex_wrap().gap(px(8.0)).child(
            Button::new("clear-activity")
                .accessibility_id("clear-activity")
                .ghost()
                .label("清除会话活动")
                .disabled(self.activity.is_empty() || self.clear_activity_confirm.is_some())
                .semantic_click(
                    !self.activity.is_empty() && self.clear_activity_confirm.is_none(),
                    cx.listener(|this, _, _, cx| {
                        this.request_clear_activity();
                        cx.notify();
                    }),
                ),
        );
        if let Some(token) = self.clear_activity_confirm {
            actions = actions
                .child(
                    Button::new("confirm-clear-activity")
                        .accessibility_id("confirm-clear-activity")
                        .primary()
                        .label("确认清除全部会话活动")
                        .semantic_click(
                            true,
                            cx.listener(move |this, _, _, cx| {
                                this.confirm_clear_activity(token);
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("cancel-clear-activity")
                        .accessibility_id("cancel-clear-activity")
                        .ghost()
                        .label("取消清除")
                        .semantic_click(
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.clear_activity_confirm = None;
                                cx.notify();
                            }),
                        ),
                );
        }
        let controls = v_flex()
            .flex_shrink_0()
            .gap(px(8.0))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(6.0))
                    .children(ActivityFilter::ALL.map(|filter| {
                        let id = format!("activity-filter-{}", filter.id());
                        Button::new(id.clone())
                            .accessibility_id(id)
                            .ghost()
                            .selected(filter == self.activity_filter)
                            .label(filter.label())
                            .semantic_click(
                                true,
                                cx.listener(move |this, _, _, cx| {
                                    this.set_activity_filter(filter);
                                    cx.notify();
                                }),
                            )
                    })),
            )
            .child(actions)
            .children(self.clear_activity_confirm.is_some().then(|| {
                div()
                    .id("activity-clear-warning")
                    .role(Role::Label)
                    .accessibility_id("activity-clear-warning")
                    .aria_label("仅清除全部会话活动，不删除持久清理收据、当前扫描警告或文件。")
                    .whitespace_normal()
                    .text_color(warning())
                    .child("仅清除全部会话活动，不删除持久清理收据、当前扫描警告或文件。")
            }));
        let visible = self
            .activity
            .iter()
            .filter(|entry| self.activity_filter.matches(entry))
            .count();
        let summary = format!(
            "当前筛选 {visible} 条 · 会话活动共 {} 条",
            self.activity.len()
        );
        let mut body = v_flex().w_full().min_w(px(0.0)).gap(px(10.0))
            .child(div().id("activity-count").role(Role::Label).accessibility_id("activity-count")
                .aria_label(summary.clone()).aria_value(summary.clone()).whitespace_normal().child(summary))
            .child(div().text_color(muted()).whitespace_normal()
                .child("保留最近 24 条会话活动。收据仍由清理页独立保存；历史不是当前权限，也不证明磁盘空间已释放。"));
        if let Some(entry) = self
            .activity
            .iter()
            .find(|e| Some(e.id) == self.activity_detail && self.activity_filter.matches(e))
        {
            let mut detail = v_flex()
                .w_full()
                .min_w(px(0.0))
                .gap(px(8.0))
                .p(px(12.0))
                .bg(surface_raised())
                .rounded(px(8.0))
                .child(
                    div()
                        .id("activity-detail-title")
                        .role(Role::Label)
                        .accessibility_id("activity-detail-title")
                        .aria_label(entry.title())
                        .text_lg()
                        .child(entry.title()),
                )
                .child(div().text_color(muted()).child(wall_label(entry.at)))
                .child(activity_detail_line(
                    "activity-detail-message",
                    entry.message.clone(),
                ));
            if let Some(task) = entry.task {
                detail = detail.child(activity_detail_line(
                    "activity-detail-task",
                    format!("任务编号：{task}"),
                ));
            }
            if let Some(operation) = entry.operation {
                detail = detail
                    .child(activity_detail_line(
                        "activity-detail-operation",
                        format!("清理操作编号：{operation}"),
                    ))
                    .child(
                        Button::new("activity-open-cleanup-history")
                            .accessibility_id("activity-open-cleanup-history")
                            .ghost()
                            .label("转到清理历史（仅导航）")
                            .semantic_click(
                                true,
                                cx.listener(|this, _, _, cx| {
                                    this.active_page = "cleanup".to_owned();
                                    this.clear_activity_confirm = None;
                                    cx.notify();
                                }),
                            ),
                    );
            }
            body = body.child(
                detail.child(
                    Button::new("activity-close-detail")
                        .accessibility_id("activity-close-detail")
                        .ghost()
                        .label("关闭详情")
                        .semantic_click(
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.activity_detail = None;
                                cx.notify();
                            }),
                        ),
                ),
            );
        }
        if visible == 0 {
            body = body.child(
                div()
                    .id("activity-empty")
                    .role(Role::Label)
                    .accessibility_id("activity-empty")
                    .aria_label("当前筛选无活动记录")
                    .text_color(muted())
                    .child("当前筛选无活动记录"),
            );
        } else {
            body = body.children(
                self.activity
                    .iter()
                    .rev()
                    .filter(|entry| self.activity_filter.matches(entry))
                    .map(|entry| {
                        let id = entry.id;
                        let label = format!("{} · {}", entry.title(), wall_label(entry.at));
                        v_flex()
                            .w_full()
                            .min_w(px(0.0))
                            .gap(px(6.0))
                            .p(px(10.0))
                            .rounded(px(8.0))
                            .bg(surface_raised())
                            .child(div().whitespace_normal().child(label))
                            .child(
                                Button::new(format!("activity-detail-{id}"))
                                    .accessibility_id(format!("activity-detail-{id}"))
                                    .ghost()
                                    .label(format!("查看详情 · {}", entry.title()))
                                    .semantic_click(
                                        true,
                                        cx.listener(move |this, _, _, cx| {
                                            this.show_activity_detail(id);
                                            cx.notify();
                                        }),
                                    ),
                            )
                    }),
            );
        }
        if matches!(
            self.activity_filter,
            ActivityFilter::All | ActivityFilter::Warning
        ) {
            body = body.child(
                TextRole::Section
                    .element()
                    .mt(px(12.0))
                    .child(format!("当前扫描警告 · {} 条", self.warnings)),
            );
            if self.warning_log.is_empty() {
                body = body.child(div().text_color(muted()).child("暂无路径警告"));
            } else {
                body = body
                    .child(
                        div()
                            .text_color(muted())
                            .child("保留最近 24 条当前报告警告；不随活动清除。"),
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
        }
        self.panel("活动", "按类型筛选本次会话事件，查看任务状态、失败原因和持久清理收据编号。记录仅保留在本机内存。", body, Some(controls.into_any_element()))
    }

    fn settings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        let editable = self.settings_editable();
        let can_default = editable && self.settings.saved.is_some() && self.root_path.is_some();
        let can_clear_default =
            editable && self.settings.saved.is_some() && self.settings.default_scope.is_some();
        let can_save = editable && self.settings_dirty();
        let can_reload = editable && !cfg!(feature = "ui-acceptance");
        let status = format!(
            "{}{}",
            self.settings.notice,
            if self.settings_dirty() {
                " · 有待保存的设置"
            } else {
                ""
            }
        );
        let default = self
            .settings
            .default_scope
            .as_ref()
            .map(|scope| scope.label())
            .unwrap_or_else(|| "未设置默认目录".into());
        let body = v_flex()
            .gap(px(16.0))
            .child(self.appearance_settings(cx))
            .child(
                settings_section("扫描范围")
                    .child(TextRole::Field.element().child("当前扫描目录"))
                    .child(selectable_text(
                        "settings-root".to_owned(),
                        self.root_label(),
                    ))
                    .child(
                        self.settings_reveal.button("settings-choose-directory", Button::new("settings-choose-directory")
                            .accessibility_id("settings-choose-directory")
                            .secondary()
                            .disabled(!self.can_choose_directory())
                            .label(if cfg!(feature = "mas-sandbox") {
                                "添加授权目录"
                            } else {
                                "选择扫描目录"
                            })
                            .semantic_click(self.can_choose_directory(), cx.listener(|this, _, _, cx| this.choose_directory(cx))), true, cx),
                    )
                    .child(settings_value_line(
                        "settings-default-scope",
                        "默认扫描范围",
                        default.clone(),
                        format!("默认范围：{default}"),
                        TextRole::Value,
                    ))
                    .child(h_flex().flex_wrap().gap(px(8.0))
                        .child(self.settings_reveal.button("settings-set-default", Button::new("settings-set-default").accessibility_id("settings-set-default")
                            .secondary().label("将当前目录设为默认范围").disabled(!can_default)
                            .semantic_click(can_default, cx.listener(|this, _, _, cx| { this.choose_default_scope(); cx.notify(); })), true, cx))
                        .child(self.settings_reveal.button("settings-clear-default", Button::new("settings-clear-default").accessibility_id("settings-clear-default")
                            .secondary().label("取消默认范围").disabled(!can_clear_default)
                            .semantic_click(can_clear_default, cx.listener(|this, _, _, cx| { this.clear_default_scope(); cx.notify(); })), true, cx)))
                    .child(settings_value_line(
                        "settings-hidden-policy",
                        "隐藏目录策略",
                        super::settings::hidden_label(self.include_hidden).to_owned(),
                        super::settings::hidden_label(self.include_hidden).to_owned(),
                        TextRole::Value,
                    ))
                    .child(h_flex().flex_wrap().gap(px(8.0))
                        .children([true, false].map(|include| {
                            let id = if include { "settings-include-hidden" } else { "settings-exclude-hidden" };
                            let selected = self.include_hidden == include;
                            let button = Button::new(id).accessibility_id(id);
                            let button = if selected { button.primary() } else { button.secondary() };
                            self.settings_reveal.button(id, button.selected(selected)
                                .disabled(!editable).label(super::settings::hidden_label(include))
                                .semantic_click(editable, cx.listener(move |this, _, _, cx| { this.set_hidden_policy(include); cx.notify(); })), true, cx)
                        })))
                    .child(TextRole::Description.element().child("排除隐藏子目录（点号开头及 macOS/Windows 系统隐藏标记）；显式根目录始终读取，隐藏文件仍统计。实际跳过目录时报告不完整，不能用于清理。")),
            )
            .child(self.scan_limits(cx))
            .child(
                settings_section("本地数据")
                    .child(
                        TextRole::Description
                            .element()
                            .child("扫描内容不会上传。活动与预览选择保存在当前应用会话中。"),
                    )
                    .child(
                        div()
                            .text_color(success())
                            .child("设置与持久清理收据独立保存；清除会话活动不删除收据。"),
                    )
                    .child(self.settings_reveal.button("settings-open-activity", Button::new("settings-open-activity").accessibility_id("settings-open-activity")
                        .secondary().label("查看或清除会话活动")
                        .semantic_click(true, cx.listener(|this, _, _, cx| {
                            this.active_page = "activity".to_owned();
                            this.set_activity_filter(super::ActivityFilter::All);
                            cx.notify();
                        })), true, cx)),
            );
        let controls = v_flex().flex_shrink_0().gap(px(6.0))
            .child(activity_detail_line("settings-status", status))
            .child(h_flex().flex_wrap().gap(px(8.0))
                .child(self.settings_reveal.button("settings-save", Button::new("settings-save").accessibility_id("settings-save").primary().label("保存设置").disabled(!can_save)
                    .semantic_click(can_save, cx.listener(|this, _, _, cx| this.save_settings(cx))), self.settings.text_scale.is_enlarged(), cx))
                .child(self.settings_reveal.button("settings-reload", Button::new("settings-reload").accessibility_id("settings-reload").secondary().label("重新读取已保存设置").disabled(!can_reload)
                    .semantic_click(can_reload, cx.listener(|this, _, _, cx| this.load_settings(cx))), self.settings.text_scale.is_enlarged(), cx)))
            .child(TextRole::Description.element().child("文字大小即时应用；扫描参数用于下一次手动扫描。显式保存后重启保留。重新读取会放弃未保存的设置。默认范围不自动启动扫描。"));
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        let body = body.child(self.authorization_panel(cx));
        #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
        let body = if super::macos_background::enabled() {
            body.child(self.background_settings(cx))
        } else {
            body
        };
        self.panel(
            "设置",
            "调整文字大小与下一次扫描参数并显式保存。任务运行、目录选择或保存期间不能修改。",
            body,
            Some(controls.into_any_element()),
        )
    }

    fn appearance_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let editable = self.settings_editable();
        let selected = self.settings.text_scale;
        settings_section("外观与可访问性")
            .child(settings_value_line(
                "settings-text-scale",
                "文字大小",
                format!("{}%", selected.percent()),
                format!("文字大小 {}%", selected.percent()),
                TextRole::Metric,
            ))
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_wrap()
                    .gap(px(8.0))
                    .children(TextScale::ALL.map(|scale| {
                        let id = format!("settings-text-scale-{}", scale.percent());
                        let button = Button::new(id.clone())
                            .accessibility_id(id)
                            .accessibility_label(format!("文字大小 {}%", scale.percent()));
                        let button = if selected == scale {
                            button.primary()
                        } else {
                            button.secondary()
                        };
                        self.settings_reveal.button(
                            &format!("settings-text-scale-{}", scale.percent()),
                            button
                                .selected(selected == scale)
                                .disabled(!editable)
                                .label(format!("{}%", scale.percent()))
                                .semantic_click(
                                    editable,
                                    cx.listener(move |this, _, _, cx| {
                                        this.set_text_scale(scale, cx)
                                    }),
                                ),
                            true,
                            cx,
                        )
                    })),
            )
            .child(
                TextRole::Description.element().child(
                    "文字大小不改变显示器分辨率、扫描范围或清理权限。选择 100% 恢复默认字号。",
                ),
            )
            .into_any_element()
    }

    fn scan_limits(&self, cx: &mut Context<Self>) -> AnyElement {
        let depth_down = self.settings_editable() && self.scan_depth > 1;
        let depth_up = self.settings_editable() && self.scan_depth < 64;
        let entries_down = self.settings_editable() && self.scan_entry_limit > 10_000;
        let entries_up = self.settings_editable() && self.scan_entry_limit < 1_000_000;
        settings_section("扫描限制")
            .child(settings_value_line(
                "settings-depth",
                "最大扫描深度",
                self.scan_depth.to_string(),
                format!("最大深度 {}", self.scan_depth),
                TextRole::Metric,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        self.settings_reveal.button(
                            "depth-down",
                            Button::new("depth-down")
                                .accessibility_id("depth-down")
                                .secondary()
                                .disabled(!depth_down)
                                .label("减少深度")
                                .semantic_click(
                                    depth_down,
                                    cx.listener(|this, _, _, cx| this.adjust_scan_depth(-1, cx)),
                                ),
                            true,
                            cx,
                        ),
                    )
                    .child(
                        self.settings_reveal.button(
                            "depth-up",
                            Button::new("depth-up")
                                .accessibility_id("depth-up")
                                .secondary()
                                .disabled(!depth_up)
                                .label("增加深度")
                                .semantic_click(
                                    depth_up,
                                    cx.listener(|this, _, _, cx| this.adjust_scan_depth(1, cx)),
                                ),
                            true,
                            cx,
                        ),
                    ),
            )
            .child(settings_value_line(
                "settings-entries",
                "最大目录项数",
                self.scan_entry_limit.to_string(),
                format!("最大目录项数 {}", self.scan_entry_limit),
                TextRole::Metric,
            ))
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        self.settings_reveal.button(
                            "entries-down",
                            Button::new("entries-down")
                                .accessibility_id("entries-down")
                                .secondary()
                                .disabled(!entries_down)
                                .label("减少 10,000")
                                .semantic_click(
                                    entries_down,
                                    cx.listener(|this, _, _, cx| {
                                        this.adjust_entry_limit(-10_000, cx)
                                    }),
                                ),
                            true,
                            cx,
                        ),
                    )
                    .child(
                        self.settings_reveal.button(
                            "entries-up",
                            Button::new("entries-up")
                                .accessibility_id("entries-up")
                                .secondary()
                                .disabled(!entries_up)
                                .label("增加 10,000")
                                .semantic_click(
                                    entries_up,
                                    cx.listener(|this, _, _, cx| {
                                        this.adjust_entry_limit(10_000, cx)
                                    }),
                                ),
                            true,
                            cx,
                        ),
                    ),
            )
            .into_any_element()
    }

    /// 固定显示扫描范围和目录操作，并在同一位置提供一个任务操作。
    fn scan_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .flex_shrink_0()
            .gap(px(8.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(border())
            .bg(surface())
            .child(
                v_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .gap(px(4.0))
                    .child(
                        div()
                            .id("scan-scope-label")
                            .role(Role::Label)
                            .accessibility_id("scan-scope-label")
                            .aria_label("当前扫描范围")
                            .text_color(muted())
                            .child("当前扫描范围"),
                    )
                    .child(selectable_text("scan-root".to_owned(), self.root_label())),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        self.scan_reveal.button(
                            "choose-directory",
                            Button::new("choose-directory")
                                .accessibility_id("choose-directory")
                                .ghost()
                                .h(super::visual::control_height(44.0))
                                .disabled(!self.can_choose_directory())
                                .label(if self.choosing_directory {
                                    "等待目录选择…"
                                } else if cfg!(feature = "mas-sandbox") {
                                    "添加授权目录"
                                } else {
                                    "选择扫描目录"
                                })
                                .semantic_click(
                                    self.can_choose_directory(),
                                    cx.listener(|this, _, _, cx| this.choose_directory(cx)),
                                ),
                            self.settings.text_scale.is_enlarged(),
                            cx,
                        ),
                    )
                    .child(self.scan_reveal.button(
                        if self.scanning {
                            "cancel-scan"
                        } else {
                            "start-scan"
                        },
                        self.scan_action(cx).min_w(px(176.0)),
                        self.settings.text_scale.is_enlarged(),
                        cx,
                    )),
            )
            .into_any_element()
    }

    /// 概览和扫描页使用同一任务状态，在固定位置提供开始、取消或等待退出。
    pub(super) fn scan_action(&self, cx: &mut Context<Self>) -> Button {
        let (start_id, cancel_id) = if self.active_page == "scan" {
            ("start-scan", "cancel-scan")
        } else {
            ("overview-start-scan", "overview-cancel-scan")
        };
        if self.scanning {
            Button::new(cancel_id)
                .accessibility_id(cancel_id)
                .secondary()
                .h(super::visual::control_height(44.0))
                .disabled(!self.can_request_cancel())
                .label(self.scan_cancel_label())
                .semantic_click(
                    self.can_request_cancel(),
                    cx.listener(|this, _, _, cx| this.cancel_scan(cx)),
                )
        } else {
            Button::new(start_id)
                .accessibility_id(start_id)
                .primary()
                .h(super::visual::control_height(44.0))
                .icon(IconName::Play)
                .disabled(!self.can_start_scan())
                .label(self.scan_start_label())
                .semantic_click(
                    self.can_start_scan(),
                    cx.listener(|this, _, window, cx| this.start_scan(window, cx)),
                )
        }
    }

    /// Single real bounded viewport, shared by wheel input and focus reveal.
    fn settings_scroll_viewport(&self, content: impl IntoElement) -> AnyElement {
        v_flex()
            .id("settings-scroll-viewport")
            .role(Role::Group)
            .accessibility_id("settings-scroll-viewport")
            .aria_label("设置滚动区域")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .min_w(px(0.0))
            .pr(px(8.0))
            .pb(px(16.0))
            .overflow_y_scroll()
            .track_scroll(&self.settings_reveal.scroll)
            .child(content)
            .vertical_scrollbar(&self.settings_reveal.scroll)
            .into_any_element()
    }

    /// AX geometry must describe the bounded scroll area, never the content.
    /// GPUI Kit 0.11.0 Scrollable moves interactivity to the inner content.
    fn scan_scroll_viewport(&self, content: impl IntoElement) -> AnyElement {
        v_flex()
            .id("scan-scroll-viewport")
            .role(Role::Group)
            .accessibility_id("scan-scroll-viewport")
            .aria_label("扫描滚动区域")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .min_w(px(0.0))
            .gap(px(10.0))
            .pr(px(if self.settings.text_scale.is_enlarged() {
                8.0
            } else {
                10.0
            }))
            .pb(px(16.0))
            .overflow_y_scroll()
            .track_scroll(&self.scan_reveal.scroll)
            .child(content)
            .vertical_scrollbar(&self.scan_reveal.scroll)
            .into_any_element()
    }

    /// 页面标题和操作保持可见，其余内容使用独立的纵向滚动区域。
    pub(super) fn panel(
        &self,
        title: &'static str,
        description: &'static str,
        body: impl IntoElement,
        controls: Option<AnyElement>,
    ) -> AnyElement {
        // Enlarged fixed headers can otherwise consume the whole window.
        // Keep the findings list as its own direct-row scroll container;
        // other pages scroll the title, controls and body together.
        if self.settings.text_scale.is_enlarged() {
            let header = v_flex()
                .w_full()
                .min_w(px(0.0))
                .gap(px(10.0))
                .child(TextRole::Page.element().flex_shrink_0().child(title))
                .child(
                    TextRole::Description
                        .element()
                        .flex_shrink_0()
                        .child(description),
                )
                .children(controls);
            let page = v_flex()
                .flex_1()
                .h_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .overflow_hidden()
                .gap(px(10.0))
                .px(px(28.0))
                .py(px(16.0))
                .bg(canvas());
            if self.active_page == "findings" {
                return page
                    .child(
                        v_flex()
                            .id("findings-header")
                            .role(Role::Group)
                            .accessibility_id("findings-header")
                            .aria_label("发现项筛选滚动区域")
                            .max_h(relative(0.40))
                            .min_h(px(0.0))
                            .flex_shrink_0()
                            .pr(px(8.0))
                            .overflow_y_scroll()
                            .track_scroll(&self.findings_header_reveal.scroll)
                            .vertical_scrollbar(&self.findings_header_reveal.scroll)
                            .child(header),
                    )
                    .child(body)
                    .into_any_element();
            }
            if self.active_page == "settings" {
                let content = v_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_shrink_0()
                    .gap(px(10.0))
                    .child(header)
                    .child(body);
                return page
                    .child(self.settings_scroll_viewport(content))
                    .into_any_element();
            }
            if self.active_page == "scan" {
                return page
                    .child(
                        self.scan_scroll_viewport(
                            v_flex()
                                .w_full()
                                .min_w(px(0.0))
                                .flex_shrink_0()
                                .gap(px(10.0))
                                .child(header.flex_shrink_0())
                                .child(
                                    v_flex().w_full().min_w(px(0.0)).flex_shrink_0().child(body),
                                ),
                        ),
                    )
                    .into_any_element();
            }
            return page
                .child(
                    v_flex()
                        .flex_1()
                        .min_h(px(0.0))
                        .w_full()
                        .min_w(px(0.0))
                        .gap(px(10.0))
                        .pr(px(8.0))
                        .pb(px(16.0))
                        .child(header.flex_shrink_0())
                        .child(v_flex().w_full().min_w(px(0.0)).flex_shrink_0().child(body))
                        .overflow_y_scrollbar()
                        .id(if self.active_page == "cleanup" {
                            format!(
                                "scaled-page-scroll-cleanup-{:?}-{}-{}-{}",
                                self.cleanup_review.revision,
                                self.cleanup_page_number(),
                                self.cleanup_review.selected_only,
                                self.cleanup_review.confirmed
                            )
                        } else {
                            format!("scaled-page-scroll-{}", self.active_page)
                        }),
                )
                .into_any_element();
        }
        // Findings owns one tracked scroll container with direct report
        // rows. Do not add a second scrolling parent around those rows.
        let scroll = if self.active_page == "findings" {
            body.into_any_element()
        } else if self.active_page == "settings" {
            self.settings_scroll_viewport(
                v_flex().w_full().min_w(px(0.0)).flex_shrink_0().child(body),
            )
        } else if self.active_page == "scan" {
            self.scan_scroll_viewport(v_flex().w_full().min_w(px(0.0)).flex_shrink_0().child(body))
        } else {
            v_flex()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
                .min_w(px(0.0))
                .pr(px(10.0))
                .pb(px(16.0))
                .child(body)
                .overflow_y_scrollbar()
                .id(if self.active_page == "cleanup" {
                    format!(
                        "page-scroll-cleanup-{:?}-{}-{}-{}",
                        self.cleanup_review.revision,
                        self.cleanup_page_number(),
                        self.cleanup_review.selected_only,
                        self.cleanup_review.confirmed
                    )
                } else {
                    format!("page-scroll-{}", self.active_page)
                })
                .into_any_element()
        };
        if self.active_page == "findings" {
            return v_flex()
                .flex_1()
                .h_full()
                .min_w(px(0.0))
                .min_h(px(0.0))
                .overflow_hidden()
                .gap(px(10.0))
                .px(px(28.0))
                .py(px(16.0))
                .bg(canvas())
                .child(
                    v_flex()
                        .id("findings-header")
                        .role(Role::Group)
                        .accessibility_id("findings-header")
                        .aria_label("发现项筛选标题区")
                        .flex_shrink_0()
                        .w_full()
                        .min_w(px(0.0))
                        .gap(px(10.0))
                        .child(TextRole::Page.element().child(title))
                        .child(TextRole::Description.element().child(description))
                        .children(controls),
                )
                .child(scroll)
                .into_any_element();
        }
        v_flex()
            .flex_1()
            .h_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .gap(px(10.0))
            .px(px(28.0))
            .py(px(16.0))
            .bg(canvas())
            .child(TextRole::Page.element().flex_shrink_0().child(title))
            .child(
                TextRole::Description
                    .element()
                    .flex_shrink_0()
                    .child(description),
            )
            .children(controls)
            .child(scroll)
            .into_any_element()
    }
}
