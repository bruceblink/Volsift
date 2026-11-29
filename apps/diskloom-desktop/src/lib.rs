//! Diskloom 的 NSH 根组件。
//!
//! 目前只提供启动壳和只读产品边界提示。扫描服务将在后续迭代通过独立 worker 接入，
//! 不允许视图直接访问文件系统或执行删除。

use nsh_base::theme;
use nsh_core::{element::desktop::window as app_window, prelude::*};

/// 注册给 NSH 的 Rust UI 模块。
#[native_module("diskloom/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// Diskloom 的最小桌面界面。
#[component]
pub fn App() -> impl IntoElement {
    let content = || {
        view()
            .flex_1()
            .bg(move || theme().background)
            .p_6()
            .gap_3()
            .child(text("Diskloom").text_size(px(28.0)))
            .child(text("本地优先的磁盘分析与安全清理工具"))
            .child(text("当前版本只读扫描，不删除文件，不提权，不上传数据。"))
    };
    app_window().id("main").content(content)
}
