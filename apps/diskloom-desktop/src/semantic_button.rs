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
pub(super) fn trace_enabled() -> bool {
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

// On macOS, native AX actions arrive asynchronously through AccessKit,
// outside GPUI's ordinary pointer/key dispatch. A dirty flag alone has
// repeatedly left the old AX tree published after a real state change.
// Finish listener dispatch and entity effects before rebuilding the
// actual frame, using GPUI's public draw/arena-clear API. Draw alone may
// leave the compositor showing an old frame: it clears the dirty flag and
// sets needs_present, without guaranteeing that a paused native display
// link wakes. Explicitly schedule the normal frame source after this draw.
// Never repeat the semantic action or present from a private backend API.
//
// This is a production macOS AX path, not a fixture-only substitute for
// rendering. Pointer/keyboard and other platforms retain their existing
// scheduling. A deactivated AX adapter only needs the normal refresh.
#[cfg(target_os = "macos")]
pub(super) fn refresh_native_frame(window: &mut Window, cx: &mut App) {
    window.refresh();
    if window.is_a11y_active() {
        window.draw(cx).clear(cx);
        // draw() publishes AX/layout but clears dirty before the Metal
        // compositor has necessarily presented. Re-arm the dirty edge now,
        // not solely from a callback on the possibly stalled display link.
        window.refresh();
        window.on_next_frame(|window, _| {
            #[cfg(feature = "ui-acceptance")]
            if trace_enabled() {
                eprintln!(
                    "P7_NATIVE_PRESENT_CALLBACK active={} visible={}",
                    window.is_window_active(),
                    window.is_visible()
                );
            }
            window.refresh();
        });
        // Fixture-only diagnostic: inspect this window after the current
        // update has returned. No captured content, titles, paths or
        // unrelated window information are emitted.
        #[cfg(feature = "ui-acceptance")]
        if trace_enabled() {
            let id = window.window_handle().window_id().as_u64();
            cx.defer(move |cx| {
                let state = cx.debug_state();
                if let Some(window) = state["windows"]
                    .as_array()
                    .and_then(|windows| windows.iter().find(|w| w["id"].as_u64() == Some(id)))
                {
                    eprintln!(
                        "P7_NATIVE_PRESENT_REQUEST {}",
                        serde_json::json!({
                            "frame": window["frame"],
                            "visibility": window["visibility"],
                            "frame_source": window["platform"]["frame_source"],
                            "renderer": window["platform"]["renderer"],
                            "request_frame_callback_installed": window["platform"]["request_frame_callback_installed"],
                        })
                    );
                }
            });
        }
    }
}

#[cfg(target_os = "macos")]
fn publish_native_action_frame(
    window: &mut Window,
    cx: &mut App,
    #[cfg(feature = "ui-acceptance")] trace_id: Option<String>,
) {
    window.defer(cx, move |window, cx| {
        refresh_native_frame(window, cx);
        #[cfg(feature = "ui-acceptance")]
        if window.is_a11y_active()
            && let Some(id) = trace_id
        {
            let tree = window.debug_a11y_tree_json();
            let contains = |name: &str| tree.as_ref().is_some_and(|tree| tree.contains(name));
            eprintln!(
                "P1_S4_A11Y_FRAME id={id} captured={} overview={} scan={} findings={} detail={}",
                tree.is_some(),
                contains("overview-start-scan"),
                contains("scan-phase"),
                contains("finding-detail-0"),
                contains("sheet-copy-path"),
            );
        }
    });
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
                    #[cfg(target_os = "macos")]
                    publish_native_action_frame(
                        window,
                        cx,
                        #[cfg(feature = "ui-acceptance")]
                        trace_id,
                    );
                });
            } else {
                handler(&(), window, cx);
                // The native action runs outside normal pointer dispatch.
                // Request a frame explicitly even if entity invalidation
                // did not schedule one on the current window.
                window.refresh();
                #[cfg(feature = "ui-acceptance")]
                trace_click(trace_id.as_deref(), "handled", window);
                #[cfg(target_os = "macos")]
                publish_native_action_frame(
                    window,
                    cx,
                    #[cfg(feature = "ui-acceptance")]
                    trace_id.clone(),
                );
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
