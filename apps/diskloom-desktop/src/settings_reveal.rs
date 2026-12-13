//! Reveal a newly focused settings control using the actual scroll viewport.
use gpui_kit::{
    Bounds, Context, Div, FocusHandle, ParentElement, Pixels, ScrollHandle, Styled,
    component::button::Button, div, px,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use super::DiskloomApp;

#[derive(Clone)]
struct Target {
    focus: FocusHandle,
    was_focused: Rc<Cell<bool>>,
}

#[derive(Default)]
pub(super) struct SettingsReveal {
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

impl SettingsReveal {
    pub(super) fn leave(&self) {
        self.targets.borrow_mut().clear();
    }

    pub(super) fn button(
        &self,
        id: &str,
        button: Button,
        in_scroll: bool,
        cx: &mut Context<DiskloomApp>,
    ) -> Div {
        let target = self
            .targets
            .borrow_mut()
            .entry(id.to_owned())
            .or_insert_with(|| Target {
                focus: cx.focus_handle(),
                was_focused: Rc::new(Cell::new(false)),
            })
            .clone();
        let scroll = self.scroll.clone();
        let app = cx.weak_entity();
        // This layout wrapper adds neither a tab stop nor an AX control.
        div()
            .min_w(px(0.))
            .child(button.track_focus(&target.focus))
            .on_children_prepainted(move |bounds, window, _| {
                let focused = target.focus.is_focused(window);
                let was_focused = target.was_focused.replace(focused);
                // No persistent snap-back when the user scrolls manually.
                if !in_scroll || !focused || was_focused || bounds.len() != 1 {
                    return;
                }
                let viewport = scroll.bounds();
                let offset = scroll.offset();
                let next = revealed_offset(viewport, bounds[0], offset.y, scroll.max_offset().y);
                if (next - offset.y).abs() <= px(0.5) {
                    return;
                }
                let scroll = scroll.clone();
                let focus = target.focus.clone();
                let app = app.clone();
                window.on_next_frame(move |window, cx| {
                    let Some(app) = app.upgrade() else {
                        return;
                    };
                    // New focus, navigation, resize or manual scroll wins.
                    if app.read(cx).active_page != "settings"
                        || !focus.is_focused(window)
                        || scroll.offset() != offset
                        || scroll.bounds() != viewport
                    {
                        return;
                    }
                    let mut position = offset;
                    position.y = next.clamp(-scroll.max_offset().y, px(0.));
                    scroll.set_offset(position);
                    window.refresh();
                });
            })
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
