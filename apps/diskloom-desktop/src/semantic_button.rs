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

// This diagnostic is compiled only in the explicit real-scan UI fixture.
// It records control IDs, not filesystem paths or scan contents.
#[cfg(feature = "ui-acceptance")]
fn trace_enabled() -> bool {
    use std::sync::OnceLock;
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("DISKLOOM_UI_TRACE_A11Y").is_ok_and(|v| v == "1")
            && std::env::var("DISKLOOM_UI_SCENARIO").is_ok_and(|v| v == "real-tree")
    })
}

#[cfg(feature = "ui-acceptance")]
fn trace_click(id: Option<&str>, stage: &str, window: &Window) {
    if let Some(id) = id {
        eprintln!(
            "P1_S4_A11Y_DISPATCH id={id} stage={stage} window_active={}",
            window.is_window_active()
        );
    }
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
    #[cfg(feature = "ui-acceptance")]
    let (button, trace_id) = {
        let mut button = button;
        let trace_id = if trace_enabled() {
            match &button.interactivity().element_id {
                Some(gpui_kit::ElementId::Name(name)) => Some(name.to_string()),
                _ => None,
            }
        } else {
            None
        };
        (button, trace_id)
    };
    let handler = Rc::new(handler);
    let pointer_handler = Rc::clone(&handler);
    let button = button.on_click(move |_, window, cx| pointer_handler(&(), window, cx));
    StatefulButton(button)
        .on_a11y_action(AccessibleAction::Click, move |_, window, cx| {
            #[cfg(feature = "ui-acceptance")]
            trace_click(trace_id.as_deref(), "received", window);
            if deferred {
                // GPUI temporarily removes this node's listener during
                // dispatch. Finish dispatch before changing view/focus.
                // These handlers validate their captured ViewToken again.
                let handler = Rc::clone(&handler);
                #[cfg(feature = "ui-acceptance")]
                let trace_id = trace_id.clone();
                window.defer(cx, move |window, cx| {
                    handler(&(), window, cx);
                    window.refresh();
                    #[cfg(feature = "ui-acceptance")]
                    trace_click(trace_id.as_deref(), "handled", window);
                });
            } else {
                handler(&(), window, cx);
                // The native action runs outside normal pointer dispatch.
                // Request a frame explicitly even if entity invalidation
                // did not schedule one on the current window.
                window.refresh();
                #[cfg(feature = "ui-acceptance")]
                trace_click(trace_id.as_deref(), "handled", window);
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
