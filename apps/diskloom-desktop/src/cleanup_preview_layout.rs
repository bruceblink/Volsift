//! 清理预览的滚动区域和焦点生命周期。

use gpui_kit::component::{button::Button, scroll::ScrollableElement, v_flex};
use gpui_kit::{
    AnyElement, Context, Div, InteractiveElement, IntoElement, ParentElement, Role,
    StatefulInteractiveElement, Styled, point, px,
};

use super::visual::TextRole;
use super::{DiskloomApp, canvas};

impl DiskloomApp {
    /// 复核和独立执行确认使用各自原有的滚动区域。
    pub(super) fn cleanup_preview_active(&self) -> bool {
        let active = self.active_page == "cleanup" && self.cleanup_review.plan.is_none();
        #[cfg(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        ))]
        {
            active && self.cleanup_execution.direct.confirmation.is_none()
        }
        #[cfg(not(all(
            any(target_os = "linux", target_os = "macos"),
            not(feature = "mas-sandbox")
        )))]
        active
    }

    /// 清单版本、页码或筛选变化时，清除上一视图的滚动位置。
    pub(super) fn sync_cleanup_preview_reveal(&mut self) {
        let key = self.cleanup_preview_active().then_some((
            self.cleanup_review.revision,
            self.cleanup_review.page,
            self.cleanup_review.selected_only,
        ));
        if key != self.cleanup_preview_key {
            if key.is_none() {
                self.cleanup_preview_reveal.leave();
            }
            let origin = point(px(0.0), px(0.0));
            if self.cleanup_preview_reveal.scroll.offset() != origin {
                self.cleanup_preview_reveal.scroll.set_offset(origin);
            }
            self.cleanup_preview_key = key;
        }
        if key.is_some() {
            let mut ids: Vec<String> = [
                "cleanup-destination-0",
                "cleanup-destination-1",
                "cleanup-show-all",
                "cleanup-show-selected",
                "begin-cleanup-review",
                "clear-cleanup-selection",
                "cleanup-prev",
                "cleanup-next",
                "load-direct-history",
                "cleanup-cancel-scan",
                "cancel-cleanup-execution",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect();
            if self.summary_report() {
                ids.push("artifact-measure-scope".to_owned());
            }
            for index in self.cleanup_page_indices() {
                ids.push(format!("cleanup-item-{index}"));
                ids.push(format!("cleanup-copy-{index}"));
            }
            self.cleanup_preview_reveal.retain_targets(&ids);
        }
    }

    pub(super) fn cleanup_preview_button(
        &self,
        id: &str,
        button: Button,
        in_scroll: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.cleanup_preview_active() {
            self.cleanup_preview_reveal
                .button(id, button, in_scroll, cx)
                .into_any_element()
        } else {
            button.into_any_element()
        }
    }

    /// 放大文字时标题和操作随正文滚动，普通文字时保持标题和操作固定。
    pub(super) fn cleanup_preview_panel(&self, body: Div, controls: Div) -> AnyElement {
        let controls = v_flex()
            .id("cleanup-preview-actions")
            .role(Role::Group)
            .accessibility_id("cleanup-preview-actions")
            .aria_label("清理预览操作")
            .w_full()
            .min_w(px(0.0))
            .flex_shrink_0()
            .child(controls);
        let mut header = Some(
            v_flex()
                .w_full()
                .min_w(px(0.0))
                .flex_shrink_0()
                .gap(px(10.0))
                .child(TextRole::Page.element().flex_shrink_0().child("清理预览"))
                .child(TextRole::Description.element().flex_shrink_0().child(if self.summary_report() {
                    "目录汇总仅供浏览。历史收据与恢复仍可独立查看。"
                } else {
                    "选择候选目录并复核后，执行按钮会再次检查实时身份。成功移动的条目会保存收据，并要求重新扫描。"
                }))
                .child(controls),
        );
        let enlarged = self.settings.text_scale.is_enlarged();
        let scrolling_header = if enlarged { header.take() } else { None };
        let content = v_flex()
            .w_full()
            .min_w(px(0.0))
            .flex_shrink_0()
            .gap(px(10.0))
            .children(scrolling_header)
            .child(body);
        let viewport = v_flex()
            .id("cleanup-preview-scroll")
            .role(Role::Group)
            .accessibility_id("cleanup-preview-scroll")
            .aria_label("清理预览滚动区域")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .min_w(px(0.0))
            .pr(px(if enlarged { 8.0 } else { 10.0 }))
            .pb(px(16.0))
            .overflow_y_scroll()
            .track_scroll(&self.cleanup_preview_reveal.scroll)
            .child(content)
            .vertical_scrollbar(&self.cleanup_preview_reveal.scroll);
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
        page.children(header).child(viewport).into_any_element()
    }
}
