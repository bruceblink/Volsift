//! 在 macOS、Windows 或 Linux 上运行 Diskloom 的 NSH 原生窗口。

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

#[cfg(any(target_os = "linux", target_os = "macos", target_os = "windows"))]
fn main() -> impl std::process::Termination {
    env_logger::init();
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<diskloom_desktop::App>()),
        platform::AppOptions {
            title: "Diskloom".to_owned(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "com.diskloom.app".to_owned(),
            size: (960, 720),
            ..Default::default()
        },
    )
}

#[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
compile_error!("Diskloom desktop 需要 macOS、Windows 或 Linux 目标");
