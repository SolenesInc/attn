use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{ClassType, MainThreadMarker, msg_send};
use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType};
use objc2_foundation::NSPoint;

type Waiting = Vec<Box<dyn FnOnce()>>;
type Awaiting = Box<dyn FnOnce(bool)>;
type BeforeQuit = Box<dyn FnOnce(Box<dyn FnOnce()>)>;

const BEFORE_WAITING: usize = 1 << 5;

/// Chromium wakes its pump with one posted event as it quits. After the app menu's Quit the pump
/// slept until some other event came, 0.2 s to 1.8 s on 6 of 12 quits on macvm (Cmd+Q and Apple
/// Event, 10 quits: at most 16 ms), and one more posted event 50 ms later woke it at once; so,
/// inferred, AppKit drops Chromium's event as the menu closes.
const WAKE_PUMP_SECONDS: f64 = 0.05;
const LOOK_AGAIN_SECONDS: f64 = 0.02;

const PANIC_EXIT: i32 = 101;

thread_local! {
    static WAITING: RefCell<Option<Waiting>> = const { RefCell::new(Some(Vec::new())) };
    static GUARD: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    static PUMP_RETURNED: Cell<bool> = const { Cell::new(false) };
    static BEFORE_QUIT: RefCell<Option<BeforeQuit>> = const { RefCell::new(None) };
    static FLUSH_COOKIES: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
    static AWAITED: RefCell<HashMap<u64, Awaiting>> = RefCell::new(HashMap::new());
    static UNENDING: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

/// Runs `initialize`, then Chromium's own pump nested in the app's run loop, from a one-shot
/// timer on the main run loop's default mode (F5: 5 of 5 launches trapped when CefInitialize ran
/// from `on_ready`, none of 5 from the timer). As the app quits, `before_quit` runs and hands
/// back, from the run loop, to end the pump; Chromium then shuts down, writing what its pages
/// stored, and the quit ends the app without its run loop turning again, which would run what
/// Chromium left on it. A quit without the shutdown runs `flush_cookies` before the pump ends.
pub(super) fn start(
    guard: PathBuf,
    initialize: impl FnOnce() -> bool + 'static,
    before_quit: impl FnOnce(Box<dyn FnOnce()>) + 'static,
    flush_cookies: impl FnOnce() + 'static,
) {
    GUARD.set(Some(guard));
    BEFORE_QUIT.set(Some(Box::new(before_quit)));
    FLUSH_COOKIES.set(Some(Box::new(flush_cookies)));
    after(0.0, move || {
        if initialize() {
            crate::crash_log::CHROMIUM_RUNS.store(true, Ordering::Relaxed);
            end_on_quit();
            rune::nested_loop(|| {
                cef::run_message_loop();
                PUMP_RETURNED.set(true);
                if UNENDING.with_borrow(HashSet::is_empty) {
                    cef::shutdown();
                }
                if stopped_by_a_panic() {
                    // SAFETY: ends the process at once, running none of its destructors.
                    unsafe { libc::_exit(PANIC_EXIT) }
                }
            });
        } else {
            keep_guard();
        }
    });
}

/// Current CoreFoundation time in seconds.
pub(super) fn now() -> f64 {
    // SAFETY: CoreFoundation clock getter, thread-safe with no preconditions.
    unsafe { CFAbsoluteTimeGetCurrent() }
}

/// Runs `f` once on the main run loop's default mode, `seconds` from now.
pub(in crate::browser) fn after(seconds: f64, f: impl FnOnce() + 'static) {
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

/// Something Chromium does once, on a thread of its own, that the main thread waits for.
#[derive(Clone, Copy)]
pub(super) struct Moment(u64);

impl Moment {
    pub(super) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        Moment(NEXT.fetch_add(1, Ordering::Relaxed))
    }

    /// Runs `f` on the main thread with true once the moment comes, or with false when it has not
    /// come `longest` seconds from now.
    pub(super) fn wait(self, longest: f64, f: impl FnOnce(bool) + 'static) {
        AWAITED.with_borrow_mut(|awaited| awaited.insert(self.0, Box::new(f)));
        after(longest, move || self.settle(false));
    }

    pub(super) fn came(self) {
        dispatch2::DispatchQueue::main().exec_async(move || self.settle(true));
    }

    fn settle(self, came: bool) {
        if let Some(f) = AWAITED.with_borrow_mut(|awaited| awaited.remove(&self.0)) {
            f(came);
        }
    }
}

/// Runs `then` with true once `holds` does, or with false when it has not `longest` seconds from
/// now.
pub(super) fn once(
    longest: f64,
    holds: impl Fn() -> bool + 'static,
    then: impl FnOnce(bool) + 'static,
) {
    fn look(until: f64, holds: impl Fn() -> bool + 'static, then: impl FnOnce(bool) + 'static) {
        let held = holds();
        if held || now() >= until {
            return then(held);
        }
        after(LOOK_AGAIN_SECONDS, move || look(until, holds, then));
    }
    look(now() + longest, holds, then);
}

extern "C" fn fired(_timer: *mut c_void, info: *mut c_void) {
    // SAFETY: `info` is the closure `after` leaked, and a one-shot timer fires once.
    let f = unsafe { Box::from_raw(info.cast::<Box<dyn FnOnce()>>()) };
    f();
}

/// A quit ends Chromium's pump from its own loop, outside any winit handler: ending it inside one,
/// such as the quit key's, posts Chromium's will-terminate into the handler and aborts the app (F5).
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
    if !rune::quitting() && !stopped_by_a_panic() {
        return;
    }
    // SAFETY: the observer whose callout this is, on the main thread.
    unsafe { CFRunLoopObserverInvalidate(observer) };
    match BEFORE_QUIT.take() {
        Some(before_quit) => before_quit(Box::new(end_pump)),
        None => end_pump(),
    }
}

pub fn stopped_by_a_panic() -> bool {
    !rune::quitting()
        && MainThreadMarker::new()
            .is_some_and(|mtm| !NSApplication::sharedApplication(mtm).isRunning())
}

fn end_pump() {
    if !UNENDING.with_borrow(HashSet::is_empty)
        && let Some(flush) = FLUSH_COOKIES.take()
    {
        flush();
    }
    cef::quit_message_loop();
    wake_pump_until_it_returns();
}

fn wake_pump_until_it_returns() {
    // SAFETY: a repeating timer with no context, added to the main run loop on the main thread.
    unsafe {
        let timer = CFRunLoopTimerCreate(
            std::ptr::null(),
            CFAbsoluteTimeGetCurrent() + WAKE_PUMP_SECONDS,
            WAKE_PUMP_SECONDS,
            0,
            0,
            wake_pump,
            std::ptr::null_mut(),
        );
        CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopDefaultMode);
        CFRelease(timer);
    }
}

extern "C" fn wake_pump(timer: *mut c_void, _info: *mut c_void) {
    let Some(mtm) = MainThreadMarker::new().filter(|_| !PUMP_RETURNED.get()) else {
        // SAFETY: the timer whose callout this is, on the main thread.
        unsafe { CFRunLoopTimerInvalidate(timer) };
        return;
    };
    let nothing: *mut AnyObject = std::ptr::null_mut();
    // SAFETY: AppKit's class method for an application-defined event, with no window or
    // graphics context, on the main thread.
    let wake: Option<Retained<NSEvent>> = unsafe {
        msg_send![
            NSEvent::class(),
            otherEventWithType: NSEventType::ApplicationDefined,
            location: NSPoint::new(0.0, 0.0),
            modifierFlags: NSEventModifierFlags::empty(),
            timestamp: 0.0f64,
            windowNumber: 0isize,
            context: nothing,
            subtype: 0i16,
            data1: 0isize,
            data2: 0isize
        ]
    };
    if let Some(wake) = wake {
        NSApplication::sharedApplication(mtm).postEvent_atStart(&wake, false);
    }
}

/// Keeps `profile`'s context for the rest of this run of the app, which then ends without
/// Chromium's shutdown, once an extension is added to the profile's `extensions.settings`: ending
/// the context clears the content settings of each extension listed there, which Chromium
/// registers only as the profile loads, and crashes on one added since (7 of 7 quits on macvm).
/// Chromium saves the addition about 10 s after it.
pub(super) fn never_end(profile: &str) {
    UNENDING.with_borrow_mut(|unending| unending.insert(profile.to_owned()));
}

pub(super) fn can_end(profile: &str) -> bool {
    UNENDING.with_borrow(|unending| !unending.contains(profile))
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
    fn CFRunLoopTimerInvalidate(timer: *mut c_void);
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
