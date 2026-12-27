//! GPUI 窗口框架、原型左侧导航和全局任务状态。

use gpui_kit::assets::IconName;
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::{
    Icon, Selectable as _,
    button::{Button, ButtonCustomVariant, ButtonVariants as _},
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, PathBuilder, Render, Styled, Window, canvas as drawing_canvas, div,
    linear_color_stop, linear_gradient, point, px, rgb,
};

use super::semantic_button::SemanticClick;

use super::visual::{text_at_base, text_primary};
use super::{DiskloomApp, border, brand_cyan, canvas, muted, success, surface, warning};

// macOS 的标题栏覆盖客户区。其他平台仍使用各自的原生窗口边框。
const TOP_INSET: f32 = if cfg!(target_os = "macos") { 39.0 } else { 0.0 };

pub(super) const NAV_ITEMS: [(&str, &str, IconName); 6] = [
    ("overview", "概览", IconName::House),
    ("scan", "扫描", IconName::Search),
    ("findings", "发现项", IconName::Layers),
    ("cleanup", "清理预览", IconName::Sparkles),
    ("activity", "活动", IconName::Activity),
    ("settings", "设置", IconName::Settings),
];

impl Render for DiskloomApp {
    /// 保留原生窗口控制，将页面与固定导航放在同一内容层。
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_settings(cx);
        self.ensure_volumes(cx);
        self.ensure_findings_browser(window, cx);
        self.sync_cleanup_preview_reveal();
        #[cfg(all(feature = "mas-sandbox", target_os = "macos"))]
        if self.settings.initialized && !self.settings.busy {
            self.ensure_authorization(cx);
        }
        let viewport = window.viewport_size();
        let compact = self
            .settings
            .text_scale
            .compact_layout(viewport.width.as_f32(), viewport.height.as_f32());
        #[cfg(feature = "ui-acceptance")]
        if self.acceptance_real_scan {
            super::acceptance::trace_matrix_viewport(window, compact, self.settings.text_scale);
        }
        self.sync_usage_browser(compact, cx);
        // The scan viewport is page-local; do not retain a stale body offset
        // after leaving it or changing text size on the settings page.
        if self.active_page != "scan" {
            self.scan_reveal.leave();
            if self.scan_reveal.scroll.offset() != point(px(0.0), px(0.0)) {
                self.scan_reveal.scroll.set_offset(point(px(0.0), px(0.0)));
            }
        }
        if self.active_page != "overview" {
            self.overview_reveal.leave();
            if self.overview_reveal.scroll.offset() != point(px(0.0), px(0.0)) {
                self.overview_reveal
                    .scroll
                    .set_offset(point(px(0.0), px(0.0)));
            }
        }
        if self.active_page != "settings" {
            self.settings_reveal.leave();
        }
        if self.active_page != "findings" {
            self.findings_reveal.leave();
            self.findings_header_reveal.leave();
            if self.findings_header_reveal.scroll.offset() != point(px(0.0), px(0.0)) {
                self.findings_header_reveal
                    .scroll
                    .set_offset(point(px(0.0), px(0.0)));
            }
        }
        self.detail_focus.begin_frame();
        let content = self.page_content(compact, cx);
        if self.active_page == "settings" {
            self.settings_reveal.bind("settings", window, cx);
        } else if self.active_page == "scan" {
            self.scan_reveal.bind("scan", window, cx);
        } else if self.active_page == "overview" {
            self.overview_reveal.bind("overview", window, cx);
        } else if self.active_page == "findings" {
            self.findings_reveal.bind("findings", window, cx);
            self.findings_header_reveal.bind("findings", window, cx);
        } else if self.cleanup_preview_active() {
            self.cleanup_preview_reveal.bind("cleanup", window, cx);
        }
        self.detail_focus.finish_frame();
        h_flex()
            .size_full()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .overflow_hidden()
            .items_stretch()
            .bg(canvas())
            .text_color(text_primary())
            .text_size(text_at_base(14.0))
            // Handle row arrows before nested scroll controls can consume
            // them. The handler requires the actual current detail-button
            // focus, so input fields and other controls retain their keys.
            .capture_key_down(cx.listener(Self::findings_key_down))
            .capture_key_down(cx.listener(Self::usage_key_down))
            .on_key_down(cx.listener(Self::handle_escape))
            .child(sidebar(self, compact, cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .h_full()
                    .pt(px(TOP_INSET))
                    .overflow_hidden()
                    .child(content)
                    .children((self.active_page != "overview").then(|| status_bar(self))),
            )
    }
}

impl DiskloomApp {
    fn handle_escape(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key != "escape" {
            return;
        }
        if window.has_active_sheet(cx) {
            window.close_sheet(cx);
        } else if self.active_page == "activity" && self.clear_activity_confirm.is_some() {
            self.clear_activity_confirm = None;
            cx.notify();
        } else if self.cleanup_execution_is_active() {
            self.cancel_cleanup_execution();
            cx.notify();
        } else if self.active_page == "cleanup"
            && self.cleanup_review.plan.is_some()
            && !self.cleanup_review.confirmed
        {
            self.cancel_cleanup_review();
            cx.notify();
        } else if self.can_request_cancel() {
            self.cancel_scan(cx);
        } else {
            return;
        }
        window.refresh();
        cx.stop_propagation();
    }
}

fn sidebar(app: &DiskloomApp, compact: bool, cx: &mut Context<DiskloomApp>) -> Div {
    v_flex()
        .w(px(app.settings.text_scale.sidebar_width(compact)))
        .h_full()
        .flex_shrink_0()
        .pt(px(TOP_INSET))
        .px(px(12.0))
        .gap(px(4.0))
        .bg(surface())
        .border_r_1()
        .border_color(rgb(0x2C323D))
        .child(brand(compact))
        .children(NAV_ITEMS.map(|(key, label, icon)| {
            v_flex()
                .children((key == "settings").then(|| {
                    div()
                        .mx(px(4.0))
                        .mt(px(8.0))
                        .mb(px(6.0))
                        .border_t_1()
                        .border_color(border())
                }))
                .child(nav_button(
                    key,
                    label,
                    icon,
                    app.active_page == key,
                    app.settings.text_scale,
                    cx,
                ))
        }))
}

fn brand(compact: bool) -> Div {
    h_flex()
        .min_h(px(70.0))
        .mb(px(10.0))
        .px(px(8.0))
        .gap(px(11.0))
        .items_center()
        .child(brand_mark())
        .child(
            v_flex()
                .min_w(px(0.0))
                .gap(px(3.0))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(text_at_base(if compact { 18.0 } else { 22.0 }))
                        .whitespace_nowrap()
                        .child(super::PRODUCT_NAME),
                )
                .child(
                    div()
                        .text_size(text_at_base(12.0))
                        .text_color(muted())
                        .whitespace_normal()
                        .child(if compact {
                            "本地磁盘分析"
                        } else {
                            "本地磁盘分析与安全清理"
                        }),
                ),
        )
}

/// 使用原型中的三层轮廓绘制小尺寸品牌图标。
fn brand_mark() -> impl IntoElement {
    drawing_canvas(
        |_, _, _| (),
        |bounds, (), window, _| {
            for (y, top, bottom) in [
                (21.0, 0x2F9AF1, 0x0570CC),
                (14.0, 0x31DAF4, 0x078ED5),
                (7.0, 0x48F2EB, 0x09BADD),
            ] {
                let mut layer = PathBuilder::fill();
                let at =
                    |x: f32, dy: f32| point(bounds.origin.x + px(x), bounds.origin.y + px(y + dy));
                layer.move_to(at(16.0, -6.0));
                layer.line_to(at(31.0, 2.0));
                layer.line_to(at(31.0, 5.0));
                layer.line_to(at(16.0, 13.0));
                layer.line_to(at(1.0, 5.0));
                layer.line_to(at(1.0, 2.0));
                layer.close();
                if let Ok(path) = layer.build() {
                    window.paint_path(
                        path,
                        linear_gradient(
                            180.0,
                            linear_color_stop(rgb(top), 0.0),
                            linear_color_stop(rgb(bottom), 1.0),
                        ),
                    );
                }
            }
        },
    )
    .w(px(32.0))
    .h(px(35.0))
    .flex_shrink_0()
}

/// 保留 GPUI 按钮的焦点、键盘操作和辅助功能名称。
fn nav_button(
    key: &'static str,
    label: &'static str,
    icon: IconName,
    selected: bool,
    scale: super::text_scale::TextScale,
    cx: &mut Context<DiskloomApp>,
) -> Button {
    let id = format!("nav-{key}");
    Button::new(id.clone())
        .accessibility_id(id)
        .accessibility_label(label)
        .custom(
            ButtonCustomVariant::new(cx)
                .foreground(text_primary().into())
                .hover(rgb(0x303744).into())
                .active(rgb(0x195AC3).into()),
        )
        .selected(selected)
        .w_full()
        .h(px(scale.nav_height()))
        .px(px(13.0))
        .child(
            h_flex()
                .flex_1()
                .min_w(px(0.0))
                .items_center()
                .gap(px(13.0))
                .child(Icon::new(icon).size(px(20.0)))
                .child(div().text_size(text_at_base(14.0)).child(label)),
        )
        .semantic_click(
            true,
            cx.listener(move |app, _, _, cx| {
                #[cfg(feature = "ui-acceptance")]
                if app.acceptance_real_scan {
                    eprintln!("P1_S4_NAV from={} to={key}", app.active_page);
                }
                app.active_page = key.to_owned();
                app.clear_activity_confirm = None;
                cx.notify();
            }),
        )
}

/// 概览与其他页面共用安全状态，执行清理期间显示写入状态。
pub(super) fn safety_badge(app: &DiskloomApp) -> Div {
    let (icon, title, tint, fill, outline) = if app.cleanup_execution_is_active() {
        (
            IconName::Activity,
            "正在执行清理",
            warning(),
            0x3C2E20,
            0x654824,
        )
    } else if app.acceptance_fixture {
        (
            IconName::ShieldCheck,
            if app.acceptance_real_scan {
                "实扫验收 · 只读"
            } else {
                "合成验收 · 只读"
            },
            warning(),
            0x3C2E20,
            0x654824,
        )
    } else {
        let label = if app.active_page == "overview" {
            "只读 · 安全"
        } else {
            "默认只读 · 写入需确认"
        };
        (IconName::ShieldCheck, label, success(), 0x1E3328, 0x304E39)
    };
    h_flex()
        .items_center()
        .flex_shrink_0()
        .gap(px(7.0))
        .px(px(12.0))
        .py(px(6.0))
        .rounded_full()
        .border_1()
        .border_color(rgb(outline))
        .bg(rgb(fill))
        .text_color(tint)
        .text_size(text_at_base(13.0))
        .child(Icon::new(icon).size(px(16.0)))
        .child(div().whitespace_nowrap().child(title))
}

fn status_bar(app: &DiskloomApp) -> AnyElement {
    #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
    let task_status = if app.background_busy() {
        app.background_status()
    } else {
        app.status.as_str()
    };
    #[cfg(not(all(target_os = "macos", not(feature = "mas-sandbox"))))]
    let task_status = app.status.as_str();
    let color = if app.scan_failed || app.cancel_requested {
        warning()
    } else if app.scanning {
        brand_cyan()
    } else {
        muted()
    };
    // Long task/error text must not consume all available height. Keep
    // the safety indicator outside the scrollable status text at large sizes.
    if app.settings.text_scale.is_enlarged() {
        return v_flex()
            .flex_shrink_0()
            .w_full()
            .min_w(px(0.0))
            .gap(px(4.0))
            .px(px(16.0))
            .py(px(6.0))
            .border_t_1()
            .border_color(border())
            .text_size(text_at_base(12.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .max_h(px(64.0))
                    .whitespace_normal()
                    .text_color(color)
                    .child(task_status.to_owned())
                    .overflow_y_scrollbar()
                    .id("scaled-task-status"),
            )
            .child(
                h_flex()
                    .w_full()
                    .min_w(px(0.0))
                    .flex_wrap()
                    .gap(px(6.0))
                    .items_center()
                    .children((app.entries > 0 || app.warnings > 0).then(|| {
                        div().whitespace_normal().text_color(muted()).child(format!(
                            "已检查 {} 项 · 警告 {} 条",
                            app.entries, app.warnings
                        ))
                    }))
                    .child(safety_badge(app)),
            )
            .into_any_element();
    }
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(14.0))
        .px(px(24.0))
        .py(px(8.0))
        .border_t_1()
        .border_color(border())
        .text_size(text_at_base(12.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .whitespace_normal()
                .text_color(color)
                .child(task_status.to_owned()),
        )
        .children((app.entries > 0 || app.warnings > 0).then(|| {
            div().flex_shrink_0().text_color(muted()).child(format!(
                "已检查 {} 项 · 警告 {} 条",
                app.entries, app.warnings
            ))
        }))
        .child(safety_badge(app))
        .into_any_element()
}
