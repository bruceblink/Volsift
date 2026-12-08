//! Volsift 的 GPUI Kit 桌面入口。

use diskloom_desktop::{DiskloomApp, PRODUCT_APP_ID, PRODUCT_NAME, configure_theme};
use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowOptions, application, px, size};

fn main() {
    application()
        // 左栏和容量区采用 GPUI 完整图标库中的图标。
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            #[cfg(target_os = "macos")]
            cx.set_window_appearance(Some(gpui_kit::WindowAppearance::Dark));
            configure_theme(cx);
            let bounds = Bounds::centered(None, size(px(1320.0), px(850.0)), cx);
            // macOS 保留系统窗口按钮，让内容区延伸到原生标题栏下方。
            let mut titlebar = WindowOptions::default().titlebar.unwrap_or_default();
            titlebar.title = Some(PRODUCT_NAME.into());
            titlebar.appears_transparent = cfg!(target_os = "macos");
            let (_window, _) = gpui_kit::open_window(
                WindowOptions {
                    app_id: Some(PRODUCT_APP_ID.to_owned()),
                    titlebar: Some(titlebar),
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    window_min_size: Some(size(px(980.0), px(640.0))),
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| DiskloomApp::new()),
            )
            .expect("Volsift 窗口启动失败");

            // The native AX fixture is launched as a raw executable, not
            // through Finder. Explicitly activate only this test instance.
            // Ordinary product/MAS launches retain their original behavior.
            #[cfg(all(
                target_os = "macos",
                feature = "ui-acceptance",
                not(feature = "mas-sandbox")
            ))]
            if std::env::var("DISKLOOM_UI_ACTIVATE_WINDOW").is_ok_and(|v| v == "1")
                && std::env::var("DISKLOOM_UI_SCENARIO").is_ok_and(|v| v == "real-tree")
            {
                cx.activate(true);
                _window
                    .update(cx, |_, window, _| window.activate_window())
                    .expect("native AX fixture window activation");
            }
        });
}
