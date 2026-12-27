//! GPUI rendering of the report-local sunburst; no filesystem access.
use gpui_kit::StatefulInteractiveElement;
use std::{cell::RefCell, f64::consts::TAU, rc::Rc};

use diskloom_core::usage::TreeReason;
use gpui_kit::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, PathBuilder, Pixels,
    Point, Rgba, Styled, Window, canvas, component::v_flex, div, point, px, rgb,
};

use super::{
    DiskloomApp,
    overview::format_logical_bytes,
    sunburst::{Sector, SectorTarget, SunburstLayout},
    usage_browser::{HoverSource, Target},
    usage_browser_view::node_name,
    visual::{TextRole, border, canvas as canvas_color, muted, surface, warning},
};

pub(super) fn completeness_reason(reason: TreeReason) -> &'static str {
    match reason {
        TreeReason::Unvisited => "未读取目录",
        TreeReason::EntryLimit => "目录项达到上限",
        TreeReason::DepthLimit => "目录深度达到上限",
        TreeReason::IoError => "路径读取失败",
        TreeReason::Cancelled => "用户取消",
        TreeReason::NodeLimit => "树节点达到上限",
        TreeReason::IndexLimit => "树索引达到上限",
        TreeReason::MountBoundary => "文件系统设备边界",
        TreeReason::HiddenDirectoryExcluded => "按设置跳过隐藏目录",
        TreeReason::ArtifactPending => "开发产物目录待统计",
    }
}

fn mix(from: Rgba, to: Rgba, amount: f32) -> Rgba {
    Rgba {
        r: from.r + (to.r - from.r) * amount,
        g: from.g + (to.g - from.g) * amount,
        b: from.b + (to.b - from.b) * amount,
        a: from.a + (to.a - from.a) * amount,
    }
}

fn fill_color(sector: &Sector) -> Rgba {
    let palette = [
        0x27A8BC, 0x5495D2, 0x8C78D1, 0x3CA990, 0xC98F55, 0xBC7297, 0x81A655, 0x647BC5,
    ];
    if matches!(&sector.target, SectorTarget::Other { .. }) {
        let mut color = mix(
            rgb(palette[sector.branch % palette.len()]),
            rgb(0xB3BBC9),
            0.44,
        );
        color.a = 0.62;
        return color;
    }
    if sector.is_file {
        return rgb(0x8995A8);
    }
    let base = rgb(palette[sector.branch % palette.len()]);
    if sector.level.is_multiple_of(2) {
        mix(base, canvas_color(), (sector.level as f32 * 0.045).min(0.3))
    } else {
        mix(base, rgb(0xF4F6FA), (sector.level as f32 * 0.045).min(0.25))
    }
}

fn polar(center: Point<Pixels>, radius: f64, angle: f64) -> Point<Pixels> {
    point(
        center.x + px((radius * angle.sin()) as f32),
        center.y - px((radius * angle.cos()) as f32),
    )
}

fn paint_interval(
    window: &mut Window,
    center: Point<Pixels>,
    radii: (f64, f64),
    angles: (f64, f64),
    color: Rgba,
) {
    let (inner, outer) = radii;
    let (start, end) = angles;
    let span = end - start;
    if span <= 0.0 || outer <= inner || inner <= 0.0 || !span.is_finite() {
        return;
    }
    let steps = ((span / TAU * 160.0).ceil() as usize).clamp(2, 160);
    let mut path = PathBuilder::fill();
    path.move_to(polar(center, outer, start));
    for i in 1..=steps {
        path.line_to(polar(center, outer, start + span * i as f64 / steps as f64));
    }
    for i in (0..=steps).rev() {
        path.line_to(polar(center, inner, start + span * i as f64 / steps as f64));
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn paint(
    window: &mut Window,
    center: Point<Pixels>,
    geometry: &SunburstLayout,
    active: Option<Target>,
) {
    for sector in &geometry.sectors {
        let angles = sector.painted_angles();
        let (inner, outer) = sector.painted_radii();
        let color = fill_color(sector);
        let highlighted = active == Some(Target::sector(&sector.target));
        let color = if highlighted {
            mix(color, rgb(0xF4F6FA), 0.34)
        } else {
            color
        };
        paint_interval(window, center, (inner, outer), angles, color);
        let marker = ((outer - inner) * 0.16).min(2.0);
        if sector.finding_index.is_some() {
            paint_interval(
                window,
                center,
                (outer - marker, outer),
                angles,
                rgb(0xF4F6FA),
            );
        }
        if sector.partial {
            paint_interval(window, center, (inner, inner + marker), angles, warning());
        }
    }
}

/// The actual painted center is recorded by prepaint, not inferred from the viewport.
pub(super) fn usage_chart(app: &DiskloomApp, cx: &mut Context<DiskloomApp>) -> AnyElement {
    let Some((snapshot, token, geometry)) = app
        .usage_snapshot()
        .zip(app.usage_browser.token())
        .zip(app.usage_browser.geometry())
        .map(|((s, t), g)| (s, t, g))
    else {
        return v_flex()
            .w_full()
            .min_w(px(0.0))
            .gap(px(6.0))
            .p(px(12.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(border())
            .bg(surface())
            .child(TextRole::Section.element().child("目录空间"))
            .child(
                div()
                    .id("usage-chart-unavailable")
                    .role(gpui_kit::Role::Label)
                    .accessibility_id("usage-chart-unavailable")
                    .aria_label(app.usage_chart_unavailable())
                    .aria_value(app.usage_chart_unavailable())
                    .text_color(muted())
                    .whitespace_normal()
                    .child(app.usage_chart_unavailable()),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(muted())
                    .whitespace_normal()
                    .child("卷容量与候选统计独立显示"),
            )
            .into_any_element();
    };
    let tree = &snapshot.tree;
    let focus = geometry.focus;
    let node = tree.node(focus).expect("focused directory");
    let partial = !node.completeness().is_complete();
    let bytes = node.measured_bytes();
    let size = if node.is_artifact_summary()
        && node.completeness().contains(TreeReason::ArtifactPending)
    {
        "待统计".to_owned()
    } else if partial && bytes == 0 {
        "未知".to_owned()
    } else {
        format_logical_bytes(bytes)
    };
    let name = node_name(tree, focus);
    let chart = chart_surface(
        app,
        token,
        geometry,
        ChartLabel {
            name,
            size,
            partial,
        },
        cx,
    );
    v_flex()
        .w_full()
        .min_w(px(0.0))
        .items_center()
        .gap(px(5.0))
        .child(
            v_flex()
                .items_center()
                .gap(px(2.0))
                .child(TextRole::Section.element().child("目录空间"))
                .child(
                    TextRole::Description
                        .element()
                        .child("文件逻辑长度（按路径）"),
                ),
        )
        .child(chart)
        .child(
            div()
                .text_xs()
                .text_color(muted())
                .whitespace_normal()
                .child("白色外边：候选 · 琥珀内边：部分统计 · 半透明：其他小项"),
        )
        .children((bytes == 0).then(|| {
            div()
                .text_xs()
                .text_color(muted())
                .whitespace_normal()
                .child(if partial {
                    "尚无已统计的非零逻辑长度，不代表目录为空。"
                } else {
                    "没有非零逻辑长度；零值不生成扇区。"
                })
        }))
        .into_any_element()
}

struct ChartLabel {
    name: String,
    size: String,
    partial: bool,
}

fn chart_surface(
    app: &DiskloomApp,
    token: super::usage_browser::ViewToken,
    geometry: Rc<SunburstLayout>,
    label: ChartLabel,
    cx: &mut Context<DiskloomApp>,
) -> AnyElement {
    let active = app
        .usage_browser
        .active()
        .map(|target| app.usage_browser.chart_target(target));
    let frame = Rc::new(RefCell::new(None::<Point<Pixels>>));
    let prepaint_frame = Rc::clone(&frame);
    let hover_frame = Rc::clone(&frame);
    let click_frame = Rc::clone(&frame);
    let extent = app.usage_browser.extent();
    let drawing = canvas(
        move |bounds, _, _| {
            let center = point(
                bounds.origin.x + bounds.size.width / 2.0,
                bounds.origin.y + bounds.size.height / 2.0,
            );
            // Layout and hit testing share the fixed logical canvas size. Reject
            // unexpected geometry instead of mapping a click to a different path.
            let actual = f32::from(bounds.size.width.min(bounds.size.height));
            *prepaint_frame.borrow_mut() = ((actual - extent).abs() < 0.5).then_some(center);
            center
        },
        move |_, center, window, _| {
            if frame.borrow().is_some() {
                paint(window, center, &geometry, active);
            }
        },
    )
    .size_full();

    div()
        .id("usage-sunburst")
        .relative()
        .size(px(extent))
        .flex_shrink_0()
        .on_mouse_move(
            cx.listener(move |this, event: &gpui_kit::MouseMoveEvent, _, cx| {
                let Some(center) = *hover_frame.borrow() else {
                    return;
                };
                this.usage_chart_hover(
                    token,
                    f64::from(f32::from(event.position.x - center.x)),
                    f64::from(f32::from(event.position.y - center.y)),
                    cx,
                );
            }),
        )
        .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
            if !*hovered {
                this.usage_leave(token, HoverSource::Chart, None, cx);
            }
        }))
        .on_click(
            cx.listener(move |this, event: &gpui_kit::ClickEvent, window, cx| {
                let Some(center) = *click_frame.borrow() else {
                    return;
                };
                let position = event.position();
                this.usage_chart_click(
                    token,
                    f64::from(f32::from(position.x - center.x)),
                    f64::from(f32::from(position.y - center.y)),
                    window,
                    cx,
                );
            }),
        )
        .child(drawing)
        .child(
            v_flex()
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(3.0))
                .child(
                    div()
                        .max_w(px(100.0))
                        .truncate()
                        .text_xs()
                        .child(label.name),
                )
                .child(
                    div()
                        .max_w(px(110.0))
                        .truncate()
                        .text_sm()
                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                        .child(label.size),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(if label.partial { warning() } else { muted() })
                        .child(if label.partial {
                            "部分统计"
                        } else {
                            "完整"
                        }),
                ),
        )
        .into_any_element()
}
