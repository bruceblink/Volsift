//! Overview directory browser. UI callbacks must revalidate the current report.
use gpui_kit::{StatefulInteractiveElement, component::WindowExt as _};
use std::{path::Path, sync::Arc};

use diskloom_core::usage::{DiskUsageTree, UsageKind, UsageNodeId};
use gpui_kit::{
    AnyElement, App, ClipboardItem, Context, InteractiveElement, IntoElement, KeyBinding,
    KeyDownEvent, ParentElement, Role, Styled, Window,
    component::{
        Disableable as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        scroll::ScrollableElement,
        v_flex,
    },
    div, px,
};

use super::semantic_button::SemanticClick;

// Use an explicit GPUI action for Return in this browser context. Action
// resolution precedes raw key dispatch (including component key bindings).
// The handler must still validate the exact browser focus and report.
gpui_kit::actions!(volsift_usage, [OpenSelection]);

/// Register the directory browser's context-specific Return binding.
pub fn bind_usage_keyboard(cx: &mut App) {
    cx.bind_keys([KeyBinding::new(
        "enter",
        OpenSelection,
        Some("VolsiftUsageBrowser"),
    )]);
}

use super::{
    DiskloomApp,
    finding_list::selectable_text,
    overview::format_logical_bytes,
    path_text::PathText,
    sunburst_chart::{completeness_reason, usage_chart},
    usage_browser::{HoverSource, Target, ViewToken},
    visual::{TextRole, border, brand_cyan, muted, surface, surface_raised, warning},
};

pub(super) fn node_name(tree: &DiskUsageTree, id: UsageNodeId) -> String {
    if id == tree.root_id() {
        PathText::new(
            tree.root()
                .file_name()
                .map(Path::new)
                .unwrap_or(tree.root()),
        )
        .text
    } else {
        tree.node(id).map_or_else(
            || "不可用".to_owned(),
            |n| PathText::new(Path::new(n.name())).text,
        )
    }
}

fn target_name(tree: &DiskUsageTree, target: Target) -> String {
    match target {
        Target::Node(id) => node_name(tree, id),
        Target::Other(_) => "其他小项".to_owned(),
    }
}

struct TargetInfo {
    name: String,
    kind: &'static str,
    bytes: u128,
    partial: bool,
    artifact_pending: bool,
    detail: String,
    path: Option<PathText>,
    candidate: Option<usize>,
}
impl TargetInfo {
    fn size(&self) -> String {
        if self.artifact_pending {
            "待统计".to_owned()
        } else if self.partial && self.bytes == 0 {
            "未知".to_owned()
        } else {
            format_logical_bytes(self.bytes)
        }
    }
}

#[path = "usage_browser_actions.rs"]
mod actions;
#[path = "usage_browser_rows.rs"]
mod rows;

impl DiskloomApp {
    fn target_info(&self, tree: &DiskUsageTree, target: Target) -> Option<TargetInfo> {
        match target {
            Target::Node(id) => {
                let n = tree.node(id)?;
                let partial = !n.completeness().is_complete();
                let artifact_pending = n.is_artifact_summary()
                    && n.completeness()
                        .contains(diskloom_core::usage::TreeReason::ArtifactPending);
                Some(TargetInfo {
                    name: node_name(tree, id),
                    kind: match n.kind() {
                        UsageKind::Directory => "目录",
                        UsageKind::File => "文件",
                        UsageKind::Unknown => "未识别类型",
                    },
                    bytes: n.measured_bytes(),
                    partial,
                    artifact_pending,
                    detail: if n.is_artifact_summary() {
                        if artifact_pending {
                            "开发产物目录汇总 · 尚未统计内部".to_owned()
                        } else if partial {
                            format!(
                                "开发产物目录汇总 · 不保留内部明细 · {}",
                                n.completeness()
                                    .reasons()
                                    .map(completeness_reason)
                                    .collect::<Vec<_>>()
                                    .join("、")
                            )
                        } else {
                            "开发产物目录汇总 · 不保留内部明细".to_owned()
                        }
                    } else if partial {
                        format!(
                            "仅已统计数据 · {}",
                            n.completeness()
                                .reasons()
                                .map(completeness_reason)
                                .collect::<Vec<_>>()
                                .join("、")
                        )
                    } else {
                        "范围内统计完整".to_owned()
                    },
                    path: tree.path(id).map(|p| PathText::new(&p)),
                    candidate: self
                        .usage_browser
                        .candidate_index(tree, &self.findings, target),
                })
            }
            Target::Other(parent) => {
                let (bytes, partial, count) = self.usage_browser.group_stats(parent)?;
                Some(TargetInfo {
                    name: "其他小项".into(),
                    kind: "聚合项",
                    bytes,
                    partial,
                    artifact_pending: false,
                    detail: format!(
                        "{count} 个真实成员；{}；聚合项不是文件路径或清理目标。",
                        if partial {
                            "仅已统计数据"
                        } else {
                            "成员范围内统计完整"
                        }
                    ),
                    path: None,
                    candidate: None,
                })
            }
        }
    }

    fn target_share(&self, tree: &DiskUsageTree, bytes: u128, partial: bool) -> String {
        let total = self
            .usage_browser
            .focus()
            .and_then(|id| tree.node(id))
            .map_or(0, |n| n.measured_bytes());
        if total == 0 || (partial && bytes == 0) {
            return "占比不可用".into();
        }
        format!("{:.1}%（已统计）", bytes as f64 / total as f64 * 100.0)
    }

    fn usage_detail(
        &self,
        tree: &DiskUsageTree,
        token: ViewToken,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(target) = self.usage_browser.active() else {
            return div().into_any_element();
        };
        let Some(info) = self.target_info(tree, target) else {
            return div().into_any_element();
        };
        let mut details = v_flex()
            .id("usage-detail")
            .role(Role::Group)
            .accessibility_id("usage-detail")
            .aria_label("目录详情")
            .w_full()
            .min_w(px(0.0))
            .gap(px(5.0))
            .p(px(10.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(border())
            .bg(surface())
            .child(TextRole::Field.element().child(info.name.clone()))
            .child(TextRole::Value.element().child(format!(
                "{} · {} · {}",
                info.kind,
                info.size(),
                self.target_share(tree, info.bytes, info.partial)
            )))
            .child(
                div()
                    .text_sm()
                    .text_color(if info.partial { warning() } else { muted() })
                    .whitespace_normal()
                    .child(info.detail),
            );
        if let Some(page) = self.usage_browser.active_row_page(tree)
            && page != self.usage_browser.page()
        {
            details = details.child(
                div()
                    .text_xs()
                    .text_color(muted())
                    .child(format!("对应列表项位于第 {} 页", page + 1)),
            );
        }
        if let Some(path) = info.path {
            details = details.child(self.usage_detail_path(path, target, token, cx));
        }
        if let Some(index) = info.candidate {
            details = details.child(self.usage_candidate_actions(index, target, token, cx));
        }
        details.into_any_element()
    }

    fn usage_detail_path(
        &self,
        path: PathText,
        target: Target,
        token: ViewToken,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let label = path.copy_label();
        v_flex()
            .gap(px(5.0))
            .child(selectable_text("usage-detail-path".to_owned(), path.text))
            .child(
                self.overview_reveal.button(
                    "usage-copy-path",
                    Button::new("usage-copy-path")
                        .secondary()
                        .h(super::visual::control_height(30.0))
                        .label(label)
                        .accessibility_label(label)
                        .accessibility_id("usage-copy-path")
                        .semantic_click(
                            true,
                            cx.listener(move |this, _, _, cx| {
                                let Some(tree) = this.usage_context(token) else {
                                    return;
                                };
                                if let Target::Node(id) = target
                                    && let Some(path) = tree.path(id)
                                {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        PathText::new(&path).text,
                                    ));
                                }
                            }),
                        ),
                    true,
                    cx,
                ),
            )
    }

    fn usage_candidate_actions(
        &self,
        index: usize,
        target: Target,
        token: ViewToken,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Div {
        let opener = self.detail_target(super::detail_focus::DetailOrigin::Usage, index, cx);
        let opener_focus = opener.focus.clone();
        let selected = self.cleanup_selected.contains(&index);
        v_flex()
            .gap(px(5.0))
            .children(
                self.artifact_source(index)
                    .map(|source| div().text_color(muted()).whitespace_normal().child(source)),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(brand_cyan())
                    .child("真实候选 · 与原报告索引一致"),
            )
            .child(
                h_flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        self.overview_reveal.button_with_focus(
                            "usage-candidate-detail",
                            &opener_focus,
                            Button::new("usage-candidate-detail")
                                .ghost()
                                .h(super::visual::control_height(32.0))
                                .label("发现项详情")
                                .accessibility_id("usage-candidate-detail")
                                .semantic_click_deferred(
                                    true,
                                    cx.listener(move |this, _, window, cx| {
                                        if let Some(tree) = this.usage_context(token)
                                            && this.usage_browser.candidate_index(
                                                &tree,
                                                &this.findings,
                                                target,
                                            ) == Some(index)
                                        {
                                            this.open_finding_detail(opener.clone(), window, cx);
                                        }
                                    }),
                                ),
                            true,
                        ),
                    )
                    .children((!self.summary_report()).then(|| {
                        self.overview_reveal.button(
                            "usage-candidate-select",
                            Button::new("usage-candidate-select")
                                .ghost()
                                .h(super::visual::control_height(32.0))
                                .label(if selected {
                                    "移出清理预览"
                                } else {
                                    "加入清理预览"
                                })
                                .accessibility_id("usage-candidate-select")
                                .disabled(self.cleanup_execution.running)
                                .semantic_click(
                                    !self.cleanup_execution.running,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(tree) = this.usage_context(token)
                                            && this.usage_browser.candidate_index(
                                                &tree,
                                                &this.findings,
                                                target,
                                            ) == Some(index)
                                        {
                                            this.update_cleanup_selection(index);
                                            cx.notify();
                                        }
                                    }),
                                ),
                            true,
                            cx,
                        )
                    })),
            )
    }

    pub(super) fn usage_panel(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some((snapshot, token, handle)) = self
            .usage_snapshot()
            .zip(self.usage_browser.token())
            .zip(self.usage_focus_handle.as_ref())
            .map(|((s, t), h)| (s, t, h))
        else {
            return usage_chart(self, cx);
        };
        let tree = &snapshot.tree;
        let chart = usage_chart(self, cx);
        let list = self.usage_list(tree, token, cx);
        let content = if compact {
            v_flex()
                .w_full()
                .min_w(px(0.0))
                .gap(px(12.0))
                .child(chart)
                .child(list)
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .min_w(px(0.0))
                .items_start()
                .gap(px(16.0))
                .child(div().w(px(320.0)).flex_shrink_0().child(chart))
                .child(list)
                .into_any_element()
        };
        // Expose the persistent keyboard selection, not transient pointer
        // hover. The same value is used by Enter; AX must not imply that
        // the merely hovered directory is selected.
        let keyboard_selection = self.usage_browser.selected().map_or_else(
            || "键盘未选择".to_owned(),
            |target| format!("键盘已选择：{}", target_name(tree, target)),
        );
        let summary = self
            .usage_browser
            .focus()
            .and_then(|id| tree.node(id))
            .is_some_and(|node| node.is_artifact_summary());
        let browser_label = if summary {
            "目录空间浏览；开发产物目录汇总，不保留内部明细；Escape 返回"
        } else {
            "目录空间浏览；上下键选择，Enter 进入，Escape 返回"
        };
        let header = self.usage_header(tree, token, keyboard_selection.clone(), cx);
        v_flex()
            .id(token.element_scope())
            .role(Role::Group)
            .accessibility_id("usage-keyboard-browser")
            .aria_label(browser_label)
            .aria_value(keyboard_selection.clone())
            .track_focus(handle)
            .key_context("VolsiftUsageBrowser")
            .on_action(cx.listener(Self::usage_open_selection))
            .w_full()
            .min_w(px(0.0))
            .gap(px(8.0))
            .child(
                self.overview_reveal
                    .anchor("usage-keyboard-browser", handle, header)
                    .w_full(),
            )
            .child(content)
            .child(self.usage_detail(tree, token, cx))
            .into_any_element()
    }
    fn usage_header(
        &self,
        tree: &DiskUsageTree,
        token: ViewToken,
        keyboard_selection: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let focus = self.usage_browser.focus();
        let has_parent =
            focus.is_some_and(|id| id != tree.root_id()) || self.usage_browser.expanded().is_some();
        v_flex()
            .id("usage-keyboard-anchor")
            .role(Role::Group)
            .accessibility_id("usage-keyboard-anchor")
            .aria_label("目录浏览导航与选择")
            .w_full()
            .min_w(px(0.0))
            .gap(px(8.0))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        Button::new("usage-back")
                            .secondary()
                            .h(super::visual::control_height(30.0))
                            .label("返回上级")
                            .disabled(!has_parent)
                            .accessibility_id("usage-back")
                            .semantic_click_deferred(
                                has_parent,
                                cx.listener(move |this, _, window, cx| {
                                    #[cfg(feature = "ui-acceptance")]
                                    if this.acceptance_real_scan {
                                        eprintln!(
                                            "P1_S4_BACK_REQUEST current={} scope={}",
                                            this.usage_browser.matches(token),
                                            token.element_scope(),
                                        );
                                    }
                                    let Some(tree) = this.usage_context(token) else {
                                        return;
                                    };
                                    let changed = this.usage_browser.back(&tree);
                                    if changed {
                                        this.usage_scroll_to_selected(&tree);
                                        cx.notify();
                                    }
                                    #[cfg(feature = "ui-acceptance")]
                                    if this.acceptance_real_scan {
                                        eprintln!("P1_S4_BACK_RESULT changed={changed}");
                                    }
                                    this.usage_focus_keyboard(window, cx);
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(self.usage_breadcrumbs(tree, token, cx)),
                    ),
            )
            .child(
                div()
                    .id("usage-keyboard-selection")
                    .role(Role::Label)
                    .accessibility_id("usage-keyboard-selection")
                    .aria_label(keyboard_selection.clone())
                    .whitespace_normal()
                    .text_sm()
                    .text_color(muted())
                    .child(keyboard_selection.clone()),
            )
            .into_any_element()
    }
}

#[cfg(all(test, not(all(feature = "mas-sandbox", target_os = "macos"))))]
#[path = "usage_browser_view_tests.rs"]
mod tests;
