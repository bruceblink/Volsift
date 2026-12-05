//! 从原型提取的画布、控件和文字配色，供所有页面共享。

use gpui_kit::component::{Theme, ThemeMode, ThemeToken};
use gpui_kit::{App, Background, Rgba, linear_color_stop, linear_gradient, px, rgb};

pub(super) fn canvas() -> Rgba {
    rgb(0x171A20)
}

pub(super) fn surface() -> Rgba {
    rgb(0x21252E)
}

pub(super) fn surface_raised() -> Rgba {
    rgb(0x282D36)
}

pub(super) fn text_primary() -> Rgba {
    rgb(0xF4F6FA)
}

pub(super) fn muted() -> Rgba {
    rgb(0xB3BBC9)
}

pub(super) fn border() -> Rgba {
    rgb(0x373E49)
}

pub(super) fn brand_cyan() -> Rgba {
    rgb(0x0DE3EF)
}

pub(super) fn brand_lime() -> Rgba {
    rgb(0xADF761)
}

pub(super) fn success() -> Rgba {
    rgb(0x8AEE8C)
}

pub(super) fn warning() -> Rgba {
    rgb(0xF4B64B)
}

/// 应用配色同时用于 GPUI 控件、滚动条和详情抽屉。
pub fn configure_theme(cx: &mut App) {
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |theme| {
        theme.radius = px(10.0);
        theme.background = canvas().into();
        theme.foreground = text_primary().into();
        theme.muted = surface().into();
        theme.muted_foreground = muted().into();
        theme.border = border().into();
        theme.input = border().into();
        theme.popover = surface().into();
        theme.popover_foreground = text_primary().into();
        theme.accent = surface_raised().into();
        theme.accent_foreground = text_primary().into();
        theme.secondary = surface_raised().into();
        theme.secondary_foreground = text_primary().into();
        theme.secondary_hover = rgb(0x353C48).into();
        theme.secondary_active = rgb(0x39414E).into();
        theme.button_secondary = theme.secondary;
        theme.button_secondary_foreground = theme.secondary_foreground;
        theme.button_secondary_hover = theme.secondary_hover;
        theme.button_secondary_active = theme.secondary_active;
        theme.primary = rgb(0x1467E8).into();
        theme.primary_hover = rgb(0x2575EF).into();
        theme.primary_active = rgb(0x145AC9).into();
        theme.primary_foreground = text_primary().into();
        theme.tokens.button_primary = ThemeToken::new(
            theme.primary,
            linear_gradient(
                180.0,
                linear_color_stop(rgb(0x2676EF), 0.0),
                linear_color_stop(rgb(0x0960DB), 1.0),
            ),
        );
        theme.button_primary_hover = theme.primary_hover;
        theme.button_primary_active = theme.primary_active;
        theme.button_primary_foreground = theme.primary_foreground;
        theme.ring = rgb(0x6AA8FF).into();
        theme.scrollbar_thumb = rgb(0x505967).into();
        theme.scrollbar_thumb_hover = rgb(0x646E7E).into();
    });
}

/// 容量图和已用进度条共用从青色到浅绿的渐变。
pub(super) fn capacity_gradient(angle: f32) -> Background {
    linear_gradient(
        angle,
        linear_color_stop(brand_cyan(), 0.0),
        linear_color_stop(brand_lime(), 1.0),
    )
}
