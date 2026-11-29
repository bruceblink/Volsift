//! Diskloom 的 NSH 根组件。

use nsh_core::{element::desktop::window as app_window, prelude::*};

mod scan;

/// 注册给 NSH 的 Rust UI 模块。
#[native_module("diskloom/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// Diskloom 的最小桌面界面。
#[component]
pub fn App() -> impl IntoElement {
    app_window().id("main").content(scan::screen)
}
