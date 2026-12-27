//! Connect macOS status commands to the existing GPUI window and application view.

use std::cell::Cell;

use async_channel::Receiver;
use gpui_kit::{AnyWindowHandle, App, Context, Window};

use crate::DiskloomApp;

pub use volsift_macos_native::{
    BackgroundAction, LoginStatus, login_status, notify_candidates,
    request_notification_permission, set_login_enabled, unhide_application, update_scan_menu,
};

thread_local! {
    static WINDOW: Cell<Option<AnyWindowHandle>> = const { Cell::new(None) };
}

/// Install in normal builds and the explicitly opted in native acceptance fixture.
pub fn enabled() -> bool {
    if cfg!(feature = "ui-acceptance") {
        std::env::var("VOLSIFT_BACKGROUND_ACCEPTANCE").is_ok_and(|value| value == "1")
            && std::env::var("DISKLOOM_UI_SCENARIO").is_ok_and(|value| value == "real-tree")
    } else {
        true
    }
}

/// Install a status item and hide the existing window when its close button is used.
/// If the status item cannot be created, retain the platform's normal close behavior.
pub fn install(window: &mut Window, cx: &mut Context<DiskloomApp>) -> Receiver<BackgroundAction> {
    let (sender, receiver) = async_channel::bounded(16);
    if !volsift_macos_native::install(sender) {
        eprintln!("Volsift 菜单栏启动失败");
        return receiver;
    }
    WINDOW.set(Some(window.window_handle()));
    window.on_window_should_close(cx, |_, cx| {
        cx.hide();
        false
    });
    eprintln!("Volsift 菜单栏已启动");
    receiver
}

/// Restore the same GPUI window when the Dock icon is reopened.
pub fn show_window(cx: &mut App) {
    if let Some(window) = WINDOW.get() {
        unhide_application();
        let _ = window.update(cx, |_, window, cx| {
            cx.activate(true);
            window.activate_window();
        });
    }
}
