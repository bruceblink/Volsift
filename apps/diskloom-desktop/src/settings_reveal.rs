//! Reveal page controls on actual GPUI focus transitions.
use gpui_kit::{
    Bounds, Context, Div, FocusHandle, IntoElement, ParentElement, Pixels, Point, ScrollHandle,
    Styled, Subscription, Window, component::button::Button, div, px,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use super::{DiskloomApp, usage_browser::ViewToken};

/// Measurements are recorded during layout, whether or not the control has
/// focus. A focus-only frame may reuse the view's cached layout.
#[derive(Clone, Copy)]
struct Measurement {
    viewport: Bounds<Pixels>,
    target: Bounds<Pixels>,
    offset: Point<Pixels>,
    max: Pixels,
}

impl Measurement {
    fn current(self, scroll: &ScrollHandle) -> bool {
        self.viewport == scroll.bounds()
            && self.offset == scroll.offset()
            && self.max == scroll.max_offset().y
    }

    fn navigation_offset(self) -> Pixels {
        if self.viewport.size.height <= px(0.) || self.target.size.height <= px(0.) {
            return self.offset.y;
        }
        // A new breadcrumb can wrap. Align the stable header origin, leaving
        // room below it instead of revealing only the old header height.
        (self.offset.y + self.viewport.top() - self.target.top())
            .clamp(-self.max.max(px(0.)), px(0.))
    }

    fn next(
        self,
        viewport: Bounds<Pixels>,
        offset: Point<Pixels>,
        max: Pixels,
    ) -> Option<Point<Pixels>> {
        if self.viewport != viewport || self.offset != offset || self.max != max {
            return None;
        }
        let mut position = self.offset;
        position.y = revealed_offset(self.viewport, self.target, self.offset.y, self.max);
        ((position.y - self.offset.y).abs() > px(0.5)).then_some(position)
    }
}

#[derive(Clone, Copy)]
struct NestedMeasurement {
    token: ViewToken,
    row: Measurement,
}

struct Target {
    focus: FocusHandle,
    measurement: Rc<Cell<Option<Measurement>>>,
    nested: Rc<Cell<Option<NestedMeasurement>>>,
    subscription: Option<Subscription>,
}

#[derive(Default)]
pub(super) struct PageReveal {
    pub(super) scroll: ScrollHandle,
    targets: RefCell<HashMap<String, Target>>,
}

/// Minimal vertical displacement using bounds from the same prepaint.
fn revealed_offset(
    viewport: Bounds<Pixels>,
    target: Bounds<Pixels>,
    offset: Pixels,
    max: Pixels,
) -> Pixels {
    if viewport.size.height <= px(0.) || target.size.height <= px(0.) {
        return offset;
    }
    let delta = if target.size.height > viewport.size.height || target.top() < viewport.top() {
        viewport.top() - target.top()
    } else if target.bottom() > viewport.bottom() {
        viewport.bottom() - target.bottom()
    } else {
        px(0.)
    };
    (offset + delta).clamp(-max.max(px(0.)), px(0.))
}

impl PageReveal {
    pub(super) fn leave(&self) {
        // Dropping subscriptions also releases the former page's listeners.
        self.targets.borrow_mut().clear();
    }

    /// Dynamic report pages retain only currently rendered action identities.
    pub(super) fn retain_targets(&self, ids: &[String]) {
        self.targets.borrow_mut().retain(|id, _| ids.contains(id));
    }

    /// Arrow selection keeps the composite focus. Reveal the real list
    /// viewport in the page without creating another focus transition.
    /// The list's ScrollHandle will reveal its selected child during layout.
    pub(super) fn reveal_list_viewport(&self, list: &ScrollHandle) {
        let viewport = self.scroll.bounds();
        let target = list.bounds();
        let offset = self.scroll.offset();
        let max = self.scroll.max_offset().y;
        let next = revealed_offset(viewport, target, offset.y, max);
        if (next - offset.y).abs() > px(0.5) {
            self.scroll.set_offset(Point { y: next, ..offset });
        }
    }

    /// Directory navigation retains the composite focus; no focus listener
    /// fires. Use the last valid header geometry, not the overflowing group.
    pub(super) fn reveal_navigation_header(&self) {
        let targets = self.targets.borrow();
        let Some(measured) = targets
            .get("usage-keyboard-browser")
            .and_then(|target| target.measurement.get())
            .filter(|measurement| measurement.current(&self.scroll))
        else {
            return;
        };
        let next = measured.navigation_offset();
        if (next - measured.offset.y).abs() > px(0.5) {
            self.scroll.set_offset(Point {
                y: next,
                ..measured.offset
            });
        }
    }

    pub(super) fn button(
        &self,
        id: &str,
        button: Button,
        in_scroll: bool,
        cx: &mut Context<DiskloomApp>,
    ) -> Div {
        let (focus, measurement) = {
            let mut targets = self.targets.borrow_mut();
            let target = targets.entry(id.to_owned()).or_insert_with(|| Target {
                focus: cx.focus_handle(),
                measurement: Rc::new(Cell::new(None)),
                nested: Rc::new(Cell::new(None)),
                subscription: None,
            });
            (target.focus.clone(), Rc::clone(&target.measurement))
        };
        self.measure(button.track_focus(&focus), in_scroll, measurement)
    }

    /// Reveal a control that already owns a stable focus handle.
    ///
    /// Detail openers are also stored by `DetailFocus` so that a sheet can
    /// return focus to the exact candidate. Reusing that handle here keeps
    /// the page scroll listener and the sheet restoration path on one focus
    /// identity. The target is replaced when a new candidate reuses the same
    /// accessibility control.
    pub(super) fn button_with_focus(
        &self,
        id: &str,
        focus: &FocusHandle,
        button: Button,
        in_scroll: bool,
    ) -> Div {
        self.element_with_focus(id, focus, button.track_focus(focus), in_scroll)
    }

    /// 将已有焦点句柄的输入控件纳入同一页的焦点揭示。
    /// 输入控件自行管理 `track_focus`，这里只保存句柄并测量其真实边界。
    pub(super) fn element_with_focus(
        &self,
        id: &str,
        focus: &FocusHandle,
        content: impl IntoElement,
        in_scroll: bool,
    ) -> Div {
        let measurement = {
            let mut targets = self.targets.borrow_mut();
            let target = targets.entry(id.to_owned()).or_insert_with(|| Target {
                focus: focus.clone(),
                measurement: Rc::new(Cell::new(None)),
                nested: Rc::new(Cell::new(None)),
                subscription: None,
            });
            if target.focus != *focus {
                target.focus = focus.clone();
                target.subscription = None;
            }
            Rc::clone(&target.measurement)
        };
        self.measure(content, in_scroll, measurement)
    }

    /// Reveal the bounded inner viewport in the page, and the focused row
    /// inside that viewport. Both measurements belong to the same prepaint.
    pub(super) fn nested_button(
        &self,
        slot: usize,
        token: ViewToken,
        inner: &ScrollHandle,
        button: Button,
        cx: &mut Context<DiskloomApp>,
    ) -> Div {
        let (focus, measurement, nested) = {
            let mut targets = self.targets.borrow_mut();
            let target = targets
                .entry(format!("usage-row-reveal-{slot}"))
                .or_insert_with(|| Target {
                    focus: cx.focus_handle(),
                    measurement: Rc::new(Cell::new(None)),
                    nested: Rc::new(Cell::new(None)),
                    subscription: None,
                });
            (
                target.focus.clone(),
                Rc::clone(&target.measurement),
                Rc::clone(&target.nested),
            )
        };
        let outer = self.scroll.clone();
        let inner = inner.clone();
        div()
            .w_full()
            .min_w(px(0.))
            .child(button.track_focus(&focus))
            .on_children_prepainted(move |bounds, _, _| {
                measurement.set(None);
                nested.set(None);
                if let [row] = bounds.as_slice() {
                    let viewport = inner.bounds();
                    measurement.set(Some(Measurement {
                        viewport: outer.bounds(),
                        target: viewport,
                        offset: outer.offset(),
                        max: outer.max_offset().y,
                    }));
                    nested.set(Some(NestedMeasurement {
                        token,
                        row: Measurement {
                            viewport,
                            target: *row,
                            offset: inner.offset(),
                            max: inner.max_offset().y,
                        },
                    }));
                }
            })
    }

    /// A composite already owns its real focus handle. Reveal only its
    /// meaningful bounded entry/header, not the entire overflowing group.
    /// The anchor itself remains non-focusable.
    pub(super) fn anchor(&self, id: &str, focus: &FocusHandle, content: impl IntoElement) -> Div {
        let measurement = {
            let mut targets = self.targets.borrow_mut();
            let target = targets.entry(id.to_owned()).or_insert_with(|| Target {
                focus: focus.clone(),
                measurement: Rc::new(Cell::new(None)),
                nested: Rc::new(Cell::new(None)),
                subscription: None,
            });
            Rc::clone(&target.measurement)
        };
        self.measure(content, true, measurement)
    }

    fn measure(
        &self,
        content: impl IntoElement,
        in_scroll: bool,
        measurement: Rc<Cell<Option<Measurement>>>,
    ) -> Div {
        let scroll = self.scroll.clone();
        // This layout wrapper adds neither a tab stop nor an AX control.
        div()
            .min_w(px(0.))
            .flex_shrink_0()
            .child(content)
            .on_children_prepainted(move |bounds, _, _| {
                let measured = if in_scroll && bounds.len() == 1 {
                    Some(Measurement {
                        viewport: scroll.bounds(),
                        target: bounds[0],
                        offset: scroll.offset(),
                        max: scroll.max_offset().y,
                    })
                } else {
                    None
                };
                measurement.set(measured);
            })
    }

    /// Register once per live handle, after the page content has been
    /// constructed. Focus-only frames need not re-run the layout callback.
    pub(super) fn bind(
        &self,
        page: &'static str,
        window: &mut Window,
        cx: &mut Context<DiskloomApp>,
    ) {
        let app = cx.weak_entity();
        for (id, target) in self.targets.borrow_mut().iter_mut() {
            if target.subscription.is_some() {
                continue;
            }
            let focus = target.focus.clone();
            let listener_focus = focus.clone();
            let measurement = Rc::clone(&target.measurement);
            let nested = Rc::clone(&target.nested);
            let scroll = self.scroll.clone();
            let app = app.clone();
            let id = id.clone();
            // Exact focus must also fire when returning from a descendant
            // to its composite ancestor (for example Shift+Tab).
            target.subscription = Some(cx.on_focus(&focus, window, move |_, window, cx| {
                let focus = listener_focus.clone();
                let scroll = scroll.clone();
                let app = app.clone();
                let id = id.clone();
                let measured = measurement.get();
                let nested = nested.get();
                // Focus listeners run during DrawPhase::Focus. Refresh is
                // suppressed there; defer the actual change until drawing ends.
                window.defer(cx, move |window, cx| {
                    let Some(app) = app.upgrade() else {
                        return;
                    };
                    if app.read(cx).active_page != page || !focus.is_focused(window) {
                        return;
                    }
                    let Some(measured) = measured else { return; };
                    if !measured.current(&scroll) {
                        return;
                    }
                    let next = measured.next(scroll.bounds(), scroll.offset(), scroll.max_offset().y);
                    let inner_next = if let Some(nested) = nested {
                        let state = app.read(cx);
                        let inner = state.usage_list_scroll.clone();
                        if !state.usage_browser.matches(nested.token) || !nested.row.current(&inner) {
                            return;
                        }
                        let next = nested.row.next(inner.bounds(), inner.offset(), inner.max_offset().y);
                        next.map(|position| (inner, position))
                    } else { None };
                    #[cfg(feature = "ui-acceptance")]
                    if super::semantic_button::trace_enabled() {
                        eprintln!(
                            "P7_FOCUS_REVEAL page={page} id={id} measured=true current_y={:?} next_y={:?}",
                            scroll.offset().y,
                            next.map(|p| p.y),
                        );
                    }
                    #[cfg(not(feature = "ui-acceptance"))]
                    let _ = &id;
                    // If a newer scroll or layout intervened, do not overwrite
                    // it. A focus event is a one-shot, not a persistent lock.
                    if next.is_none() && inner_next.is_none() {
                        return;
                    }
                    if let Some(position) = next {
                        scroll.set_offset(position);
                    }
                    if let Some((inner, position)) = inner_next {
                        inner.set_offset(position);
                    }
                    app.update(cx, |_, cx| cx.notify());
                    window.refresh();
                    // Use the established macOS native-frame publication path
                    // after entity effects, not an extra synthetic input event.
                    #[cfg(target_os = "macos")]
                    {
                        let app = app.downgrade();
                        window.defer(cx, move |window, cx| {
                            let Some(app) = app.upgrade() else {
                                return;
                            };
                            if app.read(cx).active_page == page && focus.is_focused(window) {
                                super::semantic_button::refresh_native_frame(window, cx);
                            }
                        });
                    }
                });
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{point, size};

    fn rect(top: f32, height: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(0.), px(top)),
            size: size(px(100.), px(height)),
        }
    }

    #[test]
    fn directory_navigation_aligns_header_origin_and_clamps_scroll() {
        let measured = Measurement {
            viewport: rect(100., 300.),
            target: rect(-180., 70.),
            offset: point(px(0.), px(-500.)),
            max: px(900.),
        };
        assert_eq!(measured.navigation_offset(), px(-220.));
        assert_eq!(
            Measurement {
                target: rect(100., 160.),
                ..measured
            }
            .navigation_offset(),
            px(-500.)
        );
        assert_eq!(
            Measurement {
                target: rect(-600., 70.),
                ..measured
            }
            .navigation_offset(),
            px(0.)
        );
        assert_eq!(
            Measurement {
                target: rect(700., 70.),
                ..measured
            }
            .navigation_offset(),
            px(-900.)
        );
        assert_eq!(
            Measurement {
                target: rect(100., 0.),
                ..measured
            }
            .navigation_offset(),
            px(-500.)
        );
    }

    #[test]
    fn reveal_visible_and_clipped_controls() {
        let viewport = rect(100., 300.);
        assert_eq!(
            revealed_offset(viewport, rect(150., 40.), px(-100.), px(900.)),
            px(-100.)
        );
        assert_eq!(
            revealed_offset(viewport, rect(380., 40.), px(-100.), px(900.)),
            px(-120.)
        );
        assert_eq!(
            revealed_offset(viewport, rect(80., 40.), px(-100.), px(900.)),
            px(-80.)
        );
    }

    #[test]
    fn focus_reveal_does_not_overwrite_new_scroll_or_layout() {
        let viewport = rect(100., 300.);
        let offset = point(px(0.), px(-100.));
        let max = px(900.);
        let measured = Measurement {
            viewport,
            target: rect(380., 40.),
            offset,
            max,
        };
        assert_eq!(
            measured.next(viewport, offset, max),
            Some(point(px(0.), px(-120.)))
        );
        assert_eq!(measured.next(viewport, point(px(0.), px(-90.)), max), None);
        assert_eq!(measured.next(rect(100., 280.), offset, max), None);
        assert_eq!(measured.next(viewport, offset, px(800.)), None);
        let visible = Measurement {
            target: rect(150., 40.),
            ..measured
        };
        assert_eq!(visible.next(viewport, offset, max), None);
    }

    #[test]
    fn reveal_clamps_to_actual_scroll_extent() {
        let viewport = rect(100., 300.);
        assert_eq!(
            revealed_offset(viewport, rect(500., 50.), px(-850.), px(900.)),
            px(-900.)
        );
        assert_eq!(
            revealed_offset(viewport, rect(50., 40.), px(-20.), px(900.)),
            px(0.)
        );
        assert_eq!(
            revealed_offset(viewport, rect(200., 450.), px(-100.), px(900.)),
            px(-200.)
        );
    }
}
