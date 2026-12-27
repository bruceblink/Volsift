//! Main-thread AppKit and system services used by Volsift's macOS desktop app.
#![cfg(target_os = "macos")]
#![deny(unsafe_code)]

mod menu;
#[cfg(not(feature = "ui-acceptance"))]
mod notifications;
mod services;

pub use menu::{BackgroundAction, install, unhide_application, update_scan_menu};
pub use services::{
    LoginStatus, login_status, notify_candidates, request_notification_permission,
    set_login_enabled,
};
