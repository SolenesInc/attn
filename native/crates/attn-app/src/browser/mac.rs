#![expect(
    non_snake_case,
    reason = "Objective-C delegate methods in define_class! use camelCase selector names"
)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;

use base64::Engine;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, Message, define_class, msg_send, sel};
use objc2_app_kit::{
    NSAlert, NSAlertFirstButtonReturn, NSBitmapImageFileType, NSBitmapImageRep, NSEvent,
    NSEventModifierFlags, NSEventType, NSImage, NSResponder, NSTextField, NSView, NSWindow,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSArray, NSBundle, NSData, NSDate, NSDictionary, NSError, NSHTTPCookie, NSHTTPCookieDomain,
    NSHTTPCookieExpires, NSHTTPCookieName, NSHTTPCookiePath, NSHTTPCookieSameSitePolicy,
    NSHTTPCookieSecure, NSHTTPCookieValue, NSKeyValueObservingOptions, NSObject,
    NSObjectNSKeyValueObserverRegistration, NSPoint, NSRect, NSRunLoop, NSSize, NSString, NSURL,
    NSURLRequest, NSUUID, ns_string,
};
use objc2_web_kit::{
    WKContentWorld, WKFrameInfo, WKHTTPCookieStore, WKNavigation, WKNavigationAction,
    WKNavigationActionPolicy, WKNavigationDelegate, WKNavigationType, WKPDFConfiguration,
    WKSnapshotConfiguration, WKUIDelegate, WKUserScript, WKUserScriptInjectionTime, WKWebView,
    WKWebViewConfiguration, WKWebsiteDataStore, WKWindowFeatures,
};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Map, Value, json};

use super::drawing::{self, DRAW_WITHIN_SECONDS, NOT_DRAWN, SETTLED, TWO_FRAMES};
use super::{
    Alert, AlertKind, BrowserHost, Control, Heard, History, PageId, PickLayer, Placement, Seek,
    Step,
};
use crate::keymap::Zoom;

mod artifact;
mod find;
mod session_cookies;
mod signature;
mod stage;

pub(super) use signature::rsa_signed;

/// The agent's page script.
const RUNTIME_JS: &str = include_str!("runtime.js");
pub(super) const CONTROL_WORLD: &str = "attn-browser-control";
/// The Tauri app's store, so a person signed in there stays signed in here.
const DATA_STORE_ID: [u8; 16] = *b"attn-browser-v1!";
/// `_WKRenderingProgressEventFirstMeaningfulPaint`. A tab's web view stays transparent over its
/// tile until then, or until its page finishes loading, so the tile shows attn's own background in
/// place of WebKit's before the page draws. WebKit's first layout comes about 70 ms before its paint.
const FIRST_MEANINGFUL_PAINT: usize = 1 << 8;
const EMPTY_PICTURE: &str =
    "the browser screenshot is empty: what it pictures has no size on the page";

thread_local! {
    static WAKE: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
    /// When the find key was pressed, while the last key a page was offered is that one.
    static OFFERED_FIND_KEY: Cell<Option<f64>> = const { Cell::new(None) };
    /// Set while the window hands the keyboard to a page itself, which it need not hear about.
    static HANDING: Cell<bool> = const { Cell::new(false) };
    /// A page that just resigned first responder during an AppKit `makeFirstResponder:` call,
    /// cleared on the next runloop turn, so a rejected steal by another page restores it.
    static RESIGNING: RefCell<Option<Retained<PageView>>> = const { RefCell::new(None) };
    /// The tile windows' content views, by window key.
    static TILE_WINDOWS: RefCell<HashMap<String, Retained<NSView>>> = RefCell::new(HashMap::new());
    /// Loads that wait for the session cookies of the last launch to be back in the store, so a
    /// page's first request carries them. `None` once they are.
    static AWAITING_COOKIES: RefCell<Option<Vec<PendingLoad>>> = const { RefCell::new(None) };
}

type PendingLoad = (Retained<WKWebView>, String);

pub(crate) fn content_view(window: &rune::WindowHandle) -> Option<Retained<NSView>> {
    let content = window.with_raw_handle(|handle| match handle.as_raw() {
        raw_window_handle::RawWindowHandle::AppKit(appkit) => Some(appkit.ns_view.as_ptr()),
        _ => None,
    });
    content
        .ok()
        .flatten()
        .and_then(|view| unsafe { Retained::retain(view.cast::<NSView>()) })
}

pub(super) fn tile_window(key: &str) -> Option<Retained<NSView>> {
    TILE_WINDOWS.with_borrow(|windows| windows.get(key).cloned())
}

/// Puts `window`, which the app has shown, in front of its others and gives it the app's keys.
pub fn take_keys(window: &rune::WindowHandle) {
    if let Some(window) = content_view(window).and_then(|content| content.window()) {
        window.makeKeyAndOrderFront(None);
    }
}

pub fn adopt_tile_window(key: &str, window: &rune::WindowHandle) {
    if let Some(content) = content_view(window) {
        TILE_WINDOWS.with_borrow_mut(|windows| windows.insert(key.to_owned(), content));
        wake();
    }
}

pub fn install(
    window: &rune::WindowHandle,
    wake: impl Fn() + 'static,
    automation: bool,
    cookie_jar: Option<std::path::PathBuf>,
    daemon: String,
    chromium: Option<super::cef::Dirs>,
) {
    artifact::use_daemon(daemon);
    let Some(content) = content_view(window) else {
        eprintln!("attn-app: browser tiles are off: the window has no content view");
        return;
    };
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    WAKE.with_borrow_mut(|slot| *slot = Some(Box::new(wake)));
    let chromium = chromium.map(|dirs| super::cef::chromium(content.clone(), dirs));
    let webkit = WebKitHost::new(content, mtm, automation, cookie_jar);
    super::use_hosts(Box::new(webkit), chromium);
}

pub(super) fn wake() {
    WAKE.with_borrow(|wake| {
        if let Some(wake) = wake {
            wake();
        }
    });
}

pub(super) fn tell(heard: Heard) {
    super::hear(heard);
    wake();
}

pub(super) fn reply(request_id: String, result: Result<String, String>) {
    tell(Heard::Answered { request_id, result });
}

struct WebKitHost {
    mtm: MainThreadMarker,
    content: Retained<NSView>,
    config: Retained<WKWebViewConfiguration>,
    world: Retained<WKContentWorld>,
    pages: HashMap<PageId, Shown>,
    unoccluded: bool,
}

struct Shown {
    clip: Retained<PageClip>,
    tabs: Rc<RefCell<TabViews>>,
    location: Retained<LocationWatch>,
    dialogs: Retained<PageDialogs>,
    artifact: bool,
}

struct TabViews {
    tabs: Vec<TabView>,
    shown: usize,
    next_id: u64,
}

struct TabView {
    id: String,
    acting_id: u64,
    url: String,
    title: String,
    name: String,
    pinned: bool,
    web: Option<Retained<PageView>>,
}

impl TabView {
    fn live_url(&self) -> String {
        super::tab_url(
            self.web
                .as_deref()
                .and_then(|web| web_address(web))
                .as_deref(),
            &self.url,
        )
    }
}

impl TabViews {
    fn shown(&self) -> Option<Retained<PageView>> {
        self.tabs.get(self.shown)?.web.clone()
    }

    fn shown_tab(&self) -> Option<&TabView> {
        self.tabs.get(self.shown)
    }

    /// The tab agents' verbs run on ([`super::follow_shown_tab`]).
    fn agents(&self, page: &PageId) -> usize {
        let acting = super::host::agents_tab(page);
        (self.tabs.iter().position(|tab| tab.acting_id == acting)).unwrap_or(self.shown)
    }

    fn webs(&self) -> impl Iterator<Item = &Retained<PageView>> {
        self.tabs.iter().filter_map(|tab| tab.web.as_ref())
    }

    fn of(&mut self, web: &WKWebView) -> Option<&mut TabView> {
        (self.tabs.iter_mut()).find(|tab| tab.web.as_ref().is_some_and(|w| same(w, web)))
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn insert(&mut self, index: usize, tab: super::Tab) {
        let acting_id = self.alloc_id();
        self.tabs.insert(
            index,
            TabView {
                id: tab.id,
                acting_id,
                url: tab.url,
                title: tab.title,
                name: tab.name,
                pinned: tab.pinned,
                web: None,
            },
        );
        if index <= self.shown {
            self.shown += 1;
        }
    }

    fn followed(&self) -> Vec<super::Followed> {
        (self.tabs.iter())
            .map(|tab| super::Followed {
                id: tab.acting_id,
                empty: tab.live_url().is_empty(),
                pinned: tab.pinned,
            })
            .collect()
    }

    fn told(&self) -> Vec<super::Tab> {
        (self.tabs.iter())
            .map(|tab| super::Tab {
                id: tab.id.clone(),
                title: tab.title.clone(),
                url: tab.live_url(),
                name: tab.name.clone(),
                pinned: tab.pinned,
            })
            .collect()
    }

    fn lists_tabs(&self) -> bool {
        self.tabs.len() > 1 || self.tabs.iter().any(|tab| tab.pinned)
    }
}

fn watched_paths() -> [&'static NSString; 4] {
    [
        ns_string!("URL"),
        ns_string!("title"),
        ns_string!("canGoBack"),
        ns_string!("canGoForward"),
    ]
}

fn web_address(web: &WKWebView) -> Option<String> {
    Some(unsafe { web.URL() }?.absoluteString()?.to_string())
}

fn tell_tabs(page: &PageId, tabs: &TabViews) {
    let (told, shown) = (tabs.told(), tabs.shown);
    let agents = super::follow_shown_tab(page, &tabs.followed(), shown);
    tell(Heard::Tabs {
        page: page.clone(),
        tabs: told,
        shown,
        agents,
    });
}

fn tell_history(page: &PageId, tabs: &TabViews) {
    let history = (tabs.shown()).map_or_else(History::default, |web| History {
        back: unsafe { web.canGoBack() },
        forward: unsafe { web.canGoForward() },
    });
    tell(Heard::History {
        page: page.clone(),
        history,
    });
}

fn tell_location(page: &PageId, tab: &TabView) {
    let url = tab.live_url();
    if super::is_tracked_url(&url) {
        tell(Heard::Located {
            page: page.clone(),
            url,
        });
    }
}

impl WebKitHost {
    fn focus_window_from(&self, web: &WKWebView) {
        let Some(window) = web.window() else {
            return;
        };
        if window
            .firstResponder()
            .is_some_and(|responder| same(&responder, web))
        {
            HANDING.set(true);
            let content = window.contentView();
            window.makeFirstResponder(content.as_deref().map(|view| &**view));
            HANDING.set(false);
        }
    }

    fn content_of(&self, at: &Placement) -> Option<Retained<NSView>> {
        match &at.window {
            None => Some(self.content.clone()),
            Some(key) => tile_window(key),
        }
    }

    fn new(
        content: Retained<NSView>,
        mtm: MainThreadMarker,
        unoccluded: bool,
        cookie_jar: Option<std::path::PathBuf>,
    ) -> Self {
        let world =
            unsafe { WKContentWorld::worldWithName(&NSString::from_str(CONTROL_WORLD), mtm) };
        let config = unsafe { WKWebViewConfiguration::new(mtm) };
        unsafe {
            let store =
                WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID::from_bytes(DATA_STORE_ID), mtm);
            config.setWebsiteDataStore(&store);
            config
                .preferences()
                .setJavaScriptCanOpenWindowsAutomatically(false);
            let scripts = config.userContentController();
            let runtime =
                WKUserScript::initWithSource_injectionTime_forMainFrameOnly_inContentWorld(
                    WKUserScript::alloc(mtm),
                    &NSString::from_str(RUNTIME_JS),
                    WKUserScriptInjectionTime::AtDocumentStart,
                    false,
                    &world,
                );
            scripts.addUserScript(&runtime);
            config.setApplicationNameForUserAgent(safari_user_agent().as_deref());
            if let Some(jar) = cookie_jar {
                AWAITING_COOKIES.with_borrow_mut(|waiting| *waiting = Some(Vec::new()));
                session_cookies::restore_then_keep(
                    store.httpCookieStore(),
                    jar,
                    &scripts,
                    &world,
                    mtm,
                    || {
                        let waiting = AWAITING_COOKIES.with_borrow_mut(Option::take);
                        for (web, url) in waiting.into_iter().flatten() {
                            load(&web, &url);
                        }
                    },
                );
            }
        }
        WebKitHost {
            mtm,
            content,
            config,
            world,
            pages: HashMap::new(),
            unoccluded,
        }
    }

    fn web(&self, page: &PageId) -> Option<Retained<PageView>> {
        self.pages
            .get(page)
            .and_then(|shown| shown.tabs.borrow().shown())
    }

    fn web_of(&self, page: &PageId, tab: &str) -> Option<Retained<PageView>> {
        let tabs = self.pages.get(page)?.tabs.borrow();
        tabs.tabs.iter().find(|of| of.id == tab)?.web.clone()
    }

    fn agents_web(&self, page: &PageId) -> Option<Retained<PageView>> {
        let shown = self.pages.get(page)?;
        let agents = shown.tabs.borrow().agents(page);
        self.loaded(shown, agents)
    }

    fn navigate_tab(&self, page: &PageId, shown: &Shown, index: usize, url: &str) {
        let (was_empty, web) = {
            let mut tabs = shown.tabs.borrow_mut();
            let Some(tab) = tabs.tabs.get_mut(index) else {
                return;
            };
            let was_empty = tab.url.is_empty();
            tab.url = url.to_owned();
            (was_empty, tab.web.clone())
        };
        if let Some(web) = web {
            return load(&web, url);
        }
        let web = self.loaded(shown, index);
        if index == shown.tabs.borrow().shown
            && let Some(web) = web
        {
            web.setHidden(false);
        }
        if was_empty {
            tell_tabs(page, &shown.tabs.borrow());
        }
    }

    fn loaded(&self, shown: &Shown, index: usize) -> Option<Retained<PageView>> {
        let (ids, url, pinned, frame) = {
            let tabs = shown.tabs.borrow();
            let tab = tabs.tabs.get(index)?;
            if let Some(web) = &tab.web {
                return Some(web.clone());
            }
            if tab.url.is_empty() {
                return None;
            }
            (
                (tab.acting_id, tab.id.clone()),
                tab.url.clone(),
                tab.pinned,
                tabs.shown().map(|web| web.frame()),
            )
        };
        let web = self.tab_view(
            ids,
            &shown.clip,
            &self.config,
            &shown.location,
            &shown.dialogs,
            shown.artifact,
        );
        if let Some(frame) = frame {
            web.setFrame(frame);
        }
        web.setHidden(true);
        web.ivars().pinned.set(pinned);
        shown.tabs.borrow_mut().tabs[index].web = Some(web.clone());
        load(&web, &url);
        Some(web)
    }

    fn tab_view(
        &self,
        (tab, id): (u64, String),
        clip: &PageClip,
        config: &WKWebViewConfiguration,
        location: &LocationWatch,
        dialogs: &PageDialogs,
        artifact: bool,
    ) -> Retained<PageView> {
        let none = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
        let web = PageView::new(
            self.mtm,
            PageTab {
                page: dialogs.ivars().clone(),
                tab,
                id,
                pinned: Cell::new(false),
                commenting: Cell::new(false),
                painted_hidden: Cell::new(false),
                committing: RefCell::new(None),
                captures: Cell::new(0),
                home: RefCell::new(None),
                sought: RefCell::new(String::new()),
                knows_match: Cell::new(false),
                current_match: RefCell::new(None),
                reloading: Cell::new(false),
            },
            none,
            config,
        );
        if self.unoccluded {
            stage::watch_occlusion(&web, false);
        }
        if web.respondsToSelector(objc2::sel!(_setObservedRenderingProgressEvents:)) {
            web.setAlphaValue(0.0);
            let _: () = unsafe {
                msg_send![&*web, _setObservedRenderingProgressEvents: FIRST_MEANINGFUL_PAINT]
            };
        }
        unsafe {
            web.setUIDelegate(Some(ProtocolObject::from_ref(dialogs)));
            web.setNavigationDelegate(Some(ProtocolObject::from_ref(dialogs)));
            find::listen(&web, dialogs);
            for path in watched_paths() {
                web.addObserver_forKeyPath_options_context(
                    location,
                    path,
                    NSKeyValueObservingOptions::New,
                    std::ptr::null_mut(),
                );
            }
        }
        if !artifact {
            session_cookies::watch(&web);
        }
        clip.addSubview(&web);
        web
    }

    fn free_tab(&self, web: &PageView, location: &LocationWatch, artifact: bool) {
        AWAITING_COOKIES.with_borrow_mut(|waiting| {
            if let Some(loads) = waiting.as_mut() {
                loads.retain(|(queued, _)| !same(queued, web));
            }
        });
        stage::go_home(web);
        self.focus_window_from(web);
        unsafe {
            for path in watched_paths() {
                web.removeObserver_forKeyPath(location, path);
            }
            if !artifact {
                session_cookies::unwatch(web);
            }
            web.stopLoading();
            web.setUIDelegate(None);
            web.setNavigationDelegate(None);
        }
        web.removeFromSuperview();
    }

    fn swap_shown(&self, from: &PageView, to: &PageView) {
        let focused = from.holds_first_responder();
        to.setFrame(from.frame());
        to.setHidden(false);
        if focused && let Some(window) = to.window() {
            HANDING.set(true);
            let web: &NSResponder = to;
            window.makeFirstResponder(Some(web));
            HANDING.set(false);
        }
        from.setHidden(true);
    }
}

fn load(web: &WKWebView, url: &str) {
    let waiting = AWAITING_COOKIES.with_borrow_mut(|waiting| {
        let Some(loads) = waiting.as_mut() else {
            return false;
        };
        if let Some(existing) = loads.iter_mut().find(|(queued, _)| same(queued, web)) {
            existing.1 = url.to_owned();
        } else {
            loads.push((web.retain(), url.to_owned()));
        }
        true
    });
    if waiting {
        return;
    }
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
        unsafe { web.loadRequest(&NSURLRequest::requestWithURL(&url)) };
    }
}

impl BrowserHost for WebKitHost {
    fn quit(&mut self) {
        session_cookies::save_before_quit();
    }

    fn open(&mut self, page: &PageId, _profile: &str, tabs: &[super::Tab], shown: usize) {
        let Some(url) = tabs.get(shown).map(|tab| tab.url.clone()) else {
            return;
        };
        self.close(page);
        let url = url.as_str();
        let mtm = self.mtm;
        let none = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
        let clip = PageClip::new(mtm, none);
        clip.setClipsToBounds(true);
        clip.setHidden(true);
        let artifact = crate::artifact::is_page(url);
        let config = if artifact {
            artifact::config(mtm)
        } else {
            self.config.clone()
        };
        let dialogs = PageDialogs::new(mtm, page.clone());
        let tab_views: Vec<TabView> = tabs
            .iter()
            .enumerate()
            .map(|(i, tab)| TabView {
                id: tab.id.clone(),
                acting_id: i as u64,
                url: tab.url.clone(),
                title: tab.title.clone(),
                name: tab.name.clone(),
                pinned: tab.pinned,
                web: None,
            })
            .collect();
        let shown_acting_id = tab_views[shown].acting_id;
        let views = Rc::new(RefCell::new(TabViews {
            next_id: tab_views.len() as u64,
            tabs: tab_views,
            shown,
        }));
        let location = LocationWatch::new(mtm, page.clone(), views.clone());
        let web = self.tab_view(
            (shown_acting_id, tabs[shown].id.clone()),
            &clip,
            &config,
            &location,
            &dialogs,
            artifact,
        );
        web.ivars().pinned.set(tabs[shown].pinned);
        views.borrow_mut().tabs[shown].web = Some(web.clone());
        super::set_shown_tab(page, shown_acting_id);
        self.content.addSubview(&clip);
        if views.borrow().lists_tabs() {
            tell_tabs(page, &views.borrow());
        }
        self.pages.insert(
            page.clone(),
            Shown {
                clip,
                tabs: views,
                location,
                dialogs,
                artifact,
            },
        );
        artifact::asked(page, url);
        load(&web, url);
    }

    fn open_tab(&mut self, page: &PageId, tab: super::Tab) {
        let Some(shown) = self.pages.get(page) else {
            return;
        };
        if shown.artifact {
            return tell(Heard::OpenExternal { url: tab.url });
        }
        let index = shown.tabs.borrow().tabs.len();
        shown.tabs.borrow_mut().insert(index, tab);
        self.loaded(shown, index);
        tell_tabs(page, &shown.tabs.borrow());
    }

    fn insert_tab(&mut self, page: &PageId, index: usize, tab: super::Tab) {
        let Some(shown) = self.pages.get(page) else {
            return;
        };
        shown.tabs.borrow_mut().insert(index, tab);
        tell_tabs(page, &shown.tabs.borrow());
    }

    fn tabs(&self, page: &PageId) -> Option<super::OpenTabs> {
        let tabs = self.pages.get(page)?.tabs.borrow();
        Some(super::OpenTabs {
            tabs: tabs.told(),
            shown: tabs.shown,
            agents: tabs.agents(page),
            links: super::links_tab(page, &tabs.followed(), tabs.shown),
        })
    }

    fn pin_tab(&mut self, page: &PageId, index: usize, pinned: bool) {
        let Some(shown) = self.pages.get(page) else {
            return;
        };
        {
            let views = &mut *shown.tabs.borrow_mut();
            let Some(tab) = views.tabs.get_mut(index) else {
                return;
            };
            tab.pinned = pinned;
            if let Some(web) = &tab.web {
                web.ivars().pinned.set(pinned);
            }
            super::move_behind_pinned(&mut views.tabs, &mut views.shown, index, |tab| tab.pinned);
        }
        tell_tabs(page, &shown.tabs.borrow());
    }

    fn name_tab(&mut self, page: &PageId, index: usize, name: &str) {
        let Some(shown) = self.pages.get(page) else {
            return;
        };
        if let Some(tab) = shown.tabs.borrow_mut().tabs.get_mut(index) {
            tab.name = name.to_owned();
        }
        tell_tabs(page, &shown.tabs.borrow());
    }

    fn select_tab(&mut self, page: &PageId, index: usize) {
        let Some(shown) = self.pages.get(page) else {
            return;
        };
        let from = {
            let tabs = shown.tabs.borrow();
            if index == tabs.shown || index >= tabs.tabs.len() {
                return;
            }
            tabs.shown()
        };
        let to = self.loaded(shown, index);
        shown
            .tabs
            .borrow()
            .webs()
            .for_each(|web| stage::go_home(web));
        shown.tabs.borrow_mut().shown = index;
        match (&from, &to) {
            (Some(from), Some(to)) => self.swap_shown(from, to),
            (Some(from), None) => {
                self.focus_window_from(from);
                from.setHidden(true);
            }
            (None, Some(to)) => to.setHidden(false),
            (None, None) => {}
        }
        let tabs = shown.tabs.borrow();
        if let Some(tab) = tabs.shown_tab() {
            tell_location(page, tab);
        }
        tell_history(page, &tabs);
        tell_tabs(page, &tabs);
    }

    fn close_tab(&mut self, page: &PageId, index: usize) {
        let Some(shown) = self.pages.get(page) else {
            return;
        };
        let (closed, was_shown, next) = {
            let mut tabs = shown.tabs.borrow_mut();
            if tabs.tabs.len() < 2 || index >= tabs.tabs.len() {
                return;
            }
            let was = tabs.shown;
            let closed = tabs.tabs.remove(index);
            tabs.shown = match was {
                _ if index < was => was - 1,
                _ if index == was => index.min(tabs.tabs.len() - 1),
                _ => was,
            };
            (closed, index == was, tabs.shown)
        };
        let abandoned = super::forget_tab(page, closed.acting_id);
        let now = was_shown.then(|| self.loaded(shown, next)).flatten();
        for web in [&closed.web, &now].into_iter().flatten() {
            stage::go_home(web);
        }
        match (&closed.web, &now) {
            (Some(closed), Some(to)) => self.swap_shown(closed, to),
            (None, Some(to)) => to.setHidden(false),
            _ => {}
        }
        if let Some(closed) = &closed.web {
            self.free_tab(closed, &shown.location, shown.artifact);
        }
        for request_id in abandoned {
            tell(Heard::Abandoned {
                request_id,
                reason: "the browser tab closed".into(),
            });
        }
        let tabs = shown.tabs.borrow();
        if now.is_some()
            && let Some(tab) = tabs.shown_tab()
        {
            tell_location(page, tab);
        }
        tell_history(page, &tabs);
        tell_tabs(page, &tabs);
    }

    fn navigate(&mut self, page: &PageId, url: &str) {
        let Some(shown) = self.pages.get(page) else {
            return;
        };
        let index = shown.tabs.borrow().shown;
        artifact::asked(page, url);
        self.navigate_tab(page, shown, index, url);
    }

    fn navigate_behind(&mut self, page: &PageId, index: usize, url: &str) {
        if let Some(shown) = self.pages.get(page) {
            if let Some(tab) = shown.tabs.borrow().tabs.get(index) {
                super::set_shown_tab(page, tab.acting_id);
            }
            self.navigate_tab(page, shown, index, url);
        }
    }

    fn reload_behind(&mut self, page: &PageId) {
        if let Some(web) = self.agents_web(page) {
            unsafe { web.reload() };
        }
    }

    fn find(&mut self, page: &PageId, tab: &str, query: &str, seek: Seek) {
        if let Some(web) = self.web_of(page, tab) {
            find::find(&web, query, seek);
        }
    }

    fn stop_finding(&mut self, page: &PageId, tab: &str) {
        if let Some(web) = self.web_of(page, tab) {
            find::stop(&web);
        }
    }

    fn reload(&mut self, page: &PageId) {
        if let Some(web) = self.web(page) {
            unsafe { web.reload() };
        }
    }

    fn back(&mut self, page: &PageId) {
        if let Some(web) = self.web(page) {
            unsafe { web.goBack() };
        }
    }

    fn forward(&mut self, page: &PageId) {
        if let Some(web) = self.web(page) {
            unsafe { web.goForward() };
        }
    }

    fn address_at(&self, page: &PageId, step: Step) -> Option<String> {
        let list = unsafe { self.web(page)?.backForwardList() };
        let item = unsafe {
            match step {
                Step::Back => list.backItem(),
                Step::Forward => list.forwardItem(),
            }
        }?;
        Some(unsafe { item.URL() }.absoluteString()?.to_string())
    }

    fn zoom(&mut self, page: &PageId, toward: Zoom) {
        if let Some(web) = self.web(page) {
            unsafe { web.setPageZoom(next_zoom(web.pageZoom(), toward)) };
        }
    }

    fn close(&mut self, page: &PageId) {
        let Some(shown) = self.pages.remove(page) else {
            return;
        };
        let abandoned = super::host::forget(page);
        artifact::closed(page);
        let tabs = std::mem::take(&mut shown.tabs.borrow_mut().tabs);
        for web in tabs.into_iter().filter_map(|tab| tab.web) {
            self.free_tab(&web, &shown.location, shown.artifact);
        }
        shown.clip.removeFromSuperview();
        for request_id in abandoned {
            tell(Heard::Abandoned {
                request_id,
                reason: "the browser tile closed".into(),
            });
        }
    }

    fn place(&mut self, page: &PageId, at: Option<Placement>) -> bool {
        let Some(shown) = self.pages.get(page) else {
            return false;
        };
        let web = shown.tabs.borrow().shown();
        let Some(at) = at else {
            if let Some(web) = &web {
                self.focus_window_from(web);
            }
            shown.clip.setHidden(true);
            return true;
        };
        let Some(content) = self.content_of(&at) else {
            if let Some(web) = &web {
                self.focus_window_from(web);
            }
            shown.clip.setHidden(true);
            return false;
        };
        let parent = unsafe { shown.clip.superview() };
        if !parent.is_some_and(|parent| same(&parent, &*content)) {
            if let Some(web) = &web {
                self.focus_window_from(web);
            }
            shown.clip.removeFromSuperview();
            content.addSubview(&shown.clip);
        }
        let rect = |r: [f32; 4]| {
            NSRect::new(
                NSPoint::new(f64::from(r[0]), f64::from(r[1])),
                NSSize::new(f64::from(r[2]), f64::from(r[3])),
            )
        };
        let [vx, vy, _, _] = at.visible;
        let [fx, fy, fw, fh] = at.frame;
        shown.clip.setFrame(rect(at.visible));
        shown.clip.show_through(
            (at.holes.iter())
                .map(|[x, y, w, h]| rect([x - vx, y - vy, *w, *h]))
                .collect(),
        );
        for web in shown.tabs.borrow().webs() {
            web.setFrame(rect([fx - vx, fy - vy, fw, fh]));
        }
        shown.clip.setHidden(false);
        if (content.window()).is_some_and(|to| stage::window_draws(&to, self.unoccluded))
            && let Some(web) = shown.tabs.borrow().shown()
        {
            stage::go_home(&web);
        }
        true
    }

    fn bring_home(&mut self, page: &PageId) {
        self.place(page, None);
        if let Some(shown) = self.pages.get(page) {
            shown.clip.removeFromSuperview();
            self.content.addSubview(&shown.clip);
        }
    }

    fn focus(&mut self, page: &PageId, focused: bool) {
        let Some(shown) = self.web(page) else {
            return;
        };
        if !focused {
            return self.focus_window_from(&shown);
        }
        let Some(window) = shown.window() else {
            return;
        };
        let web: &NSResponder = &shown;
        if !window
            .firstResponder()
            .is_some_and(|responder| same(&responder, web))
        {
            HANDING.set(true);
            window.makeFirstResponder(Some(web));
            HANDING.set(false);
        }
    }

    fn pick(&mut self, page: &PageId, layer: PickLayer) {
        if let Some(shown) = self.pages.get(page).filter(|shown| shown.artifact)
            && let Some(web) = shown.tabs.borrow().shown()
        {
            web.ivars().commenting.set(layer != PickLayer::Off);
            artifact::pick(&web, layer, self.mtm);
        }
    }

    fn proposed(&mut self, _page: &PageId, reply: u64, outcome: Result<(), String>) {
        artifact::reply(reply, outcome);
    }

    fn control(&mut self, page: &PageId, request: Control) {
        let Some(web) = self.agents_web(page) else {
            return reply(
                request.request_id,
                Err("browser webview is not mounted".into()),
            );
        };
        let Some(clip) = self.pages.get(page).map(|shown| shown.clip.clone()) else {
            return;
        };
        let (world, unoccluded) = (self.world.clone(), self.unoccluded);
        web.act_once_committed(move |web| {
            if !drawing::captures(&request.action) || stage::draws(web, unoccluded) {
                return act(web, &world, request, None);
            }
            let view = web.retain();
            let staged = stage::Staged::new(view.clone(), clip, unoccluded);
            once_settled(web, &world.clone(), move |settled| match settled {
                Ok(()) => act(&view, &world, request, Some(staged)),
                Err(why) => reply(request.request_id, Err(why)),
            });
        });
    }
}

/// An agent's verb to answer, and the stage its page is on until then.
struct Asked {
    id: String,
    _staged: Option<stage::Staged>,
}

/// Answers once a page that just came to draw has settled, or with an error when it draws too few
/// frames in time.
fn once_settled(
    web: &WKWebView,
    world: &WKContentWorld,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    let (view, world_) = (web.retain(), world.retain());
    once_drawn(web, world, TWO_FRAMES, move |drew| match drew {
        Ok(()) => once_drawn(&view, &world_, SETTLED, done),
        Err(why) => done(Err(why)),
    });
}

fn once_drawn(
    web: &WKWebView,
    world: &WKContentWorld,
    frames: &str,
    done: impl FnOnce(Result<(), String>) + 'static,
) {
    let done = Rc::new(Cell::new(Some(done)));
    let late = done.clone();
    super::cef::after(DRAW_WITHIN_SECONDS, move || {
        if let Some(done) = late.take() {
            done(Err(NOT_DRAWN.into()));
        }
    });
    let handler = RcBlock::new(move |_: *mut AnyObject, error: *mut NSError| {
        if let Some(done) = done.take() {
            done(match unsafe { error.as_ref() } {
                Some(error) => Err(error.localizedDescription().to_string()),
                None => Ok(()),
            });
        }
    });
    unsafe {
        web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(&format!("return await {frames}")),
            None,
            None,
            world,
            Some(&handler),
        );
    }
}

fn act(web: &WKWebView, world: &WKContentWorld, request: Control, staged: Option<stage::Staged>) {
    let Control {
        request_id: id,
        action,
        params,
    } = request;
    let asked = Asked {
        id: id.clone(),
        _staged: staged,
    };
    match action.as_str() {
        "screenshot" => snapshot(web, None, asked),
        "element_screenshot" => {
            let target = web.retain();
            run_page_action(
                web,
                world,
                "get_element_screenshot_rect",
                &params,
                move |rect| {
                    let rect = rect.and_then(|raw| {
                        serde_json::from_str::<Value>(&raw)
                            .map_err(|why| format!("decode element screenshot rectangle: {why}"))
                    });
                    match rect {
                        Ok(rect) => snapshot(&target, Some(rect), asked),
                        Err(why) => reply(asked.id, Err(why)),
                    }
                },
            );
        }
        "print_page" => print_page(web, &params, asked),
        "get_all_cookies" | "get_cookie" | "add_cookie" | "delete_cookie"
        | "delete_all_cookies" => cookies(web, &action, &params, id),
        _ => run_page_action(web, world, &action, &params, move |result| {
            reply(id, result)
        }),
    }
}

const ZOOM_STEPS: [f64; 11] = [0.5, 0.75, 0.85, 1.0, 1.15, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0];

pub(super) fn next_zoom(current: f64, toward: Zoom) -> f64 {
    let step = match toward {
        Zoom::In => ZOOM_STEPS
            .into_iter()
            .find(|step| *step > current + f64::EPSILON),
        Zoom::Out => ZOOM_STEPS
            .into_iter()
            .rev()
            .find(|step| *step < current - f64::EPSILON),
        Zoom::ActualSize => Some(1.0),
    };
    step.unwrap_or(current)
}

/// The body of an async function that runs `action` in the page script and answers with its
/// JSON envelope.
pub(super) fn action_script(action: &str, params: &Map<String, Value>) -> String {
    format!(
        r#"try {{
  if (!window.__attnBrowser) {{ {runtime} }}
  if (!window.__attnBrowser) throw new Error('attn browser runtime failed to install');
  const value = await window.__attnBrowser.execute({action}, {params});
  return JSON.stringify({{ success: true, value }});
}} catch (error) {{
  return JSON.stringify({{ success: false, error: String(error?.message || error) }});
}}"#,
        runtime = RUNTIME_JS,
        action = Value::String(action.to_owned()),
        params = Value::Object(params.clone()),
    )
}

fn run_page_action(
    web: &WKWebView,
    world: &WKContentWorld,
    action: &str,
    params: &Map<String, Value>,
    done: impl FnOnce(Result<String, String>) + 'static,
) {
    let body = action_script(action, params);
    let done = Cell::new(Some(done));
    let handler = RcBlock::new(move |value: *mut AnyObject, error: *mut NSError| {
        let Some(done) = done.take() else { return };
        done(page_answer(value, error));
    });
    unsafe {
        web.callAsyncJavaScript_arguments_inFrame_inContentWorld_completionHandler(
            &NSString::from_str(&body),
            None,
            None,
            world,
            Some(&handler),
        );
    }
}

fn page_answer(value: *mut AnyObject, error: *mut NSError) -> Result<String, String> {
    if let Some(error) = unsafe { error.as_ref() } {
        return Err(error.localizedDescription().to_string());
    }
    let raw = unsafe { value.as_ref() }
        .and_then(|value| value.downcast_ref::<NSString>())
        .map(NSString::to_string)
        .ok_or("browser script returned no result")?;
    envelope(&raw)
}

/// The value of the page script's JSON envelope, or its error.
pub(super) fn envelope(raw: &str) -> Result<String, String> {
    let envelope: Value =
        serde_json::from_str(raw).map_err(|why| format!("decode browser runtime result: {why}"))?;
    if envelope.get("success").and_then(Value::as_bool) != Some(true) {
        return Err(envelope
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("browser runtime action failed")
            .to_owned());
    }
    Ok(envelope.get("value").unwrap_or(&Value::Null).to_string())
}

fn snapshot(web: &WKWebView, rect: Option<Value>, asked: Asked) {
    let mtm = MainThreadMarker::from(web);
    let config = rect.map(|rect| {
        let number = |key: &str| rect.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let config = unsafe { WKSnapshotConfiguration::new(mtm) };
        unsafe {
            config.setRect(CGRect::new(
                CGPoint::new(number("x"), number("y")),
                CGSize::new(number("width"), number("height")),
            ));
        }
        config
    });
    let asked = Cell::new(Some(asked));
    let handler = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        let Some(asked) = asked.take() else { return };
        let result = match (unsafe { image.as_ref() }, unsafe { error.as_ref() }) {
            (_, Some(error)) => Err(error.localizedDescription().to_string()),
            (None, None) => Err("browser screenshot returned no image".to_owned()),
            (Some(image), None) => png(image),
        };
        reply(asked.id, result);
    });
    unsafe { web.takeSnapshotWithConfiguration_completionHandler(config.as_deref(), &handler) };
}

fn png(image: &NSImage) -> Result<String, String> {
    let size = image.size();
    if size.width < 1.0 || size.height < 1.0 {
        return Err(EMPTY_PICTURE.to_owned());
    }
    let bitmap = image
        .TIFFRepresentation()
        .and_then(|tiff| NSBitmapImageRep::imageRepWithData(&tiff))
        .ok_or("browser screenshot could not be encoded")?;
    if bitmap.pixelsWide() <= 1 || bitmap.pixelsHigh() <= 1 {
        return Err(EMPTY_PICTURE.to_owned());
    }
    let data = unsafe {
        bitmap.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }
    .ok_or("browser screenshot could not be encoded")?;
    Ok(base64::engine::general_purpose::STANDARD.encode(data.to_vec()))
}

fn print_page(web: &WKWebView, params: &Map<String, Value>, asked: Asked) {
    let number = |group: &str, key: &str, fallback: f64| {
        params
            .get(group)
            .and_then(|g| g.get(key))
            .and_then(Value::as_f64)
            .unwrap_or(fallback)
    };
    let (width, height) = (
        number("page", "width", 21.0),
        number("page", "height", 29.7),
    );
    let (width, height) = match params.get("orientation").and_then(Value::as_str) {
        Some("landscape") => (height, width),
        _ => (width, height),
    };
    let [top, right, bottom, left] =
        ["top", "right", "bottom", "left"].map(|side| number("margin", side, 1.0));
    let style = format!(
        r#"(() => {{
  document.getElementById('__attn_print_style')?.remove();
  const style = document.createElement('style');
  style.id = '__attn_print_style';
  style.textContent = `@page {{ size: {width}cm {height}cm; margin: {top}cm {right}cm {bottom}cm {left}cm; }} @media print {{ body {{ -webkit-print-color-adjust: exact; print-color-adjust: exact; }} }}`;
  document.head.appendChild(style);
}})()"#
    );
    let target = web.retain();
    let asked = Cell::new(Some(asked));
    let styled = RcBlock::new(move |_: *mut AnyObject, _: *mut NSError| {
        let Some(asked) = asked.take() else { return };
        let mtm = MainThreadMarker::from(&*target);
        let config = unsafe { WKPDFConfiguration::new(mtm) };
        let unstyle = target.clone();
        let asked = Cell::new(Some(asked));
        let printed = RcBlock::new(move |data: *mut NSData, error: *mut NSError| {
            let Some(asked) = asked.take() else { return };
            unsafe {
                unstyle.evaluateJavaScript_completionHandler(
                    ns_string!("document.getElementById('__attn_print_style')?.remove()"),
                    None,
                );
            }
            let result = match (unsafe { data.as_ref() }, unsafe { error.as_ref() }) {
                (_, Some(error)) => Err(error.localizedDescription().to_string()),
                (None, None) => Err("browser PDF returned no data".to_owned()),
                (Some(data), None) => {
                    Ok(base64::engine::general_purpose::STANDARD.encode(data.to_vec()))
                }
            };
            reply(asked.id, result);
        });
        unsafe { target.createPDFWithConfiguration_completionHandler(Some(&config), &printed) };
    });
    unsafe { web.evaluateJavaScript_completionHandler(&NSString::from_str(&style), Some(&styled)) };
}

fn cookies(web: &WKWebView, action: &str, params: &Map<String, Value>, id: String) {
    let Some(url) = (unsafe { web.URL() }).and_then(|url| url.absoluteString()) else {
        return reply(id, Err("read browser URL: the page has no address".into()));
    };
    let url = url.to_string();
    let (host, path, secure) = url_parts(&url);
    let store = unsafe { web.configuration().websiteDataStore().httpCookieStore() };
    if action == "add_cookie" {
        let result = add_cookie(&store, &host, params, id.clone());
        if let Err(why) = result {
            reply(id, Err(why));
        }
        return;
    }
    let action = action.to_owned();
    let params = params.clone();
    let id = Cell::new(Some(id));
    let target = store.clone();
    let handler = RcBlock::new(move |all: NonNull<NSArray<NSHTTPCookie>>| {
        let Some(id) = id.take() else { return };
        let all = unsafe { all.as_ref() };
        let sent: Vec<Retained<NSHTTPCookie>> = all
            .iter()
            .filter(|cookie| {
                domain_matches(&host, &cookie.domain().to_string())
                    && path_matches(&path, &cookie.path().to_string())
                    && (!cookie.isSecure() || secure)
            })
            .collect();
        let name = params
            .get("name")
            .and_then(Value::as_str)
            .filter(|n| !n.is_empty());
        match action.as_str() {
            "get_all_cookies" => {
                reply(
                    id,
                    Ok(
                        Value::from(sent.iter().map(|c| cookie_value(c)).collect::<Vec<_>>())
                            .to_string(),
                    ),
                );
            }
            "get_cookie" => {
                let Some(name) = name else {
                    return reply(id, Err("name must be a non-empty string".into()));
                };
                let found = sent
                    .iter()
                    .find(|c| c.name().to_string() == name)
                    .map_or(Value::Null, |c| cookie_value(c));
                reply(id, Ok(found.to_string()));
            }
            _ => {
                if action == "delete_cookie" && name.is_none() {
                    return reply(id, Err("name must be a non-empty string".into()));
                }
                let doomed: Vec<_> = sent
                    .into_iter()
                    .filter(|c| name.is_none_or(|name| c.name().to_string() == name))
                    .collect();
                delete_cookies(&target, doomed, id);
            }
        }
    });
    unsafe { store.getAllCookies(&handler) };
}

fn delete_cookies(store: &WKHTTPCookieStore, doomed: Vec<Retained<NSHTTPCookie>>, id: String) {
    if doomed.is_empty() {
        return reply(id, Ok("null".into()));
    }
    let left = Rc::new(Cell::new(doomed.len()));
    let id = Rc::new(Cell::new(Some(id)));
    for cookie in doomed {
        let (left, id) = (left.clone(), id.clone());
        let deleted = RcBlock::new(move || {
            left.set(left.get() - 1);
            if left.get() == 0
                && let Some(id) = id.take()
            {
                session_cookies::changed();
                reply(id, Ok("null".into()));
            }
        });
        unsafe { store.deleteCookie_completionHandler(&cookie, Some(&deleted)) };
    }
}

fn add_cookie(
    store: &WKHTTPCookieStore,
    host: &str,
    params: &Map<String, Value>,
    id: String,
) -> Result<(), String> {
    let source = params
        .get("cookie")
        .and_then(Value::as_object)
        .unwrap_or(params);
    source
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .ok_or("name must be a non-empty string")?;
    if host.is_empty() {
        return Err("current browser URL has no host".into());
    }
    let mut source = source.clone();
    match source.get("domain").and_then(Value::as_str) {
        Some(domain) if !domain_matches(host, domain) => {
            return Err("cookie domain does not match the current browser host".into());
        }
        Some(_) => {}
        None => {
            source.insert("domain".into(), Value::from(host));
        }
    }
    let cookie = http_cookie(&source).ok_or("set browser cookie: the cookie is not valid")?;
    let id = Cell::new(Some(id));
    let stored = RcBlock::new(move || {
        if let Some(id) = id.take() {
            session_cookies::changed();
            reply(id, Ok("null".into()));
        }
    });
    unsafe { store.setCookie_completionHandler(&cookie, Some(&stored)) };
    Ok(())
}

fn http_cookie(source: &Map<String, Value>) -> Option<Retained<NSHTTPCookie>> {
    let text = |key: &str| source.get(key).and_then(Value::as_str);
    let name = text("name").filter(|n| !n.is_empty())?;
    let domain = text("domain").filter(|d| !d.is_empty())?;
    let mut keys: Vec<&NSString> = vec![
        unsafe { NSHTTPCookieName },
        unsafe { NSHTTPCookieValue },
        unsafe { NSHTTPCookieDomain },
        unsafe { NSHTTPCookiePath },
    ];
    let mut values: Vec<Retained<AnyObject>> = vec![
        object(NSString::from_str(name)),
        object(NSString::from_str(text("value").unwrap_or(""))),
        object(NSString::from_str(domain)),
        object(NSString::from_str(text("path").unwrap_or("/"))),
    ];
    if source.get("secure").and_then(Value::as_bool) == Some(true) {
        keys.push(unsafe { NSHTTPCookieSecure });
        values.push(object(NSString::from_str("TRUE")));
    }
    if source.get("httpOnly").and_then(Value::as_bool) == Some(true) {
        keys.push(ns_string!("HttpOnly"));
        values.push(object(NSString::from_str("TRUE")));
    }
    if let Some(same_site) = text("sameSite") {
        let policy = match same_site.to_ascii_lowercase().as_str() {
            "strict" => "strict",
            "none" => "none",
            _ => "lax",
        };
        keys.push(unsafe { NSHTTPCookieSameSitePolicy });
        values.push(object(NSString::from_str(policy)));
    }
    if let Some(expiry) = source.get("expiry").and_then(Value::as_i64) {
        keys.push(unsafe { NSHTTPCookieExpires });
        values.push(object(NSDate::dateWithTimeIntervalSince1970(expiry as f64)));
    }
    let properties = NSDictionary::from_retained_objects(&keys, &values);
    unsafe { NSHTTPCookie::cookieWithProperties(&properties) }
}

fn object<T: Message>(value: Retained<T>) -> Retained<AnyObject> {
    unsafe { Retained::cast_unchecked(value) }
}

fn cookie_value(cookie: &NSHTTPCookie) -> Value {
    let same_site = cookie.sameSitePolicy().map(|policy| {
        match policy.to_string().to_ascii_lowercase().as_str() {
            "strict" => "Strict",
            "none" => "None",
            _ => "Lax",
        }
    });
    json!({
        "name": cookie.name().to_string(),
        "value": cookie.value().to_string(),
        "path": cookie.path().to_string(),
        "domain": cookie.domain().to_string().trim_start_matches('.'),
        "secure": cookie.isSecure(),
        "httpOnly": cookie.isHTTPOnly(),
        "sameSite": same_site,
        "expiry": cookie.expiresDate().map(|date| date.timeIntervalSince1970() as i64),
    })
}

fn stored_cookie(cookie: &NSHTTPCookie) -> Value {
    let mut stored = cookie_value(cookie);
    stored["domain"] = Value::from(cookie.domain().to_string());
    stored
}

pub(super) fn url_parts(url: &str) -> (String, String, bool) {
    let (scheme, rest) = url.split_once("://").unwrap_or(("", url));
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let host = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    let host = match host.strip_prefix('[') {
        Some(inside) => inside.split_once(']').map_or(inside, |(name, _)| name),
        None => host.split_once(':').map_or(host, |(name, _)| name),
    };
    let path = rest[end..].split(['?', '#']).next().unwrap_or("");
    let path = if path.is_empty() { "/" } else { path };
    (
        host.to_ascii_lowercase(),
        path.to_owned(),
        scheme.eq_ignore_ascii_case("https"),
    )
}

pub(super) fn domain_matches(host: &str, domain: &str) -> bool {
    let host = host.to_ascii_lowercase();
    let domain = domain.trim_start_matches('.').to_ascii_lowercase();
    !domain.is_empty() && (host == domain || host.ends_with(&format!(".{domain}")))
}

fn path_matches(request: &str, cookie: &str) -> bool {
    let cookie = if cookie.is_empty() { "/" } else { cookie };
    request == cookie
        || (request.starts_with(cookie)
            && (cookie.ends_with('/') || request.as_bytes().get(cookie.len()) == Some(&b'/')))
}

pub(super) fn same<T: Message>(responder: &NSResponder, view: &T) -> bool {
    std::ptr::addr_eq(responder, view)
}

fn restore_window_focus(window: Retained<NSWindow>, previous: Option<Retained<PageView>>) {
    let block = RcBlock::new(move || {
        if window
            .firstResponder()
            .is_some_and(|responder| same(&responder, &*window))
        {
            HANDING.set(true);
            let page = previous.as_ref().filter(|prev| {
                !prev.isHiddenOrHasHiddenAncestor()
                    && prev.window().is_some_and(|w| same(&w, &*window))
            });
            if let Some(prev) = page {
                let web: &NSResponder = prev;
                window.makeFirstResponder(Some(web));
            } else {
                let content = window.contentView();
                window.makeFirstResponder(content.as_deref().map(|view| &**view));
            }
            HANDING.set(false);
        }
    });
    unsafe { NSRunLoop::mainRunLoop().performBlock(&block) };
}

fn note_resigning(page: Retained<PageView>) {
    RESIGNING.with_borrow_mut(|slot| *slot = Some(page));
    let clear = RcBlock::new(|| {
        RESIGNING.with_borrow_mut(Option::take);
    });
    unsafe { NSRunLoop::mainRunLoop().performBlock(&clear) };
}

pub(super) fn key_event(event: &NSEvent) -> Option<KeyEvent> {
    if !matches!(event.r#type(), NSEventType::KeyDown | NSEventType::KeyUp) {
        return None;
    }
    let flags = event.modifierFlags();
    let command = flags.contains(NSEventModifierFlags::Command);
    let mods = Mods {
        shift: flags.contains(NSEventModifierFlags::Shift),
        cmd: command,
        alt: flags.contains(NSEventModifierFlags::Option),
        ctrl: flags.contains(NSEventModifierFlags::Control),
        logo: command,
    };
    let typed = event.charactersIgnoringModifiers()?.to_string();
    let first = typed.chars().next()?;
    let key = match u32::from(first) {
        0xF700 => Key::Up,
        0xF701 => Key::Down,
        0xF702 => Key::Left,
        0xF703 => Key::Right,
        n @ 0xF704..=0xF71B => Key::Function(u8::try_from(n - 0xF704 + 1).ok()?),
        0xF728 => Key::Delete,
        0xF729 => Key::Home,
        0xF72B => Key::End,
        0xF72C => Key::PageUp,
        0xF72D => Key::PageDown,
        0x1B => Key::Escape,
        0x0D | 0x03 => Key::Enter,
        0x09 | 0x19 => Key::Tab,
        0x7F => Key::Backspace,
        _ if command => Key::Command(first.to_ascii_lowercase()),
        _ => Key::Text(typed),
    };
    Some(KeyEvent { key, mods })
}

define_class!(
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AttnBrowserPageClip"]
    #[ivars = RefCell<Vec<NSRect>>]
    pub(super) struct PageClip;

    impl PageClip {
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            let superview = unsafe { self.superview() };
            let point_here = self.convertPoint_fromView(point, superview.as_deref());
            let through = (self.ivars().borrow().iter()).any(|hole| self.mouse_inRect(point_here, *hole));
            if through {
                None
            } else {
                unsafe { msg_send![super(self), hitTest: point] }
            }
        }

        /// WebKit takes a key as handled when a view up the chain takes its `noop:`, as the
        /// window's own view does with every command. The find key's goes past that view.
        #[unsafe(method(doCommandBySelector:))]
        fn do_command(&self, command: Sel) {
            let past = (OFFERED_FIND_KEY.get())
                .filter(|_| command == sel!(noop:))
                .and_then(|_| unsafe { self.superview()?.nextResponder() });
            let _: () = match past {
                Some(past) => unsafe { msg_send![&*past, doCommandBySelector: command] },
                None => unsafe { msg_send![super(self), doCommandBySelector: command] },
            };
        }

        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

/// Rune draws a window's content in a layer at 1.0, and keeps 2.0 for native views over it.
const OVER_THE_DRAWN_CONTENT: f64 = 2.0;

impl PageClip {
    pub(super) fn new(mtm: MainThreadMarker, frame: NSRect) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(RefCell::default());
        let clip: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        clip.setWantsLayer(true);
        let layer: Option<Retained<AnyObject>> = unsafe { msg_send![&*clip, layer] };
        if let Some(layer) = layer {
            let _: () = unsafe { msg_send![&*layer, setZPosition: OVER_THE_DRAWN_CONTENT] };
        }
        clip
    }

    /// Shows what the window draws under `holes`, and leaves the pointer there to it.
    pub(super) fn show_through(&self, holes: Vec<NSRect>) {
        if *self.ivars().borrow() == holes {
            return;
        }
        find::mask(self, &holes);
        self.ivars().replace(holes);
        if let Some(window) = self.window() {
            window.invalidateCursorRectsForView(self);
        }
    }
}

type HeldVerb = Box<dyn FnOnce(&PageView)>;

struct Committing {
    navigation: Option<Retained<WKNavigation>>,
    held: Vec<HeldVerb>,
}

struct PageTab {
    page: PageId,
    tab: u64,
    id: String,
    pinned: Cell<bool>,
    commenting: Cell<bool>,
    painted_hidden: Cell<bool>,
    committing: RefCell<Option<Committing>>,
    captures: Cell<u32>,
    home: RefCell<Option<stage::Home>>,
    sought: RefCell<String>,
    /// WebKit can tell which match of `sought` the page is on.
    knows_match: Cell<bool>,
    /// The style sheet that marks the current match, while the page is searched.
    current_match: RefCell<Option<Retained<AnyObject>>>,
    /// The navigation on its way reloads the page.
    reloading: Cell<bool>,
}

define_class!(
    #[unsafe(super(WKWebView))]
    #[thread_kind = MainThreadOnly]
    #[name = "AttnBrowserPageView"]
    #[ivars = PageTab]
    struct PageView;

    impl PageView {
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _event: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(viewDidUnhide))]
        fn view_did_unhide(&self) {
            let _: () = unsafe { msg_send![super(self), viewDidUnhide] };
            if self.ivars().painted_hidden.take() {
                show_once_presented(self);
            }
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            (HANDING.get() || self.holds_first_responder() || self.receiving_pointer_down())
                && unsafe { msg_send![super(self), acceptsFirstResponder] }
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first_responder(&self) -> bool {
            let resigned = RESIGNING.with_borrow_mut(Option::take);
            if !HANDING.get() && !self.receiving_pointer_down() {
                if let Some(window) = self.window() {
                    let previous = resigned.filter(|prev| {
                        !same(prev, self)
                            && !prev.isHiddenOrHasHiddenAncestor()
                            && prev.window().is_some_and(|w| same(&w, &*window))
                    });
                    restore_window_focus(window, previous);
                }
                false
            } else {
                let became: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
                if became && !HANDING.get() {
                    tell(Heard::Focused {
                        page: self.ivars().page.clone(),
                    });
                }
                became
            }
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first_responder(&self) -> bool {
            let resigned: bool = unsafe { msg_send![super(self), resignFirstResponder] };
            if resigned && !HANDING.get() {
                note_resigning(self.retain());
            }
            resigned
        }

        #[unsafe(method(flagsChanged:))]
        fn flags_changed(&self, event: &NSEvent) {
            let _: () = unsafe { msg_send![super(self), flagsChanged: event] };
            if let Some(content) = self.window().and_then(|window| window.contentView()) {
                content.flagsChanged(event);
            }
        }

        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> Bool {
            let window = self.window();
            let holds = window
                .as_ref()
                .and_then(|window| window.firstResponder())
                .is_some_and(|responder| same(&responder, self));
            let content = window.and_then(|window| window.contentView());
            let key = key_event(event).filter(|_| holds);
            if let Some(edit) = key.as_ref().and_then(super::page_edit) {
                self.edit(edit);
                return Bool::YES;
            }
            let commenting = self.ivars().commenting.get();
            if let Some(content) = content
                && key.as_ref().is_some_and(|key| {
                    super::claims_key(key)
                        || (commenting && super::sends_comments(key))
                        || super::steps_find(&self.ivars().page, key)
                })
            {
                content.keyDown(event);
                return Bool::YES;
            }
            if holds && self.left_find_key(event) {
                self.tell_find_key();
                return Bool::YES;
            }
            let taken: Bool = unsafe { msg_send![super(self), performKeyEquivalent: event] };
            taken
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, event: &NSEvent) {
            if self.left_find_key(event) {
                return self.tell_find_key();
            }
            let _: () = unsafe { msg_send![super(self), keyDown: event] };
        }
    }
);

impl PageView {
    /// Whether the page has already seen this press of the find key and left it. WebKit sends a key
    /// the page did not handle through the app again, as the same event.
    fn left_find_key(&self, event: &NSEvent) -> bool {
        let pressed = (key_event(event).as_ref())
            .is_some_and(super::finds)
            .then(|| event.timestamp());
        OFFERED_FIND_KEY.replace(pressed) == pressed && pressed.is_some()
    }

    fn tell_find_key(&self) {
        tell(Heard::FindKey {
            page: self.ivars().page.clone(),
        });
    }

    fn act_once_committed(&self, verb: impl FnOnce(&PageView) + 'static) {
        if let Some(committing) = self.ivars().committing.borrow_mut().as_mut() {
            committing.held.push(Box::new(verb));
            return;
        }
        verb(self);
    }

    fn holds_first_responder(&self) -> bool {
        let Some(responder) = self.window().and_then(|window| window.firstResponder()) else {
            return false;
        };
        same(&responder, self)
            || responder
                .downcast_ref::<NSView>()
                .is_some_and(|view| view.isDescendantOf(self))
    }

    fn receiving_pointer_down(&self) -> bool {
        if self.isHiddenOrHasHiddenAncestor() {
            return false;
        }
        let Some(window) = self.window() else {
            return false;
        };
        let Some(event) = window.currentEvent() else {
            return false;
        };
        if !matches!(
            event.r#type(),
            NSEventType::LeftMouseDown | NSEventType::RightMouseDown | NSEventType::OtherMouseDown
        ) {
            return false;
        }
        if !event
            .window(MainThreadMarker::from(self))
            .is_some_and(|w| same(&w, &*window))
        {
            return false;
        }
        let loc = event.locationInWindow();
        let in_self = self.mouse_inRect(self.convertPoint_fromView(loc, None), self.bounds());
        let in_clip = unsafe { self.superview() }.is_some_and(|clip| {
            clip.mouse_inRect(clip.convertPoint_fromView(loc, None), clip.bounds())
        });
        in_self && in_clip
    }

    fn edit(&self, edit: super::PageEdit) {
        use super::PageEdit;
        let command = match edit {
            PageEdit::Undo | PageEdit::Redo => {
                let Some(manager) = self.undoManager() else {
                    return;
                };
                match edit {
                    PageEdit::Undo if manager.canUndo() => manager.undo(),
                    PageEdit::Redo if manager.canRedo() => manager.redo(),
                    _ => {}
                }
                return;
            }
            PageEdit::SelectAll => objc2::sel!(selectAll:),
            PageEdit::Copy => objc2::sel!(copy:),
            PageEdit::Cut => objc2::sel!(cut:),
            PageEdit::Paste => objc2::sel!(paste:),
        };
        let _: Bool = unsafe { msg_send![self, tryToPerform: command, with: self] };
    }

    fn new(
        mtm: MainThreadMarker,
        tab: PageTab,
        frame: NSRect,
        config: &WKWebViewConfiguration,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(tab);
        unsafe { msg_send![super(this), initWithFrame: frame, configuration: config] }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AttnBrowserLocationWatch"]
    #[ivars = Watched]
    struct LocationWatch;

    impl LocationWatch {
        #[unsafe(method(observeValueForKeyPath:ofObject:change:context:))]
        fn observe(
            &self,
            path: Option<&NSString>,
            object: Option<&AnyObject>,
            _change: Option<&AnyObject>,
            _context: *mut c_void,
        ) {
            let Some(web) = object.and_then(|o| o.downcast_ref::<PageView>()) else {
                return;
            };
            let Watched { page, tabs } = self.ivars();
            let Ok(mut tabs) = tabs.try_borrow_mut() else {
                return;
            };
            let path = path.map(ToString::to_string).unwrap_or_default();
            if ["canGoBack", "canGoForward"].contains(&path.as_str()) {
                if tabs.shown().is_some_and(|shown| same(&shown, web)) {
                    tell_history(page, &tabs);
                }
                return;
            }
            let moved = path == "URL";
            let url = web_address(web).filter(|url| super::is_tracked_url(url));
            if let Some(tab) = tabs.of(web) {
                if let Some(url) = &url {
                    tab.url.clone_from(url);
                }
                tab.title = unsafe { web.title() }
                    .map(|t| t.to_string())
                    .unwrap_or_default();
            }
            if moved {
                if url.as_deref().is_some_and(super::is_web_url) {
                    session_cookies::changed();
                }
                if tabs.shown().is_some_and(|shown| same(&shown, web))
                    && let Some(tab) = tabs.shown_tab()
                {
                    tell_location(page, tab);
                }
            }
            if tabs.lists_tabs() || moved {
                tell_tabs(page, &tabs);
            }
        }
    }
);

struct Watched {
    page: PageId,
    tabs: Rc<RefCell<TabViews>>,
}

impl LocationWatch {
    fn new(mtm: MainThreadMarker, page: PageId, tabs: Rc<RefCell<TabViews>>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Watched { page, tabs });
        unsafe { msg_send![super(this), init] }
    }
}

/// Shows a new tab's web view once what its page drew is on screen. WebKit reports a paint before
/// that: a view shown at the report was white for one frame, about 30 ms, in 3 of 3 opens on macvm.
/// A hidden view presents nothing, so one that paints there waits until it is unhidden.
fn show_once_presented(web: &WKWebView) {
    if web.alphaValue() == 1.0 {
        return;
    }
    if !web.respondsToSelector(objc2::sel!(_doAfterNextPresentationUpdate:)) {
        return web.setAlphaValue(1.0);
    }
    if web.isHiddenOrHasHiddenAncestor()
        && let Some(view) = web.downcast_ref::<PageView>()
    {
        return view.ivars().painted_hidden.set(true);
    }
    let shown = web.retain();
    let show = RcBlock::new(move || shown.setAlphaValue(1.0));
    let _: () = unsafe { msg_send![web, _doAfterNextPresentationUpdate: &*show] };
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "AttnBrowserPageDialogs"]
    #[ivars = PageId]
    struct PageDialogs;

    impl PageDialogs {
        #[unsafe(method(_webView:renderingProgressDidChange:))]
        fn rendering_progress(&self, web: &WKWebView, _events: usize) {
            show_once_presented(web);
        }

        #[unsafe(method(_webView:didFindMatches:forString:withMatchIndex:))]
        fn found(&self, web: &WKWebView, count: usize, sought: &NSString, index: isize) {
            find::found(web, sought, count, index);
        }

        #[unsafe(method(_webView:didFailToFindString:))]
        fn found_none(&self, web: &WKWebView, sought: &NSString) {
            find::found(web, sought, 0, -1);
        }
    }

    unsafe impl NSObjectProtocol for PageDialogs {}

    unsafe impl WKUIDelegate for PageDialogs {
        #[unsafe(method(webView:createWebViewWithConfiguration:forNavigationAction:windowFeatures:))]
        fn webView_createWebViewWithConfiguration_forNavigationAction_windowFeatures(
            &self,
            webview: &WKWebView,
            _configuration: &WKWebViewConfiguration,
            action: &WKNavigationAction,
            _features: &WKWindowFeatures,
        ) -> *mut WKWebView {
            if let Some(heard) = pressed_elsewhere(self.ivars(), action) {
                tell(heard);
                return std::ptr::null_mut();
            }
            let request = unsafe { action.request() };
            let Some(url) = (request.URL())
                .and_then(|url| url.absoluteString())
                .map(|url| url.to_string())
                .filter(|url| super::is_web_url(url))
            else {
                return std::ptr::null_mut();
            };
            let from_page =
                unsafe { action.sourceFrame() }.is_some_and(|frame| unsafe { frame.isMainFrame() });
            let pressed = unsafe { action.navigationType() } == WKNavigationType::LinkActivated;
            match self.ivars() {
                PageId::Tile(tile) if !from_page && !artifact::is_artifact_view(webview) => {
                    tell(Heard::FrameWindow {
                        tile: tile.clone(),
                        url,
                        opener_url: None,
                    });
                }
                PageId::Tile(tile)
                    if webview
                        .downcast_ref::<PageView>()
                        .is_some_and(|view| view.ivars().pinned.get()) =>
                {
                    tell(Heard::OpenLink {
                        tile: tile.clone(),
                        url,
                    });
                }
                _ if from_page || pressed => unsafe {
                    webview.loadRequest(&request);
                },
                _ => {}
            }
            std::ptr::null_mut()
        }

        #[unsafe(method(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn webView_runJavaScriptAlertPanelWithMessage_initiatedByFrame_completionHandler(
            &self,
            webview: &WKWebView,
            message: &NSString,
            _frame: &WKFrameInfo,
            completion: &block2::DynBlock<dyn Fn()>,
        ) {
            let Some(done) =
                (unsafe { RcBlock::<dyn Fn()>::copy(completion as *const _ as *mut _) })
            else {
                return;
            };
            let alert = Alert {
                kind: AlertKind::Alert,
                message: message.to_string(),
                default_text: None,
                close: Box::new(move |_| done.call(())),
            };
            answer_or_show(
                MainThreadMarker::from(self),
                self.ivars(),
                tab_id_of(webview),
                alert,
            );
        }

        #[unsafe(method(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:))]
        fn webView_runJavaScriptConfirmPanelWithMessage_initiatedByFrame_completionHandler(
            &self,
            webview: &WKWebView,
            message: &NSString,
            _frame: &WKFrameInfo,
            completion: &block2::DynBlock<dyn Fn(Bool)>,
        ) {
            let Some(done) =
                (unsafe { RcBlock::<dyn Fn(Bool)>::copy(completion as *const _ as *mut _) })
            else {
                return;
            };
            let alert = Alert {
                kind: AlertKind::Confirm,
                message: message.to_string(),
                default_text: None,
                close: Box::new(move |answer: Option<String>| {
                    done.call((Bool::new(answer.is_some()),))
                }),
            };
            answer_or_show(
                MainThreadMarker::from(self),
                self.ivars(),
                tab_id_of(webview),
                alert,
            );
        }

        #[unsafe(method(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:))]
        fn webView_runJavaScriptTextInputPanelWithPrompt_defaultText_initiatedByFrame_completionHandler(
            &self,
            webview: &WKWebView,
            prompt: &NSString,
            default_text: Option<&NSString>,
            _frame: &WKFrameInfo,
            completion: &block2::DynBlock<dyn Fn(*mut NSString)>,
        ) {
            let Some(done) = (unsafe {
                RcBlock::<dyn Fn(*mut NSString)>::copy(completion as *const _ as *mut _)
            }) else {
                return;
            };
            let alert = Alert {
                kind: AlertKind::Prompt,
                message: prompt.to_string(),
                default_text: default_text.map(NSString::to_string),
                close: Box::new(move |answer: Option<String>| match answer {
                    Some(text) => {
                        let text = NSString::from_str(&text);
                        done.call((Retained::as_ptr(&text).cast_mut(),));
                    }
                    None => done.call((std::ptr::null_mut(),)),
                }),
            };
            answer_or_show(
                MainThreadMarker::from(self),
                self.ivars(),
                tab_id_of(webview),
                alert,
            );
        }
    }

    unsafe impl WKNavigationDelegate for PageDialogs {
        #[unsafe(method(webView:decidePolicyForNavigationAction:decisionHandler:))]
        fn webView_decidePolicyForNavigationAction_decisionHandler(
            &self,
            webview: &WKWebView,
            action: &WKNavigationAction,
            decision: &block2::DynBlock<dyn Fn(WKNavigationActionPolicy)>,
        ) {
            if let Some(policy) = artifact::decide(webview, action) {
                decision.call((policy,));
                return;
            }
            find::note_navigation(webview, action);
            let policy = match pressed_elsewhere(self.ivars(), action) {
                Some(heard) => {
                    tell(heard);
                    WKNavigationActionPolicy::Cancel
                }
                None => WKNavigationActionPolicy::Allow,
            };
            decision.call((policy,));
        }

        #[unsafe(method(webView:didStartProvisionalNavigation:))]
        fn webView_didStartProvisionalNavigation(
            &self,
            webview: &WKWebView,
            navigation: Option<&WKNavigation>,
        ) {
            started_committing(webview, navigation);
        }

        #[unsafe(method(webView:didCommitNavigation:))]
        fn webView_didCommitNavigation(
            &self,
            webview: &WKWebView,
            navigation: Option<&WKNavigation>,
        ) {
            stopped_committing(webview, navigation);
            find::committed(webview);
        }

        #[unsafe(method(webView:didFinishNavigation:))]
        fn webView_didFinishNavigation(
            &self,
            webview: &WKWebView,
            _navigation: Option<&WKNavigation>,
        ) {
            show_once_presented(webview);
            find::loaded(webview);
        }

        #[unsafe(method(webView:didFailProvisionalNavigation:withError:))]
        fn webView_didFailProvisionalNavigation_withError(
            &self,
            webview: &WKWebView,
            navigation: Option<&WKNavigation>,
            _error: &NSError,
        ) {
            webview.setAlphaValue(1.0);
            stopped_committing(webview, navigation);
        }

        #[unsafe(method(webView:didFailNavigation:withError:))]
        fn webView_didFailNavigation_withError(
            &self,
            webview: &WKWebView,
            _navigation: Option<&WKNavigation>,
            _error: &NSError,
        ) {
            webview.setAlphaValue(1.0);
        }

        #[unsafe(method(webViewWebContentProcessDidTerminate:))]
        fn webViewWebContentProcessDidTerminate(&self, webview: &WKWebView) {
            webview.setAlphaValue(1.0);
            if let Some(view) = webview.downcast_ref::<PageView>() {
                act_on_held(view);
            }
        }
    }
);

fn safari_user_agent() -> Option<Retained<NSString>> {
    let safari = NSBundle::bundleWithPath(ns_string!("/Applications/Safari.app"))?;
    let version = safari
        .objectForInfoDictionaryKey(ns_string!("CFBundleShortVersionString"))?
        .downcast::<NSString>()
        .ok()?;
    Some(NSString::from_str(&format!(
        "Version/{version} Safari/605.1.15"
    )))
}

/// `buttonNumber` of a navigation the middle button started, which WebKit gives as a mask of
/// buttons.
const MIDDLE_BUTTON: isize = 1 << 2;

fn pressed_elsewhere(page: &PageId, action: &WKNavigationAction) -> Option<Heard> {
    if unsafe { action.navigationType() } != WKNavigationType::LinkActivated {
        return None;
    }
    let flags = unsafe { action.modifierFlags() };
    let opens = super::link_opens(
        flags.contains(NSEventModifierFlags::Command),
        flags.contains(NSEventModifierFlags::Shift),
        unsafe { action.buttonNumber() } == MIDDLE_BUTTON,
    );
    if opens == super::LinkOpens::InPlace {
        return None;
    }
    let url = unsafe { action.request() }
        .URL()
        .and_then(|url| url.absoluteString())
        .map(|url| url.to_string())?;
    if !super::is_web_url(&url) {
        return None;
    }
    Some(match opens {
        super::LinkOpens::InNewTab => Heard::OpenTab {
            page: page.clone(),
            url,
            opener_url: None,
        },
        _ => Heard::OpenExternal { url },
    })
}

fn started_committing(web: &WKWebView, navigation: Option<&WKNavigation>) {
    let Some(view) = web.downcast_ref::<PageView>() else {
        return;
    };
    let mut committing = view.ivars().committing.borrow_mut();
    let held = committing.take().map(|c| c.held).unwrap_or_default();
    *committing = Some(Committing {
        navigation: navigation.map(Message::retain),
        held,
    });
}

fn stopped_committing(web: &WKWebView, navigation: Option<&WKNavigation>) {
    let Some(view) = web.downcast_ref::<PageView>() else {
        return;
    };
    let this_one = view.ivars().committing.borrow().as_ref().is_some_and(|c| {
        c.navigation.as_deref().map(std::ptr::from_ref) == navigation.map(std::ptr::from_ref)
    });
    if this_one {
        act_on_held(view);
    }
}

fn act_on_held(view: &PageView) {
    let held = view.ivars().committing.take().map(|c| c.held);
    for verb in held.into_iter().flatten() {
        verb(view);
    }
}

fn tab_id_of(web: &WKWebView) -> u64 {
    web.downcast_ref::<PageView>()
        .map_or(0, |view| view.ivars().tab)
}

fn answer_or_show(mtm: MainThreadMarker, page: &PageId, tab: u64, alert: Alert) {
    match super::page_alert_in_tab(page, tab, alert) {
        None => wake(),
        Some(alert) => show(mtm, alert),
    }
}

impl PageDialogs {
    fn new(mtm: MainThreadMarker, page: PageId) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(page);
        unsafe { msg_send![super(this), init] }
    }
}

fn show(mtm: MainThreadMarker, alert: Alert) {
    let panel = NSAlert::new(mtm);
    panel.setMessageText(&NSString::from_str(&alert.message));
    panel.addButtonWithTitle(ns_string!("OK"));
    if alert.kind != AlertKind::Alert {
        panel.addButtonWithTitle(ns_string!("Cancel"));
    }
    let input = (alert.kind == AlertKind::Prompt).then(|| {
        let initial = NSString::from_str(alert.default_text.as_deref().unwrap_or(""));
        let input = NSTextField::textFieldWithString(&initial, mtm);
        input.setFrame(NSRect::new(
            NSPoint::new(0.0, 0.0),
            NSSize::new(320.0, 24.0),
        ));
        panel.setAccessoryView(Some(&input));
        input
    });
    let accepted = panel.runModal() == NSAlertFirstButtonReturn;
    let text = input.map_or_else(String::new, |input| input.stringValue().to_string());
    (alert.close)(accepted.then_some(text));
}
