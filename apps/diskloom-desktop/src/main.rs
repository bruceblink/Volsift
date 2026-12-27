//! Volsift 的 GPUI Kit 桌面入口。

use diskloom_desktop::{
    DiskloomApp, PRODUCT_APP_ID, PRODUCT_NAME, bind_usage_keyboard, configure_theme,
};
use gpui_kit::{AppContext as _, Bounds, WindowBounds, WindowOptions, application, px, size};

fn main() {
    let app = application()
        // 左栏和容量区采用 GPUI 完整图标库中的图标。
        .with_assets(gpui_kit::assets::AllAssets);
    #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
    app.on_reopen(diskloom_desktop::macos_background::show_window);
    app.run(|cx| {
        gpui_kit::init(cx);
        bind_usage_keyboard(cx);
        // Diagnostic only for the disposable fixture. Log allowed
        // key names before GPUI keymap/action/raw-handler resolution.
        // Never intercept or record arbitrary input in a normal build.
        #[cfg(feature = "ui-acceptance")]
        if std::env::var("DISKLOOM_UI_TRACE_A11Y").is_ok_and(|v| v == "1")
            && std::env::var("DISKLOOM_UI_SCENARIO").is_ok_and(|v| v == "real-tree")
        {
            cx.intercept_keystrokes(|event, window, _| {
                if matches!(
                    event.keystroke.key.as_str(),
                    "up" | "down" | "enter" | "escape"
                ) {
                    eprintln!(
                        "P7_NATIVE_KEY_RECEIVED key={} modified={} active={}",
                        event.keystroke.key,
                        event.keystroke.modifiers.modified(),
                        window.is_window_active()
                    );
                }
            })
            .detach();
        }
        #[cfg(target_os = "macos")]
        cx.set_window_appearance(Some(gpui_kit::WindowAppearance::Dark));
        configure_theme(cx);
        let bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
        // Only the explicit real-scan acceptance build may request a
        // matrix size beyond the host's default centered-window clamp.
        // The actual native resize result, not this request, is tested.
        #[cfg(feature = "ui-acceptance")]
        let acceptance_size =
            if std::env::var("DISKLOOM_UI_SCENARIO").is_ok_and(|value| value == "real-tree") {
                match std::env::var("DISKLOOM_UI_WINDOW_SIZE").as_deref() {
                    Ok("980x640") => Some(size(px(980.0), px(640.0))),
                    Ok("1160x735") => Some(size(px(1160.0), px(735.0))),
                    Ok("1320x850") => Some(size(px(1320.0), px(850.0))),
                    _ => None,
                }
            } else {
                None
            };
        // macOS 保留系统窗口按钮，让内容区延伸到原生标题栏下方。
        let mut titlebar = WindowOptions::default().titlebar.unwrap_or_default();
        titlebar.title = Some(PRODUCT_NAME.into());
        titlebar.appears_transparent = cfg!(target_os = "macos");
        let opening = gpui_kit::open_window(
            WindowOptions {
                app_id: Some(PRODUCT_APP_ID.to_owned()),
                titlebar: Some(titlebar),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(980.0), px(640.0))),
                ..Default::default()
            },
            cx,
            |_, cx| cx.new(|_| DiskloomApp::new()),
        );
        // GPUI Kit 1.0 opens windows asynchronously. Retain the task
        // until the native window exists before using its handle.
        cx.spawn(async move |_cx| {
            let (_window, _view) = opening.await.expect("Volsift 窗口启动失败");

            #[cfg(all(target_os = "macos", not(feature = "mas-sandbox")))]
            if diskloom_desktop::macos_background::enabled() {
                _cx.update(|cx| {
                    _window
                        .update(cx, |_, window, cx| {
                            _view.update(cx, |app, cx| app.attach_background(window, cx));
                        })
                        .expect("Volsift 后台窗口初始化失败");
                });
            }

            #[cfg(feature = "ui-acceptance")]
            _cx.update(|cx| {
                if let Some(size) = acceptance_size {
                    _window
                        .update(cx, |_, window, _| window.resize(size))
                        .expect("native acceptance content resize request");
                }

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
        })
        .detach();
    });
}
