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
    detail: String,
    path: Option<PathText>,
    candidate: Option<usize>,
}
impl TargetInfo {
    fn size(&self) -> String {
        if self.partial && self.bytes == 0 {
            "未知".to_owned()
        } else {
            format_logical_bytes(self.bytes)
        }
    }
}

impl DiskloomApp {
    pub(super) fn sync_usage_browser(&mut self, compact: bool, cx: &mut Context<Self>) {
        if self.active_page != "overview" {
            self.usage_browser.clear();
            return;
        }
        let Some((version, tree)) = self
            .usage_snapshot()
            .map(|s| (s.report_version, Arc::clone(&s.tree)))
        else {
            self.usage_browser.clear();
            return;
        };
        if self.usage_focus_handle.is_none() {
            // Explicitly tracked handles keep their own tab configuration in
            // GPUI Kit 1.0. Element-level tab_index only configures handles
            // allocated by the element itself, not this persistent handle.
            self.usage_focus_handle = Some(cx.focus_handle().tab_index(0).tab_stop(true));
        }
        let previous = self.usage_browser.token();
        self.usage_browser
            .sync(version, &tree, if compact { 280.0 } else { 300.0 });
        if previous != self.usage_browser.token() {
            self.usage_list_scroll = gpui_kit::ScrollHandle::new();
        }
    }

    fn usage_context(&self, token: ViewToken) -> Option<Arc<DiskUsageTree>> {
        if self.active_page != "overview" || !self.usage_browser.matches(token) {
            return None;
        }
        let snapshot = self.usage_snapshot()?;
        (snapshot.report_version == token.version).then(|| Arc::clone(&snapshot.tree))
    }

    fn usage_scroll_to_selected(&mut self, tree: &DiskUsageTree) {
        if let Some(row) = self.usage_browser.selected_page_row(tree) {
            self.usage_list_scroll.scroll_to_item(row);
        } else {
            self.usage_list_scroll = gpui_kit::ScrollHandle::new();
        }
    }

    fn usage_focus_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = &self.usage_focus_handle {
            handle.focus(window, cx);
        }
    }

    pub(super) fn usage_chart_hover(
        &mut self,
        token: ViewToken,
        x: f64,
        y: f64,
        cx: &mut Context<Self>,
    ) {
        let Some(tree) = self.usage_context(token) else {
            return;
        };
        let target = self.usage_browser.target_at(x, y);
        if self.usage_browser.hover(&tree, HoverSource::Chart, target) {
            cx.notify();
        }
    }

    pub(super) fn usage_leave(
        &mut self,
        token: ViewToken,
        source: HoverSource,
        target: Option<Target>,
        cx: &mut Context<Self>,
    ) {
        if self.usage_context(token).is_some() && self.usage_browser.leave(source, target) {
            cx.notify();
        }
    }

    pub(super) fn usage_chart_click(
        &mut self,
        token: ViewToken,
        x: f64,
        y: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tree) = self.usage_context(token) else {
            return;
        };
        if self.usage_browser.is_center(x, y) {
            if self.usage_browser.parent(&tree) {
                self.usage_scroll_to_selected(&tree);
                cx.notify();
            }
        } else if let Some(target) = self.usage_browser.target_at(x, y)
            && self.usage_browser.activate(&tree, target)
        {
            self.usage_scroll_to_selected(&tree);
            cx.notify();
        }
        self.usage_focus_keyboard(window, cx);
    }

    fn usage_activate(
        &mut self,
        token: ViewToken,
        target: Target,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tree) = self.usage_context(token) else {
            return;
        };
        if self.usage_browser.activate(&tree, target) {
            self.usage_scroll_to_selected(&tree);
            cx.notify();
        }
        self.usage_focus_keyboard(window, cx);
    }

    pub(super) fn usage_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.keystroke.modifiers.modified() {
            self.usage_command(event.keystroke.key.as_str(), window, cx);
        }
    }

    fn usage_open_selection(
        &mut self,
        _: &OpenSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A descendant button or input owns its Return. Let GPUI continue
        // normal dispatch rather than consume it at the browser ancestor.
        if !self.usage_command("enter", window, cx) {
            cx.propagate();
        }
    }

    fn usage_command(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.active_page != "overview"
            || window.has_active_sheet(cx)
            || !self
                .usage_focus_handle
                .as_ref()
                .is_some_and(|h| h.is_focused(window))
        {
            return false;
        }
        let Some(token) = self.usage_browser.token() else {
            return false;
        };
        let Some(tree) = self.usage_context(token) else {
            return false;
        };
        let previous_directory = self.usage_browser.focus();
        let previous_group = self.usage_browser.expanded();
        let changed = match key {
            "up" => self.usage_browser.move_selection(&tree, false),
            "down" => self.usage_browser.move_selection(&tree, true),
            "enter" => self
                .usage_browser
                .selected()
                .is_some_and(|target| self.usage_browser.activate(&tree, target)),
            "escape" | "backspace" => self.usage_browser.back(&tree),
            _ => return false,
        };
        window.prevent_default();
        cx.stop_propagation();
        #[cfg(feature = "ui-acceptance")]
        if super::semantic_button::trace_enabled() {
            eprintln!(
                "P7_USAGE_KEY key={} changed={} depth={} selected_row={:?}",
                key,
                changed,
                self.usage_browser.breadcrumbs(&tree).len(),
                self.usage_browser.selected_page_row(&tree)
            );
        }
        if changed {
            self.usage_scroll_to_selected(&tree);
            if matches!(key, "up" | "down") && self.usage_browser.selected_page_row(&tree).is_some()
            {
                // The persistent group owns arrow selection. Its row need not
                // receive Tab focus, but must still be visible in both scrolls.
                self.overview_reveal
                    .reveal_list_viewport(&self.usage_list_scroll);
            } else if matches!(key, "enter" | "escape" | "backspace")
                && (self.usage_browser.focus() != previous_directory
                    || self.usage_browser.expanded() != previous_group)
            {
                self.overview_reveal.reveal_navigation_header();
            }
            cx.notify();
            window.refresh();
            #[cfg(target_os = "macos")]
            {
                let app = cx.weak_entity();
                let current = self.usage_browser.token();
                window.defer(cx, move |window, cx| {
                    let Some(app) = app.upgrade() else {
                        return;
                    };
                    if window.has_active_sheet(cx) {
                        return;
                    }
                    let app = app.read(cx);
                    if app.active_page != "overview"
                        || app.usage_browser.token() != current
                        || !app
                            .usage_focus_handle
                            .as_ref()
                            .is_some_and(|h| h.is_focused(window))
                    {
                        return;
                    }
                    super::semantic_button::refresh_native_frame(window, cx);
                });
            }
        }
        true
    }

    fn target_info(&self, tree: &DiskUsageTree, target: Target) -> Option<TargetInfo> {
        match target {
            Target::Node(id) => {
                let n = tree.node(id)?;
                let partial = !n.completeness().is_complete();
                Some(TargetInfo {
                    name: node_name(tree, id),
                    kind: match n.kind() {
                        UsageKind::Directory => "目录",
                        UsageKind::File => "文件",
                        UsageKind::Unknown => "未识别类型",
                    },
                    bytes: n.measured_bytes(),
                    partial,
                    detail: if partial {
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

    fn usage_breadcrumbs(
        &self,
        tree: &DiskUsageTree,
        token: ViewToken,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let crumbs = self.usage_browser.breadcrumbs(tree);
        let mut line = h_flex().w_full().min_w(px(0.0)).flex_wrap().gap(px(4.0));
        for (i, id) in crumbs.iter().copied().enumerate() {
            if i > 0 {
                line = line.child(div().text_color(muted()).child("›"));
            }
            let name = node_name(tree, id);
            line = line.child(
                Button::new(format!("usage-crumb-{i}"))
                    .ghost()
                    .h(super::visual::control_height(30.0))
                    .max_w(px(240.0))
                    .accessibility_id(format!("usage-crumb-{i}"))
                    .accessibility_label(format!("返回目录 {name}"))
                    .child(div().truncate().child(name))
                    .disabled(i + 1 == crumbs.len())
                    .semantic_click_deferred(
                        i + 1 != crumbs.len(),
                        cx.listener(move |this, _, window, cx| {
                            let Some(tree) = this.usage_context(token) else {
                                return;
                            };
                            if this.usage_browser.jump_ancestor(&tree, id) {
                                this.usage_scroll_to_selected(&tree);
                                cx.notify();
                            }
                            this.usage_focus_keyboard(window, cx);
                        }),
                    ),
            );
        }
        line.into_any_element()
    }

    fn usage_list(
        &self,
        tree: &DiskUsageTree,
        token: ViewToken,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let browser = &self.usage_browser;
        let active = browser
            .active()
            .and_then(|target| browser.row_for(tree, target));
        let selected = browser
            .selected()
            .and_then(|target| browser.row_for(tree, target));
        let mut list = v_flex().w_full().min_w(px(0.0)).gap(px(4.0));
        for (i, target) in browser.page_rows().iter().copied().enumerate() {
            let Some(info) = self.target_info(tree, target) else {
                continue;
            };
            let name = target_name(tree, target);
            let description = format!(
                "{} · {} · {}{}",
                info.kind,
                info.size(),
                self.target_share(tree, info.bytes, info.partial),
                if info.partial { " · 部分统计" } else { "" }
            );
            let marked = info.candidate.is_some();
            let highlighted = active == Some(target);
            let row_id = format!("usage-row-{}-{i}", browser.page());
            list = list.child(
                div()
                    .id(row_id.clone())
                    .w_full()
                    .min_w(px(0.0))
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            if let Some(tree) = this.usage_context(token)
                                && this
                                    .usage_browser
                                    .hover(&tree, HoverSource::List, Some(target))
                            {
                                cx.notify();
                            }
                        } else {
                            this.usage_leave(token, HoverSource::List, Some(target), cx);
                        }
                    }))
                    .child(
                        self.overview_reveal.nested_button(
                            i,
                            token,
                            &self.usage_list_scroll,
                            Button::new(format!("{row_id}-button"))
                                .accessibility_id(row_id)
                                .accessibility_label(format!(
                                    "{name}；{description}{}",
                                    if marked { "；候选" } else { "" }
                                ))
                                .ghost()
                                .w_full()
                                .min_w(px(0.0))
                                .h(super::visual::control_height(48.0))
                                .px(px(8.0))
                                .border_1()
                                .border_color(if highlighted || selected == Some(target) {
                                    brand_cyan()
                                } else {
                                    border()
                                })
                                .bg(if highlighted {
                                    surface_raised()
                                } else {
                                    surface()
                                })
                                .child(
                                    v_flex()
                                        .w_full()
                                        .min_w(px(0.0))
                                        .gap(px(3.0))
                                        .child(
                                            h_flex()
                                                .w_full()
                                                .min_w(px(0.0))
                                                .gap(px(6.0))
                                                .child(
                                                    TextRole::Field
                                                        .element()
                                                        .flex_1()
                                                        .truncate()
                                                        .child(name),
                                                )
                                                .children(marked.then(|| {
                                                    div()
                                                        .text_xs()
                                                        .text_color(brand_cyan())
                                                        .child("候选")
                                                }))
                                                .children(matches!(target, Target::Other(_)).then(
                                                    || {
                                                        div()
                                                            .text_xs()
                                                            .text_color(muted())
                                                            .child("展开")
                                                    },
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(if info.partial {
                                                    warning()
                                                } else {
                                                    muted()
                                                })
                                                .truncate()
                                                .child(description),
                                        ),
                                )
                                .semantic_click_deferred(
                                    true,
                                    cx.listener(move |this, _, window, cx| {
                                        this.usage_activate(token, target, window, cx)
                                    }),
                                ),
                            cx,
                        ),
                    ),
            );
        }
        if browser.row_count() == 0 {
            list = list.child(
                div()
                    .text_sm()
                    .text_color(muted())
                    .child("没有已记录的直接子项。"),
            );
        }
        let page = browser.page();
        let pages = browser.page_count();
        let mut panel = v_flex()
            .flex_1()
            .w_full()
            .min_w(px(0.0))
            .gap(px(6.0))
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .gap(px(8.0))
                    .items_center()
                    .child(TextRole::Section.element().flex_1().child(
                        if browser.expanded().is_some() {
                            "其他小项 · 成员列表"
                        } else {
                            "当前目录 · 直接子项"
                        },
                    ))
                    .child(
                        self.overview_reveal.button(
                            "usage-keyboard",
                            Button::new("usage-keyboard")
                                .secondary()
                                .h(super::visual::control_height(30.0))
                                .label("键盘浏览")
                                .accessibility_id("usage-keyboard")
                                .accessibility_label(
                                    "键盘浏览；上下键选择，Enter 打开，Escape 返回",
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    if this.usage_context(token).is_some() {
                                        this.usage_focus_keyboard(window, cx);
                                    }
                                })),
                            true,
                            cx,
                        ),
                    ),
            );
        if let Some(parent) = browser.expanded() {
            panel = panel
                .child(
                    div()
                        .text_sm()
                        .text_color(muted())
                        .whitespace_normal()
                        .child(format!("聚合父目录：{}", node_name(tree, parent))),
                )
                .child(
                    Button::new("usage-close-group")
                        .secondary()
                        .h(super::visual::control_height(30.0))
                        .label("返回目录列表")
                        .accessibility_id("usage-close-group")
                        .semantic_click_deferred(
                            true,
                            cx.listener(move |this, _, window, cx| {
                                let Some(tree) = this.usage_context(token) else {
                                    return;
                                };
                                if this.usage_browser.close_group(&tree) {
                                    this.usage_scroll_to_selected(&tree);
                                    cx.notify();
                                }
                                this.usage_focus_keyboard(window, cx);
                            }),
                        ),
                );
        }
        panel
            .child(
                list.h(px(266.0))
                    .pr(px(8.0))
                    .id(format!("usage-list-{}-{page}", token.version))
                    .role(Role::Group)
                    .accessibility_id("usage-list-viewport")
                    .aria_label("目录列表滚动区域")
                    .overflow_y_scroll()
                    .track_scroll(&self.usage_list_scroll)
                    .vertical_scrollbar(&self.usage_list_scroll),
            )
            .child(
                h_flex()
                    .w_full()
                    .items_center()
                    .gap(px(5.0))
                    .flex_wrap()
                    .child(
                        self.overview_reveal.button(
                            "usage-prev",
                            Button::new("usage-prev")
                                .secondary()
                                .h(super::visual::control_height(30.0))
                                .label("上一页")
                                .disabled(page == 0)
                                .accessibility_id("usage-prev")
                                .semantic_click_deferred(
                                    page > 0,
                                    cx.listener(move |this, _, window, cx| {
                                        let Some(tree) = this.usage_context(token) else {
                                            return;
                                        };
                                        if this.usage_browser.set_page(page.saturating_sub(1)) {
                                            this.usage_scroll_to_selected(&tree);
                                            cx.notify();
                                        }
                                        this.usage_focus_keyboard(window, cx);
                                    }),
                                ),
                            true,
                            cx,
                        ),
                    )
                    .child(div().flex_1().text_xs().text_color(muted()).child(format!(
                        "{}/{} 页 · {} 项",
                        page + 1,
                        pages,
                        browser.row_count()
                    )))
                    .child(
                        self.overview_reveal.button(
                            "usage-next",
                            Button::new("usage-next")
                                .secondary()
                                .h(super::visual::control_height(30.0))
                                .label("下一页")
                                .disabled(page + 1 >= pages)
                                .accessibility_id("usage-next")
                                .semantic_click_deferred(
                                    page + 1 < browser.page_count(),
                                    cx.listener(move |this, _, window, cx| {
                                        let Some(tree) = this.usage_context(token) else {
                                            return;
                                        };
                                        if this.usage_browser.set_page(page + 1) {
                                            this.usage_scroll_to_selected(&tree);
                                            cx.notify();
                                        }
                                        this.usage_focus_keyboard(window, cx);
                                    }),
                                ),
                            true,
                            cx,
                        ),
                    ),
            )
            .into_any_element()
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
            let label = path.copy_label();
            details = details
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
                );
        }
        if let Some(index) = info.candidate {
            let opener = self.detail_target(super::detail_focus::DetailOrigin::Usage, index, cx);
            let opener_focus = opener.focus.clone();
            let selected = self.cleanup_selected.contains(&index);
            details = details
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
                                                this.open_finding_detail(
                                                    opener.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }
                                        }),
                                    ),
                                true,
                            ),
                        )
                        .child(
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
                            ),
                        ),
                );
        }
        details.into_any_element()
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
        let focus = self.usage_browser.focus();
        let has_parent =
            focus.is_some_and(|id| id != tree.root_id()) || self.usage_browser.expanded().is_some();
        let header = v_flex()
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
            );
        v_flex()
            .id(token.element_scope())
            .role(Role::Group)
            .accessibility_id("usage-keyboard-browser")
            .aria_label("目录空间浏览；上下键选择，Enter 进入，Escape 返回")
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
}

#[cfg(all(test, not(all(feature = "mas-sandbox", target_os = "macos"))))]
mod tests {
    use super::*;
    use diskloom_core::{
        CleanupDisposition, Confidence, Finding, FindingCategory, SafetyClass, ScanCompleteness,
        usage::{TreeLimits, TreeReason, UsageBuilder},
    };
    use std::{ffi::OsStr, path::PathBuf};

    #[test]
    fn current_report_guard_rejects_replaced_roots_and_preserves_cleanup_review() {
        let mut app = DiskloomApp::new();
        let root = PathBuf::from("/fixture/tree");
        app.select_root(root.clone());
        let mut b = UsageBuilder::new(&root, 10, TreeLimits::default()).unwrap();
        let rid = b.root_id();
        b.enumerated(rid);
        let dir = b
            .push(rid, OsStr::new(".cache"), UsageKind::Directory, None)
            .unwrap();
        b.enumerated(dir);
        b.associate(dir, 0);
        b.push(dir, OsStr::new("artifact"), UsageKind::File, Some(12))
            .unwrap();
        let missing = b
            .push(rid, OsStr::new("unknown"), UsageKind::Directory, None)
            .unwrap();
        b.mark(missing, TreeReason::IoError);
        let tree = Arc::new(b.finish());
        app.findings.push(Finding {
            rule_id: "fixture".into(),
            path: root.join(".cache"),
            category: FindingCategory::ToolCache,
            bytes: 12,
            item_count: 1,
            completeness: ScanCompleteness::Complete,
            confidence: Confidence::High,
            reason: "fixture".into(),
            safety_class: SafetyClass::ReviewRequired,
            cleanup_disposition: CleanupDisposition::ReportOnly,
        });
        let version = app.usage_snapshot.token().unwrap();
        app.usage_snapshot.commit(
            super::super::UsageSnapshot {
                report_version: version,
                tree: tree.clone(),
            },
            Some(&root),
        );
        app.usage_browser.sync(version, &tree, 300.0);
        let token = app.usage_browser.token().unwrap();
        assert!(app.usage_context(token).is_some());
        assert_eq!(
            app.usage_browser
                .candidate_index(&tree, &app.findings, Target::Node(dir)),
            Some(0)
        );
        assert_eq!(
            app.usage_browser
                .candidate_index(&tree, &app.findings, Target::Node(missing)),
            None
        );
        assert_eq!(
            app.usage_browser
                .candidate_index(&tree, &app.findings, Target::Other(rid)),
            None
        );
        let info = app.target_info(&tree, Target::Node(missing)).unwrap();
        assert_eq!(info.size(), "未知");
        assert_eq!(
            app.target_share(&tree, info.bytes, info.partial),
            "占比不可用"
        );

        app.scan_completeness = Some(ScanCompleteness::Complete);
        app.update_cleanup_selection(0);
        let selected = app.cleanup_selected.clone();
        let review = app.begin_cleanup_review().unwrap();
        assert!(app.confirm_cleanup_review(review));
        app.usage_browser.activate(&tree, Target::Node(dir));
        assert_eq!(app.cleanup_selected, selected);
        assert!(app.cleanup_plan_is_current());
        assert!(app.cleanup_review.confirmed);
        assert_eq!(app.cleanup_review.revision, Some(review));
        assert!(app.usage_context(token).is_none());
        let next = app.usage_browser.token().unwrap();
        assert!(app.usage_context(next).is_some());
        app.findings[0].path = root.join("other");
        assert_eq!(
            app.usage_browser
                .candidate_index(&tree, &app.findings, Target::Node(dir)),
            None
        );
        app.active_page = "findings".into();
        assert!(app.usage_context(next).is_none());
        app.active_page = "overview".into();
        app.select_root(PathBuf::from("/fixture/replacement"));
        assert!(app.usage_context(next).is_none());
        assert!(app.usage_browser.token().is_none());
    }
}
