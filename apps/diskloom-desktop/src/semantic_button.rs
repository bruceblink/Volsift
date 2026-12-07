//! Dispatch keyboard/pointer and native accessibility activation to the same
//! action without relying on a synthesized pointer hit test.

use std::rc::Rc;

use gpui_kit::{
    AccessibleAction, App, InteractiveElement, Interactivity, StatefulInteractiveElement, Window,
    component::button::Button,
};

// The component Button delegates InteractiveElement to its GPUI base button,
// but does not itself implement StatefulInteractiveElement.
struct StatefulButton(Button);

impl InteractiveElement for StatefulButton {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.0.interactivity()
    }
}

impl StatefulInteractiveElement for StatefulButton {}

pub(super) trait SemanticClick {
    fn semantic_click(
        self,
        enabled: bool,
        handler: impl Fn(&(), &mut Window, &mut App) + 'static,
    ) -> Self;

    /// Only for callbacks that validate their captured report/view token.
    fn semantic_click_deferred(
        self,
        enabled: bool,
        handler: impl Fn(&(), &mut Window, &mut App) + 'static,
    ) -> Self;
}

fn bind_semantic_click(
    button: Button,
    enabled: bool,
    deferred: bool,
    handler: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> Button {
    if !enabled {
        return button;
    }
    let handler = Rc::new(handler);
    let pointer_handler = Rc::clone(&handler);
    let button = button.on_click(move |_, window, cx| pointer_handler(&(), window, cx));
    StatefulButton(button)
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            if deferred {
                // GPUI temporarily removes this node's listener during
                // dispatch. Finish dispatch before changing view/focus.
                // These handlers validate their captured ViewToken again.
                let handler = Rc::clone(&handler);
                window.defer(cx, move |window, cx| {
                    handler(&(), window, cx);
                    window.refresh();
                });
            } else {
                handler(&(), window, cx);
            }
        })
        .0
}

impl SemanticClick for Button {
    fn semantic_click(
        self,
        enabled: bool,
        handler: impl Fn(&(), &mut Window, &mut App) + 'static,
    ) -> Self {
        bind_semantic_click(self, enabled, false, handler)
    }

    fn semantic_click_deferred(
        self,
        enabled: bool,
        handler: impl Fn(&(), &mut Window, &mut App) + 'static,
    ) -> Self {
        bind_semantic_click(self, enabled, true, handler)
    }
}
