//! 发现项详情抽屉及关闭后的焦点恢复。
use super::*;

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
        let trace = crate::semantic_button::trace_enabled();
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
        crate::semantic_button::refresh_native_frame(window, cx);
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
    pub(crate) fn select_finding_for_detail(
        &mut self,
        index: usize,
    ) -> Option<diskloom_core::Finding> {
        let finding = self.findings.get(index)?.clone();
        self.selected_finding = Some(index);
        Some(finding)
    }

    // A deferred detail request is only valid for the report, page and
    // original finding which were selected when the action was dispatched.
    pub(crate) fn finding_detail_request_is_current(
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

    pub(crate) fn open_finding_detail(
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
        let artifact_source = self.artifact_source(index);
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
                    .footer(detail_actions(close_app, close_target, &finding))
                    .child(detail_body(
                        &finding,
                        index,
                        artifact_source.as_deref(),
                        &timing,
                        report_status,
                    ))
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

fn detail_actions(
    close_app: WeakEntity<DiskloomApp>,
    close_target: DetailTarget,
    finding: &diskloom_core::Finding,
) -> AnyElement {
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
                .h(crate::visual::control_height(40.0))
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
        .child(copy_path_button("sheet-copy-path".to_owned(), finding).secondary())
        .into_any_element()
}

fn detail_body(
    finding: &diskloom_core::Finding,
    index: usize,
    artifact_source: Option<&str>,
    timing: &[String],
    report_status: &str,
) -> AnyElement {
    finding_card(finding, "sheet", index, false)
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
        .children(artifact_source.map(|source| {
            div()
                .text_color(muted())
                .whitespace_normal()
                .child(source.to_owned())
        }))
        .children(
            timing
                .iter()
                .cloned()
                .map(|line| div().text_color(muted()).whitespace_normal().child(line)),
        )
        .child(
            div()
                .id("finding-detail-body-end")
                .role(Role::Group)
                .accessibility_id("finding-detail-body-end")
                .aria_label("此处为报告快照，不是实时文件状态。")
                .text_color(muted())
                .whitespace_normal()
                .child("此处为报告快照，不是实时文件状态。"),
        )
        .into_any_element()
}
