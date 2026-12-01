//! The main window parked for the packaged-app harness: at the right edge of the desktop, with
//! `ATTN_HARNESS_PARK_VISIBLE_PX` points on screen, where its floating never covers the person's
//! work. AppKit opens the window where it fits on screen and moves it onto a screen when a display
//! change leaves it off every one, so the app parks it again after each move and resize.

use std::cell::RefCell;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2_app_kit::{
    NSScreen, NSView, NSWindow, NSWindowDidMoveNotification, NSWindowDidResizeNotification,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSPoint, NSRect};

thread_local! {
    static WATCHES: RefCell<Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>> = const { RefCell::new(Vec::new()) };
}

/// Parks `window` when the harness asks for it, and parks it again after every move or resize.
pub(super) fn keep(window: &rune::WindowHandle) {
    let (Some(showing), Some(window)) = (showing_points(), ns_window(window)) else {
        return;
    };
    park(&window, showing);
    let moved = window.clone();
    let reparks = RcBlock::new(move |_: NonNull<NSNotification>| park(&moved, showing));
    let center = NSNotificationCenter::defaultCenter();
    let changes = unsafe { [NSWindowDidMoveNotification, NSWindowDidResizeNotification] };
    let watches = changes.map(|change| unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(change),
            Some(&window),
            None,
            &reparks,
        )
    });
    WATCHES.with_borrow_mut(|earlier| {
        for observer in std::mem::replace(earlier, watches.into()) {
            let observer: &AnyObject = (*observer).as_ref();
            unsafe { center.removeObserver(observer) };
        }
    });
}

fn showing_points() -> Option<f64> {
    let points: u32 = std::env::var("ATTN_HARNESS_PARK_VISIBLE_PX")
        .ok()?
        .parse()
        .ok()?;
    (points > 0).then_some(f64::from(points))
}

fn park(window: &NSWindow, showing: f64) {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let Some(edge) = NSScreen::screens(mtm)
        .iter()
        .map(|screen| screen.frame())
        .max_by(|a, b| right(a).total_cmp(&right(b)))
    else {
        return;
    };
    let frame = window.frame();
    let top = (frame.origin.y + frame.size.height).clamp(
        edge.origin.y + frame.size.height.min(edge.size.height),
        edge.origin.y + edge.size.height,
    );
    let parked = NSPoint::new(right(&edge) - showing, top);
    if parked.x != frame.origin.x || parked.y != frame.origin.y + frame.size.height {
        window.setFrameTopLeftPoint(parked);
    }
}

fn right(rect: &NSRect) -> f64 {
    rect.origin.x + rect.size.width
}

fn ns_window(window: &rune::WindowHandle) -> Option<Retained<NSWindow>> {
    let view = window
        .with_raw_handle(|handle| match handle.as_raw() {
            raw_window_handle::RawWindowHandle::AppKit(appkit) => Some(appkit.ns_view.as_ptr()),
            _ => None,
        })
        .ok()
        .flatten()?;
    unsafe { Retained::retain(view.cast::<NSView>()) }?.window()
}
