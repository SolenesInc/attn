use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use attn_client::TileKey;
use rune::{Chord, Key, KeyEvent, KeyPlatform};
use serde_json::{Map, Value};

use super::chrome::{Chrome, Copied, Site, SiteCookies};
use super::downloads::Download;
use super::extensions::{Added, ExtensionId};
use super::permissions::{Capture, MacRefusal, Question};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PageId {
    Tile(TileKey),
    Asks,
}

pub trait BrowserHost {
    fn open(&mut self, page: &PageId, profile: &str, tabs: &[Tab], shown: usize);
    fn open_tab(&mut self, page: &PageId, tab: Tab);
    /// Opens `tab` on `page` on behalf of an existing page at `opener_url`, when known.
    fn open_tab_from(&mut self, page: &PageId, tab: Tab, opener_url: Option<&str>) {
        let _ = opener_url;
        self.open_tab(page, tab);
    }
    /// Puts `tab` at `index` among the page's tabs, unloaded until it shows.
    fn insert_tab(&mut self, page: &PageId, index: usize, tab: Tab);
    fn tabs(&self, page: &PageId) -> Option<OpenTabs>;
    /// Pins or unpins a tab and moves it behind the pinned ones ([`move_behind_pinned`]).
    fn pin_tab(&mut self, page: &PageId, index: usize, pinned: bool);
    fn name_tab(&mut self, page: &PageId, index: usize, name: &str);
    fn select_tab(&mut self, page: &PageId, index: usize);
    fn close_tab(&mut self, page: &PageId, index: usize);
    fn navigate(&mut self, page: &PageId, url: &str);
    fn reload(&mut self, page: &PageId);
    /// Loads `url` in the tab at `index`, which is not the shown one, and points agents' verbs at
    /// that tab ([`set_shown_tab`]).
    fn navigate_behind(&mut self, page: &PageId, index: usize, url: &str);
    /// Reloads the tab agents act on while it is not the shown one.
    fn reload_behind(&mut self, page: &PageId);
    fn back(&mut self, page: &PageId);
    fn forward(&mut self, page: &PageId);
    /// The address one step away in the shown tab's history.
    fn address_at(&self, page: &PageId, step: Step) -> Option<String>;
    fn zoom(&mut self, page: &PageId, toward: crate::keymap::Zoom);
    /// Searches the tab's page, marks its matches, and tells [`Heard::Found`].
    fn find(&mut self, page: &PageId, tab: &str, query: &str, seek: Seek);
    /// Takes the marks off the tab's page. The current match stays selected.
    fn stop_finding(&mut self, page: &PageId, tab: &str);
    fn close(&mut self, page: &PageId);
    /// Drops what closed pages of `profile` keep for their tile's next page, but for `tiles`, the
    /// profile's tiles that hold an address.
    fn keep_tiles(&mut self, profile: &str, tiles: &[TileKey]) {
        let _ = (profile, tiles);
    }
    fn place(&mut self, page: &PageId, at: Option<Placement>) -> bool;
    /// Hides the page inside attn's main window, out of a tile window that is closing.
    fn bring_home(&mut self, page: &PageId);
    fn focus(&mut self, page: &PageId, focused: bool);
    fn control(&mut self, page: &PageId, request: Control);
    fn pick(&mut self, page: &PageId, layer: PickLayer) {
        let _ = (page, layer);
    }
    fn proposed(&mut self, page: &PageId, reply: u64, outcome: Result<(), String>) {
        let _ = (page, reply, outcome);
    }
    fn toggle_devtools(&mut self, page: &PageId) {
        let _ = page;
    }
    /// Opens the shown tab's page in a window of Chromium's own too, with the buttons of the
    /// profile's extensions.
    fn open_window(&mut self, page: &PageId) {
        let _ = page;
    }
    /// Restarts the browser of `profile` alone. Its pages come back with their tabs, sign-ins and
    /// session storage, without what was typed in them, and its downloads stop.
    fn restart(&mut self, profile: &str) {
        let _ = profile;
    }
    /// Tells [`Heard::Unanswered`] when the browser behind `page` does not answer while its shown
    /// tab waits for `on`.
    fn check_answers(&mut self, page: &PageId, on: Awaits) {
        let _ = (page, on);
    }
    fn extensions_changed(&mut self, profile: &str) {
        let _ = profile;
    }
    /// Puts cookies copied from Chrome into `profile`'s Chromium profile, and tells the app how
    /// each site's fared. False when no Chromium takes them.
    fn add_cookies(&mut self, profile: &str, sites: Vec<SiteCookies>) -> bool {
        let _ = (profile, sites);
        false
    }
    /// The answer to a page's [`Question`].
    fn answer_permission(&mut self, id: u64, allowed: bool) {
        let _ = (id, allowed);
    }
    /// Opens a page of macOS's System Settings.
    fn open_settings_page(&mut self, url: &str) {
        let _ = url;
    }
    fn cancel_download(&mut self, profile: &str, id: u32) {
        let _ = (profile, id);
    }
    /// Answers a download waiting for confirmation: saves it when `save`, discards it otherwise.
    fn confirm_download(&mut self, profile: &str, id: u32, save: bool) {
        let _ = (profile, id, save);
    }
    /// Marks the tile's next navigation to `url` as initiated by the person (address bar, link, or
    /// favorite), not by an agent.
    fn note_person_navigation(&mut self, page: &PageId, url: &str) {
        let _ = (page, url);
    }
    /// Opens a downloaded file in the app macOS has for it; false when it could not.
    fn open_file(&mut self, path: &Path) -> bool {
        let _ = path;
        false
    }
    /// Shows a downloaded file in Finder; false when it is not there.
    fn show_file(&mut self, path: &Path) -> bool {
        let _ = path;
        false
    }
    fn quit(&mut self) {}
}

#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    pub window: Option<String>,
    pub frame: [f32; 4],
    pub visible: [f32; 4],
    /// The parts of `visible` that show what attn draws there in place of the page.
    pub holes: Vec<[f32; 4]>,
}

/// Which match a search goes to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seek {
    /// The first of a new search from where the page is.
    New,
    Next,
    Previous,
}

/// How many matches the page has, and which one is current, counted from 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub count: u32,
    /// The engine stopped counting at `count`.
    pub more: bool,
    pub current: Option<u32>,
}

impl Placement {
    pub(super) fn on_whole_points(
        window: Option<String>,
        area: &rune::ElementInfo,
        holes: Vec<[f32; 4]>,
        zoom: f32,
    ) -> Placement {
        let nearest = |[x, y, w, h]: [f32; 4]| {
            let [left, top, right, bottom] = [x, y, x + w, y + h].map(|v| (v * zoom).round());
            [left, top, right - left, bottom - top]
        };
        Placement {
            window,
            frame: nearest(area.rect),
            visible: nearest(area.visible),
            holes: (holes.into_iter()).map(|at| at.map(|v| v * zoom)).collect(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub request_id: String,
    pub action: String,
    pub params: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Back,
    Forward,
}

/// Which ways the shown tab's page can step through its history.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct History {
    pub back: bool,
    pub forward: bool,
}

impl History {
    pub fn allows(self, step: Step) -> bool {
        match step {
            Step::Back => self.back,
            Step::Forward => self.forward,
        }
    }
}

/// What a tab waits for, with a number no other wait has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Awaits {
    /// The page the engine was asked to make.
    Page(u64),
    /// The end of a load.
    Load(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// The page left the find key it was offered to attn.
    FindKey {
        page: PageId,
    },
    Found {
        page: PageId,
        tab: String,
        found: Found,
    },
    /// Another document came to the tab, or the same one again when `reload`.
    NewDocument {
        page: PageId,
        tab: String,
        reload: bool,
    },
    DocumentLoaded {
        page: PageId,
        tab: String,
    },
    Located {
        page: PageId,
        url: String,
    },
    History {
        page: PageId,
        history: History,
    },
    /// What the tile's shown tab waits for now, if anything.
    Awaits {
        tile: TileKey,
        on: Option<Awaits>,
    },
    /// The browser did not answer while the tile's shown tab waited for `on`.
    Unanswered {
        tile: TileKey,
        on: Awaits,
    },
    Focused {
        page: PageId,
    },
    /// The person, not an agent, pressed in the page or a key that acts on it.
    Pressed {
        tile: TileKey,
        tab: String,
    },
    /// The tab begins to load another page.
    Leaves {
        tile: TileKey,
        tab: String,
    },
    /// The tab shows `url`, which loaded, or its title changed there.
    Arrived {
        tile: TileKey,
        tab: String,
        url: String,
        title: String,
        /// Whether the page just loaded, rather than changed its title or address since.
        just_loaded: bool,
    },
    Answered {
        request_id: String,
        result: Result<String, String>,
    },
    Alerted {
        page: PageId,
        tab: u64,
    },
    Abandoned {
        request_id: String,
        reason: String,
    },
    OpenExternal {
        url: String,
    },
    OpenTab {
        page: PageId,
        url: String,
        opener_url: Option<String>,
    },
    /// A press in a pinned tab asked for a new window.
    OpenLink {
        tile: TileKey,
        url: String,
    },
    FrameWindow {
        tile: TileKey,
        url: String,
        opener_url: Option<String>,
    },
    Tabs {
        page: PageId,
        tabs: Vec<Tab>,
        shown: usize,
        agents: usize,
    },
    Served {
        page: PageId,
        url: String,
        version: u32,
    },
    Picked {
        page: PageId,
        pick: Pick,
    },
    PickLayerLoaded {
        page: PageId,
    },
    Proposed {
        page: PageId,
        url: String,
        proposal: Proposal,
        reply: u64,
    },
    TileEngineFailed {
        why: String,
    },
    Download(Download),
    Asked(Question),
    Unasked {
        id: u64,
    },
    Captures(Capture),
    MacRefused(MacRefusal),
    ExtensionsSettled {
        profile: String,
        result: Result<Vec<ExtensionId>, String>,
    },
    ExtensionAdded {
        profile: String,
        result: Result<Added, String>,
    },
    /// What the package of an extension holds that waits for the person's word.
    ExtensionPrepared {
        profile: String,
        result: Result<Added, String>,
    },
    ChromeSites {
        profile: String,
        from: String,
        result: Result<Vec<Site>, String>,
    },
    ChromeImported {
        profile: String,
        result: Result<Vec<Copied>, String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub url: String,
    /// The person's own name for a pinned tab, shown in place of its title; empty for none.
    pub name: String,
    /// Links and agents' opens go to another tab. A press in its page can still change its address.
    pub pinned: bool,
}

/// A page's tabs as its engine holds them now, the shown one, the one agents act on and the
/// unpinned one that links open in ([`links_tab`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenTabs {
    pub tabs: Vec<Tab>,
    pub shown: usize,
    pub agents: usize,
    pub links: Option<usize>,
}

impl OpenTabs {
    pub(super) fn shown_tab(&self) -> &Tab {
        &self.tabs[self.shown]
    }

    pub(super) fn agents_tab(&self) -> &Tab {
        &self.tabs[self.agents]
    }
}

/// Moves the tab at `index` behind the other pinned ones, with `shown` following the shown tab.
pub fn move_behind_pinned<T>(
    tabs: &mut Vec<T>,
    shown: &mut usize,
    index: usize,
    pinned: impl Fn(&T) -> bool,
) {
    let tab = tabs.remove(index);
    let to = tabs.iter().filter(|tab| pinned(tab)).count();
    tabs.insert(to, tab);
    *shown = if *shown == index {
        to
    } else {
        let without = *shown - usize::from(*shown > index);
        without + usize::from(without >= to)
    };
}

impl Tab {
    pub fn at(url: &str) -> Tab {
        Tab {
            id: uuid::Uuid::new_v4().to_string(),
            title: String::new(),
            url: url.to_owned(),
            name: String::new(),
            pinned: false,
        }
    }

    /// A new tab that waits for an address. It has no page, so its tile's background shows.
    pub fn empty() -> Tab {
        Tab::at("")
    }

    pub fn is_empty(&self) -> bool {
        self.url.is_empty()
    }
}

impl From<attn_client::layout::StoredTab> for Tab {
    fn from(tab: attn_client::layout::StoredTab) -> Tab {
        Tab {
            id: tab.id,
            title: tab.title,
            url: tab.url,
            name: tab.name,
            pinned: tab.pinned,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub question: String,
    pub answer: Proposed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Proposed {
    Choice(String),
    Text(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickLayer {
    Off,
    Armed,
    Marked,
    Held,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub text: String,
    pub path: String,
    pub rect: [i64; 4],
    pub window: [i64; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Alert,
    Confirm,
    Prompt,
}

pub struct Alert {
    pub kind: AlertKind,
    pub message: String,
    pub default_text: Option<String>,
    pub close: Box<dyn FnOnce(Option<String>)>,
}

#[derive(Default)]
struct TabActing {
    running: HashSet<String>,
    alert: Option<Alert>,
    alert_from_away: bool,
    typed: Option<String>,
}

#[derive(Default)]
struct Acting {
    shown: u64,
    links: Option<u64>,
    away: bool,
    tabs: HashMap<u64, TabActing>,
}

/// The Chromium engine browser tiles can run on. The app chooses it as it starts, and it starts
/// with the first browser tile's page or the first change to a profile's extensions. `guard`
/// names the file that stands from then until its host clears it, so finding it at launch means
/// Chromium stopped attn the last time. `ready` runs before the guard stands, because it may wait
/// on a prompt a person can leave by ending attn. `chrome` is the Google Chrome a person can import
/// logins from, where this app may read one.
pub struct Chromium {
    pub framework: PathBuf,
    pub profiles: PathBuf,
    pub guard: PathBuf,
    pub chrome: Option<Chrome>,
    pub ready: Box<dyn FnOnce() -> Result<(), String>>,
    pub start: Box<dyn FnOnce() -> Result<Box<dyn BrowserHost>, String>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TileEngine {
    WebKit,
    Chromium,
    NoEngine,
    Stopped,
    Failed(String),
}

impl TileEngine {
    /// Why browser tiles run on WebKit though the person turned Chromium on, and what to do.
    pub fn why_not_chromium(&self) -> Option<String> {
        match self {
            TileEngine::WebKit | TileEngine::Chromium => None,
            TileEngine::NoEngine => Some(
                "This build of attn has no Chromium engine, so browser tiles run on WebKit.".into(),
            ),
            TileEngine::Stopped => Some(
                "Chromium failed when attn last started, so browser tiles run on WebKit. Turn Chromium off and on, then restart attn, to try again.".into(),
            ),
            TileEngine::Failed(why) => Some(format!(
                "Chromium did not start: {why}. Browser tiles run on WebKit."
            )),
        }
    }
}

struct Hosts {
    webkit: Box<dyn BrowserHost>,
    profiles: Option<PathBuf>,
    chrome: Option<Chrome>,
    chromium: Option<Chromium>,
    chosen: Option<Chromium>,
    tiles: Option<Box<dyn BrowserHost>>,
    open: HashMap<PageId, bool>,
    stopped: Option<PathBuf>,
}

impl Hosts {
    fn choose(&mut self, chromium_on: bool, profiles: &[String]) -> TileEngine {
        let Some(chromium) = self.chromium.take() else {
            return TileEngine::WebKit;
        };
        if !chromium_on {
            take_down(&chromium.guard);
        }
        if !chromium.framework.is_dir() {
            return TileEngine::NoEngine;
        }
        if !chromium_on {
            return TileEngine::WebKit;
        }
        if chromium.guard.exists() {
            self.stopped = Some(chromium.guard);
            return TileEngine::Stopped;
        }
        super::extensions::sweep(&chromium.profiles);
        super::extensions::gather(&chromium.profiles, profiles);
        for download in super::downloads::take_unfinished(&chromium.profiles) {
            hear(Heard::Download(download));
        }
        self.chosen = Some(chromium);
        TileEngine::Chromium
    }

    fn tiles_started(&mut self) -> bool {
        if self.tiles.is_some() {
            return true;
        }
        let Some(chromium) = self.chosen.take() else {
            return false;
        };
        if let Err(why) = (chromium.ready)() {
            hear(Heard::TileEngineFailed { why });
            return false;
        }
        if let Err(why) = stand(&chromium.guard) {
            let why = format!("cannot write {}: {why}", chromium.guard.display());
            hear(Heard::TileEngineFailed { why });
            return false;
        }
        match (chromium.start)() {
            Ok(tiles) => {
                self.tiles = Some(tiles);
                true
            }
            Err(why) => {
                take_down(&chromium.guard);
                hear(Heard::TileEngineFailed { why });
                false
            }
        }
    }

    fn chromium(&mut self) -> &mut dyn BrowserHost {
        self.tiles.as_mut().unwrap_or(&mut self.webkit).as_mut()
    }

    fn on_tiles(&self, page: &PageId) -> bool {
        self.open.get(page).copied().unwrap_or(false)
    }

    fn host(&mut self, page: &PageId) -> &mut dyn BrowserHost {
        let on_tiles = self.on_tiles(page);
        match &mut self.tiles {
            Some(tiles) if on_tiles => tiles.as_mut(),
            _ => self.webkit.as_mut(),
        }
    }
}

impl BrowserHost for Hosts {
    fn open(&mut self, page: &PageId, profile: &str, tabs: &[Tab], shown: usize) {
        let web = tabs
            .get(shown)
            .is_some_and(|tab| !crate::artifact::is_page(&tab.url));
        let to_tiles = matches!(page, PageId::Tile(_)) && web && self.tiles_started();
        if self.open.get(page) == Some(&!to_tiles) {
            self.host(page).close(page);
        }
        self.open.insert(page.clone(), to_tiles);
        self.host(page).open(page, profile, tabs, shown);
    }
    fn open_tab(&mut self, page: &PageId, tab: Tab) {
        self.host(page).open_tab(page, tab);
    }
    fn open_tab_from(&mut self, page: &PageId, tab: Tab, opener_url: Option<&str>) {
        self.host(page).open_tab_from(page, tab, opener_url);
    }
    fn insert_tab(&mut self, page: &PageId, index: usize, tab: Tab) {
        self.host(page).insert_tab(page, index, tab);
    }
    fn tabs(&self, page: &PageId) -> Option<OpenTabs> {
        match &self.tiles {
            Some(tiles) if self.on_tiles(page) => tiles.tabs(page),
            _ => self.webkit.tabs(page),
        }
    }
    fn pin_tab(&mut self, page: &PageId, index: usize, pinned: bool) {
        self.host(page).pin_tab(page, index, pinned);
    }
    fn name_tab(&mut self, page: &PageId, index: usize, name: &str) {
        self.host(page).name_tab(page, index, name);
    }
    fn select_tab(&mut self, page: &PageId, index: usize) {
        self.host(page).select_tab(page, index);
    }
    fn close_tab(&mut self, page: &PageId, index: usize) {
        self.host(page).close_tab(page, index);
    }
    fn navigate(&mut self, page: &PageId, url: &str) {
        self.host(page).navigate(page, url);
    }
    fn reload(&mut self, page: &PageId) {
        self.host(page).reload(page);
    }
    fn navigate_behind(&mut self, page: &PageId, index: usize, url: &str) {
        self.host(page).navigate_behind(page, index, url);
    }
    fn reload_behind(&mut self, page: &PageId) {
        self.host(page).reload_behind(page);
    }
    fn back(&mut self, page: &PageId) {
        self.host(page).back(page);
    }
    fn forward(&mut self, page: &PageId) {
        self.host(page).forward(page);
    }
    fn address_at(&self, page: &PageId, step: Step) -> Option<String> {
        match &self.tiles {
            Some(tiles) if self.on_tiles(page) => tiles.address_at(page, step),
            _ => self.webkit.address_at(page, step),
        }
    }
    fn zoom(&mut self, page: &PageId, toward: crate::keymap::Zoom) {
        self.host(page).zoom(page, toward);
    }
    fn find(&mut self, page: &PageId, tab: &str, query: &str, seek: Seek) {
        self.host(page).find(page, tab, query, seek);
    }
    fn stop_finding(&mut self, page: &PageId, tab: &str) {
        self.host(page).stop_finding(page, tab);
    }
    fn close(&mut self, page: &PageId) {
        self.host(page).close(page);
        self.open.remove(page);
    }
    fn keep_tiles(&mut self, profile: &str, tiles: &[TileKey]) {
        if let Some(chromium) = &mut self.tiles {
            chromium.keep_tiles(profile, tiles);
        } else if let Some(root) = &self.profiles
            && let Some(folder) = super::extensions::profile_folder(root, profile)
        {
            super::kept::keep_only(&folder, tiles);
        }
    }
    fn place(&mut self, page: &PageId, at: Option<Placement>) -> bool {
        self.host(page).place(page, at)
    }
    fn bring_home(&mut self, page: &PageId) {
        self.host(page).bring_home(page);
    }
    fn focus(&mut self, page: &PageId, focused: bool) {
        self.host(page).focus(page, focused);
    }
    fn control(&mut self, page: &PageId, request: Control) {
        self.host(page).control(page, request);
    }
    fn pick(&mut self, page: &PageId, layer: PickLayer) {
        self.host(page).pick(page, layer);
    }
    fn proposed(&mut self, page: &PageId, reply: u64, outcome: Result<(), String>) {
        self.host(page).proposed(page, reply, outcome);
    }
    fn toggle_devtools(&mut self, page: &PageId) {
        self.host(page).toggle_devtools(page);
    }
    fn open_window(&mut self, page: &PageId) {
        self.host(page).open_window(page);
    }
    fn restart(&mut self, profile: &str) {
        if let Some(tiles) = &mut self.tiles {
            tiles.restart(profile);
        }
    }
    fn check_answers(&mut self, page: &PageId, on: Awaits) {
        self.host(page).check_answers(page, on);
    }
    fn extensions_changed(&mut self, profile: &str) {
        if self.tiles_started()
            && let Some(tiles) = &mut self.tiles
        {
            tiles.extensions_changed(profile);
        }
    }
    fn add_cookies(&mut self, profile: &str, sites: Vec<SiteCookies>) -> bool {
        self.tiles_started()
            && (self.tiles.as_mut()).is_some_and(|tiles| tiles.add_cookies(profile, sites))
    }
    fn answer_permission(&mut self, id: u64, allowed: bool) {
        self.chromium().answer_permission(id, allowed);
    }
    fn open_settings_page(&mut self, url: &str) {
        self.chromium().open_settings_page(url);
    }
    fn cancel_download(&mut self, profile: &str, id: u32) {
        self.chromium().cancel_download(profile, id);
    }
    fn confirm_download(&mut self, profile: &str, id: u32, save: bool) {
        self.chromium().confirm_download(profile, id, save);
    }
    fn note_person_navigation(&mut self, page: &PageId, url: &str) {
        self.chromium().note_person_navigation(page, url);
    }
    fn open_file(&mut self, path: &Path) -> bool {
        self.chromium().open_file(path)
    }
    fn show_file(&mut self, path: &Path) -> bool {
        self.chromium().show_file(path)
    }
    fn quit(&mut self) {
        self.webkit.quit();
        if let Some(tiles) = &mut self.tiles {
            tiles.quit();
        }
    }
}

thread_local! {
    static HOST: RefCell<Option<Hosts>> = const { RefCell::new(None) };
    static HEARD: RefCell<Vec<Heard>> = const { RefCell::new(Vec::new()) };
    static ACTING: RefCell<HashMap<PageId, Acting>> = RefCell::new(HashMap::new());
    static CLAIMED: RefCell<Claimed> = const {
        RefCell::new(Claimed {
            by_pages: Vec::new(),
            devtools: None,
            commenting: None,
            find: None,
            find_steps: Vec::new(),
        })
    };
    /// The tabs whose find field is open.
    static FINDING: RefCell<HashSet<(PageId, String)>> = RefCell::new(HashSet::new());
}

/// The keys a focused page hands to attn. Only Chromium's pages hand over DevTools' key: WebKit's
/// have no DevTools and keep it. An artifact's page hands over the key that sends comments while
/// comment mode is on. A tile's page is offered `find` first, and hands it over when it leaves it;
/// it hands over `find_steps` while its find field is open.
#[derive(Default)]
pub(super) struct Claimed {
    pub(super) by_pages: Vec<Chord>,
    pub(super) devtools: Option<Chord>,
    pub(super) commenting: Option<Chord>,
    pub(super) find: Option<Chord>,
    pub(super) find_steps: Vec<Chord>,
}

pub fn use_host(host: Box<dyn BrowserHost>) {
    use_hosts(host, None);
}

/// Pages run on `webkit`, and browser tiles' pages on `chromium` once [`choose_tile_engine`]
/// chooses it.
pub fn use_hosts(webkit: Box<dyn BrowserHost>, chromium: Option<Chromium>) {
    HOST.with_borrow_mut(|slot| {
        *slot = Some(Hosts {
            webkit,
            profiles: chromium.as_ref().map(|chromium| chromium.profiles.clone()),
            chrome: chromium
                .as_ref()
                .and_then(|chromium| chromium.chrome.clone()),
            chromium,
            chosen: None,
            tiles: None,
            open: HashMap::new(),
            stopped: None,
        });
    });
}

/// Lets Chromium start again at the next launch after it stopped attn.
pub(super) fn forgive_chromium() {
    HOST.with_borrow_mut(|slot| {
        if let Some(guard) = slot.as_mut().and_then(|hosts| hosts.stopped.take()) {
            take_down(&guard);
        }
    });
}

fn stand(guard: &std::path::Path) -> std::io::Result<()> {
    if let Some(folder) = guard.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(guard, b"")
}

fn take_down(guard: &std::path::Path) {
    if let Err(why) = std::fs::remove_file(guard)
        && why.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!("attn-app: cannot remove {}: {why}", guard.display());
    }
}

/// Picks the engine of browser tiles' pages for the rest of the app's run: Chromium when the
/// person turned it on and the app's bundle carries its engine. `profiles` are attn's, by id.
pub(super) fn choose_tile_engine(chromium_on: bool, profiles: &[String]) -> Option<TileEngine> {
    HOST.with_borrow_mut(|slot| {
        slot.as_mut()
            .map(|hosts| hosts.choose(chromium_on, profiles))
    })
}

/// Whether Chromium runs, for browser tiles' pages or a profile's extensions.
pub(super) fn chromium_runs() -> bool {
    HOST.with_borrow(|slot| slot.as_ref().is_some_and(|hosts| hosts.tiles.is_some()))
}

/// Whether `page` runs on Chromium.
pub(super) fn on_chromium(page: &PageId) -> bool {
    HOST.with_borrow(|slot| {
        slot.as_ref()
            .is_some_and(|hosts| hosts.tiles.is_some() && hosts.on_tiles(page))
    })
}

/// The Chromium folder of the attn profile `profile`, when this app's browser tiles can run on
/// Chromium.
pub fn chromium_profile(profile: &str) -> Option<PathBuf> {
    let root = HOST.with_borrow(|slot| slot.as_ref()?.profiles.clone())?;
    super::extensions::profile_folder(&root, profile)
}

/// The Google Chrome this app may import logins from.
pub(super) fn chrome() -> Option<Chrome> {
    HOST.with_borrow(|slot| slot.as_ref()?.chrome.clone())
}

/// The folder of the list of extensions `profile` runs, its own or the shared one.
pub fn extension_list(profile: &str) -> Option<PathBuf> {
    chromium_profile(profile).map(|folder| super::extensions::list_of(&folder))
}

/// Starts Chromium, when browser tiles run on it, and writes `profile`'s extensions into its
/// Chromium profile.
pub fn extensions_changed(profile: &str) {
    with_host(|host| host.extensions_changed(profile));
}

/// Downloads extension `id` from the Chrome Web Store into the list `profile` runs, away from
/// the main thread, and tells the app how it went.
pub fn add_extension(profile: &str, id: ExtensionId) -> Result<(), String> {
    fetch_extension(profile, id, super::extensions::add, |profile, result| {
        Heard::ExtensionAdded { profile, result }
    })
}

/// As [`add_extension`], but leaves the extension for [`keep_extension`] to add.
pub fn prepare_extension(profile: &str, id: ExtensionId) -> Result<(), String> {
    fetch_extension(
        profile,
        id,
        super::extensions::prepare,
        |profile, result| Heard::ExtensionPrepared { profile, result },
    )
}

fn fetch_extension(
    profile: &str,
    id: ExtensionId,
    fetch: fn(&Path, &ExtensionId, &str) -> Result<Added, String>,
    told: fn(String, Result<Added, String>) -> Heard,
) -> Result<(), String> {
    let list = extension_list(profile).ok_or(NO_CHROMIUM)?;
    let version = super::engine::chromium_version().ok_or(NO_CHROMIUM)?;
    let profile = profile.to_owned();
    std::thread::spawn(move || {
        let result = fetch(&list, &id, version);
        tell_from_any_thread(told(profile, result));
    });
    Ok(())
}

pub fn keep_extension(profile: &str, id: &ExtensionId) -> Result<Added, String> {
    super::extensions::keep(&extension_list(profile).ok_or(NO_CHROMIUM)?, id)
}

pub fn discard_extension(profile: &str, id: &ExtensionId) {
    if let Some(list) = extension_list(profile) {
        super::extensions::discard(&list, id);
    }
}

/// Takes extension `id` out of the list `profile` runs from Chromium's next start.
pub fn remove_extension(profile: &str, id: &ExtensionId) -> Result<(), String> {
    super::extensions::remove(&extension_list(profile).ok_or(NO_CHROMIUM)?, id)
}

/// Switches `profile` between a list of extensions of its own and the shared one, from Chromium's
/// next start.
pub fn choose_extension_list(profile: &str, own: bool) -> Result<(), String> {
    super::extensions::choose_list(&chromium_profile(profile).ok_or(NO_CHROMIUM)?, own)
}

const NO_CHROMIUM: &str = "This build of attn has no Chromium engine";

#[cfg(target_os = "macos")]
fn tell_from_any_thread(heard: Heard) {
    dispatch2::DispatchQueue::main().exec_async(move || super::mac::tell(heard));
}

#[cfg(not(target_os = "macos"))]
fn tell_from_any_thread(heard: Heard) {
    drop(heard);
}

pub fn hosts_pages() -> bool {
    HOST.with_borrow(Option::is_some)
}

/// A page's newest tabs replace the ones not taken yet, so tabs it no longer holds are never
/// stored, and so does what a download last said.
pub fn hear(heard: Heard) {
    HEARD.with_borrow_mut(|all| {
        if let Heard::Tabs { page: told, .. } = &heard {
            all.retain(|old| !matches!(old, Heard::Tabs { page, .. } if page == told));
        }
        if let Heard::Download(told) = &heard {
            all.retain(|old| !matches!(old, Heard::Download(old) if old.same(told)));
        }
        all.push(heard);
    });
}

pub fn quit() {
    super::visits::flush();
    with_host(|host| host.quit());
}

pub(super) fn with_host(f: impl FnOnce(&mut dyn BrowserHost)) {
    HOST.with_borrow_mut(|slot| {
        if let Some(host) = slot.as_mut() {
            f(host);
        }
    });
}

pub(super) fn open_tabs(page: &PageId) -> Option<OpenTabs> {
    HOST.with_borrow(|slot| slot.as_ref()?.tabs(page))
}

pub(super) fn place(page: &PageId, at: Option<Placement>) -> bool {
    HOST.with_borrow_mut(|slot| slot.as_mut().is_some_and(|host| host.place(page, at)))
}

pub(super) fn take_heard() -> Vec<Heard> {
    HEARD.with_borrow_mut(std::mem::take)
}

pub fn page_alert(page: &PageId, alert: Alert) -> Option<Alert> {
    page_alert_in_tab(page, agents_tab(page), alert)
}

pub fn page_alert_in_tab(page: &PageId, tab: u64, alert: Alert) -> Option<Alert> {
    let (verb_runs, away) = ACTING.with_borrow(|acting| {
        let on_page = acting.get(page);
        let acting = on_page
            .and_then(|on_page| on_page.tabs.get(&tab))
            .is_some_and(|on_tab| !on_tab.running.is_empty());
        (acting, on_page.is_some_and(|on_page| on_page.away))
    });
    if !verb_runs && !away {
        return Some(alert);
    }
    let earlier = ACTING.with_borrow_mut(|acting| {
        let on_tab = acting
            .entry(page.clone())
            .or_default()
            .tabs
            .entry(tab)
            .or_default();
        on_tab.typed = None;
        on_tab.alert_from_away = !verb_runs;
        on_tab.alert.replace(alert)
    });
    if let Some(earlier) = earlier {
        (earlier.close)(None);
    }
    hear(Heard::Alerted {
        page: page.clone(),
        tab,
    });
    None
}

/// While an agent's page is on a desktop the person does not see, its dialogs wait for the agent
/// instead of showing over what the person does. Those that no verb raised are dismissed when the
/// page comes back.
pub(super) fn set_away(page: &PageId, away: bool) {
    let left: Vec<Alert> = ACTING.with_borrow_mut(|acting| {
        let on_page = acting.entry(page.clone()).or_default();
        on_page.away = away;
        if away {
            return Vec::new();
        }
        (on_page.tabs.values_mut())
            .filter_map(|on_tab| {
                std::mem::take(&mut on_tab.alert_from_away)
                    .then(|| on_tab.alert.take())
                    .flatten()
            })
            .collect()
    });
    for alert in left {
        (alert.close)(None);
    }
}

pub fn set_shown_tab(page: &PageId, tab: u64) {
    ACTING.with_borrow_mut(|acting| {
        acting.entry(page.clone()).or_default().shown = tab;
    });
}

/// A tab as [`follow_shown_tab`] and [`links_tab`] weigh it: its acting id, and whether it is empty or pinned.
#[derive(Clone, Copy)]
pub struct Followed {
    pub id: u64,
    pub empty: bool,
    pub pinned: bool,
}

fn nearest_tab(
    tabs: &[Followed],
    shown: usize,
    before: Option<u64>,
    fits: impl Fn(&Followed) -> bool,
) -> Option<usize> {
    let before = before.and_then(|id| tabs.iter().position(|tab| tab.id == id));
    ([Some(shown), before].into_iter().flatten())
        .chain((0..shown).rev())
        .chain(shown..tabs.len())
        .find(|at| tabs.get(*at).is_some_and(&fits))
}

/// Points agents' verbs at the shown tab, pinned or not, or while that one is empty at the web tab
/// they acted on before it, and returns its index.
pub fn follow_shown_tab(page: &PageId, tabs: &[Followed], shown: usize) -> usize {
    let agents = nearest_tab(tabs, shown, Some(agents_tab(page)), |tab| !tab.empty);
    let agents = agents.unwrap_or(shown);
    if let Some(tab) = tabs.get(agents) {
        set_shown_tab(page, tab.id);
    }
    if let Some(at) = links_tab(page, tabs, shown) {
        ACTING.with_borrow_mut(|acting| {
            acting.entry(page.clone()).or_default().links = Some(tabs[at].id);
        });
    }
    agents
}

/// The unpinned web tab that links and agents' opens load in: the shown one, or the one they last
/// had while that is pinned or empty.
pub fn links_tab(page: &PageId, tabs: &[Followed], shown: usize) -> Option<usize> {
    let before = ACTING.with_borrow(|acting| acting.get(page)?.links);
    nearest_tab(tabs, shown, before, |tab| !tab.empty && !tab.pinned)
}

/// The acting id of the tab agents' verbs run on.
pub(super) fn agents_tab(page: &PageId) -> u64 {
    ACTING.with_borrow(|acting| acting.get(page).map_or(0, |on_page| on_page.shown))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageEdit {
    SelectAll,
    Copy,
    Cut,
    Paste,
    Undo,
    Redo,
}

pub fn page_edit(ev: &KeyEvent) -> Option<PageEdit> {
    let Key::Command(c) = ev.key else {
        return None;
    };
    if ev.mods.alt || (attn_ui::platform() == KeyPlatform::Mac && ev.mods.ctrl) {
        return None;
    }
    match (c, ev.mods.shift) {
        ('a', false) => Some(PageEdit::SelectAll),
        ('c', false) => Some(PageEdit::Copy),
        ('x', false) => Some(PageEdit::Cut),
        ('v', false) => Some(PageEdit::Paste),
        ('z', false) => Some(PageEdit::Undo),
        ('z', true) => Some(PageEdit::Redo),
        _ => None,
    }
}

pub fn claims_key(ev: &KeyEvent) -> bool {
    page_edit(ev).is_none()
        && CLAIMED.with_borrow(|claimed| {
            claimed
                .by_pages
                .iter()
                .any(|chord| chord.matches_on(ev, attn_ui::platform()))
        })
}

pub fn chromium_claims_key(ev: &KeyEvent) -> bool {
    claims_key(ev)
        || page_edit(ev).is_none()
            && CLAIMED.with_borrow(|claimed| {
                claimed
                    .devtools
                    .is_some_and(|chord| chord.matches_on(ev, attn_ui::platform()))
            })
}

pub fn sends_comments(ev: &KeyEvent) -> bool {
    CLAIMED.with_borrow(|claimed| {
        (claimed.commenting).is_some_and(|chord| chord.matches_on(ev, attn_ui::platform()))
    })
}

/// Whether `ev` is the key that opens the find field once a page leaves it.
pub fn finds(ev: &KeyEvent) -> bool {
    CLAIMED.with_borrow(|claimed| {
        (claimed.find).is_some_and(|chord| chord.matches_on(ev, attn_ui::platform()))
    })
}

/// Whether `ev` steps through the matches in `page`, whose shown tab has its find field open.
pub fn steps_find(page: &PageId, ev: &KeyEvent) -> bool {
    let steps = CLAIMED.with_borrow(|claimed| {
        (claimed.find_steps.iter()).any(|chord| chord.matches_on(ev, attn_ui::platform()))
    });
    steps
        && HOST.with(|slot| {
            let Ok(slot) = slot.try_borrow() else {
                return false;
            };
            (slot.as_ref().and_then(|hosts| hosts.tabs(page))).is_some_and(|open| {
                let tab = open.shown_tab().id.clone();
                FINDING.with_borrow(|finding| finding.contains(&(page.clone(), tab)))
            })
        })
}

pub(super) fn set_finding(page: &PageId, tab: &str, open: bool) {
    let tab = (page.clone(), tab.to_owned());
    FINDING.with_borrow_mut(|finding| {
        if open {
            finding.insert(tab);
        } else {
            finding.remove(&tab);
        }
    });
}

pub(super) fn finding_tabs(page: &PageId) -> Vec<String> {
    FINDING.with_borrow(|finding| {
        (finding.iter())
            .filter(|(of, _)| of == page)
            .map(|(_, tab)| tab.clone())
            .collect()
    })
}

pub(super) fn claim_keys(claimed: Claimed) {
    CLAIMED.set(claimed);
}

pub(super) fn run(page: &PageId, request: Control) {
    ACTING.with_borrow_mut(|acting| {
        let on_page = acting.entry(page.clone()).or_default();
        let shown = on_page.shown;
        on_page
            .tabs
            .entry(shown)
            .or_default()
            .running
            .insert(request.request_id.clone());
    });
    with_host(|h| h.control(page, request));
}

/// Whether an agent's verb runs on the page.
pub(super) fn acting(page: &PageId) -> bool {
    ACTING.with_borrow(|acting| {
        (acting.get(page)).is_some_and(|on_page| {
            on_page
                .tabs
                .values()
                .any(|on_tab| !on_tab.running.is_empty())
        })
    })
}

pub(super) fn settle(request_id: &str) -> bool {
    ACTING.with_borrow_mut(|acting| {
        acting.values_mut().any(|on_page| {
            on_page
                .tabs
                .values_mut()
                .any(|on_tab| on_tab.running.remove(request_id))
        })
    })
}

pub(super) fn interrupt(page: &PageId, tab: u64) -> Vec<String> {
    ACTING.with_borrow_mut(|acting| {
        acting
            .get_mut(page)
            .and_then(|on_page| on_page.tabs.get_mut(&tab))
            .map(|on_tab| on_tab.running.drain().collect())
            .unwrap_or_default()
    })
}

pub(super) fn alert_text(page: &PageId) -> Option<String> {
    ACTING.with_borrow(|acting| {
        let on_page = acting.get(page)?;
        Some(
            on_page
                .tabs
                .get(&on_page.shown)?
                .alert
                .as_ref()?
                .message
                .clone(),
        )
    })
}

pub(super) fn type_alert(page: &PageId, text: &str) -> bool {
    ACTING.with_borrow_mut(|acting| {
        let Some(on_page) = acting.get_mut(page) else {
            return false;
        };
        let shown = on_page.shown;
        let Some(on_tab) = on_page.tabs.get_mut(&shown) else {
            return false;
        };
        let prompt = on_tab
            .alert
            .as_ref()
            .is_some_and(|a| a.kind == AlertKind::Prompt);
        if prompt {
            on_tab.typed = Some(text.to_owned());
        }
        prompt
    })
}

pub(super) fn close_alert(page: &PageId, accept: bool) -> bool {
    let taken = ACTING.with_borrow_mut(|acting| {
        let on_page = acting.get_mut(page)?;
        let shown = on_page.shown;
        let on_tab = on_page.tabs.get_mut(&shown)?;
        let alert = on_tab.alert.take()?;
        let typed = on_tab.typed.take();
        Some((alert, typed))
    });
    let Some((alert, typed)) = taken else {
        return false;
    };
    let text = accept.then(|| typed.or(alert.default_text).unwrap_or_default());
    (alert.close)(text);
    true
}

pub fn forget_tab(page: &PageId, tab: u64) -> Vec<String> {
    let gone = ACTING.with_borrow_mut(|acting| {
        acting
            .get_mut(page)
            .and_then(|on_page| on_page.tabs.remove(&tab))
    });
    let Some(gone) = gone else {
        return Vec::new();
    };
    if let Some(alert) = gone.alert {
        (alert.close)(None);
    }
    gone.running.into_iter().collect()
}

pub(super) fn forget_agents_tab(page: &PageId) -> Vec<String> {
    forget_tab(page, agents_tab(page))
}

pub(super) fn forget(page: &PageId) -> Vec<String> {
    let gone = ACTING.with_borrow_mut(|acting| acting.remove(page));
    let Some(gone) = gone else {
        return Vec::new();
    };
    let mut abandoned = Vec::new();
    let mut alerts = Vec::new();
    for (_, on_tab) in gone.tabs {
        abandoned.extend(on_tab.running);
        if let Some(alert) = on_tab.alert {
            alerts.push(alert);
        }
    }
    for alert in alerts {
        (alert.close)(None);
    }
    abandoned
}
