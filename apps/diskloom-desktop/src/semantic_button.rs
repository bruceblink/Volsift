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
}

impl SemanticClick for Button {
    fn semantic_click(
        self,
        enabled: bool,
        handler: impl Fn(&(), &mut Window, &mut App) + 'static,
    ) -> Self {
        if !enabled {
            // Do not register an accessible or pointer action for a disabled
            // control. Callers must also retain their live state validation.
            return self;
        }
        let handler = Rc::new(handler);
        let pointer_handler = Rc::clone(&handler);
        let button = self.on_click(move |_, window, cx| pointer_handler(&(), window, cx));
        StatefulButton(button)
            .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
                handler(&(), window, cx);
            })
            .0
    }
}
