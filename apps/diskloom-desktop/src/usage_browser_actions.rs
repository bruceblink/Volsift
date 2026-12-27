//! 目录浏览的键盘、焦点和导航状态。
use super::*;

impl DiskloomApp {
    pub(crate) fn sync_usage_browser(&mut self, compact: bool, cx: &mut Context<Self>) {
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

    pub(super) fn usage_context(&self, token: ViewToken) -> Option<Arc<DiskUsageTree>> {
        if self.active_page != "overview" || !self.usage_browser.matches(token) {
            return None;
        }
        let snapshot = self.usage_snapshot()?;
        (snapshot.report_version == token.version).then(|| Arc::clone(&snapshot.tree))
    }

    pub(super) fn usage_scroll_to_selected(&mut self, tree: &DiskUsageTree) {
        if let Some(row) = self.usage_browser.selected_page_row(tree) {
            self.usage_list_scroll.scroll_to_item(row);
        } else {
            self.usage_list_scroll = gpui_kit::ScrollHandle::new();
        }
    }

    pub(super) fn usage_focus_keyboard(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = &self.usage_focus_handle {
            handle.focus(window, cx);
        }
    }

    pub(crate) fn usage_chart_hover(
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

    pub(crate) fn usage_leave(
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

    pub(crate) fn usage_chart_click(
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

    pub(super) fn usage_activate(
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

    pub(crate) fn usage_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.keystroke.modifiers.modified() {
            self.usage_command(event.keystroke.key.as_str(), window, cx);
        }
    }

    pub(super) fn usage_open_selection(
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

    pub(super) fn usage_command(
        &mut self,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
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
        if crate::semantic_button::trace_enabled() {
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
                    crate::semantic_button::refresh_native_frame(window, cx);
                });
            }
        }
        true
    }
}
