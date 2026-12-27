//! Route only Volsift's own notification responses to the existing app view.

use std::cell::RefCell;

use async_channel::Sender;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_foundation::{NSObject, NSObjectProtocol};
use objc2_user_notifications::{
    UNNotificationResponse, UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};

use crate::BackgroundAction;

thread_local! {
    // The notification center holds its delegate weakly.
    static DELEGATE: RefCell<Option<Retained<NotificationDelegate>>> = const { RefCell::new(None) };
}

define_class!(
    // SAFETY: NSObject requires no special subclassing behavior. The only
    // instance state is a thread-safe channel, as callbacks may be off main.
    #[unsafe(super = NSObject)]
    #[ivars = Sender<BackgroundAction>]
    struct NotificationDelegate;

    unsafe impl NSObjectProtocol for NotificationDelegate {}

    unsafe impl UNUserNotificationCenterDelegate for NotificationDelegate {
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn received_response(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            completion: &block2::DynBlock<dyn Fn()>,
        ) {
            let identifier = response.notification().request().identifier();
            if identifier.to_string() == super::services::NOTIFICATION_ID
                && let Err(error) = self.ivars().try_send(BackgroundAction::ShowResults)
            {
                eprintln!("Volsift 通知操作未送达: {error}");
            }
            completion.call(());
        }
    }
);

impl NotificationDelegate {
    #[allow(
        unsafe_code,
        reason = "Initialize the Objective-C notification delegate"
    )]
    fn new(sender: Sender<BackgroundAction>) -> Retained<Self> {
        let this = Self::alloc().set_ivars(sender);
        // SAFETY: NSObject's initializer matches this subclass's initialization.
        unsafe { msg_send![super(this), init] }
    }
}

/// Set the delegate without requesting notification permission.
pub(super) fn install(sender: Sender<BackgroundAction>) {
    if !super::services::is_product_bundle() {
        return;
    }
    let delegate = NotificationDelegate::new(sender);
    UNUserNotificationCenter::currentNotificationCenter()
        .setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    DELEGATE.with_borrow_mut(|stored| *stored = Some(delegate));
}
