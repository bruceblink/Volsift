//! GPUI rendering of the report-local sunburst; no filesystem access.
use std::{cell::RefCell, f64::consts::TAU, path::Path, rc::Rc, sync::Arc};

use diskloom_core::usage::{DiskUsageTree, TreeReason, UsageNodeId};
use gpui_kit::{
    AnyElement, IntoElement, ParentElement, PathBuilder, Pixels, Point, Rgba, Styled, Window,
    canvas, component::v_flex, div, point, px, rgb,
};

use super::{
    UsageSnapshot,
    overview::format_logical_bytes,
    path_text::PathText,
    sunburst::{MAX_SECTORS, Sector, SectorTarget, SunburstLayout, layout},
    visual::{canvas as canvas_color, muted, warning},
};

#[derive(Default, Clone)]
pub(super) struct SunburstCache(Rc<RefCell<Option<CacheEntry>>>);

struct CacheEntry {
    version: u64,
    focus: UsageNodeId,
    radius: f64,
    geometry: Rc<SunburstLayout>,
}

impl SunburstCache {
    pub(super) fn clear(&self) {
        self.0.borrow_mut().take();
    }

    fn geometry(
        &self,
        version: u64,
        tree: &DiskUsageTree,
        focus: UsageNodeId,
        radius: f64,
    ) -> Option<Rc<SunburstLayout>> {
        if let Some(entry) = self.0.borrow().as_ref()
            && entry.version == version
            && entry.focus == focus
            && entry.radius == radius
        {
            return Some(Rc::clone(&entry.geometry));
        }
        let geometry = Rc::new(layout(tree, focus, radius, MAX_SECTORS)?);
        *self.0.borrow_mut() = Some(CacheEntry {
            version,
            focus,
            radius,
            geometry: Rc::clone(&geometry),
        });
        Some(geometry)
    }
}

fn completeness_reason(reason: TreeReason) -> &'static str {
    match reason {
        TreeReason::Unvisited => "未读取目录",
        TreeReason::EntryLimit => "目录项达到上限",
        TreeReason::DepthLimit => "目录深度达到上限",
        TreeReason::IoError => "路径读取失败",
        TreeReason::Cancelled => "用户取消",
        TreeReason::NodeLimit => "树节点达到上限",
        TreeReason::IndexLimit => "树索引达到上限",
        TreeReason::MountBoundary => "文件系统设备边界",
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

fn paint(window: &mut Window, center: Point<Pixels>, geometry: &SunburstLayout) {
    for sector in &geometry.sectors {
        let angles = sector.painted_angles();
        let (inner, outer) = sector.painted_radii();
        paint_interval(window, center, (inner, outer), angles, fill_color(sector));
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

/// Root-only view for P1-S2. P1-S3 will add focus and interaction routing.
pub(super) fn usage_chart(
    snapshot: Option<&UsageSnapshot>,
    cache: &SunburstCache,
    unavailable: &'static str,
) -> AnyElement {
    let Some(snapshot) = snapshot else {
        cache.clear();
        return v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .child(div().text_lg().child("目录空间"))
            .child(
                div()
                    .text_color(muted())
                    .whitespace_normal()
                    .child(unavailable),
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
    let tree = Arc::clone(&snapshot.tree);
    let root = tree.root_id();
    let node = tree.node(root).expect("snapshot root");
    let partial = !node.completeness().is_complete();
    let bytes = node.measured_bytes();
    let size = if partial && bytes == 0 {
        "未知".to_owned()
    } else {
        format_logical_bytes(bytes)
    };
    let name = PathText::new(
        tree.root()
            .file_name()
            .map(Path::new)
            .unwrap_or(tree.root()),
    )
    .text;
    let detail = if partial {
        format!(
            "仅已统计数据 · {}",
            node.completeness()
                .reasons()
                .map(completeness_reason)
                .collect::<Vec<_>>()
                .join("、")
        )
    } else {
        "范围内统计完整".to_owned()
    };
    let version = snapshot.report_version;
    let cache = cache.clone();
    let drawing = canvas(
        move |bounds, _, _| {
            let radius =
                f64::from(f32::from(bounds.size.width.min(bounds.size.height))) / 2.0 - 4.0;
            cache.geometry(version, &tree, root, radius)
        },
        move |bounds, geometry, window, _| {
            if let Some(geometry) = geometry {
                let center = point(
                    bounds.origin.x + bounds.size.width / 2.0,
                    bounds.origin.y + bounds.size.height / 2.0,
                );
                paint(window, center, &geometry);
            }
        },
    )
    .size_full();
    v_flex()
        .size_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .gap(px(4.0))
        .child(
            div()
                .text_sm()
                .text_color(muted())
                .whitespace_normal()
                .child("目录空间 · 文件逻辑长度（按路径）"),
        )
        .child(
            div()
                .relative()
                .flex_1()
                .min_h(px(0.0))
                .w_full()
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
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .max_w(px(110.0))
                                .truncate()
                                .text_sm()
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(size.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(if partial { warning() } else { muted() })
                                .child(if partial { "部分统计" } else { "完整" }),
                        ),
                ),
        )
        .child(
            div()
                .text_sm()
                .whitespace_normal()
                .child(format!("{name} · {size}")),
        )
        .child(
            div()
                .text_xs()
                .text_color(if partial { warning() } else { muted() })
                .whitespace_normal()
                .child(detail),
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
        .children((bytes > 0).then(|| {
            div()
                .text_xs()
                .text_color(muted())
                .whitespace_normal()
                .child("白色外边：候选 · 琥珀内边：部分统计 · 半透明：其他小项")
        }))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use diskloom_core::usage::{TreeLimits, UsageBuilder, UsageKind};
    use std::ffi::OsStr;

    #[test]
    fn cache_reuses_only_matching_report_focus_and_radius() {
        let mut b = UsageBuilder::new(Path::new("/fixture"), 2, TreeLimits::default()).unwrap();
        let root = b.root_id();
        b.enumerated(root);
        b.push(root, OsStr::new("a"), UsageKind::File, Some(8))
            .unwrap();
        let tree = b.finish();
        let cache = SunburstCache::default();
        let a = cache.geometry(1, &tree, root, 120.0).unwrap();
        let b = cache.geometry(1, &tree, root, 120.0).unwrap();
        assert!(Rc::ptr_eq(&a, &b));
        let changed = cache.geometry(2, &tree, root, 120.0).unwrap();
        assert!(!Rc::ptr_eq(&a, &changed));
        let resized = cache.geometry(2, &tree, root, 150.0).unwrap();
        assert!(!Rc::ptr_eq(&changed, &resized));
        cache.clear();
        let new = cache.geometry(2, &tree, root, 150.0).unwrap();
        assert!(!Rc::ptr_eq(&resized, &new));
    }
}
