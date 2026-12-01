//! GPUI Kit 窗口布局和全局导航。

use gpui_kit::component::{
    Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{Context, IntoElement, ParentElement, Render, Styled, Window, div, px};

use super::{DiskloomApp, NAV_ITEMS, border, canvas, muted, surface, surface_raised};

impl Render for DiskloomApp {
    /// 组合顶部状态栏、左侧导航和当前页面。
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active_page = self.active_page.clone();
        let sidebar = v_flex()
            .w(px(224.0))
            .h_full()
            .p(px(16.0))
            .gap(px(8.0))
            .bg(surface())
            .children(NAV_ITEMS.into_iter().map(|(key, label)| {
                let key = key.to_owned();
                let selected = active_page == key;
                Button::new(format!("nav-{key}"))
                    .ghost()
                    .selected(selected)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_page = key.clone();
                        cx.notify();
                    }))
            }));
        v_flex().size_full().bg(canvas()).child(header()).child(
            h_flex()
                .flex_1()
                .child(sidebar)
                .child(self.page_content(cx)),
        )
    }
}

/// 顶部栏固定显示产品名、卷选择器占位和只读状态。
fn header() -> impl IntoElement {
    h_flex()
        .h(px(56.0))
        .px(px(20.0))
        .items_center()
        .gap(px(10.0))
        .border_b_1()
        .border_color(border())
        .child(
            div()
                .text_lg()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child("◈  Diskloom"),
        )
        .child(div().flex_1())
        .child(
            div()
                .px(px(12.0))
                .py(px(8.0))
                .rounded(px(8.0))
                .bg(surface_raised())
                .child("Macintosh HD · APFS"),
        )
        .child(div().text_color(muted()).child("✓ 只读 · 安全"))
}
