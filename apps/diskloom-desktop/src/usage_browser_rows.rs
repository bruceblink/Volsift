//! 目录浏览的面包屑和列表。
use super::*;

impl DiskloomApp {
    pub(super) fn usage_breadcrumbs(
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
                    .h(crate::visual::control_height(30.0))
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

    pub(super) fn usage_list(
        &self,
        tree: &DiskUsageTree,
        token: ViewToken,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let browser = &self.usage_browser;
        let mut list = v_flex().w_full().min_w(px(0.0)).gap(px(4.0));
        for (i, target) in browser.page_rows().iter().copied().enumerate() {
            if let Some(row) = self.usage_list_row(tree, token, i, target, cx) {
                list = list.child(row);
            }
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
                                .h(crate::visual::control_height(30.0))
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
                        .h(crate::visual::control_height(30.0))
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
            .child(self.usage_pagination(token, cx))
            .into_any_element()
    }

    fn usage_pagination(&self, token: ViewToken, cx: &mut Context<Self>) -> gpui_kit::Div {
        let browser = &self.usage_browser;
        let page = browser.page();
        let pages = browser.page_count();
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
                        .h(crate::visual::control_height(30.0))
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
                        .h(crate::visual::control_height(30.0))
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
            )
    }

    fn usage_list_row(
        &self,
        tree: &DiskUsageTree,
        token: ViewToken,
        i: usize,
        target: Target,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let browser = &self.usage_browser;
        let active = browser
            .active()
            .and_then(|target| browser.row_for(tree, target));
        let selected = browser
            .selected()
            .and_then(|target| browser.row_for(tree, target));
        let info = self.target_info(tree, target)?;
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
        Some(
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
                            .h(crate::visual::control_height(48.0))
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
                            .child(usage_row_content(
                                name,
                                description,
                                marked,
                                matches!(target, Target::Other(_)),
                                info.partial,
                            ))
                            .semantic_click_deferred(
                                true,
                                cx.listener(move |this, _, window, cx| {
                                    this.usage_activate(token, target, window, cx)
                                }),
                            ),
                        cx,
                    ),
                )
                .into_any_element(),
        )
    }
}

fn usage_row_content(
    name: String,
    description: String,
    marked: bool,
    other: bool,
    partial: bool,
) -> gpui_kit::Div {
    v_flex()
        .w_full()
        .min_w(px(0.0))
        .gap(px(3.0))
        .child(
            h_flex()
                .w_full()
                .min_w(px(0.0))
                .gap(px(6.0))
                .child(TextRole::Field.element().flex_1().truncate().child(name))
                .children(marked.then(|| div().text_xs().text_color(brand_cyan()).child("候选")))
                .children(other.then(|| div().text_xs().text_color(muted()).child("展开"))),
        )
        .child(
            div()
                .text_xs()
                .text_color(if partial { warning() } else { muted() })
                .truncate()
                .child(description),
        )
}
