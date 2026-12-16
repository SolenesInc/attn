//! A window with one view standing in for a browser tile, and a Chromium page as its child view.
//! PROBE_URL picks the page, CEF_SWITCHES adds switches ("name=value name2"), PROBE_CACHE the
//! cache root, PROBE_PORT the DevTools port.

#[cfg(target_os = "macos")]
fn main() {
    use objc2::MainThreadOnly;
    use objc2_app_kit::{
        NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSView, NSWindow,
        NSWindowStyleMask,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

    struct Print;
    impl attn_cef::PageEvents for Print {
        fn address(&self, url: String) {
            eprintln!("probe: address {url} at {}", attn_cef::epoch_ms());
        }
        fn title(&self, title: String) {
            eprintln!("probe: title {title}");
        }
        fn loaded(&self, status: i32) {
            eprintln!("probe: loaded {status} at {}", attn_cef::epoch_ms());
        }
    }

    let mtm = objc2::MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    let park = std::env::var("PROBE_PARK").is_ok();
    app.setActivationPolicy(if park {
        NSApplicationActivationPolicy::Accessory
    } else {
        NSApplicationActivationPolicy::Regular
    });
    let frame = NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(1200.0, 800.0));
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            frame,
            NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str("CEF probe"));
    let content = window.contentView().expect("content view");
    let tile = NSView::initWithFrame(
        NSView::alloc(mtm),
        NSRect::new(NSPoint::new(40.0, 40.0), NSSize::new(1120.0, 720.0)),
    );
    content.addSubview(&tile);
    if park {
        let right = objc2_app_kit::NSScreen::screens(mtm)
            .iter()
            .map(|s| s.frame().origin.x + s.frame().size.width)
            .fold(f64::MIN, f64::max);
        window.setFrameTopLeftPoint(NSPoint::new(right - 2.0, 900.0));
        window.orderFrontRegardless();
    } else {
        window.makeKeyAndOrderFront(None);
    }

    let switches = std::env::var("CEF_SWITCHES")
        .unwrap_or_default()
        .split_whitespace()
        .map(|s| match s.split_once('=') {
            Some((k, v)) => (k.to_owned(), Some(v.to_owned())),
            None => (s.to_owned(), None),
        })
        .collect();
    let cache = std::env::var("PROBE_CACHE").unwrap_or_else(|_| {
        format!(
            "{}/Library/Caches/attn-cef-probe",
            std::env::var("HOME").unwrap()
        )
    });
    let port = std::env::var("PROBE_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(9333);
    attn_cef::start(attn_cef::Options {
        cache_root: cache.into(),
        switches,
        remote_debugging_port: port,
        log_file: std::env::var("PROBE_LOG").ok().map(Into::into),
    })
    .expect("start CEF");
    let url = std::env::var("PROBE_URL").unwrap_or_else(|_| "https://example.com/".into());
    let parent = objc2::rc::Retained::as_ptr(&tile) as *mut std::ffi::c_void;
    attn_cef::when_ready(move || {
        eprintln!("probe: open {url} at {}", attn_cef::epoch_ms());
        let browser =
            attn_cef::open_child(parent, [0, 0, 1120, 720], &url, std::rc::Rc::new(Print));
        eprintln!("probe: browser {}", browser.is_some());
        std::mem::forget(browser);
    });
    app.run();
}

#[cfg(not(target_os = "macos"))]
fn main() {}
