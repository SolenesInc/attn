use std::cell::Cell;
use std::ffi::CStr;

use objc2::runtime::{AnyClass, AnyObject, AnyProtocol, Bool, Imp, Sel};
use objc2::{MainThreadMarker, ffi, sel};
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};

type SendEvent = unsafe extern "C-unwind" fn(&NSApplication, Sel, &NSEvent);

thread_local! {
    static HANDLING: Cell<bool> = const { Cell::new(false) };
    static ORIGINAL: Cell<Option<SendEvent>> = const { Cell::new(None) };
    static PRESSED: Cell<NSEventModifierFlags> = const { Cell::new(NSEventModifierFlags(0)) };
}

/// Whether ⌘ was down at the person's last press. Chromium reports the link a press opens after
/// the press, when the keys may already be up.
pub(super) fn pressed_with_command() -> bool {
    PRESSED.get().contains(NSEventModifierFlags::Command)
}

/// What an agent's action opens comes from no press of the person's.
pub(super) fn forget_press() {
    PRESSED.set(NSEventModifierFlags(0));
}

unsafe extern "C-unwind" fn is_handling(_: &AnyObject, _: Sel) -> Bool {
    Bool::new(HANDLING.get())
}

unsafe extern "C-unwind" fn set_handling(_: &AnyObject, _: Sel, on: Bool) {
    HANDLING.set(on.as_bool());
}

/// The app menu's Quit item claims `event`, a key press, read as AppKit reads a key equivalent: by
/// the key's characters with ⌘ held, which a layout such as Dvorak - QWERTY ⌘ or Russian maps to
/// QWERTY. AppKit offers a press to the key window before the menu, and Chromium's own window, such
/// as DevTools, takes ⌘Q as Chrome's quit, which puts Chromium's delegate on NSApp, after which
/// winit aborts the app (3 of 3 quits on macvm).
fn quits(app: &NSApplication, event: &NSEvent) -> bool {
    let mask = NSEventModifierFlags::Command
        | NSEventModifierFlags::Shift
        | NSEventModifierFlags::Option
        | NSEventModifierFlags::Control;
    let Some(item) = app
        .mainMenu()
        .and_then(|menu| menu.itemAtIndex(0))
        .and_then(|app_menu| app_menu.submenu())
        .and_then(|app_menu| {
            (0..app_menu.numberOfItems())
                .filter_map(|i| app_menu.itemAtIndex(i))
                .find(|item| item.action() == Some(sel!(terminate:)))
        })
    else {
        return false;
    };
    let key = item.keyEquivalent().to_string();
    let typed = event
        .charactersByApplyingModifiers(NSEventModifierFlags::Command)
        .map(|typed| typed.to_string().to_lowercase());
    !key.is_empty()
        && typed.as_deref() == Some(key.as_str())
        && event.modifierFlags() & mask == item.keyEquivalentModifierMask() & mask
}

unsafe extern "C-unwind" fn send_event(app: &NSApplication, sel: Sel, event: &NSEvent) {
    if event.r#type() == NSEventType::KeyDown && quits(app, event) {
        app.terminate(None);
        return;
    }
    if matches!(
        event.r#type(),
        NSEventType::LeftMouseDown | NSEventType::OtherMouseDown | NSEventType::KeyDown
    ) {
        PRESSED.set(event.modifierFlags());
    }
    let was = HANDLING.replace(true);
    if let Some(original) = ORIGINAL.get() {
        unsafe { original(app, sel, event) };
    }
    HANDLING.set(was);
}

fn protocol(name: &CStr) -> *const AnyProtocol {
    if let Some(found) = AnyProtocol::get(name) {
        return found;
    }
    unsafe {
        let made = ffi::objc_allocateProtocol(name.as_ptr());
        ffi::objc_registerProtocol(made);
        made
    }
}

pub(super) fn adopt(mtm: MainThreadMarker) {
    let app = NSApplication::sharedApplication(mtm);
    let class: &AnyClass = app.class();
    if class.instance_method(sel!(isHandlingSendEvent)).is_some() {
        return;
    }
    let raw = class as *const AnyClass as *mut AnyClass;
    unsafe {
        let is: Imp = std::mem::transmute(is_handling as unsafe extern "C-unwind" fn(_, _) -> _);
        let set: Imp = std::mem::transmute(set_handling as unsafe extern "C-unwind" fn(_, _, _));
        ffi::class_addMethod(raw, sel!(isHandlingSendEvent), is, c"B@:".as_ptr());
        ffi::class_addMethod(raw, sel!(setHandlingSendEvent:), set, c"v@:B".as_ptr());
        for name in [c"CrAppProtocol", c"CrAppControlProtocol", c"CefAppProtocol"] {
            ffi::class_addProtocol(raw, protocol(name));
        }
        let method = class
            .instance_method(sel!(sendEvent:))
            .expect("NSApplication has sendEvent:");
        let ours: Imp = std::mem::transmute(send_event as SendEvent);
        let original = method.set_implementation(ours);
        ORIGINAL.set(Some(std::mem::transmute::<Imp, SendEvent>(original)));
    }
}
