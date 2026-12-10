//! The phone's Home Screen long press on Quiet's icon (iOS Quick Actions, Android App
//! Shortcuts): 新建文档, which opens a new document where 新建 would put it, its title
//! taking the keyboard. The items are set from here at launch and whenever the language
//! changes, so their words follow the app's own language (`tr`), not the system's.
//!
//! A picked item reaches the app as its type through `on_open_urls` (`Incoming`): iOS's
//! scene delegate hands the item's type over (vendor patch 0066), Android's shortcut is an
//! ACTION_VIEW intent for QuietActivity whose data is the type. `quiet-shortcut:` is no
//! scheme the system knows, so no link from a page or another app can open one.

/// What the types start with.
pub const PREFIX: &str = "quiet-shortcut:";
/// 新建文档.
pub const NEW: &str = "new";

pub fn is_shortcut(s: &str) -> bool { s.starts_with(PREFIX) }

/// (type, title) of each item, in the menu's order.
fn items() -> Vec<(String, &'static str)> { vec![(format!("{PREFIX}{NEW}"), crate::settings::tr("新建文档", "New document"))] }

/// Sets the items, in the current language (once per language; again on the next call
/// when the app was not up yet to take them, as when the settings are first read).
pub fn install() {
    if !cfg!(any(target_os = "ios", target_os = "android")) { return }
    use std::sync::atomic::{AtomicU8, Ordering};
    static DONE: AtomicU8 = AtomicU8::new(u8::MAX);
    let lang = crate::settings::lang() as u8;
    if DONE.load(Ordering::Relaxed) == lang { return }
    if set(&items()) { DONE.store(lang, Ordering::Relaxed); }
}

#[cfg(target_os = "ios")]
fn set(items: &[(String, &'static str)]) -> bool {
    use objc2::rc::Retained;
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2::msg_send;
    use objc2_foundation::{NSArray, NSString};
    // UIKit's, looked up by name as `ios_auth` does; the icon is the asset catalog's template image (Nucleo's pen).
    let (Some(item_class), Some(icon_class), Some(app_class)) = (AnyClass::get(c"UIApplicationShortcutItem"), AnyClass::get(c"UIApplicationShortcutIcon"), AnyClass::get(c"UIApplication")) else { return false };
    let made: Vec<Retained<AnyObject>> = items.iter().filter_map(|(kind, title)| unsafe {
        let icon: *mut AnyObject = msg_send![icon_class, iconWithTemplateImageName: &*NSString::from_str("shortcut-new")];
        let item: *mut AnyObject = msg_send![item_class, alloc];
        let nil: *const AnyObject = std::ptr::null();
        let item: *mut AnyObject = msg_send![item, initWithType: &*NSString::from_str(kind), localizedTitle: &*NSString::from_str(title), localizedSubtitle: nil, icon: icon, userInfo: nil];
        Retained::from_raw(item)
    }).collect();
    let array = NSArray::from_retained_slice(&made);
    unsafe {
        let app: *mut AnyObject = msg_send![app_class, sharedApplication];
        if app.is_null() { return false }
        let _: () = msg_send![app, setShortcutItems: &*array];
    }
    true
}

#[cfg(target_os = "android")]
fn set(items: &[(String, &'static str)]) -> bool {
    // QuietActivity.setHomeShortcuts: type and title, one item per two lines.
    crate::android::set_home_shortcuts(&items.iter().map(|(k, t)| format!("{k}\n{t}")).collect::<Vec<_>>().join("\n"))
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
fn set(_: &[(String, &'static str)]) -> bool { true }
