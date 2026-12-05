//! GPUI Kit 窗口布局和全局导航。

use gpui_kit::assets::IconName;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::{
    Disableable as _, Icon, Selectable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    Context, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, Styled, Window,
    div, px, rgb,
};

use super::{DiskloomApp, NAV_ITEMS, border, brand_cyan, canvas, muted, success, surface, warning};

impl Render for DiskloomApp {
    /// 保留全局状态和导航，为当前页面分配可滚动的剩余空间。
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_volumes(cx);
        self.ensure_findings_browser(window, cx);
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        self.ensure_authorization(cx);
        let viewport = window.viewport_size();
        let compact = viewport.width < px(1200.0) || viewport.height < px(760.0);
        let active_page = self.active_page.clone();
        let sidebar = v_flex()
            .w(px(if compact { 176.0 } else { 224.0 }))
            .flex_shrink_0()
            .h_full()
            .p(px(16.0))
            .gap(px(8.0))
            .bg(surface())
            .border_r_1()
            .border_color(border())
            .child(
                h_flex()
                    .gap(px(10.0))
                    .items_center()
                    .p(px(8.0))
                    .child(Icon::new(IconName::LayoutDashboard).text_color(brand_cyan()))
                    .child(
                        v_flex()
                            .min_w(px(0.0))
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .child("Diskloom"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(muted())
                                    .whitespace_normal()
                                    .child("本地磁盘分析"),
                            ),
                    ),
            )
            .children(NAV_ITEMS.into_iter().map(|(key, label)| {
                let icon = match key {
                    "overview" => IconName::ChartPie,
                    "scan" => IconName::Search,
                    "findings" => IconName::Folder,
                    "cleanup" => IconName::Inbox,
                    "activity" => IconName::FileText,
                    _ => IconName::Settings,
                };
                let key = key.to_owned();
                let selected = active_page == key;
                Button::new(format!("nav-{key}"))
                    .custom(
                        ButtonCustomVariant::new(cx)
                            .foreground(rgb(0xF6F8FB).into())
                            .hover(rgb(0x26354D).into())
                            .active(rgb(0x2563BE).into()),
                    )
                    .h(px(44.0))
                    .selected(selected)
                    .icon(icon)
                    .label(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_page = key.clone();
                        this.clear_activity_confirm = false;
                        cx.notify();
                    }))
            }));
        v_flex()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .bg(canvas())
            .text_color(rgb(0xF6F8FB))
            .text_size(px(14.0))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    if window.has_active_sheet(cx) {
                        window.close_sheet(cx);
                    } else if this.active_page == "cleanup"
                        && this.cleanup_review.plan.is_some()
                        && !this.cleanup_review.confirmed
                    {
                        this.cancel_cleanup_review();
                        cx.notify();
                    } else {
                        this.cancel_scan(cx);
                    }
                    window.refresh();
                    cx.stop_propagation();
                }
            }))
            .child(header(self, cx))
            .child(status_bar(self))
            .child(
                h_flex()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.0))
                    .items_stretch()
                    .child(sidebar)
                    .child(self.page_content(compact, cx)),
            )
    }
}

/// 卷按钮只切换容量信息，不改变用户授权的扫描目录。
fn header(app: &DiskloomApp, cx: &mut Context<DiskloomApp>) -> impl IntoElement {
    h_flex()
        .min_h(px(56.0))
        .flex_shrink_0()
        .px(px(20.0))
        .py(px(8.0))
        .gap(px(14.0))
        .border_b_1()
        .border_color(border())
        .child(
            div()
                .text_lg()
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .child("Diskloom"),
        )
        .children(
            app.acceptance_fixture
                .then(|| div().text_color(warning()).child("UI 验收夹具 · 合成数据")),
        )
        .child(
            div()
                .flex_1()
                .text_color(muted())
                .child(if cfg!(feature = "mas-sandbox") {
                    "书签授权模式"
                } else {
                    "本地磁盘分析"
                }),
        )
        .child(
            Button::new("header-volume")
                .ghost()
                .disabled(!app.can_cycle_volume())
                .label("切换容量显示卷")
                .on_click(cx.listener(|this, _, _, cx| this.cycle_volume(cx))),
        )
        .child(
            div()
                .text_color(if app.cleanup_execution_is_active() {
                    warning()
                } else {
                    success()
                })
                .child(if app.cleanup_execution_is_active() {
                    "正在执行清理"
                } else {
                    "默认只读 · 写入需确认"
                }),
        )
}

/// 任何页面都能看到扫描失败、取消与部分完成的原因。
fn status_bar(app: &DiskloomApp) -> impl IntoElement {
    let color = if app.scan_failed || app.cancel_requested {
        warning()
    } else if app.scanning {
        brand_cyan()
    } else {
        muted()
    };
    h_flex()
        .flex_shrink_0()
        .items_start()
        .gap(px(16.0))
        .px(px(20.0))
        .py(px(10.0))
        .border_b_1()
        .border_color(border())
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .whitespace_normal()
                .text_color(color)
                .child(app.status.clone()),
        )
        .child(div().flex_shrink_0().text_color(muted()).child(format!(
            "已检查 {} 项 · 警告 {} 条",
            app.entries, app.warnings
        )))
}
