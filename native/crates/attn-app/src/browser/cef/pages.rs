use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::os::raw::c_int;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use attn_client::TileKey;
use block2::RcBlock;
use parking_lot::Mutex;

use cef::rc::Rc as _;
use cef::{
    Browser, CefString, Client, CompletionCallback, ImplBrowser, ImplBrowserHost,
    ImplCompletionCallback, ImplCookieManager, ImplFrame, ImplJsdialogCallback,
    ImplNavigationEntry, ImplNavigationEntryVisitor, ImplRequestContext, JsdialogCallback,
    NavigationEntry, NavigationEntryVisitor, RequestContext, RequestContextSettings, RuntimeStyle,
    WindowInfo, WindowOpenDisposition, WrapCompletionCallback, WrapNavigationEntryVisitor,
    wrap_completion_callback, wrap_navigation_entry_visitor,
};
use objc2::rc::{Retained, Weak as WeakView};
use objc2::runtime::{AnyObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{
    NSEvent, NSView, NSWindow, NSWindowDidChangeOcclusionStateNotification, NSWindowOcclusionState,
    NSWorkspace,
};
use objc2_foundation::{
    NSArray, NSDate, NSDefaultRunLoopMode, NSNotification, NSNotificationCenter, NSPoint, NSRect,
    NSRunLoop, NSSize, NSString, NSURL,
};

use super::super::chrome::SiteCookies;
use super::super::extensions::profile_folder;
use super::super::host::{
    Followed, OpenTabs, agents_tab, follow_shown_tab, forget, links_tab, move_behind_pinned,
    set_shown_tab,
};
use super::super::mac::{PageClip, key_event, next_zoom, reply, same, tell, tile_window, wake};
use super::super::{
    Alert, AlertKind, Awaits, BrowserHost, Control, Found, Heard, History, LinkOpens, PageEdit,
    PageId, Placement, Seek, Step, Tab, chromium_claims_key, forget_tab, is_tracked_url,
    is_web_url, kept, page_alert_in_tab, page_edit, steps_find,
};
use super::run::Moment;
use super::session::{self, Kept};
use super::{agent, client, cookies, downloads, extensions, find, permissions, run, window};
use crate::keymap::Zoom;

/// The longest a quit without Chromium's shutdown waits for Chromium to write the profiles'
/// cookies, as WebKit's save waits.
const LONGEST_QUIT_FLUSH_SECONDS: f64 = 1.0;
/// The longest a restart waits for Chromium's network helper to write a profile's cookies before
/// it takes the helper for stuck. Ending a helper that is only slow costs every profile.
const LONGEST_HELPER_ANSWER_SECONDS: f64 = 3.0;
/// The longest a restart waits for Chromium to let go of a profile. Its pages come back either way.
const LONGEST_RELEASE_SECONDS: f64 = 10.0;
/// Chromium ignores a page's hides until it has once been visible, so an off-screen page's clip
/// stays unhidden at no size, and only its pages' views hide.
const NO_RECT: NSRect = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(0.0, 0.0));
/// Chrome's zoom levels: each step of 1 scales the page by 1.2.
const ZOOM_BASE: f64 = 1.2;

pub(super) struct ChromiumHost {
    mtm: MainThreadMarker,
    content: Retained<NSView>,
    contexts: Rc<Contexts>,
    pages: Pages,
}

type Shared = Rc<RefCell<Page>>;
type Pages = Rc<RefCell<HashMap<PageId, Shared>>>;

thread_local! {
    static LIVE: RefCell<HashMap<u64, Weak<RefCell<Page>>>> = RefCell::new(HashMap::new());
    static NEXT_SERIAL: Cell<u64> = const { Cell::new(0) };
    static NEXT_WAIT: Cell<u64> = const { Cell::new(0) };
    /// Browsers of closed tabs that live on, out of sight on an empty page, until their downloads
    /// end.
    static LEFT: RefCell<Vec<Made>> = const { RefCell::new(Vec::new()) };
}

struct Contexts {
    root: PathBuf,
    made: RefCell<HashMap<String, RequestContext>>,
    /// The profiles whose Chromium restarts, each with what waits for its next context.
    restarting: RefCell<HashMap<String, Vec<Box<dyn FnOnce()>>>>,
    loaded: extensions::Loaded,
}

handler! { wrap_completion_callback!
    struct Written {
        done: Arc<dyn Fn() + Send + Sync>,
    }

    impl CompletionCallback {
        fn on_complete(&self) {
            (self.done)();
        }
    }
}

handler! { wrap_navigation_entry_visitor!
    struct Entries {
        seen: Arc<Mutex<Vec<(String, bool)>>>,
    }

    impl NavigationEntryVisitor {
        fn visit(
            &self,
            entry: Option<&mut NavigationEntry>,
            current: c_int,
            _index: c_int,
            _total: c_int,
        ) -> c_int {
            if let Some(entry) = entry {
                let url = CefString::from(&entry.url()).to_string();
                self.seen.lock().push((url, current == 1));
            }
            1
        }
    }
}

/// Has Chromium write one profile's cookies, and runs `done` once it has, or at once when it takes
/// no such request.
fn write_cookies(context: &RequestContext, done: impl Fn() + Send + Sync + 'static) {
    let done: Arc<dyn Fn() + Send + Sync> = Arc::new(done);
    let asked = (context.cookie_manager(None))
        .is_some_and(|cookies| cookies.flush_store(Some(&mut Written::new(done.clone()))) == 1);
    if !asked {
        done();
    }
}

/// Ends Chromium's network helper, which serves every profile, and runs `then` once it is gone:
/// a page that opens before Chromium finds it gone never loads. Chromium starts another. Only
/// SIGKILL ends a helper that is stopped.
fn end_network_helper(then: impl FnOnce() + 'static) {
    let app = std::process::id().cast_signed();
    let helpers: Vec<i32> = (attn_processes::child_arguments(app).into_iter())
        .filter(|(_, args)| {
            attn_processes::chromium_role(args) == Some(attn_processes::ROLE_CHROMIUM_NETWORK)
        })
        .map(|(pid, _)| pid)
        .collect();
    for pid in &helpers {
        // SAFETY: a signal to a child of this process.
        unsafe { libc::kill(*pid, libc::SIGKILL) };
    }
    let gone = move || {
        let left = attn_processes::children(app);
        !helpers.iter().any(|helper| left.contains(helper))
    };
    run::once(LONGEST_RELEASE_SECONDS, gone, move |_| then());
}

/// The files in `folder` that Chromium has open, in attn's process and its helpers.
fn holders(folder: &Path) -> impl Iterator<Item = PathBuf> {
    let app = std::process::id().cast_signed();
    std::iter::once(app)
        .chain(attn_processes::children(app))
        .flat_map(attn_processes::open_files)
        .map(PathBuf::from)
        .filter(move |file| file.starts_with(folder))
}

impl Contexts {
    fn flush_cookies(&self) {
        let left = Arc::new(AtomicUsize::new(self.made.borrow().len()));
        for context in self.made.borrow().values() {
            let left = left.clone();
            write_cookies(context, move || {
                left.fetch_sub(1, Ordering::Relaxed);
            });
        }
        let run_loop = NSRunLoop::currentRunLoop();
        let deadline = NSDate::dateWithTimeIntervalSinceNow(LONGEST_QUIT_FLUSH_SECONDS);
        while left.load(Ordering::Relaxed) > 0 && deadline.timeIntervalSinceNow() > 0.0 {
            unsafe { run_loop.runMode_beforeDate(NSDefaultRunLoopMode, &deadline) };
        }
        if left.load(Ordering::Relaxed) > 0 {
            eprintln!(
                "attn-app: Chromium did not write cookies within {LONGEST_QUIT_FLUSH_SECONDS} s of the quit"
            );
        }
    }

    fn folder(&self, profile: &str) -> Option<PathBuf> {
        profile_folder(&self.root, profile)
    }

    fn of(&self, profile: &str) -> Option<RequestContext> {
        if let Some(made) = self.made.borrow().get(profile) {
            return Some(made.clone());
        }
        let Some(folder) = profile_folder(&self.root, profile) else {
            eprintln!("attn-app: no Chromium profile folder for profile {profile:?}");
            return None;
        };
        let settings = RequestContextSettings {
            cache_path: CefString::from(folder.to_string_lossy().as_ref()),
            persist_session_cookies: 1,
            ..Default::default()
        };
        let mut settle = extensions::when_loaded(profile, folder, self.loaded.clone());
        let made = cef::request_context_create_context(Some(&settings), Some(&mut settle))?;
        self.made
            .borrow_mut()
            .insert(profile.to_owned(), made.clone());
        Some(made)
    }

    /// Runs `f`, which may ask for `profile`'s context, now or as the profile's restart ends.
    fn once_open(&self, profile: &str, f: impl FnOnce() + 'static) {
        if let Some(waiting) = self.restarting.borrow_mut().get_mut(profile) {
            return waiting.push(Box::new(f));
        }
        f();
    }

    /// Holds back what asks for `profile`'s context until [`Contexts::replace`] has replaced it;
    /// false when a restart holds it already.
    fn hold(&self, profile: &str) -> bool {
        let mut restarting = self.restarting.borrow_mut();
        let starts = !restarting.contains_key(profile);
        if starts {
            restarting.insert(profile.to_owned(), Vec::new());
        }
        starts
    }

    /// Writes `profile`'s cookies, which takes Chromium's network helper, and runs `then` with
    /// whether the helper answered.
    fn helper_answers(&self, profile: &str, then: impl FnOnce(bool) + 'static) {
        let written = Moment::new();
        match self.made.borrow().get(profile) {
            Some(context) => write_cookies(context, move || written.came()),
            None => written.came(),
        }
        written.wait(LONGEST_HELPER_ANSWER_SECONDS, then);
    }

    /// Writes `profile`'s cookies and drops its context, whose pages the caller closes, then lets
    /// what waits make the next one. A network helper that does not say it wrote the cookies is
    /// stuck, and the next context would load nothing through it, so it is ended. A context that
    /// cannot end stays, for the pages to open in again.
    fn replace(self: Rc<Self>, profile: String) {
        let (contexts, of) = (self.clone(), profile.clone());
        contexts.helper_answers(&of, move |answered| {
            if answered {
                return self.release(profile);
            }
            eprintln!("attn-app: Chromium's network helper does not answer, so attn ends it");
            end_network_helper(move || self.release(profile));
        });
    }

    fn release(self: Rc<Self>, profile: String) {
        let folder = (self.folder(&profile)).and_then(|folder| folder.canonicalize().ok());
        let Some(folder) = folder.filter(|_| run::can_end(&profile)) else {
            return self.reopen(&profile);
        };
        self.loaded.lock().remove(&profile);
        self.made.borrow_mut().remove(&profile);
        run::once(
            LONGEST_RELEASE_SECONDS,
            move || holders(&folder).next().is_none(),
            move |released| {
                if !released {
                    eprintln!("attn-app: Chromium still holds the last context of {profile}");
                }
                self.reopen(&profile);
            },
        );
    }

    fn reopen(&self, profile: &str) {
        let waiting = self.restarting.borrow_mut().remove(profile);
        for f in waiting.unwrap_or_default() {
            f();
        }
    }

    /// Writes `profile`'s extensions into its Chromium profile: now when it has loaded, else
    /// once it loads.
    fn extensions_changed(&self, profile: &str) {
        let Some(context) = self.of(profile) else {
            return;
        };
        if self.loaded.lock().contains(profile)
            && let Some(folder) = profile_folder(&self.root, profile)
        {
            extensions::settle(&context, profile, &folder);
        }
    }
}

pub(super) struct Page {
    serial: u64,
    id: PageId,
    clip: Retained<PageClip>,
    profile: String,
    contexts: Rc<Contexts>,
    tabs: Vec<TabPage>,
    shown: usize,
    next_id: u64,
    on_screen: bool,
    frame: NSRect,
    window_watch: Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    devtools_follow: bool,
}

struct TabPage {
    id: String,
    acting_id: u64,
    url: String,
    title: String,
    name: String,
    pinned: bool,
    asked: bool,
    opener: Option<u64>,
    opener_url: Option<String>,
    kept: Option<Kept>,
    made: Option<Made>,
    waiting: Vec<Control>,
    document: Document,
    awaits: Option<Awaits>,
}

/// Where a tab is with its page, for the visits it reports.
#[derive(Default)]
struct Document {
    /// Another page has begun to load and has not come yet.
    leaving: bool,
    /// The page here loaded, and not as an error.
    loaded: bool,
    /// Where the page is. The tab's own address is already the next page's while that one loads.
    url: String,
}

struct Made {
    browser: Browser,
    view: Retained<NSView>,
    tools: agent::Tools,
    drawing: Cell<u32>,
    blank_behind: Cell<bool>,
    sought: RefCell<String>,
}

impl Made {
    fn hide(&self, hidden: bool) {
        self.view.setHidden(hidden && self.drawing.get() == 0);
    }

    /// Whether the tile's own background still shows in place of the page. Chromium's view is
    /// white until its page first paints.
    fn awaits_paint(&self) -> bool {
        self.view.alphaValue() == 0.0
    }

    fn focus(&self) {
        if let Some(host) = self.browser.host() {
            host.set_focus(1);
        }
    }

    fn close(self) {
        permissions::left(&self.browser);
        self.view.removeFromSuperview();
        if downloads::busy(&self.browser) {
            self.view.setHidden(true);
            if let Some(frame) = self.browser.main_frame() {
                frame.load_url(Some(&CefString::from(session::BLANK)));
            }
            return LEFT.with_borrow_mut(|left| left.push(self));
        }
        downloads::forget_browser(&self.browser);
        if let Some(host) = self.browser.host() {
            host.close_browser(1);
        }
    }
}

/// Closes the browser a closed tab left to finish its downloads.
pub(super) fn close_left(browser: i32) {
    let gone = LEFT.with_borrow_mut(|left| {
        let at = (left.iter()).position(|made| made.browser.identifier() == browser)?;
        Some(left.remove(at))
    });
    if let Some(made) = gone {
        made.close();
    }
}

/// An off-screen tab's page, shown inside its clip, which has no size, so Chromium draws it for
/// an agent's verb while the person sees nothing; hidden again when dropped, unless it came on
/// screen. A page with no size there takes the tile's, or the window's when it was never on screen.
pub(super) struct Drawn {
    page: Weak<RefCell<Page>>,
    acting_id: u64,
}

impl Drawn {
    fn new(shared: &Shared, made: &Made, acting_id: u64, size: NSSize) -> Self {
        let frame = made.view.frame();
        if frame.size.width < 1.0 || frame.size.height < 1.0 {
            made.view
                .setFrame(NSRect::new(NSPoint::new(0.0, 0.0), size));
        }
        made.drawing.set(made.drawing.get() + 1);
        made.hide(false);
        Drawn {
            page: Rc::downgrade(shared),
            acting_id,
        }
    }
}

impl Drop for Drawn {
    fn drop(&mut self) {
        let Some(shared) = self.page.upgrade() else {
            return;
        };
        let Ok(page) = shared.try_borrow() else {
            return;
        };
        let Some(index) = page.index_of(self.acting_id) else {
            return;
        };
        if let Some(made) = &page.tabs[index].made {
            made.drawing.set(made.drawing.get().saturating_sub(1));
            made.hide(index != page.shown || !page.seen());
        }
    }
}

/// Runs an agent's verb on a tab's page, or keeps it for a page still being created.
fn run_on(shared: &Shared, index: usize, window: NSRect, request: Control) {
    let (tools, browser, drawn) = {
        let mut page = shared.borrow_mut();
        let off_screen = index != page.shown || !page.seen();
        let size = if page.frame.size.width < 1.0 {
            window.size
        } else {
            page.frame.size
        };
        let Some(tab) = page.tabs.get_mut(index) else {
            return;
        };
        let Some(made) = &tab.made else {
            return tab.waiting.push(request);
        };
        let drawn = (off_screen && agent::draws(&request.action))
            .then(|| Drawn::new(shared, made, tab.acting_id, size));
        (made.tools.clone(), made.browser.clone(), drawn)
    };
    agent::run(&tools, &browser, request, drawn);
}

/// Closes a tab's DevTools; true when they were open.
fn close_devtools(browser: &Browser) -> bool {
    let Some(host) = browser.host().filter(|host| host.has_dev_tools() == 1) else {
        return false;
    };
    host.close_dev_tools();
    true
}

/// Opens a tab's DevTools in Chromium's own window. CEF 158 makes DevTools only in Chrome style,
/// which takes no parent view on macOS: asking for them inside a tile stops the app.
fn open_devtools(browser: &Browser) {
    if let Some(host) = browser.host() {
        let window = WindowInfo {
            runtime_style: RuntimeStyle::CHROME,
            ..Default::default()
        };
        host.show_dev_tools(
            Some(&window),
            None,
            Some(&cef::BrowserSettings::default()),
            None,
        );
    }
}

pub(super) fn view_of(browser: &Browser) -> Option<Retained<NSView>> {
    let view = browser.host()?.window_handle();
    // SAFETY: on macOS a browser's window handle is its NSView, which CEF keeps alive while the
    // browser lives.
    unsafe { Retained::retain(view.cast::<NSView>()) }
}

fn window_info(clip: &PageClip) -> WindowInfo {
    WindowInfo {
        parent_view: std::ptr::from_ref(clip).cast_mut().cast(),
        runtime_style: RuntimeStyle::ALLOY,
        ..Default::default()
    }
}

impl Page {
    fn browsers(&self) -> Vec<Browser> {
        (self.tabs.iter())
            .filter_map(|tab| Some(tab.made.as_ref()?.browser.clone()))
            .collect()
    }

    /// What the page's tabs have not given back yet.
    fn unrestored(&self) -> Vec<Kept> {
        (self.tabs.iter())
            .filter_map(|tab| {
                let kept = tab.kept.as_ref()?;
                Some(Kept {
                    tab: tab.id.clone(),
                    ..kept.clone()
                })
            })
            .collect()
    }

    /// Gives the page's tabs back what the tile's last page kept.
    fn take_kept(&mut self, tile: &TileKey) {
        let Some(folder) = self.contexts.folder(&self.profile) else {
            return;
        };
        let kept = session::of_tabs(&self.listed(), session::take(&folder, tile));
        for (tab, kept) in self.tabs.iter_mut().zip(kept) {
            tab.kept = kept;
        }
    }

    /// What the page's close or a quit keeps of it: what its tabs have not given back yet, and the
    /// session storage of its live tabs, which may be at another origin by now.
    fn keeping(&self, tile: &TileKey) -> Option<session::Keeping> {
        Some(session::Keeping {
            folder: self.contexts.folder(&self.profile)?,
            tile: tile.clone(),
            kept: self.unrestored(),
            live: (self.tabs.iter())
                .filter_map(|tab| {
                    let made = tab.made.as_ref()?;
                    Some((tab.id.clone(), made.tools.clone(), made.browser.clone()))
                })
                .collect(),
        })
    }

    fn shown_made(&self) -> Option<&Made> {
        self.tabs.get(self.shown)?.made.as_ref()
    }

    fn index_of(&self, acting_id: u64) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.acting_id == acting_id)
    }

    /// The tab agents' verbs run on ([`follow_shown_tab`]).
    fn agents(&self) -> usize {
        self.index_of(agents_tab(&self.id)).unwrap_or(self.shown)
    }

    fn insert(&mut self, index: usize, tab: Tab, opener_url: Option<&str>) {
        let acting_id = self.next_id;
        self.next_id += 1;
        self.tabs.insert(
            index,
            TabPage {
                id: tab.id,
                acting_id,
                url: tab.url,
                title: tab.title,
                name: tab.name,
                pinned: tab.pinned,
                asked: false,
                opener: None,
                opener_url: opener_url.map(str::to_owned),
                kept: None,
                made: None,
                waiting: Vec::new(),
                document: Document::default(),
                awaits: None,
            },
        );
        if index <= self.shown {
            self.shown += 1;
        }
    }

    fn followed(&self) -> Vec<Followed> {
        (self.tabs.iter())
            .map(|tab| Followed {
                id: tab.acting_id,
                empty: tab.url.is_empty(),
                pinned: tab.pinned,
            })
            .collect()
    }

    fn told(&self) -> Heard {
        let agents = follow_shown_tab(&self.id, &self.followed(), self.shown);
        Heard::Tabs {
            page: self.id.clone(),
            tabs: self.listed(),
            shown: self.shown,
            agents,
        }
    }

    fn listed(&self) -> Vec<Tab> {
        (self.tabs.iter())
            .map(|tab| Tab {
                id: tab.id.clone(),
                title: tab.title.clone(),
                url: tab.url.clone(),
                name: tab.name.clone(),
                pinned: tab.pinned,
            })
            .collect()
    }

    fn lists_tabs(&self) -> bool {
        self.tabs.len() > 1 || self.tabs.iter().any(|tab| tab.pinned)
    }

    fn tell_location(&self) {
        if let Some(tab) = self.tabs.get(self.shown)
            && is_tracked_url(&tab.url)
        {
            tell(Heard::Located {
                page: self.id.clone(),
                url: tab.url.clone(),
            });
        }
    }

    fn tell_awaits(&self) {
        if let (PageId::Tile(tile), Some(tab)) = (&self.id, self.tabs.get(self.shown)) {
            tell(Heard::Awaits {
                tile: tile.clone(),
                on: tab.awaits,
            });
        }
    }

    fn set_awaits(&mut self, index: usize, on: Option<Awaits>) {
        self.tabs[index].awaits = on;
        if index == self.shown {
            self.tell_awaits();
        }
    }

    /// Says which page the tab shows, once that page has loaded. `just_loaded` is false when only
    /// its title or address changed since.
    fn tell_arrival(&self, index: usize, just_loaded: bool) {
        let tab = &self.tabs[index];
        if let PageId::Tile(tile) = &self.id
            && tab.document.loaded
            && !tab.document.leaving
        {
            tell(Heard::Arrived {
                tile: tile.clone(),
                tab: tab.id.clone(),
                url: tab.document.url.clone(),
                title: tab.title.clone(),
                just_loaded,
            });
        }
    }

    /// A restored tab's blank start is no page to go back to, so until it is dropped from the
    /// tab's history the tab has none.
    fn tell_history(&self) {
        let made = self.shown_made().filter(|made| !made.blank_behind.get());
        let history = made.map_or_else(History::default, |made| History {
            back: made.browser.can_go_back() == 1,
            forward: made.browser.can_go_forward() == 1,
        });
        tell(Heard::History {
            page: self.id.clone(),
            history,
        });
    }

    fn holds_keys(&self) -> bool {
        let Some(window) = self.clip.window() else {
            return false;
        };
        window.firstResponder().is_some_and(|responder| {
            responder
                .downcast_ref::<NSView>()
                .is_some_and(|view| view.isDescendantOf(&self.clip))
        })
    }

    /// Keeps the keys on the page while it has no view to take them.
    fn keep_keys(&self) {
        if let Some(window) = self.clip.window() {
            window.makeFirstResponder(Some(&self.clip));
        }
    }

    fn take_keys(&self) {
        match self.shown_made().filter(|_| self.window_shown()) {
            Some(made) => made.focus(),
            None => self.keep_keys(),
        }
    }

    fn window_shown(&self) -> bool {
        self.clip.window().is_some_and(|window| shown(&window))
    }

    /// Whether the person can see the page: on screen, in a window they can see.
    fn seen(&self) -> bool {
        self.on_screen && self.window_shown()
    }

    /// Hides the shown tab's view while the person cannot see its window, keeping the keys on the
    /// clip. Chromium keeps drawing an animating page there otherwise: 16–20 % CPU, against
    /// 0.1–0.2 %.
    fn follow_window(&self) {
        let Some(made) = self.shown_made().filter(|_| self.on_screen) else {
            return;
        };
        let focused = self.holds_keys();
        made.hide(!self.seen());
        if focused {
            self.take_keys();
        }
    }

    fn give_keys_back(&self) {
        if !self.holds_keys() {
            return;
        }
        if let Some(window) = self.clip.window() {
            let content = window.contentView();
            window.makeFirstResponder(content.as_deref().map(|view| &**view));
        }
    }

    fn move_into(&self, content: &NSView) {
        let parent = unsafe { self.clip.superview() };
        if !parent.is_some_and(|parent| same(&parent, content)) {
            self.give_keys_back();
            self.clip.removeFromSuperview();
            content.addSubview(&self.clip);
        }
    }

    fn hide(&mut self) {
        self.give_keys_back();
        self.clip.setFrame(NO_RECT);
        if self.on_screen {
            self.on_screen = false;
            if let Some(made) = self.shown_made() {
                made.hide(true);
            }
        }
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        let _ = LIVE.try_with(|live| live.borrow_mut().remove(&self.serial));
        if let Some(watch) = self.window_watch.take() {
            let observer: &AnyObject = (*watch).as_ref();
            unsafe { NSNotificationCenter::defaultCenter().removeObserver(observer) };
        }
    }
}

/// Whether macOS shows the window and Chromium has found none of attn's windows over all of it.
/// A popped-out tile behind attn's window drew 178 frames in 3 s otherwise.
fn shown(window: &NSWindow) -> bool {
    window
        .occlusionState()
        .contains(NSWindowOcclusionState::Visible)
        && !chromium_occludes(window)
}

fn chromium_occludes(window: &NSWindow) -> bool {
    window.respondsToSelector(sel!(isOccluded)) && unsafe { msg_send![window, isOccluded] }
}

fn watch_window(shared: &Shared) {
    let page = Rc::downgrade(shared);
    let follow = RcBlock::new(move |changed: NonNull<NSNotification>| {
        let changed = unsafe { changed.as_ref() }.object();
        let Some(shared) = page.upgrade() else {
            return;
        };
        let Ok(page) = shared.try_borrow() else {
            return;
        };
        let window = page.clip.window();
        if window.zip(changed).is_some_and(|(window, changed)| {
            std::ptr::addr_eq(Retained::as_ptr(&window), Retained::as_ptr(&changed))
        }) {
            page.follow_window();
        }
    });
    let watch = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidChangeOcclusionStateNotification),
            None,
            None,
            &follow,
        )
    };
    shared.borrow_mut().window_watch = Some(watch);
}

/// Asks Chromium for a tab's page, once the tile's last page has left what the tab reads back.
fn make(shared: &Shared, index: usize) {
    let (id, clip, profile, contexts, acting_id) = {
        let mut page = shared.borrow_mut();
        let Some(tab) = page.tabs.get_mut(index) else {
            return;
        };
        if tab.asked || tab.url.is_empty() {
            return;
        }
        tab.asked = true;
        tab.awaits = None;
        let acting_id = tab.acting_id;
        (
            page.id.clone(),
            page.clip.clone(),
            page.profile.clone(),
            page.contexts.clone(),
            acting_id,
        )
    };
    let page = Rc::downgrade(shared);
    let (of, named) = (contexts.clone(), profile.clone());
    let ask = move || {
        let Some(shared) = page.upgrade() else {
            return;
        };
        let url = {
            let page = shared.borrow();
            let Some(index) = page.index_of(acting_id) else {
                return;
            };
            let tab = &page.tabs[index];
            if tab.kept.is_some() {
                session::BLANK.to_owned()
            } else {
                tab.url.clone()
            }
        };
        let Some(mut context) = of.of(&named) else {
            return;
        };
        let page = shared.borrow().serial;
        let mut client = client::new(Owner { page, acting_id });
        let asked = cef::browser_host_create_browser(
            Some(&window_info(&clip)),
            Some(&mut client),
            Some(&CefString::from(url.as_str())),
            Some(&cef::BrowserSettings::default()),
            None,
            Some(&mut context),
        );
        if asked != 1 {
            eprintln!("attn-app: Chromium made no page for {url}");
        }
    };
    let (opens, of_profile) = (contexts.clone(), profile.clone());
    let owner = Owner {
        page: shared.borrow().serial,
        acting_id,
    };
    run::when_ready(move || opens.once_open(&of_profile, move || owner.awaits_page()));
    let ask = move || run::when_ready(move || contexts.once_open(&profile, ask));
    match id {
        PageId::Tile(tile) => session::once_left(&tile, ask),
        PageId::Asks => ask(),
    }
}

fn next_wait() -> u64 {
    NEXT_WAIT.replace(NEXT_WAIT.get() + 1)
}

fn show(shared: &Shared, from: Option<usize>) {
    let left = from.and_then(|from| {
        let page = shared.borrow();
        page.tabs
            .get(from)?
            .made
            .as_ref()
            .map(|made| made.browser.clone())
    });
    if left.is_some_and(|browser| close_devtools(&browser)) {
        shared.borrow_mut().devtools_follow = true;
    }
    let shown = {
        let page = shared.borrow();
        let focused = page.holds_keys();
        if let Some(made) = from.and_then(|from| page.tabs.get(from)?.made.as_ref()) {
            made.hide(true);
        }
        if let Some(made) = page.shown_made() {
            made.view.setFrame(page.frame);
            made.hide(!page.seen());
        }
        if focused {
            page.take_keys();
        }
        page.tell_location();
        page.tell_history();
        page.tell_awaits();
        tell(page.told());
        page.shown
    };
    make(shared, shown);
    follow_devtools(shared);
}

/// Opens DevTools on the shown tab when they were open on the tab shown before it.
fn follow_devtools(shared: &Shared) {
    let mut page = shared.borrow_mut();
    if !page.devtools_follow {
        return;
    }
    let Some(made) = page.shown_made() else {
        return;
    };
    let browser = made.browser.clone();
    page.devtools_follow = false;
    drop(page);
    open_devtools(&browser);
}

fn navigate_tab(shared: &Shared, index: usize, url: &str) {
    let (was_empty, browser) = {
        let mut page = shared.borrow_mut();
        let Some(tab) = page.tabs.get_mut(index) else {
            return;
        };
        let was_empty = tab.url.is_empty();
        url.clone_into(&mut tab.url);
        tab.opener_url = None;
        (
            was_empty,
            tab.made.as_ref().map(|made| made.browser.clone()),
        )
    };
    match browser.and_then(|browser| browser.main_frame()) {
        Some(frame) => frame.load_url(Some(&CefString::from(url))),
        None => make(shared, index),
    }
    if was_empty {
        tell(shared.borrow().told());
    }
}

fn remove_tab(shared: &Shared, index: usize) {
    let (closed, id, was_shown) = {
        let mut page = shared.borrow_mut();
        if page.tabs.len() < 2 || index >= page.tabs.len() {
            return;
        }
        let was = page.shown;
        let closed = page.tabs.remove(index);
        let opener = (closed.opener)
            .and_then(|opener| page.tabs.iter().position(|tab| tab.acting_id == opener));
        page.shown = match opener {
            Some(opener) if index == was => opener,
            _ if index < was => was - 1,
            _ if index == was => index.min(page.tabs.len() - 1),
            _ => was,
        };
        (closed, page.id.clone(), index == was)
    };
    let abandoned = forget_tab(&id, closed.acting_id);
    if was_shown && shared.borrow().holds_keys() {
        shared.borrow().keep_keys();
    }
    if let Some(made) = closed.made {
        if close_devtools(&made.browser) {
            shared.borrow_mut().devtools_follow = true;
        }
        made.close();
    }
    show(shared, None);
    for request_id in abandoned {
        tell(Heard::Abandoned {
            request_id,
            reason: "the browser tab closed".into(),
        });
    }
}

fn reopen(shared: &Shared, index: usize) {
    let made = {
        let mut page = shared.borrow_mut();
        let Some(tab) = page.tabs.get_mut(index) else {
            return;
        };
        tab.asked = false;
        tab.opener_url = None;
        if page.holds_keys() {
            page.keep_keys();
        }
        page.tabs[index].made.take()
    };
    if let Some(made) = made {
        downloads::discard_browser(&made.browser);
        if close_devtools(&made.browser) {
            shared.borrow_mut().devtools_follow = true;
        }
        made.close();
    }
    shared.borrow().tell_history();
    make(shared, index);
}

fn is(disposition: &WindowOpenDisposition, kind: WindowOpenDisposition) -> bool {
    disposition.get_raw() == kind.get_raw()
}

/// Where a link the page asks to open elsewhere goes, from Chromium's reading of the press: ⌘ or
/// the middle button opens a background tab and ⇧ with either a foreground one, which for ⇧⌘
/// goes to the default browser as on WebKit.
fn opens(disposition: &WindowOpenDisposition) -> LinkOpens {
    if is(disposition, WindowOpenDisposition::NEW_BACKGROUND_TAB) {
        return LinkOpens::InNewTab;
    }
    if !is(disposition, WindowOpenDisposition::NEW_FOREGROUND_TAB) {
        return LinkOpens::InPlace;
    }
    if super::app::pressed_with_command() {
        LinkOpens::InDefaultBrowser
    } else {
        LinkOpens::InNewTab
    }
}

/// Hands attn the keys it claims while a page has the keyboard, and runs the edit keys in the
/// page.
pub(super) fn pre_key(browser: &Browser, owner: &Owner, event: &NSEvent) -> bool {
    let Some(key) = key_event(event) else {
        return false;
    };
    if let Some(edit) = page_edit(&key) {
        if let Some(frame) = browser.focused_frame() {
            match edit {
                PageEdit::SelectAll => frame.select_all(),
                PageEdit::Copy => frame.copy(),
                PageEdit::Cut => frame.cut(),
                PageEdit::Paste => frame.paste(),
                PageEdit::Undo => frame.undo(),
                PageEdit::Redo => frame.redo(),
            }
        }
        return true;
    }
    let steps = || {
        (owner.page()).is_some_and(|page| {
            let id = page.try_borrow().ok().map(|page| page.id.clone());
            id.is_some_and(|id| steps_find(&id, &key))
        })
    };
    if !chromium_claims_key(&key) && !steps() {
        return false;
    }
    let content = view_of(browser)
        .and_then(|view| view.window())
        .and_then(|window| window.contentView());
    let Some(content) = content else {
        return false;
    };
    content.keyDown(event);
    true
}

/// The tab a browser's handlers report about. CEF asks a client for its handlers, and drops
/// them, on its IO thread too, so an owner names its page and only the main thread finds it.
#[derive(Clone, Copy)]
pub(super) struct Owner {
    page: u64,
    acting_id: u64,
}

impl Owner {
    fn page(&self) -> Option<Shared> {
        LIVE.with_borrow(|live| live.get(&self.page).and_then(Weak::upgrade))
    }

    fn with(&self, f: impl FnOnce(&mut Page, usize)) {
        let Some(shared) = self.page() else {
            return;
        };
        let Ok(mut page) = shared.try_borrow_mut() else {
            return;
        };
        if let Some(index) = page.index_of(self.acting_id) {
            f(&mut page, index);
        }
    }

    /// The attn profile of a tab in a tile, its Chromium profile's folder and the tile. None once
    /// the tab closed.
    pub(super) fn tile(&self) -> Option<(String, PathBuf, TileKey)> {
        let shared = self.page()?;
        let page = shared.try_borrow().ok()?;
        page.index_of(self.acting_id)?;
        let PageId::Tile(tile) = &page.id else {
            return None;
        };
        let folder = page.contexts.folder(&page.profile)?;
        Some((page.profile.clone(), folder, tile.clone()))
    }

    /// The page URL that initiated a download in this tab, falling back to the URL of the page
    /// that opened this tab while no document has committed here.
    pub(super) fn page_url(&self, browser: &Browser) -> Option<String> {
        let main = browser
            .main_frame()
            .map(|frame| CefString::from(&frame.url()).to_string())
            .filter(|url| is_tracked_url(url));
        if main.is_some() {
            return main;
        }
        let shared = self.page()?;
        let page = shared.try_borrow().ok()?;
        let index = page.index_of(self.acting_id)?;
        page.tabs[index]
            .opener_url
            .as_deref()
            .filter(|url| is_tracked_url(url))
            .map(str::to_owned)
    }

    /// What a tab's page asked for turned out to be a file. A tab that never had a page goes, or
    /// is empty when the tile has no other; any other tab names the page it still shows.
    pub(super) fn became_download(&self, browser: &Browser) {
        let (owner, browser) = (*self, browser.clone());
        run::after(0.0, move || {
            let at = (browser.main_frame())
                .map(|frame| CefString::from(&frame.url()).to_string())
                .filter(|url| is_tracked_url(url));
            match at {
                Some(url) => owner.moved(url),
                None => owner.leave_unopened(),
            }
        });
    }

    fn leave_unopened(&self) {
        let Some(shared) = self.page() else {
            return;
        };
        let (index, alone, pinned) = {
            let page = shared.borrow();
            let Some(index) = page.index_of(self.acting_id) else {
                return;
            };
            (index, page.tabs.len() < 2, page.tabs[index].pinned)
        };
        if pinned {
            return;
        }
        if !alone {
            return remove_tab(&shared, index);
        }
        let made = {
            let mut page = shared.borrow_mut();
            if page.holds_keys() {
                page.keep_keys();
            }
            let tab = &mut page.tabs[index];
            tab.url.clear();
            tab.title.clear();
            tab.asked = false;
            tab.opener_url = None;
            tab.kept = None;
            tab.made.take()
        };
        if let Some(made) = made {
            close_devtools(&made.browser);
            made.close();
        }
        shared.borrow().tell_history();
        tell(shared.borrow().told());
    }

    pub(super) fn moved(&self, url: String) {
        self.with(|page, index| {
            page.tabs[index].document.url.clone_from(&url);
            if is_tracked_url(&url) {
                page.tabs[index].url = url;
            }
            if index == page.shown {
                page.tell_location();
                page.tell_history();
            }
            tell(page.told());
            page.tell_arrival(index, false);
        });
    }

    pub(super) fn pressed(&self, browser: &Browser) {
        if agent::acts_on(browser) {
            return;
        }
        self.tell_of_tab(|tile, tab| Heard::Pressed { tile, tab });
    }

    pub(super) fn leaves_find_key(&self) {
        self.with(|page, _| {
            tell(Heard::FindKey {
                page: page.id.clone(),
            });
        });
    }

    pub(super) fn found(&self, found: Found) {
        self.tell_of_find(|page, tab| Heard::Found { page, tab, found });
    }

    pub(super) fn show_match(&self, at: &cef::Rect) {
        let mut searched = None;
        self.with(|page, index| {
            searched = (page.tabs[index].made.as_ref()).map(|made| {
                let sought = made.sought.borrow().clone();
                (made.tools.clone(), made.browser.clone(), sought)
            });
        });
        if let Some((tools, browser, sought)) = searched {
            let zoom = (browser.host()).map_or(1.0, |host| ZOOM_BASE.powf(host.zoom_level()));
            find::show(&tools, &browser, &sought, at, zoom);
        }
    }

    pub(super) fn new_document(&self, reload: bool) {
        self.tell_of_find(|page, tab| Heard::NewDocument { page, tab, reload });
    }

    pub(super) fn document_loaded(&self) {
        self.tell_of_find(|page, tab| Heard::DocumentLoaded { page, tab });
    }

    fn tell_of_find(&self, says: impl FnOnce(PageId, String) -> Heard) {
        self.with(|page, index| tell(says(page.id.clone(), page.tabs[index].id.clone())));
    }

    /// The tab waits for its page from now on, unless Chromium made that already.
    fn awaits_page(&self) {
        self.with(|page, index| {
            let tab = &page.tabs[index];
            if tab.asked && tab.made.is_none() && tab.awaits.is_none() {
                page.set_awaits(index, Some(Awaits::Page(next_wait())));
            }
        });
    }

    /// The tab loads. Chromium says so again while the same load goes on.
    pub(super) fn loads(&self) {
        self.with(|page, index| {
            if !matches!(page.tabs[index].awaits, Some(Awaits::Load(_))) {
                page.set_awaits(index, Some(Awaits::Load(next_wait())));
            }
        });
    }

    pub(super) fn leaves(&self) {
        self.with(|page, index| {
            page.tabs[index].document.leaving = true;
            page.set_awaits(index, Some(Awaits::Load(next_wait())));
        });
        self.tell_of_tab(|tile, tab| Heard::Leaves { tile, tab });
    }

    pub(super) fn committed(&self) {
        self.with(|page, index| {
            let document = &mut page.tabs[index].document;
            (document.leaving, document.loaded) = (false, false);
        });
    }

    pub(super) fn loaded(&self) {
        self.with(|page, index| {
            page.tabs[index].document.loaded = true;
            page.tell_arrival(index, true);
        });
    }

    pub(super) fn stopped(&self) {
        self.with(|page, index| {
            page.tabs[index].document.leaving = false;
            page.set_awaits(index, None);
        });
    }

    fn tell_of_tab(&self, says: impl FnOnce(TileKey, String) -> Heard) {
        self.with(|page, index| {
            if let PageId::Tile(tile) = &page.id {
                tell(says(tile.clone(), page.tabs[index].id.clone()));
            }
        });
    }

    pub(super) fn history_changed(&self) {
        self.with(|page, index| {
            if index == page.shown {
                page.tell_history();
            }
        });
    }

    pub(super) fn titled(&self, title: String) {
        self.with(|page, index| {
            page.tabs[index].title = title;
            if page.lists_tabs() {
                tell(page.told());
            }
            page.tell_arrival(index, false);
        });
    }

    /// Whether this is the shown tab of a page that has the keyboard.
    pub(super) fn holds_keys(&self) -> bool {
        let Some(shared) = self.page() else {
            return false;
        };
        shared.try_borrow().is_ok_and(|page| {
            page.index_of(self.acting_id) == Some(page.shown) && page.holds_keys()
        })
    }

    pub(super) fn loading(&self, url: &str) {
        if url == session::BLANK {
            return;
        }
        if is_tracked_url(url) {
            self.with(|page, index| page.tabs[index].opener_url = None);
        }
        let restoring = self.page().and_then(|shared| {
            let page = shared.try_borrow().ok()?;
            let tab = &page.tabs[page.index_of(self.acting_id)?];
            let (made, kept) = (tab.made.as_ref()?, tab.kept.as_ref()?);
            Some((
                made.tools.clone(),
                made.browser.clone(),
                kept.origin.clone(),
                made.blank_behind.get(),
            ))
        });
        let Some((tools, browser, origin, after_blank)) = restoring else {
            return;
        };
        let owner = *self;
        session::arrived(
            &tools,
            &browser,
            &origin,
            after_blank,
            move || {
                owner.with(|page, index| {
                    if let Some(made) = &page.tabs[index].made {
                        made.blank_behind.set(false);
                    }
                });
                owner.history_changed();
            },
            move || owner.with(|page, index| page.tabs[index].kept = None),
        );
    }

    /// Shows a new tab's view once its page has painted. A page that has `loaded` shows even when
    /// it cannot say whether it painted. A tab closed before it was ever shown never answers, so
    /// the wait keeps no hold on its view.
    pub(super) fn show_once_painted(&self, loaded: bool) {
        let waiting = self.page().and_then(|shared| {
            let page = shared.try_borrow().ok()?;
            let made = page.tabs[page.index_of(self.acting_id)?].made.as_ref()?;
            made.awaits_paint().then(|| {
                (
                    made.tools.clone(),
                    made.browser.clone(),
                    WeakView::from_retained(&made.view),
                )
            })
        });
        if let Some((tools, browser, view)) = waiting {
            agent::once_painted(&tools, &browser, move |painted| {
                if (loaded || painted.is_ok())
                    && let Some(view) = view.load()
                {
                    view.setAlphaValue(1.0);
                }
            });
        }
    }

    /// Loads a restored tab's address, unless the tab has left its blank start.
    fn load_restored(&self) {
        let mut restored = None;
        self.with(|page, index| {
            let tab = &page.tabs[index];
            restored = (tab.made.as_ref()).map(|made| (made.browser.clone(), tab.url.clone()));
        });
        if let Some((browser, url)) = restored
            && let Some(frame) = browser.main_frame()
            && CefString::from(&frame.url()).to_string() == session::BLANK
        {
            frame.load_url(Some(&CefString::from(url.as_str())));
        }
    }

    pub(super) fn focused(&self) {
        self.with(|page, _| {
            tell(Heard::Focused {
                page: page.id.clone(),
            });
        });
    }

    pub(super) fn created(&self, browser: Browser) {
        let Some(view) = view_of(&browser) else {
            eprintln!("attn-app: Chromium's page has no view");
            return;
        };
        view.setAlphaValue(0.0);
        let made = Made {
            browser,
            view,
            tools: agent::Tools::default(),
            drawing: Cell::new(0),
            blank_behind: Cell::new(false),
            sought: RefCell::default(),
        };
        let Some(shared) = self.page() else {
            return made.close();
        };
        let Ok(mut page) = shared.try_borrow_mut() else {
            return made.close();
        };
        let Some(index) = page.index_of(self.acting_id) else {
            drop(page);
            return made.close();
        };
        made.view.setFrame(page.frame);
        let shown = index == page.shown;
        made.hide(!(shown && page.seen()));
        let restore = (page.tabs[index].kept.clone())
            .map(|kept| (kept, made.tools.clone(), made.browser.clone()));
        if page.tabs[index].opener.is_some() {
            downloads::note_popup_navigation(&made.browser);
        }
        made.blank_behind.set(restore.is_some());
        page.tabs[index].made = Some(made);
        if matches!(page.tabs[index].awaits, Some(Awaits::Page(_))) {
            page.set_awaits(index, None);
        }
        let waiting = std::mem::take(&mut page.tabs[index].waiting);
        let window = page.clip.window().and_then(|window| window.contentView());
        let window = window.map_or(page.frame, |view| view.bounds());
        drop(page);
        if let Some((kept, tools, browser)) = restore {
            let owner = *self;
            session::restore(&tools, &browser, &kept, move || owner.load_restored());
        }
        follow_devtools(&shared);
        for request in waiting {
            run_on(&shared, index, window, request);
        }
    }

    pub(super) fn agent_takes_dialog(
        &self,
        kind: AlertKind,
        message: String,
        default_text: Option<String>,
        callback: JsdialogCallback,
    ) -> bool {
        let Some(shared) = self.page() else {
            return false;
        };
        let Ok(page) = shared.try_borrow().map(|page| page.id.clone()) else {
            return false;
        };
        let alert = Alert {
            kind,
            message,
            default_text,
            close: Box::new(move |answer: Option<String>| {
                let typed = answer.as_deref().map(CefString::from);
                callback.cont(i32::from(answer.is_some()), typed.as_ref());
            }),
        };
        if page_alert_in_tab(&page, self.acting_id, alert).is_some() {
            return false;
        }
        wake();
        true
    }

    /// A page closing its own tab, as a sign-in popup does when it is done.
    pub(super) fn closing(&self, browser: &Browser) {
        let Some(shared) = self.page() else {
            return;
        };
        let (index, stays) = {
            let Ok(page) = shared.try_borrow() else {
                return;
            };
            let Some(index) = page.index_of(self.acting_id) else {
                return;
            };
            let this = (page.tabs[index].made.as_ref())
                .is_some_and(|made| made.browser.is_same(Some(&mut browser.clone())) == 1);
            if !this {
                return;
            }
            (index, page.tabs.len() < 2 || page.tabs[index].pinned)
        };
        if stays {
            reopen(&shared, index);
        } else {
            remove_tab(&shared, index);
        }
    }

    /// Opens a link the person pressed with keys that send it elsewhere; true when it went.
    pub(super) fn link(
        &self,
        browser: &Browser,
        url: String,
        disposition: &WindowOpenDisposition,
        pressed: bool,
    ) -> bool {
        match opens(disposition) {
            LinkOpens::InNewTab => {
                if pressed && let Some((_, _, tile)) = self.tile() {
                    downloads::note_person_navigation(&tile, &url);
                }
                self.open_tab(browser, url);
            }
            LinkOpens::InDefaultBrowser => open_external(url),
            LinkOpens::InPlace => {
                if let Some(frame) = browser.main_frame() {
                    frame.load_url(Some(&CefString::from(url.as_str())));
                }
            }
        }
        true
    }

    /// Where a window the page opens goes: a tab Chromium makes, keeping its opener, when the
    /// person's press opened it; otherwise as a link.
    pub(super) fn popup(
        &self,
        browser: &Browser,
        from_page: bool,
        url: String,
        disposition: &WindowOpenDisposition,
        pressed: bool,
    ) -> Option<(WindowInfo, Client)> {
        let foreground = is(disposition, WindowOpenDisposition::NEW_FOREGROUND_TAB);
        match opens(disposition) {
            LinkOpens::InNewTab if !foreground => self.open_tab(browser, url),
            LinkOpens::InDefaultBrowser => open_external(url),
            _ if pressed => return self.popup_tab(browser, url),
            _ if from_page && !self.is_pinned() => {
                if let Some(frame) = browser.main_frame() {
                    frame.load_url(Some(&CefString::from(url.as_str())));
                }
            }
            _ => {
                let opener_url = self.page_url(browser);
                self.with(|page, _| {
                    if let PageId::Tile(tile) = &page.id
                        && is_web_url(&url)
                    {
                        tell(Heard::FrameWindow {
                            tile: tile.clone(),
                            url,
                            opener_url,
                        });
                    }
                });
            }
        }
        None
    }

    fn is_pinned(&self) -> bool {
        self.page().is_some_and(|shared| {
            shared.try_borrow().is_ok_and(|page| {
                (page.index_of(self.acting_id)).is_some_and(|index| page.tabs[index].pinned)
            })
        })
    }

    fn popup_tab(&self, browser: &Browser, url: String) -> Option<(WindowInfo, Client)> {
        let opener_url = self.page_url(browser);
        let url = if url.is_empty() {
            "about:blank".to_owned()
        } else {
            url
        };
        let shared = self.page()?;
        let (info, page, acting_id, from) = {
            let mut page = shared.try_borrow_mut().ok()?;
            let acting_id = page.next_id;
            page.next_id += 1;
            page.tabs.push(TabPage {
                id: Tab::at(&url).id,
                acting_id,
                url,
                title: String::new(),
                name: String::new(),
                pinned: false,
                asked: true,
                opener: Some(self.acting_id),
                opener_url,
                kept: None,
                made: None,
                waiting: Vec::new(),
                document: Document::default(),
                awaits: None,
            });
            let last = page.tabs.len() - 1;
            let from = if page.tabs[page.shown].url.is_empty() {
                set_shown_tab(&page.id, acting_id);
                None
            } else {
                Some(std::mem::replace(&mut page.shown, last))
            };
            (window_info(&page.clip), page.serial, acting_id, from)
        };
        show(&shared, from);
        Some((info, client::new(Owner { page, acting_id })))
    }

    fn open_tab(&self, browser: &Browser, url: String) {
        let opener_url = self.page_url(browser);
        self.with(|page, _| {
            if is_web_url(&url) {
                tell(Heard::OpenTab {
                    page: page.id.clone(),
                    url,
                    opener_url,
                });
            }
        });
    }
}

fn open_external(url: String) {
    if is_web_url(&url) {
        tell(Heard::OpenExternal { url });
    }
}

fn rect(r: [f32; 4]) -> NSRect {
    NSRect::new(
        NSPoint::new(f64::from(r[0]), f64::from(r[1])),
        NSSize::new(f64::from(r[2]), f64::from(r[3])),
    )
}

impl ChromiumHost {
    pub(super) fn new(content: Retained<NSView>, mtm: MainThreadMarker, root: PathBuf) -> Self {
        ChromiumHost {
            mtm,
            content,
            contexts: Rc::new(Contexts {
                root,
                made: RefCell::new(HashMap::new()),
                restarting: RefCell::default(),
                loaded: extensions::Loaded::default(),
            }),
            pages: Pages::default(),
        }
    }

    fn page(&self, page: &PageId) -> Option<Shared> {
        self.pages.borrow().get(page).cloned()
    }

    fn browser_of(&self, page: &PageId, tab: &str) -> Option<Browser> {
        let shared = self.page(page)?;
        let page = shared.borrow();
        let tab = page.tabs.iter().find(|of| of.id == tab)?;
        Some(tab.made.as_ref()?.browser.clone())
    }

    fn shown_browser(&self, page: &PageId) -> Option<Browser> {
        let shared = self.page(page)?;
        let page = shared.borrow();
        Some(page.shown_made()?.browser.clone())
    }

    pub(super) fn cookie_flush(&self) -> impl FnOnce() + 'static {
        let contexts = self.contexts.clone();
        move || contexts.flush_cookies()
    }

    /// Closes every tab's DevTools, then leaves each tile's session storage for its next launch,
    /// once the pages that closed just before have left theirs, and last closes Chromium's own
    /// windows. Chromium's quit with DevTools open never ends: an Apple Event quit waited 17 min on
    /// macvm, and none of 7 quits did once DevTools closed first.
    pub(super) fn quitting(&self) -> impl FnOnce(Box<dyn FnOnce()>) + 'static {
        let pages = Rc::downgrade(&self.pages);
        let leave = move |then: Box<dyn FnOnce()>| {
            let Some(pages) = pages.upgrade() else {
                return then();
            };
            let (mut browsers, mut keeping) = (Vec::new(), Vec::new());
            for (id, shared) in pages.borrow().iter() {
                let Ok(page) = shared.try_borrow() else {
                    continue;
                };
                browsers.extend(page.browsers());
                if let PageId::Tile(tile) = id {
                    keeping.extend(page.keeping(tile));
                }
            }
            for browser in &browsers {
                close_devtools(browser);
            }
            session::keep_all(keeping, Box::new(move || window::close(None, then)));
        };
        move |then| {
            downloads::stop_all();
            session::once_all_left(Box::new(move || leave(then)));
        }
    }
}

impl BrowserHost for ChromiumHost {
    fn open(&mut self, page: &PageId, profile: &str, tabs: &[Tab], shown: usize) {
        if tabs.get(shown).is_none() {
            return;
        }
        self.close(page);
        let clip = PageClip::new(self.mtm, NO_RECT);
        clip.setClipsToBounds(true);
        self.content.addSubview(&clip);
        let serial = NEXT_SERIAL.replace(NEXT_SERIAL.get() + 1);
        let opened = Rc::new(RefCell::new(Page {
            serial,
            id: page.clone(),
            clip,
            profile: profile.to_owned(),
            contexts: self.contexts.clone(),
            tabs: (tabs.iter().enumerate())
                .map(|(i, tab)| TabPage {
                    id: tab.id.clone(),
                    acting_id: i as u64,
                    url: tab.url.clone(),
                    title: tab.title.clone(),
                    name: tab.name.clone(),
                    pinned: tab.pinned,
                    asked: false,
                    opener: None,
                    opener_url: None,
                    kept: None,
                    made: None,
                    waiting: Vec::new(),
                    document: Document::default(),
                    awaits: None,
                })
                .collect(),
            shown,
            next_id: tabs.len() as u64,
            on_screen: false,
            frame: NO_RECT,
            devtools_follow: false,
            window_watch: None,
        }));
        LIVE.with_borrow_mut(|live| live.insert(serial, Rc::downgrade(&opened)));
        watch_window(&opened);
        set_shown_tab(page, shown as u64);
        if let PageId::Tile(tile) = page {
            let (page, taken) = (Rc::downgrade(&opened), tile.clone());
            session::once_left(tile, move || {
                if let Some(page) = page.upgrade() {
                    page.borrow_mut().take_kept(&taken);
                }
            });
        }
        make(&opened, shown);
        if opened.borrow().lists_tabs() {
            tell(opened.borrow().told());
        }
        self.pages.borrow_mut().insert(page.clone(), opened);
    }

    fn open_tab(&mut self, page: &PageId, tab: Tab) {
        self.open_tab_from(page, tab, None);
    }

    fn open_tab_from(&mut self, page: &PageId, tab: Tab, opener_url: Option<&str>) {
        let Some(shared) = &self.page(page) else {
            return;
        };
        let index = {
            let mut page = shared.borrow_mut();
            let index = page.tabs.len();
            page.insert(index, tab, opener_url);
            index
        };
        make(shared, index);
        tell(shared.borrow().told());
    }

    fn insert_tab(&mut self, page: &PageId, index: usize, tab: Tab) {
        let Some(shared) = &self.page(page) else {
            return;
        };
        shared.borrow_mut().insert(index, tab, None);
        tell(shared.borrow().told());
    }

    fn tabs(&self, page: &PageId) -> Option<OpenTabs> {
        let shared = self.page(page)?;
        let page = shared.borrow();
        Some(OpenTabs {
            tabs: page.listed(),
            shown: page.shown,
            agents: page.agents(),
            links: links_tab(&page.id, &page.followed(), page.shown),
        })
    }

    fn pin_tab(&mut self, page: &PageId, index: usize, pinned: bool) {
        let Some(shared) = &self.page(page) else {
            return;
        };
        {
            let page = &mut *shared.borrow_mut();
            let Some(tab) = page.tabs.get_mut(index) else {
                return;
            };
            tab.pinned = pinned;
            move_behind_pinned(&mut page.tabs, &mut page.shown, index, |tab| tab.pinned);
        }
        tell(shared.borrow().told());
    }

    fn name_tab(&mut self, page: &PageId, index: usize, name: &str) {
        let Some(shared) = &self.page(page) else {
            return;
        };
        if let Some(tab) = shared.borrow_mut().tabs.get_mut(index) {
            tab.name = name.to_owned();
        }
        tell(shared.borrow().told());
    }

    fn select_tab(&mut self, page: &PageId, index: usize) {
        let Some(shared) = &self.page(page) else {
            return;
        };
        let from = {
            let mut page = shared.borrow_mut();
            if index == page.shown || index >= page.tabs.len() {
                return;
            }
            std::mem::replace(&mut page.shown, index)
        };
        show(shared, Some(from));
    }

    fn close_tab(&mut self, page: &PageId, index: usize) {
        if let Some(shared) = &self.page(page) {
            let browser = {
                let page = shared.borrow();
                page.tabs
                    .get(index)
                    .and_then(|tab| tab.made.as_ref())
                    .map(|made| made.browser.clone())
            };
            if let Some(browser) = browser {
                downloads::discard_browser(&browser);
            }
            remove_tab(shared, index);
        }
    }

    fn navigate(&mut self, page: &PageId, url: &str) {
        let Some(shared) = &self.page(page) else {
            return;
        };
        let shown = shared.borrow().shown;
        navigate_tab(shared, shown, url);
    }

    fn navigate_behind(&mut self, page: &PageId, index: usize, url: &str) {
        if let Some(shared) = &self.page(page) {
            if let Some(tab) = shared.borrow().tabs.get(index) {
                set_shown_tab(page, tab.acting_id);
            }
            navigate_tab(shared, index, url);
        }
    }

    fn reload_behind(&mut self, page: &PageId) {
        let Some(shared) = &self.page(page) else {
            return;
        };
        let agents = shared.borrow().agents();
        let browser = (shared.borrow().tabs[agents].made.as_ref()).map(|made| made.browser.clone());
        match browser {
            Some(browser) => browser.reload(),
            None => make(shared, agents),
        }
    }

    fn find(&mut self, page: &PageId, tab: &str, query: &str, seek: Seek) {
        if let Some(browser) = self.browser_of(page, tab) {
            find::find(&browser, query, seek);
        }
        if let Some(shared) = self.page(page)
            && let Some(made) = (shared.borrow().tabs.iter())
                .find(|of| of.id == tab)
                .and_then(|tab| tab.made.as_ref())
        {
            made.sought.replace(query.to_owned());
        }
    }

    fn stop_finding(&mut self, page: &PageId, tab: &str) {
        if let Some(browser) = self.browser_of(page, tab) {
            find::stop(&browser);
        }
    }

    fn reload(&mut self, page: &PageId) {
        if let Some(browser) = self.shown_browser(page) {
            browser.reload();
        }
    }

    fn back(&mut self, page: &PageId) {
        if let Some(browser) = self.shown_browser(page) {
            browser.go_back();
        }
    }

    fn forward(&mut self, page: &PageId) {
        if let Some(browser) = self.shown_browser(page) {
            browser.go_forward();
        }
    }

    fn address_at(&self, page: &PageId, step: Step) -> Option<String> {
        let host = self.shown_browser(page)?.host()?;
        let seen = Arc::new(Mutex::new(Vec::new()));
        host.navigation_entries(Some(&mut Entries::new(seen.clone())), 0);
        let entries = std::mem::take(&mut *seen.lock());
        let current = entries.iter().position(|(_, current)| *current)?;
        let at = match step {
            Step::Back => current.checked_sub(1)?,
            Step::Forward => current + 1,
        };
        entries.into_iter().nth(at).map(|(url, _)| url)
    }

    fn zoom(&mut self, page: &PageId, toward: Zoom) {
        if let Some(host) = self.shown_browser(page).and_then(|browser| browser.host()) {
            let factor = next_zoom(ZOOM_BASE.powf(host.zoom_level()), toward);
            host.set_zoom_level(factor.ln() / ZOOM_BASE.ln());
        }
    }

    /// Takes the page off the screen at once, and closes its browsers after the session storage of
    /// its tabs is read from them. A page still waiting for what the tile's last page leaves has
    /// nothing to keep, and leaves that for the next one.
    fn close(&mut self, page: &PageId) {
        let Some(gone) = self.pages.borrow_mut().remove(page) else {
            return;
        };
        let abandoned = forget(page);
        let (keeping, made, clip) = {
            let mut gone = gone.borrow_mut();
            gone.hide();
            gone.move_into(&self.content);
            let keeping = match page {
                PageId::Tile(tile) if !session::leaving(tile) => gone.keeping(tile),
                _ => None,
            };
            let made: Vec<Made> = (gone.tabs.drain(..)).filter_map(|tab| tab.made).collect();
            (keeping, made, gone.clip.clone())
        };
        for made in &made {
            downloads::discard_browser(&made.browser);
            close_devtools(&made.browser);
        }
        let close = move || {
            for made in made {
                made.close();
            }
            clip.removeFromSuperview();
        };
        match keeping {
            Some(keeping) => session::leave(keeping, close),
            None => close(),
        }
        for request_id in abandoned {
            tell(Heard::Abandoned {
                request_id,
                reason: "the browser tile closed".into(),
            });
        }
    }

    /// Opens each of the profile's pages again. That closes the page before it, which leaves its
    /// session storage for the next one, whose browsers wait for the profile's next context.
    fn restart(&mut self, profile: &str) {
        if !self.contexts.hold(profile) {
            return;
        }
        let (contexts, restarted) = (self.contexts.clone(), profile.to_owned());
        run::when_ready(move || {
            let folder = contexts.folder(&restarted);
            window::close(folder, move || contexts.replace(restarted));
        });
        downloads::stop(profile);
        let pages: Vec<PageId> = (self.pages.borrow().iter())
            .filter(|(_, page)| page.borrow().profile == profile)
            .map(|(id, _)| id.clone())
            .collect();
        for page in pages {
            if let Some(open) = self.tabs(&page) {
                self.open(&page, profile, &open.tabs, open.shown);
            }
        }
    }

    fn check_answers(&mut self, page: &PageId, on: Awaits) {
        let (Some(shared), PageId::Tile(tile)) = (self.page(page), page) else {
            return;
        };
        let (profile, tile) = (shared.borrow().profile.clone(), tile.clone());
        self.contexts.helper_answers(&profile, move |answered| {
            if !answered {
                tell(Heard::Unanswered { tile, on });
            }
        });
    }

    fn keep_tiles(&mut self, profile: &str, tiles: &[TileKey]) {
        if let Some(folder) = self.contexts.folder(profile) {
            let tiles = tiles.to_vec();
            session::once_all_left(Box::new(move || kept::keep_only(&folder, &tiles)));
        }
    }

    fn place(&mut self, page: &PageId, at: Option<Placement>) -> bool {
        let content = at.as_ref().map(|at| match &at.window {
            None => Some(self.content.clone()),
            Some(key) => tile_window(key),
        });
        let Some(shared) = &self.page(page) else {
            return false;
        };
        let mut page = shared.borrow_mut();
        match (at, content) {
            (Some(at), Some(Some(content))) => {
                page.move_into(&content);
                let [vx, vy, _, _] = at.visible;
                let [fx, fy, fw, fh] = at.frame;
                page.clip.setFrame(rect(at.visible));
                let holes = (at.holes.iter()).map(|[x, y, w, h]| rect([x - vx, y - vy, *w, *h]));
                page.clip.show_through(holes.collect());
                page.frame = rect([fx - vx, fy - vy, fw, fh]);
                for made in page.tabs.iter().filter_map(|tab| tab.made.as_ref()) {
                    made.view.setFrame(page.frame);
                }
                page.on_screen = true;
                if let Some(made) = page.shown_made() {
                    made.hide(!page.seen());
                }
                true
            }
            (None, _) => {
                page.hide();
                true
            }
            (Some(_), _) => {
                page.hide();
                false
            }
        }
    }

    fn bring_home(&mut self, page: &PageId) {
        let Some(shared) = &self.page(page) else {
            return;
        };
        let mut page = shared.borrow_mut();
        page.hide();
        page.move_into(&self.content);
    }

    fn focus(&mut self, page: &PageId, focused: bool) {
        let Some(shared) = &self.page(page) else {
            return;
        };
        let page = shared.borrow();
        if !focused {
            return page.give_keys_back();
        }
        page.take_keys();
    }

    fn extensions_changed(&mut self, profile: &str) {
        let (contexts, profile) = (self.contexts.clone(), profile.to_owned());
        let no_page = self.pages.borrow().is_empty();
        run::when_ready(move || {
            let (of, named) = (contexts.clone(), profile.clone());
            contexts.once_open(&profile, move || {
                of.extensions_changed(&named);
                if no_page {
                    run::settled();
                }
            });
        });
    }

    fn add_cookies(&mut self, profile: &str, sites: Vec<SiteCookies>) -> bool {
        let (contexts, profile) = (self.contexts.clone(), profile.to_owned());
        let no_page = self.pages.borrow().is_empty();
        run::when_ready(move || {
            let (of, named) = (contexts.clone(), profile.clone());
            contexts.once_open(&profile, move || {
                let store = (of.of(&named)).and_then(|context| context.cookie_manager(None));
                cookies::add(store, named, sites);
                if no_page {
                    run::settled();
                }
            });
        });
        true
    }

    fn control(&mut self, page: &PageId, request: Control) {
        let window = self.content.bounds();
        let mounted = self.page(page).and_then(|shared| {
            let agents = shared.borrow().agents();
            let web = !shared.borrow().tabs.get(agents)?.url.is_empty();
            web.then_some((shared, agents))
        });
        let Some((shared, agents)) = mounted else {
            return reply(
                request.request_id,
                Err("browser webview is not mounted".into()),
            );
        };
        run_on(&shared, agents, window, request);
        make(&shared, agents);
    }

    fn toggle_devtools(&mut self, page: &PageId) {
        if let Some(browser) = self.shown_browser(page)
            && !close_devtools(&browser)
        {
            open_devtools(&browser);
        }
    }

    fn open_window(&mut self, page: &PageId) {
        let Some(shared) = self.page(page) else {
            return;
        };
        let (profile, url) = {
            let page = shared.borrow();
            (page.profile.clone(), page.tabs[page.shown].url.clone())
        };
        let contexts = self.contexts.clone();
        run::when_ready(move || {
            let (of, named) = (contexts.clone(), profile.clone());
            contexts.once_open(&profile, move || {
                if let Some(mut context) = of.of(&named) {
                    window::open(&url, &mut context);
                }
            });
        });
    }

    fn answer_permission(&mut self, id: u64, allowed: bool) {
        permissions::answer(id, allowed);
    }

    fn open_settings_page(&mut self, url: &str) {
        if let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) {
            NSWorkspace::sharedWorkspace().openURL(&url);
        }
    }

    fn cancel_download(&mut self, profile: &str, id: u32) {
        downloads::cancel(profile, id);
    }

    fn confirm_download(&mut self, profile: &str, id: u32, save: bool) {
        downloads::confirm(profile, id, save);
    }

    fn note_person_navigation(&mut self, page: &PageId, url: &str) {
        if let PageId::Tile(tile) = page {
            downloads::note_person_navigation(tile, url);
        }
    }

    fn open_file(&mut self, path: &Path) -> bool {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        path.exists() && NSWorkspace::sharedWorkspace().openURL(&url)
    }

    fn show_file(&mut self, path: &Path) -> bool {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let there = path.exists();
        if there {
            NSWorkspace::sharedWorkspace()
                .activateFileViewerSelectingURLs(&NSArray::from_retained_slice(&[url]));
        }
        there
    }

    fn quit(&mut self) {
        run::settled();
    }
}
