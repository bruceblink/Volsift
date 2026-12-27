//! Login registration and advisory notifications for the bundled macOS app.

use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Bool};
#[cfg(not(feature = "ui-acceptance"))]
use objc2_foundation::NSString;
use objc2_foundation::{NSBundle, NSError};

#[cfg(not(feature = "ui-acceptance"))]
const PRODUCT_APP_ID: &str = "io.github.bruceblink.volsift";
#[cfg(not(feature = "ui-acceptance"))]
pub(super) const NOTIFICATION_ID: &str = "volsift-background-scan";

#[cfg(not(feature = "ui-acceptance"))]
pub(super) fn is_product_bundle() -> bool {
    bundled_identity().is_some_and(|(id, _)| id == PRODUCT_APP_ID)
}

// SMAppService is an Objective-C API. Linking the framework also registers
// the class before the runtime lookup used below.
#[allow(unsafe_code, reason = "Link the public ServiceManagement framework")]
#[link(name = "ServiceManagement", kind = "framework")]
unsafe extern "C" {}

/// Current system registration state for the main application login item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginStatus {
    /// The application is not registered.
    Disabled,
    /// The system has enabled the login item.
    Enabled,
    /// The user must approve the item in System Settings.
    RequiresApproval,
    /// The current bundle or system service cannot be used.
    Unavailable,
}

fn bundled_identity() -> Option<(String, std::path::PathBuf)> {
    let bundle = NSBundle::mainBundle();
    let identifier = bundle.bundleIdentifier()?.to_string();
    let path = std::path::PathBuf::from(bundle.bundlePath().to_string());
    if path.extension().is_none_or(|extension| extension != "app") {
        return None;
    }
    Some((identifier, path))
}

fn login_bundle_allowed_uncached() -> bool {
    let Some((identifier, path)) = bundled_identity() else {
        #[cfg(feature = "ui-acceptance")]
        eprintln!("VOLSIFT_NATIVE_LOGIN guard=bundle_identity allowed=false");
        return false;
    };
    #[cfg(not(feature = "ui-acceptance"))]
    {
        let _ = path;
        identifier == PRODUCT_APP_ID
    }
    #[cfg(feature = "ui-acceptance")]
    {
        // A disposable QA bundle must have its own matching UUID, canonical
        // temporary location and verified ad hoc signature. Never register
        // the production identity from an acceptance build.
        let roundtrip = std::env::var("VOLSIFT_QA_LOGIN_ROUNDTRIP").as_deref() == Ok("1");
        let background = std::env::var("VOLSIFT_BACKGROUND_ACCEPTANCE").as_deref() == Ok("1");
        let real_tree = std::env::var("DISKLOOM_UI_SCENARIO").as_deref() == Ok("real-tree");
        eprintln!(
            "VOLSIFT_NATIVE_LOGIN roundtrip={roundtrip} background={background} real_tree={real_tree}"
        );
        if !roundtrip || !background || !real_tree {
            return false;
        }
        let Ok(canonical) = path.canonicalize() else {
            eprintln!("VOLSIFT_NATIVE_LOGIN canonical=false");
            return false;
        };
        let Some(folder) = canonical.parent() else {
            eprintln!("VOLSIFT_NATIVE_LOGIN guard=parent_folder allowed=false");
            return false;
        };
        let Some(name) = folder.file_name().and_then(|name| name.to_str()) else {
            eprintln!("VOLSIFT_NATIVE_LOGIN guard=folder_name allowed=false");
            return false;
        };
        let Some(id) = name.strip_prefix("volsift-background-qa-") else {
            eprintln!("VOLSIFT_NATIVE_LOGIN guard=folder_prefix allowed=false");
            return false;
        };
        let app_name = canonical
            .file_name()
            .is_some_and(|name| name == "Volsift.app");
        let temp_root = folder.parent() == Some(std::path::Path::new("/private/tmp"));
        let uuid = uuid::Uuid::parse_str(id).is_ok();
        let matching_id = identifier == format!("io.github.bruceblink.volsift.qa.{id}");
        eprintln!(
            "VOLSIFT_NATIVE_LOGIN canonical=true app_name={app_name} temp_root={temp_root} uuid={uuid} matching_id={matching_id}"
        );
        if !app_name || !temp_root || !uuid || !matching_id {
            return false;
        }
        let verified = std::process::Command::new("/usr/bin/codesign")
            .args(["--verify", "--strict"])
            .arg(&canonical)
            .output()
            .is_ok_and(|output| output.status.success());
        let adhoc = verified
            && std::process::Command::new("/usr/bin/codesign")
                .args(["-d", "--verbose=4"])
                .arg(&canonical)
                .output()
                .is_ok_and(|output| {
                    output.status.success()
                        && String::from_utf8_lossy(&output.stderr)
                            .lines()
                            .any(|line| line == "Signature=adhoc")
                });
        eprintln!("VOLSIFT_NATIVE_LOGIN signature_verified={verified} adhoc={adhoc}");
        adhoc
    }
}

#[cfg(feature = "ui-acceptance")]
fn login_bundle_allowed() -> bool {
    static ALLOWED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ALLOWED.get_or_init(login_bundle_allowed_uncached)
}

#[cfg(not(feature = "ui-acceptance"))]
fn login_bundle_allowed() -> bool {
    login_bundle_allowed_uncached()
}

#[allow(unsafe_code, reason = "Call the public SMAppService Objective-C API")]
fn service() -> Option<Retained<AnyObject>> {
    let class = AnyClass::get(c"SMAppService");
    #[cfg(feature = "ui-acceptance")]
    static SERVICE_TRACE: std::sync::Once = std::sync::Once::new();
    #[cfg(feature = "ui-acceptance")]
    SERVICE_TRACE.call_once(|| eprintln!("VOLSIFT_NATIVE_LOGIN service_class={}", class.is_some()));
    let class = class?;
    // SAFETY: mainAppService returns the framework's shared main app service.
    let service: Option<Retained<AnyObject>> = unsafe { msg_send![class, mainAppService] };
    #[cfg(feature = "ui-acceptance")]
    {
        static INSTANCE_TRACE: std::sync::Once = std::sync::Once::new();
        INSTANCE_TRACE.call_once(|| {
            eprintln!(
                "VOLSIFT_NATIVE_LOGIN service_instance={}",
                service.is_some()
            )
        });
    }
    service
}

/// Read the system's current login item state. Unbundled launches cannot register.
#[allow(unsafe_code, reason = "Read the public SMAppService status enum")]
pub fn login_status() -> LoginStatus {
    if !login_bundle_allowed() {
        return LoginStatus::Unavailable;
    }
    let Some(service) = service() else {
        return LoginStatus::Unavailable;
    };
    // SAFETY: SMAppService.status returns an NSInteger enum.
    let status: isize = unsafe { msg_send![&*service, status] };
    #[cfg(feature = "ui-acceptance")]
    {
        use std::sync::atomic::{AtomicIsize, Ordering};
        static LAST_STATUS: AtomicIsize = AtomicIsize::new(isize::MIN);
        if LAST_STATUS.swap(status, Ordering::Relaxed) != status {
            eprintln!("VOLSIFT_NATIVE_LOGIN raw_status={status}");
        }
    }
    match status {
        0isize => LoginStatus::Disabled,
        1 => LoginStatus::Enabled,
        2 => LoginStatus::RequiresApproval,
        // A valid main-app service can return NotFound before its first
        // registration. The caller can offer an explicit registration attempt.
        3 => LoginStatus::Disabled,
        _ => LoginStatus::Unavailable,
    }
}

/// Called only by the user's explicit login setting action.
#[allow(
    unsafe_code,
    reason = "Call SMAppService with its NSError out parameter"
)]
pub fn set_login_enabled(enabled: bool) -> Result<LoginStatus, String> {
    if !login_bundle_allowed() {
        return Err("登录启动需要已安装的 Volsift 应用包".into());
    }
    let service = service().ok_or_else(|| "系统登录项接口不可用".to_owned())?;
    let mut error: *mut NSError = std::ptr::null_mut();
    // SAFETY: the selectors accept an autoreleasing NSError out parameter.
    let success: Bool = unsafe {
        if enabled {
            msg_send![&*service, registerAndReturnError: &mut error]
        } else {
            msg_send![&*service, unregisterAndReturnError: &mut error]
        }
    };
    if !success.as_bool() {
        let message = if error.is_null() {
            "系统未完成登录项设置".to_owned()
        } else {
            // SAFETY: the framework supplied a valid error for this call.
            unsafe { (&*error).localizedDescription().to_string() }
        };
        return Err(message);
    }
    Ok(login_status())
}

/// Request notification permission only after an explicit user action.
pub fn request_notification_permission() {
    #[cfg(not(feature = "ui-acceptance"))]
    if is_product_bundle() {
        use block2::RcBlock;
        use objc2_user_notifications::{UNAuthorizationOptions, UNUserNotificationCenter};
        let completion = RcBlock::new(|granted: Bool, _error: *mut NSError| {
            eprintln!("Volsift 通知授权结果 granted={}", granted.as_bool());
        });
        UNUserNotificationCenter::currentNotificationCenter()
            .requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert,
                &completion,
            );
    }
}

/// Deliver only a count. The menu remains available if notifications are denied.
pub fn notify_candidates(count: usize) {
    #[cfg(not(feature = "ui-acceptance"))]
    if count > 0 && is_product_bundle() {
        use objc2_user_notifications::{
            UNMutableNotificationContent, UNNotificationRequest, UNUserNotificationCenter,
        };
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str("Volsift 发现清理候选"));
        content.setBody(&NSString::from_str(&format!(
            "后台只读扫描发现 {count} 个候选目录。打开 Volsift 复核。"
        )));
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(NOTIFICATION_ID),
            &content,
            None,
        );
        UNUserNotificationCenter::currentNotificationCenter()
            .addNotificationRequest_withCompletionHandler(&request, None);
    }
    #[cfg(feature = "ui-acceptance")]
    let _ = count;
}
