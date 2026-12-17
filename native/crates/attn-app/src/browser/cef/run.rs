use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;

type Waiting = Vec<Box<dyn FnOnce()>>;

const BEFORE_WAITING: usize = 1 << 5;

thread_local! {
    static WAITING: RefCell<Option<Waiting>> = const { RefCell::new(Some(Vec::new())) };
    static GUARD: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static BEFORE_QUIT: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

/// Runs `initialize`, then Chromium's own pump nested in the app's run loop, from a one-shot
/// timer on the main run loop's default mode (F5: 5 of 5 launches trapped when CefInitialize ran
/// from `on_ready`, none of 5 from the timer). `before_quit` runs once as the app quits.
pub(super) fn start(
    guard: PathBuf,
    initialize: impl FnOnce() -> bool + 'static,
    before_quit: impl FnOnce() + 'static,
) {
    GUARD.set(Some(guard));
    BEFORE_QUIT.set(Some(Box::new(before_quit)));
    after(0.0, move || {
        if initialize() {
            end_on_quit();
            cef::run_message_loop();
        } else {
            keep_guard();
        }
    });
}

/// Runs `f` once on the main run loop's default mode, `seconds` from now.
pub(super) fn after(seconds: f64, f: impl FnOnce() + 'static) {
    let f: Box<Box<dyn FnOnce()>> = Box::new(Box::new(f));
    let mut context = CFRunLoopTimerContext {
        version: 0,
        info: Box::into_raw(f).cast(),
        retain: std::ptr::null(),
        release: std::ptr::null(),
        copy_description: std::ptr::null(),
    };
    // SAFETY: a one-shot timer on the main run loop, on the main thread; `fired` takes back the
    // closure CFRunLoopTimerCreate copied the context's pointer to.
    unsafe {
        let timer = CFRunLoopTimerCreate(
            std::ptr::null(),
            CFAbsoluteTimeGetCurrent() + seconds,
            0.0,
            0,
            0,
            fired,
            &mut context,
        );
        CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopDefaultMode);
        CFRelease(timer);
    }
}

extern "C" fn fired(_timer: *mut c_void, info: *mut c_void) {
    // SAFETY: `info` is the closure `after` leaked, and a one-shot timer fires once.
    let f = unsafe { Box::from_raw(info.cast::<Box<dyn FnOnce()>>()) };
    f();
}

/// rune ends a quit started inside the app once `[NSApp run]` returns, which Chromium's pump keeps
/// from returning while it runs nested in it. So the pump, about to wait in its own mode after the
/// quit started, ends itself, and Chromium's will-terminate ends the app through rune's quit.
/// Ending it from inside a winit handler, such as the quit key's, posts that will-terminate into
/// the handler and aborts the app (F5).
fn end_on_quit() {
    // SAFETY: a repeating observer with no context, added to the main run loop on the main thread.
    unsafe {
        let observer = CFRunLoopObserverCreate(
            std::ptr::null(),
            BEFORE_WAITING,
            1,
            0,
            end_if_quitting,
            std::ptr::null_mut(),
        );
        CFRunLoopAddObserver(CFRunLoopGetMain(), observer, kCFRunLoopDefaultMode);
        CFRelease(observer);
    }
}

extern "C" fn end_if_quitting(observer: *mut c_void, _activity: usize, _info: *mut c_void) {
    if !rune::quitting() {
        return;
    }
    // SAFETY: the observer whose callout this is, on the main thread.
    unsafe { CFRunLoopObserverInvalidate(observer) };
    if let Some(before_quit) = BEFORE_QUIT.take() {
        before_quit();
        cef::quit_message_loop();
    }
}

/// Runs `before_quit` from the app's quit hooks unless the pump already did. The hooks run inside
/// a winit handler, where ending the pump would post a second will-terminate into it (F5).
pub(super) fn before_quit() {
    if let Some(before_quit) = BEFORE_QUIT.take() {
        before_quit();
    }
}

/// Leaves the launch guard for the app's next start, which then keeps browser tiles on WebKit.
fn keep_guard() {
    GUARD.take();
}

/// Runs `f` once CEF's context is up, at once when it is.
pub(super) fn when_ready(f: impl FnOnce() + 'static) {
    let now = WAITING.with_borrow_mut(|waiting| match waiting {
        Some(list) => {
            list.push(Box::new(f));
            None
        }
        None => Some(f),
    });
    if let Some(f) = now {
        f();
    }
}

/// Clears the launch guard once Chromium has loaded a page, or failed to, or is ready with no
/// page to load, or the app quits on its own.
pub(super) fn settled() {
    if let Some(guard) = GUARD.take()
        && let Err(why) = std::fs::remove_file(&guard)
    {
        eprintln!("attn-app: cannot remove {}: {why}", guard.display());
    }
}

pub(super) fn ready() {
    let waiting = WAITING.with_borrow_mut(Option::take).unwrap_or_default();
    for f in waiting {
        f();
    }
}

#[repr(C)]
struct CFRunLoopTimerContext {
    version: isize,
    info: *mut c_void,
    retain: *const c_void,
    release: *const c_void,
    copy_description: *const c_void,
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFRunLoopAddTimer(rl: *mut c_void, timer: *mut c_void, mode: *const c_void);
    fn CFRunLoopAddObserver(rl: *mut c_void, observer: *mut c_void, mode: *const c_void);
    fn CFRunLoopObserverCreate(
        allocator: *const c_void,
        activities: usize,
        repeats: u8,
        order: isize,
        callout: extern "C" fn(*mut c_void, usize, *mut c_void),
        context: *mut c_void,
    ) -> *mut c_void;
    fn CFRunLoopObserverInvalidate(observer: *mut c_void);
    fn CFRelease(cf: *const c_void);
    fn CFRunLoopTimerCreate(
        allocator: *const c_void,
        fire_date: f64,
        interval: f64,
        flags: u64,
        order: isize,
        callout: extern "C" fn(*mut c_void, *mut c_void),
        context: *mut CFRunLoopTimerContext,
    ) -> *mut c_void;
}
