//! GPUI Kit 窗口布局和全局导航。

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::{
    Disableable as _, Selectable as _,
    button::{Button, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    Context, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, Styled, Window,
    div, px,
};

use super::{DiskloomApp, NAV_ITEMS, border, canvas, muted, surface};

impl Render for DiskloomApp {
    /// 组合顶部状态栏、左侧导航和当前页面。
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_volumes(cx);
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
        v_flex()
            .size_full()
            .bg(canvas())
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.cancel_scan(cx);
                    window.close_sheet(cx);
                }
            }))
            .child(header(self, cx))
            .child(
                h_flex()
                    .flex_1()
                    .child(sidebar)
                    .child(self.page_content(cx)),
            )
    }
}

/// 顶部栏固定显示产品名、卷选择器占位和只读状态。
fn header(app: &DiskloomApp, cx: &mut Context<DiskloomApp>) -> impl IntoElement {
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
            Button::new("header-volume")
                .ghost()
                .disabled(app.scanning || app.volumes.is_empty())
                .label(app.volume_label())
                .on_click(cx.listener(|this, _, _, cx| this.cycle_volume(cx))),
        )
        .child(div().text_color(muted()).child("✓ 只读 · 安全"))
}
