//! Diskloom 的 GPUI Kit 桌面入口。

use diskloom_desktop::DiskloomApp;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowOptions, application, px, size};

fn main() {
    application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx| {
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            let bounds = Bounds::centered(None, size(px(1180.0), px(820.0)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    app_id: Some("com.diskloom.app".to_owned()),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(980.0), px(640.0))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| DiskloomApp::new()),
            )
            .expect("Diskloom 窗口启动失败");
        });
}
