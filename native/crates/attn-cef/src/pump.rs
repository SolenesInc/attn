//! CEF's external message pump on the main dispatch queue: CEF says when it has work, from any
//! thread, and the main queue runs `CefDoMessageLoopWork` then. No timer runs when CEF asks for
//! nothing.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

static NOW: AtomicBool = AtomicBool::new(false);
static LATEST: AtomicU64 = AtomicU64::new(0);
static WORK: AtomicU64 = AtomicU64::new(0);

/// How many times the pump has run CEF's work, for measuring an idle page.
pub fn work_count() -> u64 {
    WORK.load(Ordering::Relaxed)
}

fn trace() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("ATTN_CEF_TRACE").is_some())
}

pub fn schedule(delay_ms: i64) {
    if trace() {
        eprintln!(
            "pump: schedule {delay_ms} main={}",
            objc2::MainThreadMarker::new().is_some()
        );
    }
    if delay_ms <= 0 {
        if !NOW.swap(true, Ordering::AcqRel) {
            unsafe { dispatch_async_f(&raw const _dispatch_main_q, std::ptr::null_mut(), now) };
        }
        return;
    }
    let id = LATEST.fetch_add(1, Ordering::AcqRel) + 1;
    let when = unsafe { dispatch_time(0, delay_ms.saturating_mul(1_000_000)) };
    unsafe { dispatch_after_f(when, &raw const _dispatch_main_q, id as *mut c_void, later) };
}

extern "C" fn now(_: *mut c_void) {
    NOW.store(false, Ordering::Release);
    work();
}

extern "C" fn later(id: *mut c_void) {
    if id as u64 == LATEST.load(Ordering::Acquire) {
        work();
    }
}

fn work() {
    let n = WORK.fetch_add(1, Ordering::Relaxed);
    if trace() {
        eprintln!("pump: work {n}");
    }
    cef::do_message_loop_work();
    if let Some(ms) = std::env::var("ATTN_CEF_FALLBACK_MS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        schedule(ms);
    }
}

/// Whether CEF runs Chromium's own macOS pump, nested in the app's run loop, instead of the
/// external pump. ATTN_CEF_PUMP=external picks the external pump.
pub fn native() -> bool {
    std::env::var("ATTN_CEF_PUMP").as_deref() != Ok("external")
}

thread_local! {
    static START: std::cell::Cell<Option<Box<dyn FnOnce() -> bool>>> = const { std::cell::Cell::new(None) };
}

/// Starts CEF and then Chromium's own pump from a one-shot timer on the main run loop's default
/// mode, outside any dispatch block or winit handler. `start` registers Chromium's run-loop
/// observers, and the pump must enter before the run-loop pass they were registered in exits:
/// an exit they never saw an entry for pops an empty stack in Chromium's pump and traps.
pub fn run_nested(start: impl FnOnce() -> bool + 'static) {
    START.set(Some(Box::new(start)));
    unsafe {
        let timer = CFRunLoopTimerCreate(
            std::ptr::null(),
            CFAbsoluteTimeGetCurrent(),
            0.0,
            0,
            0,
            nested,
            std::ptr::null_mut(),
        );
        CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopDefaultMode);
    }
}

extern "C" fn nested(_timer: *mut c_void, _info: *mut c_void) {
    let Some(start) = START.take() else {
        return;
    };
    if !start() {
        return;
    }
    if trace() {
        eprintln!("pump: CefRunMessageLoop starts");
    }
    cef::run_message_loop();
    if trace() {
        eprintln!("pump: CefRunMessageLoop ended");
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFRunLoopDefaultMode: *const c_void;
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFRunLoopGetMain() -> *mut c_void;
    fn CFRunLoopAddTimer(rl: *mut c_void, timer: *mut c_void, mode: *const c_void);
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

unsafe extern "C" {
    static _dispatch_main_q: c_void;
    fn dispatch_time(when: u64, delta: i64) -> u64;
    fn dispatch_async_f(
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
    fn dispatch_after_f(
        when: u64,
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
}
