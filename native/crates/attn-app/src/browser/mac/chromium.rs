//! Spike: browser tiles' pages in Chromium (CEF), each a child view of the window's content view,
//! which CEF runs Alloy style. The Asks panel's page stays on WebKit. Picked at launch when the
//! bundle carries CEF's framework.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::rc::Rc;

use attn_cef::cef::{self, ImplBrowser, ImplBrowserHost, ImplFrame};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::NSView;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::{PageClip, reply, same, tell};
use crate::browser::{
    BrowserHost, Control, Heard, PageId, PickLayer, Placement, Tab, is_tracked_url,
};
use crate::keymap::Zoom;

/// Starts CEF when the bundle carries it; `None` keeps every page on WebKit.
pub(super) fn start(
    content: Retained<NSView>,
    mtm: MainThreadMarker,
    cookie_jar: Option<&Path>,
) -> Option<ChromiumHost> {
    if !attn_cef::framework_present() || std::env::var_os("ATTN_CEF_OFF").is_some() {
        return None;
    }
    let root = cookie_jar?.parent()?.join("chromium");
    let extensions: Vec<String> = std::fs::read_dir(root.join("extensions"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("manifest.json").exists())
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    let mut switches = vec![
        ("use-mock-keychain".to_owned(), None),
        (
            "disable-features".to_owned(),
            Some("MediaRouter,AsyncDns".to_owned()),
        ),
    ];
    if !extensions.is_empty() {
        switches.push(("load-extension".to_owned(), Some(extensions.join(","))));
    }
    let port = std::env::var("ATTN_CEF_DEVTOOLS_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(0);
    let started = attn_cef::start(attn_cef::Options {
        cache_root: root.join("profiles"),
        switches,
        remote_debugging_port: port,
        log_file: Some(root.join("cef.log")),
    });
    match started {
        Ok(()) => {
            eprintln!(
                "attn-app: browser tiles run on Chromium, extensions: {}",
                extensions.len()
            );
            Some(ChromiumHost {
                mtm,
                content,
                pages: HashMap::new(),
            })
        }
        Err(why) => {
            eprintln!("attn-app: browser tiles stay on WebKit: {why}");
            None
        }
    }
}

/// Routes the Asks panel's page to WebKit and tiles' pages to Chromium.
pub(super) struct Routed {
    pub webkit: Box<dyn BrowserHost>,
    pub chromium: ChromiumHost,
}

impl Routed {
    fn host(&mut self, page: &PageId) -> &mut dyn BrowserHost {
        match page {
            PageId::Asks => &mut *self.webkit,
            PageId::Tile(_) => &mut self.chromium,
        }
    }
}

impl BrowserHost for Routed {
    fn open(&mut self, page: &PageId, tabs: &[Tab], shown: usize) {
        self.host(page).open(page, tabs, shown)
    }
    fn open_tab(&mut self, page: &PageId, tab: Tab) {
        self.host(page).open_tab(page, tab)
    }
    fn tab_count(&self, page: &PageId) -> usize {
        match page {
            PageId::Asks => self.webkit.tab_count(page),
            PageId::Tile(_) => self.chromium.tab_count(page),
        }
    }
    fn select_tab(&mut self, page: &PageId, index: usize) {
        self.host(page).select_tab(page, index)
    }
    fn close_tab(&mut self, page: &PageId, index: usize) {
        self.host(page).close_tab(page, index)
    }
    fn navigate(&mut self, page: &PageId, url: &str) {
        self.host(page).navigate(page, url)
    }
    fn reload(&mut self, page: &PageId) {
        self.host(page).reload(page)
    }
    fn back(&mut self, page: &PageId) {
        self.host(page).back(page)
    }
    fn forward(&mut self, page: &PageId) {
        self.host(page).forward(page)
    }
    fn zoom(&mut self, page: &PageId, toward: Zoom) {
        self.host(page).zoom(page, toward)
    }
    fn close(&mut self, page: &PageId) {
        self.host(page).close(page)
    }
    fn place(&mut self, page: &PageId, at: Option<Placement>) -> bool {
        self.host(page).place(page, at)
    }
    fn focus(&mut self, page: &PageId, focused: bool) {
        self.host(page).focus(page, focused)
    }
    fn control(&mut self, page: &PageId, request: Control) {
        self.host(page).control(page, request)
    }
    fn pick(&mut self, page: &PageId, layer: PickLayer) {
        self.host(page).pick(page, layer)
    }
    fn proposed(&mut self, page: &PageId, reply: u64, outcome: Result<(), String>) {
        self.host(page).proposed(page, reply, outcome)
    }
    fn quit(&mut self) {
        self.webkit.quit();
    }
}

pub(super) struct ChromiumHost {
    mtm: MainThreadMarker,
    content: Retained<NSView>,
    pages: HashMap<PageId, Page>,
}

struct Page {
    clip: Retained<PageClip>,
    told: Rc<Told>,
    view_frame: Rc<Cell<NSRect>>,
    made: Rc<RefCell<Option<Made>>>,
}

/// The page's browser and its view, once CEF has started and made them.
struct Made {
    browser: cef::Browser,
    view: Retained<NSView>,
}

impl Page {
    fn browser(&self) -> Option<cef::Browser> {
        self.made.borrow().as_ref().map(|m| m.browser.clone())
    }
}

/// The tile's tabs. The spike runs one Chromium browser per tile, and showing a tab loads its
/// address in it.
struct Told {
    page: PageId,
    tabs: RefCell<Vec<Tab>>,
    shown: Cell<usize>,
}

impl Told {
    fn tabs(&self) {
        tell(Heard::Tabs {
            page: self.page.clone(),
            tabs: self.tabs.borrow().clone(),
            shown: self.shown.get(),
        });
    }

    fn shown_url(&self) -> Option<String> {
        self.tabs
            .borrow()
            .get(self.shown.get())
            .map(|t| t.url.clone())
    }

    fn update(&self, change: impl FnOnce(&mut Tab)) {
        if let Some(tab) = self.tabs.borrow_mut().get_mut(self.shown.get()) {
            change(tab);
        }
        self.tabs();
    }
}

impl attn_cef::PageEvents for Told {
    fn address(&self, url: String) {
        eprintln!("attn-cef: address {url} at {}", attn_cef::epoch_ms());
        if is_tracked_url(&url) {
            tell(Heard::Located {
                page: self.page.clone(),
                url: url.clone(),
            });
        }
        self.update(|tab| tab.url = url);
    }
    fn title(&self, title: String) {
        self.update(|tab| tab.title = title);
    }
    fn loaded(&self, status: i32) {
        eprintln!("attn-cef: loaded {status} at {}", attn_cef::epoch_ms());
    }
    fn focused(&self) {
        tell(Heard::Focused {
            page: self.page.clone(),
        });
    }
}

fn rect(r: [f32; 4]) -> NSRect {
    NSRect::new(
        NSPoint::new(f64::from(r[0]), f64::from(r[1])),
        NSSize::new(f64::from(r[2]), f64::from(r[3])),
    )
}

impl ChromiumHost {
    fn browser(&self, page: &PageId) -> Option<cef::Browser> {
        self.pages.get(page).and_then(Page::browser)
    }

    /// Gives the keyboard back to the window when the page's view, or a view in it, holds it.
    fn focus_window_from(&self, page: &Page) {
        let Some(window) = page.clip.window() else {
            return;
        };
        let inside = window.firstResponder().is_some_and(|responder| {
            responder
                .downcast_ref::<NSView>()
                .is_some_and(|view| view.isDescendantOf(&page.clip))
        });
        if inside {
            let content = window.contentView();
            window.makeFirstResponder(content.as_deref().map(|view| &**view));
        }
    }
}

impl BrowserHost for ChromiumHost {
    fn open(&mut self, page: &PageId, tabs: &[Tab], shown: usize) {
        let told = Rc::new(Told {
            page: page.clone(),
            tabs: RefCell::new(tabs.to_vec()),
            shown: Cell::new(shown.min(tabs.len().saturating_sub(1))),
        });
        let Some(url) = told.shown_url() else {
            return;
        };
        let none = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
        let clip = PageClip::new(self.mtm, none);
        clip.setClipsToBounds(true);
        clip.setHidden(true);
        self.content.addSubview(&clip);
        eprintln!("attn-cef: open {url} at {}", attn_cef::epoch_ms());
        let view_frame = Rc::new(Cell::new(none));
        let made = Rc::new(RefCell::new(None));
        let (parent, frame, slot, events) =
            (clip.clone(), view_frame.clone(), made.clone(), told.clone());
        attn_cef::when_ready(move || {
            if unsafe { parent.superview() }.is_none() {
                return;
            }
            let handle = Retained::as_ptr(&parent) as *mut c_void;
            let Some(browser) = attn_cef::open_child(handle, [0, 0, 800, 600], &url, events) else {
                eprintln!("attn-app: Chromium made no browser for {url}");
                return;
            };
            let view = browser
                .host()
                .map(|h| h.window_handle())
                .and_then(|h| unsafe { Retained::retain(h.cast::<NSView>()) });
            let Some(view) = view else {
                eprintln!("attn-app: Chromium's browser has no view");
                return;
            };
            view.setFrame(frame.get());
            *slot.borrow_mut() = Some(Made { browser, view });
        });
        self.pages.insert(
            page.clone(),
            Page {
                clip,
                told,
                view_frame,
                made,
            },
        );
    }

    fn open_tab(&mut self, page: &PageId, tab: Tab) {
        let Some(told) = self.pages.get(page).map(|p| p.told.clone()) else {
            return;
        };
        let url = tab.url.clone();
        told.tabs.borrow_mut().push(tab);
        told.shown.set(told.tabs.borrow().len() - 1);
        told.tabs();
        self.navigate(page, &url);
    }

    fn tab_count(&self, page: &PageId) -> usize {
        self.pages
            .get(page)
            .map_or(0, |shown| shown.told.tabs.borrow().len())
    }

    fn select_tab(&mut self, page: &PageId, index: usize) {
        let Some(told) = self.pages.get(page).map(|p| p.told.clone()) else {
            return;
        };
        if index >= told.tabs.borrow().len() || index == told.shown.get() {
            return;
        }
        told.shown.set(index);
        told.tabs();
        if let Some(url) = told.shown_url() {
            self.navigate(page, &url);
        }
    }

    fn close_tab(&mut self, page: &PageId, index: usize) {
        let Some(told) = self.pages.get(page).map(|p| p.told.clone()) else {
            return;
        };
        let count = told.tabs.borrow().len();
        if index >= count || count == 1 {
            return;
        }
        told.tabs.borrow_mut().remove(index);
        let shown = told.shown.get();
        let reload = index == shown;
        if index < shown || shown >= count - 1 {
            told.shown.set(shown.saturating_sub(1));
        }
        told.tabs();
        if reload {
            if let Some(url) = told.shown_url() {
                self.navigate(page, &url);
            }
        }
    }

    fn navigate(&mut self, page: &PageId, url: &str) {
        if let Some(frame) = self.browser(page).and_then(|b| b.main_frame()) {
            frame.load_url(Some(&cef::CefString::from(url)));
        }
    }

    fn reload(&mut self, page: &PageId) {
        if let Some(browser) = self.browser(page) {
            browser.reload();
        }
    }

    fn back(&mut self, page: &PageId) {
        if let Some(browser) = self.browser(page) {
            browser.go_back();
        }
    }

    fn forward(&mut self, page: &PageId) {
        if let Some(browser) = self.browser(page) {
            browser.go_forward();
        }
    }

    fn zoom(&mut self, page: &PageId, toward: Zoom) {
        if let Some(host) = self.browser(page).and_then(|b| b.host()) {
            let level = match toward {
                Zoom::In => host.zoom_level() + 0.5,
                Zoom::Out => host.zoom_level() - 0.5,
                Zoom::ActualSize => 0.0,
            };
            host.set_zoom_level(level);
        }
    }

    fn close(&mut self, page: &PageId) {
        let Some(gone) = self.pages.remove(page) else {
            return;
        };
        self.focus_window_from(&gone);
        if let Some(host) = gone.browser().and_then(|b| b.host()) {
            host.close_browser(1);
        }
        gone.clip.removeFromSuperview();
    }

    fn place(&mut self, page: &PageId, at: Option<Placement>) -> bool {
        let Some(shown) = self.pages.get(page) else {
            return false;
        };
        let Some(at) = at else {
            self.focus_window_from(shown);
            shown.clip.setHidden(true);
            return true;
        };
        if at.window.is_some() {
            self.focus_window_from(shown);
            shown.clip.setHidden(true);
            return false;
        }
        let parent = unsafe { shown.clip.superview() };
        if !parent.is_some_and(|parent| same(&parent, &*self.content)) {
            shown.clip.removeFromSuperview();
            self.content.addSubview(&shown.clip);
        }
        let [vx, vy, _, _] = at.visible;
        let [fx, fy, fw, fh] = at.frame;
        shown.clip.setFrame(rect(at.visible));
        shown.view_frame.set(rect([fx - vx, fy - vy, fw, fh]));
        if let Some(made) = shown.made.borrow().as_ref() {
            made.view.setFrame(shown.view_frame.get());
        }
        shown.clip.setHidden(false);
        true
    }

    fn focus(&mut self, page: &PageId, focused: bool) {
        let Some(shown) = self.pages.get(page) else {
            return;
        };
        if !focused {
            return self.focus_window_from(shown);
        }
        if let Some(host) = shown.browser().and_then(|b| b.host()) {
            host.set_focus(1);
        }
    }

    fn control(&mut self, _page: &PageId, request: Control) {
        reply(
            request.request_id,
            Err("the Chromium proof build answers no agent verbs".into()),
        );
    }
}
