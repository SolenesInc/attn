use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;

type Waiting = Vec<Box<dyn FnOnce()>>;

thread_local! {
    static START: RefCell<Option<Box<dyn FnOnce() -> bool>>> = const { RefCell::new(None) };
    static WAITING: RefCell<Option<Waiting>> = const { RefCell::new(Some(Vec::new())) };
    static GUARD: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Runs `initialize`, then Chromium's own pump nested in the app's run loop, from a one-shot
/// timer on the main run loop's default mode (F5: 5 of 5 launches trapped when CefInitialize ran
/// from `on_ready`, none of 5 from the timer).
pub(super) fn start(guard: PathBuf, initialize: impl FnOnce() -> bool + 'static) {
    GUARD.set(Some(guard));
    START.set(Some(Box::new(initialize)));
    // SAFETY: a one-shot timer with no context, added to the main run loop on the main thread.
    unsafe {
        let timer = CFRunLoopTimerCreate(
            std::ptr::null(),
            CFAbsoluteTimeGetCurrent(),
            0.0,
            0,
            0,
            fired,
            std::ptr::null_mut(),
        );
        CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopDefaultMode);
        CFRelease(timer);
    }
}

extern "C" fn fired(_timer: *mut c_void, _info: *mut c_void) {
    let Some(initialize) = START.take() else {
        return;
    };
    if initialize() {
        cef::run_message_loop();
    } else {
        keep_guard();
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

/// Clears the launch guard once Chromium has loaded a page, or failed to, or the app quits on
/// its own.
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

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFRunLoopAddTimer(rl: *mut c_void, timer: *mut c_void, mode: *const c_void);
    fn CFRelease(cf: *const c_void);
    fn CFRunLoopTimerCreate(
        allocator: *const c_void,
        fire_date: f64,
        interval: f64,
        flags: u64,
        order: isize,
        callout: extern "C" fn(*mut c_void, *mut c_void),
        context: *mut c_void,
    ) -> *mut c_void;
}
