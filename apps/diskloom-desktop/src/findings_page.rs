//! 发现项页面的搜索、分页与详情抽屉。

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::{
    Disableable as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::Input,
    scroll::ScrollableElement,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, Context, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, Role, StatefulInteractiveElement, Styled, WeakEntity, Window, div, px,
};

use super::{
    detail_focus::{DetailOrigin, DetailTarget},
    semantic_button::SemanticClick,
};

use super::finding_list::{
    copy_path_button, finding_card, finding_card_with_actions, selectable_text,
};
use super::findings_browser::CATEGORIES;
use super::pages::SIZE_LIMITATION;
use super::visual::TextRole;
use super::{DiskloomApp, category_label, muted, surface_raised, warning};

// Restore the same live opener after the sheet state has been removed and
// the entity effects have been applied. The sheet's normal prior-focus
// mechanism remains in place; this additionally republishes the native
// focus in the non-modal tree after dismissal. Never focus a stale row or
// a different/new sheet.
fn finish_detail_close(
    app: WeakEntity<DiskloomApp>,
    target: DetailTarget,
    window: &mut Window,
    cx: &mut App,
) {
    window.defer(cx, move |window, cx| {
        if window.has_active_sheet(cx) {
            return;
        }
        let Some(app) = app.upgrade() else {
            return;
        };
        if !app.read(cx).detail_target_is_current(&target) {
            return;
        }
        #[cfg(feature = "ui-acceptance")]
        let trace = super::semantic_button::trace_enabled();
        #[cfg(feature = "ui-acceptance")]
        if trace {
            eprintln!(
                "P7_DETAIL_CLOSE prior_focus={}",
                target.focus.is_focused(window)
            );
        }
        target.focus.focus(window, cx);
        #[cfg(not(target_os = "macos"))]
        window.refresh();
        #[cfg(target_os = "macos")]
        super::semantic_button::refresh_native_frame(window, cx);
        #[cfg(feature = "ui-acceptance")]
        if trace {
            eprintln!(
                "P7_DETAIL_CLOSE restored_focus={} sheet={}",
                target.focus.is_focused(window),
                window.has_active_sheet(cx)
            );
        }
    });
}

impl DiskloomApp {
    pub(super) fn findings_page(&self, cx: &mut Context<Self>) -> AnyElement {
        self.panel(
            "发现项",
            "输入关键词后按 Enter 或搜索；详情按钮支持上下键移动焦点、Enter 打开详情。每页最多 20 项。",
            self.finding_browser(cx),
            Some(self.findings_controls(cx)),
        )
    }

    pub(super) fn findings_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.active_page != "findings" || window.has_active_sheet(cx) {
            return;
        }
        let down = match event.keystroke.key.as_str() {
            "up" => false,
            "down" => true,
            _ => return,
        };
        if event.keystroke.modifiers.modified() {
            return;
        }
        let current = self.focused_finding_target(window);
        #[cfg(feature = "ui-acceptance")]
        if super::semantic_button::trace_enabled() {
            eprintln!(
                "P7_FINDINGS_KEY key={} current={:?}",
                event.keystroke.key,
                current.as_ref().map(DetailTarget::index)
            );
        }
        let Some(current) = current else {
            return;
        };
        if !self.detail_target_is_current(&current) {
            return;
        }
        // Do not allow an arrow at the page boundary to scroll a parent or
        // change selection. Explicit pagination remains the only page change.
        if let Some(index) = self.findings_browser.adjacent_index(current.index(), down)
            && let Some(item) = self.findings_browser.scroll_item_index(index)
            && let Some(next) = self.current_finding_target(index)
            && self.detail_target_is_current(&next)
        {
            // The cards are direct scroll children. Resolve their actual
            // current-frame bounds in GPUI prepaint instead of using an
            // asynchronous anchor whose origin can belong to an old frame.
            self.findings_scroll.scroll_to_item(item);
            next.focus.focus(window, cx);
            cx.notify();
            window.refresh();

            // On macOS publish the updated native focus after event dispatch
            // and entity effects, as for the existing native AX click path.
            // Never send a second key or restore a stale focus target.
            #[cfg(target_os = "macos")]
            {
                let app = cx.weak_entity();
                window.defer(cx, move |window, cx| {
                    let Some(app) = app.upgrade() else {
                        return;
                    };
                    if window.has_active_sheet(cx)
                        || !app.read(cx).detail_target_is_current(&next)
                        || !next.focus.is_focused(window)
                    {
                        return;
                    }
                    super::semantic_button::refresh_native_frame(window, cx);
                    #[cfg(feature = "ui-acceptance")]
                    if super::semantic_button::trace_enabled() {
                        eprintln!(
                            "P7_FINDINGS_KEY_FRAME target={} focused={}",
                            next.index(),
                            next.focus.is_focused(window)
                        );
                    }
                });
            }
            #[cfg(feature = "ui-acceptance")]
            if super::semantic_button::trace_enabled() {
                eprintln!("P7_FINDINGS_KEY_MOVE target={index} scroll_item={item}");
            }
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn findings_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let browser = &self.findings_browser;
        v_flex()
            .w_full()
            .min_w(px(0.0))
            .flex_shrink_0()
            .gap(px(6.0))
            .child(TextRole::Section.element().child("搜索与筛选"))
            .child(self.findings_search_controls(cx))
            .child(self.findings_category_controls(cx))
            .child(self.findings_filter_controls(cx))
            .children(browser.query_error.then(|| {
                div()
                    .text_color(warning())
                    .whitespace_normal()
                    .child("搜索词超过 4096 字节，未应用；仍显示上次搜索结果。")
            }))
            .child(self.findings_pagination_controls(cx))
            .into_any_element()
    }

    /// 搜索行只负责提交当前输入或清空浏览条件。
    fn findings_search_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let in_scroll = self.settings.text_scale.is_enlarged();
        let mut search = h_flex().w_full().min_w(px(0.0)).gap(px(8.0)).items_center();
        if let Some(input) = &self.findings_search {
            let focus = input.read(cx).focus_handle(cx);
            search = search.child(
                self.findings_header_reveal
                    .element_with_focus(
                        "findings-search",
                        &focus,
                        div().flex_1().min_w(px(0.0)).child(
                            Input::new(input)
                                .id("findings-search")
                                .accessibility_id("findings-search"),
                        ),
                        in_scroll,
                    )
                    .flex_1()
                    .min_w(px(0.0)),
            );
        }
        search = search
            .child(
                self.findings_header_reveal.button(
                    "apply-findings-search",
                    Button::new("apply-findings-search")
                        .accessibility_id("apply-findings-search")
                        .h(super::visual::control_height(40.0))
                        .primary()
                        .label("搜索")
                        .semantic_click(
                            true,
                            cx.listener(|this, _, _, cx| this.submit_findings_search(cx)),
                        ),
                    in_scroll,
                    cx,
                ),
            )
            .child(
                self.findings_header_reveal.button(
                    "reset-findings-filter",
                    Button::new("reset-findings-filter")
                        .accessibility_id("reset-findings-filter")
                        .h(super::visual::control_height(40.0))
                        .secondary()
                        .label("重置")
                        .semantic_click(
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.reset_findings_browser();
                                cx.notify();
                            }),
                        ),
                    in_scroll,
                    cx,
                ),
            );
        search.into_any_element()
    }

    /// 类别按钮直接更新当前报告的类别条件。
    fn findings_category_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let browser = &self.findings_browser;
        let filter = browser.filter();
        let in_scroll = self.settings.text_scale.is_enlarged();
        let mut categories = h_flex().flex_wrap().gap(px(4.0)).child(
            self.findings_header_reveal.button(
                "category-all",
                Button::new("category-all")
                    .accessibility_id("category-all")
                    .h(super::visual::control_height(40.0))
                    .secondary()
                    .selected(filter.category.is_none())
                    .label(format!("全部 {}", self.findings.len()))
                    .semantic_click(
                        true,
                        cx.listener(|this, _, _, cx| {
                            this.findings_browser.set_category(None);
                            cx.notify();
                        }),
                    ),
                in_scroll,
                cx,
            ),
        );
        for (index, category) in CATEGORIES.into_iter().enumerate() {
            categories = categories.child(
                self.findings_header_reveal.button(
                    &format!("category-{index}"),
                    Button::new(format!("category-{index}"))
                        .accessibility_id(format!("category-{index}"))
                        .h(super::visual::control_height(40.0))
                        .secondary()
                        .selected(filter.category == Some(category))
                        .label(format!(
                            "{} {}",
                            category_label(category),
                            browser.category_count(index)
                        ))
                        .semantic_click(
                            true,
                            cx.listener(move |this, _, _, cx| {
                                this.findings_browser.set_category(Some(category));
                                cx.notify();
                            }),
                        ),
                    in_scroll,
                    cx,
                ),
            );
        }
        categories.into_any_element()
    }

    /// 条件按钮保留可信度、完整性和排序的现有循环行为。
    fn findings_filter_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let browser = &self.findings_browser;
        let filter = browser.filter();
        let in_scroll = self.settings.text_scale.is_enlarged();
        h_flex()
            .flex_wrap()
            .gap(px(4.0))
            .child(
                self.findings_header_reveal.button(
                    "filter-confidence",
                    Button::new("filter-confidence")
                        .accessibility_id("filter-confidence")
                        .h(super::visual::control_height(40.0))
                        .secondary()
                        .label(format!("可信度：{}", browser.confidence_label()))
                        .semantic_click(
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.findings_browser.cycle_confidence();
                                cx.notify();
                            }),
                        ),
                    in_scroll,
                    cx,
                ),
            )
            .child(
                self.findings_header_reveal.button(
                    "filter-completeness",
                    Button::new("filter-completeness")
                        .accessibility_id("filter-completeness")
                        .h(super::visual::control_height(40.0))
                        .secondary()
                        .label(format!("完整性：{}", filter.completeness.label()))
                        .semantic_click(
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.findings_browser.cycle_completeness();
                                cx.notify();
                            }),
                        ),
                    in_scroll,
                    cx,
                ),
            )
            .child(
                self.findings_header_reveal.button(
                    "sort-findings",
                    Button::new("sort-findings")
                        .accessibility_id("sort-findings")
                        .h(super::visual::control_height(40.0))
                        .secondary()
                        .label(format!("排序：{}", filter.sort.label()))
                        .semantic_click(
                            true,
                            cx.listener(|this, _, _, cx| {
                                this.findings_browser.cycle_sort();
                                cx.notify();
                            }),
                        ),
                    in_scroll,
                    cx,
                ),
            )
            .into_any_element()
    }

    /// 分页行显示当前匹配数与页码，并限制前后翻页边界。
    fn findings_pagination_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let browser = &self.findings_browser;
        let in_scroll = self.settings.text_scale.is_enlarged();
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
                self.findings_header_reveal.button(
                    "findings-prev",
                    Button::new("findings-prev")
                        .accessibility_id("findings-prev")
                        .h(super::visual::control_height(40.0))
                        .ghost()
                        .label("上一页")
                        .disabled(browser.page_number() == 1)
                        .semantic_click(
                            browser.page_number() != 1,
                            cx.listener(|this, _, _, cx| {
                                this.findings_browser.move_page(-1);
                                cx.notify();
                            }),
                        ),
                    in_scroll,
                    cx,
                ),
            )
            .child(
                self.findings_header_reveal.button(
                    "findings-next",
                    Button::new("findings-next")
                        .accessibility_id("findings-next")
                        .h(super::visual::control_height(40.0))
                        .ghost()
                        .label("下一页")
                        .disabled(browser.page_number() == browser.page_count())
                        .semantic_click(
                            browser.page_number() != browser.page_count(),
                            cx.listener(|this, _, _, cx| {
                                this.findings_browser.move_page(1);
                                cx.notify();
                            }),
                        ),
                    in_scroll,
                    cx,
                ),
            )
            .into_any_element()
    }

    fn finding_browser(&self, cx: &mut Context<Self>) -> AnyElement {
        let live_ids: Vec<_> = self
            .findings_browser
            .page_indices()
            .iter()
            .flat_map(|index| {
                [
                    format!("finding-detail-{index}"),
                    format!("finding-copy-{index}"),
                    format!("finding-preview-{index}"),
                ]
            })
            .collect();
        self.findings_reveal.retain_targets(&live_ids);
        let mut list = v_flex()
            .id("findings-list")
            .role(Role::Group)
            .accessibility_id("findings-list")
            .aria_label("发现项列表")
            .w_full()
            .min_w(px(0.0))
            .gap(px(12.0))
            .flex_1()
            .min_h(px(0.0))
            .pr(px(10.0))
            .pb(px(16.0));
        if !self.findings_browser.filter().query.is_empty() {
            list = list.child(
                v_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .gap(px(8.0))
                    .flex_shrink_0()
                    .child(
                        div()
                            .text_color(muted())
                            .whitespace_normal()
                            .child("已应用搜索："),
                    )
                    .child(selectable_text(
                        "applied-query".to_owned(),
                        self.findings_browser.filter().query.clone(),
                    )),
            );
        }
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
                    let target = self.detail_target(DetailOrigin::Findings, index, cx);
                    let focus = target.focus.clone();
                    let detail_id = format!("finding-detail-{index}");
                    let copy_id = format!("finding-copy-{index}");
                    let preview_id = format!("finding-preview-{index}");
                    let actions = h_flex()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            self.findings_reveal.button_with_focus(
                                &detail_id,
                                &focus,
                                Button::new(format!("finding-{index}"))
                                    .accessibility_id(detail_id.clone())
                                    .accessibility_label(format!(
                                        "查看详情：{}",
                                        super::path_text::PathText::new(&finding.path).text
                                    ))
                                    .ghost()
                                    .h(super::visual::control_height(40.0))
                                    .label("查看详情")
                                    .semantic_click(
                                        true,
                                        cx.listener(move |this, _, window, cx| {
                                            this.open_finding_detail(target.clone(), window, cx)
                                        }),
                                    ),
                                true,
                            ),
                        )
                        .child(self.findings_reveal.button(
                            &copy_id,
                            copy_path_button(copy_id.clone(), finding),
                            true,
                            cx,
                        ))
                        .child(
                            self.findings_reveal.button(
                                &preview_id,
                                Button::new(preview_id.clone())
                                    .accessibility_id(preview_id.clone())
                                    .disabled(self.cleanup_execution.running)
                                    .ghost()
                                    .h(super::visual::control_height(40.0))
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
                        .into_any_element();
                    Some(
                        finding_card_with_actions(
                            finding,
                            "finding",
                            index,
                            self.selected_finding == Some(index),
                            Some(actions),
                            self.settings.text_scale.is_enlarged(),
                        )
                        .flex_shrink_0(),
                    )
                },
            ));
        }
        list.overflow_y_scroll()
            .track_scroll(&self.findings_scroll)
            .vertical_scrollbar(&self.findings_scroll)
            .into_any_element()
    }

    pub(super) fn select_finding_for_detail(
        &mut self,
        index: usize,
    ) -> Option<diskloom_core::Finding> {
        let finding = self.findings.get(index)?.clone();
        self.selected_finding = Some(index);
        Some(finding)
    }

    // A deferred detail request is only valid for the report, page and
    // original finding which were selected when the action was dispatched.
    pub(super) fn finding_detail_request_is_current(
        &self,
        revision: u64,
        page: &str,
        index: usize,
        finding: &diskloom_core::Finding,
    ) -> bool {
        self.usage_snapshot.token() == Some(revision)
            && self.active_page == page
            && self.selected_finding == Some(index)
            && self.findings.get(index) == Some(finding)
    }

    pub(super) fn open_finding_detail(
        &mut self,
        target: DetailTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.detail_target_is_current(&target) || window.has_active_sheet(cx) {
            return;
        }
        let index = target.index();
        let Some(revision) = self.usage_snapshot.token() else {
            return;
        };
        let Some(finding) = self.select_finding_for_detail(index) else {
            return;
        };
        let page = self.active_page.clone();
        let timing = self.scan_timing_labels();
        let report_status = self.scan_phase().label();
        let app = cx.weak_entity();
        #[cfg(feature = "ui-acceptance")]
        let trace = self.acceptance_real_scan;
        #[cfg(feature = "ui-acceptance")]
        if trace {
            eprintln!("P1_S4_DETAIL_REQUEST index={index}");
        }
        cx.notify();

        // Modal focus and the component root layer are changed only after
        // the current pointer/keyboard/native accessibility dispatch has
        // returned. Revalidate the immutable report before opening the sheet.
        window.defer(cx, move |window, cx| {
            let Some(app) = app.upgrade() else {
                return;
            };
            if window.has_active_sheet(cx)
                || !app.read(cx).detail_target_is_current(&target)
                || !app
                    .read(cx)
                    .finding_detail_request_is_current(revision, &page, index, &finding)
            {
                return;
            }
            // GPUI Kit remembers the previously focused handle when opening
            // a sheet. AX and pointer activation do not necessarily focus the
            // opener, so explicitly focus the still-live actual control.
            target.focus.focus(window, cx);
            let scale = app.read(cx).settings.text_scale;
            let sheet_width =
                px(480.0 + 180.0 * (scale.factor() - 1.0)).min(window.viewport_size().width);
            let app = app.downgrade();
            window.open_sheet(cx, move |sheet, _, _| {
                let close_app = app.clone();
                let close_target = target.clone();
                let dismiss_app = app.clone();
                let dismiss_target = target.clone();
                sheet
                    .title(
                        div()
                            .id("finding-detail-heading")
                            .role(Role::Group)
                            .accessibility_id("finding-detail-heading")
                            .aria_label("发现项详情")
                            .self_stretch()
                            .flex()
                            .items_center()
                            .child("发现项详情"),
                    )
                    .size(sheet_width)
                    .on_close(move |_, window, cx| {
                        finish_detail_close(
                            dismiss_app.clone(),
                            dismiss_target.clone(),
                            window,
                            cx,
                        );
                    })
                    .footer(
                        h_flex()
                            .id("finding-detail-actions")
                            .role(Role::Group)
                            .accessibility_id("finding-detail-actions")
                            .aria_label("详情操作")
                            .w_full()
                            .min_w(px(0.0))
                            .flex_shrink_0()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                Button::new("close-finding-detail")
                                    .accessibility_id("close-finding-detail")
                                    .secondary()
                                    .h(super::visual::control_height(40.0))
                                    .label("关闭详情")
                                    .semantic_click(true, move |_, window, cx| {
                                        let app = close_app.clone();
                                        let target = close_target.clone();
                                        // Finish AX dispatch before removing its listener.
                                        window.defer(cx, move |window, cx| {
                                            if window.has_active_sheet(cx) {
                                                window.close_sheet(cx);
                                                window.refresh();
                                                finish_detail_close(app, target, window, cx);
                                            }
                                        });
                                    }),
                            )
                            .child(
                                copy_path_button("sheet-copy-path".to_owned(), &finding)
                                    .secondary(),
                            ),
                    )
                    .child(
                        finding_card(&finding, "sheet", index, false)
                            .id("finding-detail-sheet")
                            .role(Role::Group)
                            .accessibility_id("finding-detail-sheet")
                            .aria_label("发现项详情")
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
                            .children(timing.iter().cloned().map(|line| {
                                div().text_color(muted()).whitespace_normal().child(line)
                            }))
                            .child(
                                div()
                                    .id("finding-detail-body-end")
                                    .role(Role::Group)
                                    .accessibility_id("finding-detail-body-end")
                                    .aria_label("此处为报告快照，不是实时文件状态。")
                                    .text_color(muted())
                                    .whitespace_normal()
                                    .child("此处为报告快照，不是实时文件状态。"),
                            ),
                    )
            });
            window.refresh();
            // Diagnostics are restricted to the explicit real-scan QA
            // fixture and contain no paths, file contents or bookmark bytes.
            #[cfg(feature = "ui-acceptance")]
            if trace {
                eprintln!("P1_S4_DETAIL_OPEN active={}", window.has_active_sheet(cx));
                window.on_next_frame(|window, cx| {
                    let tree = window.debug_a11y_tree_json();
                    eprintln!(
                        "P1_S4_DETAIL_FRAME active={} group={} copy={}",
                        window.has_active_sheet(cx),
                        tree.as_ref()
                            .is_some_and(|s| s.contains("finding-detail-sheet")),
                        tree.as_ref().is_some_and(|s| s.contains("sheet-copy-path")),
                    );
                });
            }
        });
    }
}
