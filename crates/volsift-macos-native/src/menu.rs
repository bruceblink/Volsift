//! AppKit status item. Its objects and callbacks remain on the main thread.

use std::cell::RefCell;

use async_channel::Sender;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSBezierPath, NSColor, NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem,
};
use objc2_foundation::{
    MainThreadMarker, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString,
};

/// Commands delivered to the desktop's existing application view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundAction {
    /// Show the existing desktop window.
    ShowWindow,
    /// Pause or resume the scheduled scanner.
    TogglePause,
    /// Show the latest in-memory scan report.
    ShowResults,
    /// Request a safe application quit.
    Quit,
}

struct StatusMenu {
    _item: Retained<NSStatusItem>,
    _target: Retained<MenuTarget>,
    status: Retained<NSMenuItem>,
    pause: Retained<NSMenuItem>,
    results: Retained<NSMenuItem>,
    sender: Sender<BackgroundAction>,
}

thread_local! {
    static MENU: RefCell<Option<StatusMenu>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. AppKit calls this
    // target on the main thread while StatusMenu retains it.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    struct MenuTarget;

    unsafe impl NSObjectProtocol for MenuTarget {}

    impl MenuTarget {
        #[unsafe(method(volsiftMenuAction:))]
        fn menu_action(&self, item: &NSMenuItem) {
            let action = match item.tag() {
                1 => BackgroundAction::ShowWindow,
                2 => BackgroundAction::TogglePause,
                3 => BackgroundAction::ShowResults,
                4 => BackgroundAction::Quit,
                _ => return,
            };
            MENU.with_borrow(|menu| {
                if let Some(menu) = menu
                    && let Err(error) = menu.sender.try_send(action)
                {
                    eprintln!("Volsift 菜单操作未送达 {action:?}: {error}");
                }
            });
        }
    }
);

impl MenuTarget {
    #[allow(
        unsafe_code,
        reason = "Initialize the NSObject subclass using its superclass initializer"
    )]
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        // SAFETY: NSObject's init is the designated initializer for this class.
        unsafe { msg_send![super(this), init] }
    }
}

/// Install one status item on the main thread. Returns false if AppKit cannot
/// provide a button, in which case the desktop must keep normal close behavior.
pub fn install(sender: Sender<BackgroundAction>) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    if MENU.with_borrow(|menu| menu.is_some()) {
        return false;
    }
    let item = NSStatusBar::systemStatusBar().statusItemWithLength(-1.0);
    let Some(button) = item.button(mtm) else {
        NSStatusBar::systemStatusBar().removeStatusItem(&item);
        return false;
    };
    let target = MenuTarget::new(mtm);
    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    let show = menu_item("显示 Volsift", "volsift-show-window", 1, &target, mtm);
    let status = menu_item(
        "后台扫描：未启用",
        "volsift-background-status",
        0,
        &target,
        mtm,
    );
    status.setEnabled(false);
    let pause = menu_item("暂停后台扫描", "volsift-toggle-background", 2, &target, mtm);
    pause.setEnabled(false);
    let results = menu_item("查看扫描结果", "volsift-show-results", 3, &target, mtm);
    results.setEnabled(false);
    let quit = menu_item("退出 Volsift", "volsift-quit", 4, &target, mtm);
    for entry in [&show, &status, &pause, &results, &quit] {
        menu.addItem(entry);
    }
    item.setMenu(Some(&menu));
    button.setImage(Some(&status_image()));
    button.setToolTip(Some(&NSString::from_str("Volsift")));
    set_accessibility_id(&button, "volsift-status-item");
    set_accessibility_label(&button, "Volsift");
    #[cfg(feature = "ui-acceptance")]
    trace_status(&item, &button);
    #[cfg(not(feature = "ui-acceptance"))]
    super::notifications::install(sender.clone());
    MENU.with_borrow_mut(|state| {
        *state = Some(StatusMenu {
            _item: item,
            _target: target,
            status,
            pause,
            results,
            sender,
        });
    });
    true
}

#[allow(
    unsafe_code,
    reason = "Connect AppKit menu items to the retained Objective-C target"
)]
fn menu_item(
    title: &str,
    identifier: &str,
    tag: isize,
    target: &MenuTarget,
    mtm: MainThreadMarker,
) -> Retained<NSMenuItem> {
    // SAFETY: the selector is implemented by MenuTarget and the target is retained.
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            (tag != 0).then_some(sel!(volsiftMenuAction:)),
            &NSString::from_str(""),
        )
    };
    item.setTag(tag);
    if tag != 0 {
        // SAFETY: StatusMenu retains the target for the lifetime of the menu.
        unsafe { item.setTarget(Some(target)) };
    }
    set_accessibility_id(&item, identifier);
    item
}

#[allow(
    unsafe_code,
    reason = "Set the accessibility identifier when supported by AppKit"
)]
fn set_accessibility_id(object: &AnyObject, identifier: &str) {
    // Some AppKit menu items do not implement the accessibility setter.
    // Their visible titles remain available to accessibility in that case.
    unsafe {
        let supported: objc2::runtime::Bool =
            msg_send![object, respondsToSelector: sel!(setAccessibilityIdentifier:)];
        if supported.as_bool() {
            let _: () =
                msg_send![object, setAccessibilityIdentifier: &*NSString::from_str(identifier)];
        }
    }
}

#[allow(
    unsafe_code,
    reason = "Set the AppKit status button's accessibility label"
)]
fn set_accessibility_label(object: &AnyObject, label: &str) {
    // SAFETY: Check the selector before sending it to the native object.
    unsafe {
        let supported: Bool = msg_send![object, respondsToSelector: sel!(setAccessibilityLabel:)];
        if supported.as_bool() {
            let _: () = msg_send![object, setAccessibilityLabel: &*NSString::from_str(label)];
        }
    }
}

#[cfg(feature = "ui-acceptance")]
#[allow(
    unsafe_code,
    reason = "Read the owned status button's accessibility metadata for native QA"
)]
fn trace_status(item: &NSStatusItem, button: &objc2_app_kit::NSStatusBarButton) {
    let window = button.window();
    let number = window.as_ref().map(|window| window.windowNumber());
    let rect = window.as_ref().map(|window| {
        let in_window = button.convertRect_toView(button.bounds(), None);
        window.convertRectToScreen(in_window)
    });
    let template = button.image().is_some_and(|image| image.isTemplate());
    // SAFETY: These are the public NSAccessibility getters on the owned button.
    let (label, identifier): (Option<Retained<NSString>>, Option<Retained<NSString>>) = unsafe {
        let label = msg_send![button, accessibilityLabel];
        let identifier = msg_send![button, accessibilityIdentifier];
        (label, identifier)
    };
    eprintln!(
        "VOLSIFT_NATIVE_STATUS visible={} button_window={} window_number={:?} appkit_screen_rect={:?} template={} label={:?} identifier={:?}",
        item.isVisible(),
        window.is_some(),
        number,
        rect.map(|rect| [
            rect.origin.x,
            rect.origin.y,
            rect.size.width,
            rect.size.height
        ]),
        template,
        label.map(|label| label.to_string()),
        identifier.map(|identifier| identifier.to_string()),
    );
}

/// Draw the stacked brand mark as a monochrome template. AppKit adapts it to
/// the menu bar's current appearance.
fn status_image() -> Retained<NSImage> {
    let drawing = block2::RcBlock::new(|_: NSRect| {
        NSColor::blackColor().setFill();
        for y in [3.0, 8.4, 13.8] {
            let path = NSBezierPath::new();
            path.moveToPoint(NSPoint::new(9.0, y + 2.6));
            path.lineToPoint(NSPoint::new(17.0, y));
            path.lineToPoint(NSPoint::new(9.0, y - 2.6));
            path.lineToPoint(NSPoint::new(1.0, y));
            path.closePath();
            path.fill();
        }
        Bool::YES
    });
    let image =
        NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(18.0, 18.0), false, &drawing);
    image.setTemplate(true);
    image
}

/// Update the menu from the desktop's current in-memory scan state.
pub fn update_scan_menu(status: &str, can_pause: bool, paused: bool, has_results: bool) {
    MENU.with_borrow(|menu| {
        if let Some(menu) = menu {
            menu.status
                .setTitle(&NSString::from_str(&format!("后台扫描：{status}")));
            menu.pause.setTitle(&NSString::from_str(if paused {
                "恢复后台扫描"
            } else {
                "暂停后台扫描"
            }));
            menu.pause.setEnabled(can_pause);
            menu.results.setEnabled(has_results);
        }
    });
}

/// Reveal the existing application after its window was hidden.
pub fn unhide_application() {
    if let Some(mtm) = MainThreadMarker::new() {
        NSApplication::sharedApplication(mtm).unhide(None);
    }
}
