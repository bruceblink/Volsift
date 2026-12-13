//! 从原型提取的画布、控件和文字配色，供所有页面共享。

use gpui_kit::component::{Theme, ThemeMode, ThemeToken};
use gpui_kit::{
    App, Background, Div, FontWeight, Rems, Rgba, Styled, div, linear_color_stop, linear_gradient,
    px, rgb,
};

use super::text_scale::TextScale;

/// The default typography baseline in logical pixels. GPUI Kit's root
/// uses the theme font size as its REM unit. Keep product-specific text
/// relative to this baseline, not to the physical display's DPI.
const BASE_FONT_PX: f32 = 16.0;

/// Express an existing 100% font size in REM units without changing its
/// default logical size. The later text-scale setting will change the
/// theme baseline; all these text roles then inherit the same scale.
pub(super) fn text_at_base(logical_px: f32) -> Rems {
    Rems(logical_px / BASE_FONT_PX)
}

/// Shared information hierarchy, relative to the user's text-scale setting.
/// Weight and position distinguish function names from explanatory text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum TextRole {
    Page,
    Section,
    Field,
    Value,
    Metric,
    Description,
}

impl TextRole {
    fn base_px(self) -> f32 {
        match self {
            Self::Page => 28.0,
            Self::Section => 18.0,
            Self::Field => 14.0,
            Self::Value => 16.0,
            Self::Metric => 22.0,
            Self::Description => 13.0,
        }
    }

    pub(super) fn element(self) -> Div {
        div()
            .min_w(px(0.0))
            .whitespace_normal()
            .text_size(text_at_base(self.base_px()))
            .font_weight(if self == Self::Description {
                FontWeight::NORMAL
            } else {
                FontWeight::SEMIBOLD
            })
            .text_color(if self == Self::Description {
                muted()
            } else {
                text_primary()
            })
    }
}

/// Preserve 100% control geometry while allowing text-bearing controls to
/// grow with the shared REM unit. Do not scale charts or monitor DPI.
pub(super) fn control_height(logical_px: f32) -> Rems {
    text_at_base(logical_px)
}

pub(super) fn apply_text_scale(scale: TextScale, cx: &mut App) {
    let font_size = px(BASE_FONT_PX * scale.factor());
    if Theme::global(cx).font_size != font_size {
        Theme::update(cx, |theme| theme.font_size = font_size);
    }
}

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
        theme.font_size = px(BASE_FONT_PX);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_roles_keep_a_distinct_hierarchy_at_every_supported_scale() {
        let roles = [
            TextRole::Page,
            TextRole::Metric,
            TextRole::Section,
            TextRole::Value,
            TextRole::Field,
            TextRole::Description,
        ];
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            for pair in roles.windows(2) {
                let larger = text_at_base(pair[0].base_px()).to_pixels(px(BASE_FONT_PX * scale));
                let smaller = text_at_base(pair[1].base_px()).to_pixels(px(BASE_FONT_PX * scale));
                assert!(larger > smaller);
            }
        }
    }

    #[test]
    fn relative_text_preserves_baseline_and_scales_without_dpi_changes() {
        for base_px in [12.0, 13.0, 14.0, 18.0, 22.0, 26.0, 32.0] {
            for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
                let actual = text_at_base(base_px).to_pixels(px(BASE_FONT_PX * scale));
                assert_eq!(actual, px(base_px * scale));
            }
        }
    }
}
