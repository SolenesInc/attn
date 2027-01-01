use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use attn_app::browser::chrome::SiteCookies;
use attn_app::browser::{
    self, Alert, AlertKind, BrowserHost, Capture, Control, Devices, Download, DownloadState,
    Entered, Followed, Heard, History, LinkOpens, OpenTabs, PageId, PickLayer, Placement, Question,
    Seek, Step, Tab, Wish,
};
use attn_app::{Action, Binding, Keymap, Zoom};
use attn_client::TileKey;
use attn_protocol::{
    AskReference, AsksUpdatedMessage, BrowserControlRequestMessage, Desktop, DesktopPane,
    DesktopTileContentMessage, InitialStateMessage, Profile, ProfileArrangementChangedMessage,
    ProfileID, Session, TileDocumentReadResultMessage,
};
use attn_testkit::tree::{pane, row, tile};
use attn_testkit::{Daemon, Target, World, key_event, message};

use super::keys::shortcut_records;
use super::terminal::output_frame_to;
use rune::{Key, KeyEvent, Mods, PhysicalInput};
use serde_json::{Value, json};

pub(super) const DESKTOP: &str = "work/desktop_1";
pub(super) const TILE: &str = "tile-browser";
pub(super) const START: &str = "https://start.example/";

/// What the window asked of the web engine, in order.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Asked {
    /// Made the page with more than one tab, unloaded but for the one at the index.
    Restore(Vec<Tab>, usize),
    /// Made the page, or restored it, and loaded this address in the tab it shows.
    Open(String),
    OpenTab(String),
    InsertTab(usize, String),
    SelectTab(usize),
    CloseTab(usize),
    PinTab(usize, bool),
    Navigate(String),
    Reload,
    /// Loaded this address in, or reloaded, the tab agents act on behind the shown one.
    NavigateBehind(usize, String),
    ReloadBehind,
    Back,
    Forward,
    Zoom(Zoom),
    Close,
    Place(Option<Placement>),
    /// Moved the page, hidden, out of a tile window that closes.
    BringHome,
    Focus(bool),
    Control(Control),
    Pick(PickLayer),
    Proposed(u64, Result<(), String>),
    DevTools,
    /// Searched the tab with this id.
    Find(String, String, Seek),
    StopFinding(String),
}

/// Cookies the window gave the web engine, each batch with its attn profile.
type GivenCookies = Vec<(String, Vec<SiteCookies>)>;
type TabOpeners = Vec<(String, Option<String>)>;

/// What the window asked of the web engine, by page, in order.
#[derive(Clone, Default)]
pub(super) struct Engine {
    asked: Rc<RefCell<Vec<(PageId, Asked)>>>,
    refuse_tile_place: Rc<Cell<bool>>,
    extensions_changed: Rc<RefCell<Vec<String>>>,
    restarted: Rc<RefCell<Vec<String>>>,
    cookies: Rc<RefCell<GivenCookies>>,
    kept: Rc<RefCell<HashSet<TileKey>>>,
    files: Rc<RefCell<Vec<FileAsked>>>,
    person_navigations: Rc<RefCell<Vec<String>>>,
    tab_openers: Rc<RefCell<TabOpeners>>,
    answers: Rc<RefCell<Vec<(u64, bool)>>>,
    /// The addresses one step back and one step forward in the shown tab's history.
    beside: Rc<RefCell<[Option<String>; 2]>>,
}

/// What the window asked of the web engine about a download.
#[derive(Clone, Debug, PartialEq)]
enum FileAsked {
    Cancel(String, u32),
    Confirm(String, u32, bool),
    Open(PathBuf),
    Show(PathBuf),
}

impl Engine {
    /// The profiles whose browser the window restarted, in order.
    pub(super) fn restarted(&self) -> Vec<String> {
        self.restarted.borrow().clone()
    }

    /// The profiles whose extensions the window asked the engine to write, in order.
    pub(super) fn extensions_changed(&self) -> Vec<String> {
        self.extensions_changed.borrow().clone()
    }

    /// The cookies the window gave the engine since the last call, each with its attn profile.
    #[cfg_attr(
        not(target_os = "macos"),
        expect(dead_code, reason = "only macOS chrome_import tests read cookies")
    )]
    pub(super) fn take_cookies(&self) -> GivenCookies {
        self.cookies.take()
    }

    /// The answers to pages' questions the window gave the engine since the last call.
    pub(super) fn take_answers(&self) -> Vec<(u64, bool)> {
        self.answers.take()
    }

    /// Whether the engine holds what the tile's closed page left for the tile's next one.
    pub(super) fn keeps(&self, page: &PageId) -> bool {
        matches!(page, PageId::Tile(tile) if self.kept.borrow().contains(tile))
    }

    fn take_tab_openers(&self) -> TabOpeners {
        self.tab_openers.take()
    }

    /// What the window asked of the browser tile's page since the last call.
    pub(super) fn take(&self) -> Vec<Asked> {
        let mut all = self.asked.borrow_mut();
        let (tile, asks) = std::mem::take(&mut *all)
            .into_iter()
            .partition(|(page, _)| *page == page_id());
        *all = asks;
        tile.into_iter().map(|(_, asked)| asked).collect()
    }

    fn asked(&self) -> Vec<Asked> {
        self.of(&page_id())
    }

    pub(super) fn of(&self, page: &PageId) -> Vec<Asked> {
        (self.asked.borrow().iter())
            .filter(|(on, _)| on == page)
            .map(|(_, asked)| asked.clone())
            .collect()
    }

    /// The last place the window showed the browser tile's page, or `None` while it is hidden.
    pub(super) fn shown(&self) -> Option<Placement> {
        self.shown_of(&page_id())
    }

    pub(super) fn shown_of(&self, page: &PageId) -> Option<Placement> {
        self.of(page)
            .into_iter()
            .rev()
            .find_map(|asked| match asked {
                Asked::Place(at) => Some(at),
                Asked::BringHome => Some(None),
                _ => None,
            })?
    }

    fn controls(&self) -> Vec<Control> {
        (self.asked().into_iter())
            .filter_map(|asked| match asked {
                Asked::Control(control) => Some(control),
                _ => None,
            })
            .collect()
    }
}

thread_local! {
    /// The tabs each page holds, as the window's asks and the test's [`page_says`] leave them.
    static OPEN: RefCell<HashMap<PageId, OpenTabs>> = RefCell::new(HashMap::new());
    static NUMBERED: RefCell<HashMap<PageId, Vec<String>>> = RefCell::new(HashMap::new());
}

fn with_open(page: &PageId, change: impl FnOnce(&mut OpenTabs)) {
    OPEN.with_borrow_mut(|open| {
        if let Some(open) = open.get_mut(page) {
            change(open);
            follow(page, open);
        }
    });
}

fn number_of(page: &PageId, id: &str) -> u64 {
    NUMBERED.with_borrow(|numbered| {
        let at = numbered[page].iter().position(|known| known == id);
        at.expect("the tab is numbered") as u64
    })
}

/// Points agents' verbs as a real engine does, which numbers a page's tabs as they open.
fn follow(page: &PageId, open: &mut OpenTabs) {
    let followed: Vec<_> = NUMBERED.with_borrow_mut(|numbered| {
        let numbered = numbered.entry(page.clone()).or_default();
        if !open.tabs.iter().any(|tab| numbered.contains(&tab.id)) {
            numbered.clear();
        }
        (open.tabs.iter())
            .map(|tab| {
                let known = numbered.iter().position(|id| *id == tab.id);
                let number = known.unwrap_or_else(|| {
                    numbered.push(tab.id.clone());
                    numbered.len() - 1
                });
                Followed {
                    id: number as u64,
                    empty: tab.url.is_empty(),
                    pinned: tab.pinned,
                }
            })
            .collect()
    });
    open.agents = browser::follow_shown_tab(page, &followed, open.shown);
    open.links = browser::links_tab(page, &followed, open.shown);
}

/// The engine telling the window the tabs it holds now, as a real one does after each change.
fn engine_tells(world: &mut World) {
    engine_tells_of(world, page_id());
}

fn engine_tells_of(world: &mut World, page: PageId) {
    let open = OPEN.with_borrow(|open| open[&page].clone());
    let url = open.tabs[open.shown].url.clone();
    if !url.is_empty() {
        let page = page.clone();
        browser::hear(Heard::Located { page, url });
    }
    page_says(
        world,
        Heard::Tabs {
            page,
            tabs: open.tabs,
            shown: open.shown,
            agents: open.agents,
        },
    );
}

struct Scripted(Engine);

impl Scripted {
    fn note(&self, page: &PageId, asked: Asked) {
        self.0.asked.borrow_mut().push((page.clone(), asked));
    }
}

impl BrowserHost for Scripted {
    fn open(&mut self, page: &PageId, profile: &str, tabs: &[Tab], shown: usize) {
        assert!(matches!(page, PageId::Asks | PageId::Tile(_)));
        let of = match page {
            PageId::Tile(tile) => tile.desktop.split('/').next().unwrap(),
            PageId::Asks => "work",
        };
        assert_eq!(profile, of, "a page opens in the selected profile");
        if let PageId::Tile(tile) = page {
            self.0.kept.borrow_mut().remove(tile);
        }
        let open = OpenTabs {
            tabs: tabs.to_vec(),
            shown,
            agents: shown,
            links: None,
        };
        OPEN.with_borrow_mut(|all| all.insert(page.clone(), open));
        with_open(page, |_| ());
        if tabs.len() > 1 {
            self.note(page, Asked::Restore(tabs.to_vec(), shown));
        }
        self.note(page, Asked::Open(tabs[shown].url.clone()));
    }
    fn open_tab(&mut self, page: &PageId, tab: Tab) {
        assert!(!tab.id.is_empty(), "a new tab comes with its id");
        self.note(page, Asked::OpenTab(tab.url.clone()));
        with_open(page, |open| open.tabs.push(tab));
    }
    fn insert_tab(&mut self, page: &PageId, index: usize, tab: Tab) {
        self.note(page, Asked::InsertTab(index, tab.url.clone()));
        with_open(page, |open| {
            open.tabs.insert(index, tab);
            if index <= open.shown {
                open.shown += 1;
            }
        });
    }
    fn open_tab_from(&mut self, page: &PageId, tab: Tab, opener_url: Option<&str>) {
        self.0
            .tab_openers
            .borrow_mut()
            .push((tab.url.clone(), opener_url.map(str::to_owned)));
        self.open_tab(page, tab);
    }
    fn tabs(&self, page: &PageId) -> Option<OpenTabs> {
        OPEN.with_borrow(|open| open.get(page).cloned())
    }
    fn pin_tab(&mut self, page: &PageId, index: usize, pinned: bool) {
        self.note(page, Asked::PinTab(index, pinned));
        with_open(page, |open| {
            open.tabs[index].pinned = pinned;
            browser::move_behind_pinned(&mut open.tabs, &mut open.shown, index, |tab| tab.pinned);
        });
    }
    fn name_tab(&mut self, page: &PageId, index: usize, name: &str) {
        with_open(page, |open| open.tabs[index].name = name.to_owned());
    }
    fn select_tab(&mut self, page: &PageId, index: usize) {
        self.note(page, Asked::SelectTab(index));
        with_open(page, |open| open.shown = index);
    }
    fn close_tab(&mut self, page: &PageId, index: usize) {
        self.note(page, Asked::CloseTab(index));
        with_open(page, |open| {
            open.tabs.remove(index);
            if index < open.shown {
                open.shown -= 1;
            }
            open.shown = open.shown.min(open.tabs.len() - 1);
        });
    }
    fn navigate(&mut self, page: &PageId, url: &str) {
        self.note(page, Asked::Navigate(url.into()));
        with_open(page, |open| open.tabs[open.shown].url = url.into());
    }
    fn reload(&mut self, page: &PageId) {
        self.note(page, Asked::Reload);
    }
    fn navigate_behind(&mut self, page: &PageId, index: usize, url: &str) {
        self.note(page, Asked::NavigateBehind(index, url.into()));
        with_open(page, |open| {
            open.tabs[index].url = url.into();
            browser::set_shown_tab(page, number_of(page, &open.tabs[index].id));
        });
    }
    fn reload_behind(&mut self, page: &PageId) {
        self.note(page, Asked::ReloadBehind);
    }
    fn back(&mut self, page: &PageId) {
        self.note(page, Asked::Back);
    }
    fn forward(&mut self, page: &PageId) {
        self.note(page, Asked::Forward);
    }
    fn address_at(&self, _page: &PageId, step: Step) -> Option<String> {
        let [back, forward] = self.0.beside.borrow().clone();
        match step {
            Step::Back => back,
            Step::Forward => forward,
        }
    }
    fn zoom(&mut self, page: &PageId, toward: Zoom) {
        self.note(page, Asked::Zoom(toward));
    }
    fn close(&mut self, page: &PageId) {
        OPEN.with_borrow_mut(|open| open.remove(page));
        if let PageId::Tile(tile) = page {
            self.0.kept.borrow_mut().insert(tile.clone());
        }
        self.note(page, Asked::Close);
    }
    fn keep_tiles(&mut self, profile: &str, tiles: &[TileKey]) {
        let of_profile = format!("{profile}/");
        (self.0.kept.borrow_mut())
            .retain(|tile| !tile.desktop.starts_with(&of_profile) || tiles.contains(tile));
    }
    fn bring_home(&mut self, page: &PageId) {
        self.note(page, Asked::BringHome);
    }
    fn place(&mut self, page: &PageId, at: Option<Placement>) -> bool {
        if self.0.refuse_tile_place.get() && at.as_ref().is_some_and(|at| at.window.is_some()) {
            return false;
        }
        self.note(page, Asked::Place(at));
        true
    }
    fn focus(&mut self, page: &PageId, focused: bool) {
        self.note(page, Asked::Focus(focused));
    }
    fn control(&mut self, page: &PageId, request: Control) {
        self.note(page, Asked::Control(request));
    }
    fn pick(&mut self, page: &PageId, layer: PickLayer) {
        self.note(page, Asked::Pick(layer));
    }
    fn find(&mut self, page: &PageId, tab: &str, query: &str, seek: Seek) {
        self.note(page, Asked::Find(tab.into(), query.into(), seek));
    }
    fn stop_finding(&mut self, page: &PageId, tab: &str) {
        self.note(page, Asked::StopFinding(tab.into()));
    }
    fn toggle_devtools(&mut self, page: &PageId) {
        self.note(page, Asked::DevTools);
    }
    fn proposed(&mut self, page: &PageId, reply: u64, outcome: Result<(), String>) {
        self.note(page, Asked::Proposed(reply, outcome));
    }
    /// Its pages open again, placed nowhere and without the keyboard.
    fn restart(&mut self, profile: &str) {
        self.0.asked.borrow_mut().clear();
        self.0.restarted.borrow_mut().push(profile.to_owned());
    }
    fn extensions_changed(&mut self, profile: &str) {
        self.0
            .extensions_changed
            .borrow_mut()
            .push(profile.to_owned());
    }
    fn add_cookies(&mut self, profile: &str, sites: Vec<SiteCookies>) -> bool {
        self.0
            .cookies
            .borrow_mut()
            .push((profile.to_owned(), sites));
        true
    }
    fn answer_permission(&mut self, id: u64, allowed: bool) {
        self.0.answers.borrow_mut().push((id, allowed));
    }
    fn cancel_download(&mut self, profile: &str, id: u32) {
        (self.0.files.borrow_mut()).push(FileAsked::Cancel(profile.to_owned(), id));
    }
    fn confirm_download(&mut self, profile: &str, id: u32, save: bool) {
        (self.0.files.borrow_mut()).push(FileAsked::Confirm(profile.to_owned(), id, save));
    }
    fn note_person_navigation(&mut self, _page: &PageId, url: &str) {
        self.0.person_navigations.borrow_mut().push(url.to_owned());
    }
    fn open_file(&mut self, path: &Path) -> bool {
        (self.0.files.borrow_mut()).push(FileAsked::Open(path.to_owned()));
        true
    }
    fn show_file(&mut self, path: &Path) -> bool {
        self.0
            .files
            .borrow_mut()
            .push(FileAsked::Show(path.to_owned()));
        false
    }
}

pub(super) fn page_id() -> PageId {
    PageId::Tile(TileKey {
        desktop: DESKTOP.into(),
        tile: TILE.into(),
    })
}

pub(super) fn browser_at(url: &str) -> Value {
    let mut browser = tile(TILE, "browser");
    browser["tile_params"] = json!(url);
    browser
}

fn desktop(tree: Value, revision: i64) -> Desktop {
    desktop_on(tree, revision, "a")
}

pub(super) fn desktop_on(tree: Value, revision: i64, active: &str) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new("work"),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: active.into(),
        panes: vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "a".into(),
            runtime_id: attn_protocol::TerminalID::new("r-a"),
            session_id: attn_protocol::SessionID::new("s-a"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }],
        revision,
        ..Desktop::default()
    }
}

pub(super) fn with_browser(url: &str) -> Value {
    row(vec![pane("a"), browser_at(url)])
}

fn profile() -> Profile {
    Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        current_desktop_id: DESKTOP.into(),
        ..Profile::default()
    }
}

fn daemon(tree: Value) -> Daemon {
    daemon_with(tree, &[])
}

pub(super) fn daemon_with(tree: Value, settings: &[(&str, &str)]) -> Daemon {
    daemon_of(initial_state(tree, settings))
}

/// What the daemon's hello answers: the work profile with agent `s-a` and its desktop laid out
/// as `tree`, with `settings`.
pub(super) fn initial_state(tree: Value, settings: &[(&str, &str)]) -> InitialStateMessage {
    InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile()]),
        sessions: Some(vec![Session {
            id: attn_protocol::SessionID::new("s-a"),
            label: "agent".into(),
            directory: "/work/a".into(),
            profile_id: ProfileID::new("work"),
            ..Session::default()
        }]),
        desktops: Some(vec![desktop(tree, 1)]),
        settings: Some(
            [("analytics.enabled", "true")]
                .iter()
                .chain(settings)
                .map(|&(name, value)| (name.to_owned(), value.to_owned()))
                .collect(),
        ),
        ..InitialStateMessage::new()
    }
}

/// A daemon whose hello answers `initial_state` and that stores where browser tiles browse.
pub(super) fn daemon_of(initial_state: InitialStateMessage) -> Daemon {
    let daemon = Daemon::scripted().state(initial_state);
    daemon.on("desktop_update_tile", |r| {
        json!({"event": "desktop_update_tile_result", "request_id": r["request_id"], "success": true})
    });
    daemon
}

/// The app with a scripted web engine, on a desktop whose browser tile is at `url`.
pub(super) fn start(url: &str) -> (World, Engine) {
    start_on(daemon(with_browser(url)))
}

pub(super) fn start_on(daemon: Daemon) -> (World, Engine) {
    let engine = scripted();
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    (world, engine)
}

/// The window's web engine from here on: one that notes what the window asks of it.
pub(super) fn scripted() -> Engine {
    let engine = Engine::default();
    browser::use_host(scripted_host(&engine));
    engine
}

/// A web engine that notes in `engine` what the window asks of it.
pub(super) fn scripted_host(engine: &Engine) -> Box<dyn BrowserHost> {
    Box::new(Scripted(engine.clone()))
}

pub(super) fn lay_out(world: &mut World, tree: Value, revision: i64) {
    arrange(world, desktop(tree, revision));
}

pub(super) fn arrange(world: &mut World, desktop: Desktop) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![desktop],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

/// The page tells the window something, as WebKit's callbacks do between frames.
/// The id of the tab the browser tile shows.
pub(super) fn shown_tab() -> String {
    OPEN.with_borrow(|open| {
        let open = &open[&page_id()];
        open.tabs[open.shown].id.clone()
    })
}

pub(super) fn page_says(world: &mut World, heard: Heard) {
    match &heard {
        Heard::Tabs {
            page,
            tabs,
            shown,
            agents,
        } => OPEN.with_borrow_mut(|open| {
            let open = open.get_mut(page).expect("the page is open");
            (open.tabs, open.shown, open.agents) = (tabs.clone(), *shown, *agents);
        }),
        Heard::Located { page, url } => OPEN.with_borrow_mut(|open| {
            if let Some(open) = open.get_mut(page) {
                open.tabs[open.shown].url.clone_from(url);
            }
        }),
        _ => {}
    }
    browser::hear(heard);
    world.gesture(|app| app.update(|_, _| {}));
}

pub(super) fn ask(world: &mut World, id: &str, action: &str, params: Value) {
    world.daemon.emit(BrowserControlRequestMessage {
        request_id: id.into(),
        desktop_id: DESKTOP.into(),
        tile_id: TILE.into(),
        action: action.into(),
        params: Some(params.to_string()),
        ..BrowserControlRequestMessage::new()
    });
    world.settle();
}

/// The window's answer to the request `id`, as the daemon read it.
fn result(world: &World, id: &str) -> Option<Value> {
    world
        .daemon
        .sent_of("browser_control_result")
        .into_iter()
        .find(|r| r["request_id"] == id)
}

fn answered(id: &str, data: &str) -> Value {
    json!({"cmd": "browser_control_result", "request_id": id, "success": true, "data": data})
}

fn failed(id: &str, error: &str) -> Value {
    json!({"cmd": "browser_control_result", "request_id": id, "success": false, "error": error})
}

/// The addresses the app asked the daemon to store as the browser tile's, in order: its
/// `tile_params`, or the shown tab's of its `tile_tabs`.
fn stored(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("desktop_update_tile")
        .iter()
        .map(|r| {
            let shown = r["tile_tab_shown"].as_u64().unwrap_or(0) as usize;
            (r["tile_params"].as_str())
                .or_else(|| r["tile_tabs"][shown]["url"].as_str())
                .unwrap_or_default()
                .to_owned()
        })
        .collect()
}

pub(super) fn address(world: &World) -> String {
    let field = world
        .screen()
        .find(Target::key(format!("tile.{TILE}.address.{DESKTOP}")))
        .expect("the browser tile shows its address field");
    field.value.unwrap_or_default()
}

fn page_rect(world: &World) -> [f32; 4] {
    area_in(world.runtime())
}

fn area_in(window: &rune::Runtime<attn_app::State>) -> [f32; 4] {
    window
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(&format!("tile.{TILE}.page.{DESKTOP}")))
        .expect("the page area is laid out")
        .rect
}

pub(super) fn rest(world: &mut World) {
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());
}

/// The window draws nothing while a page an agent used is kept: only the page's end, hours away,
/// may wake it.
pub(super) fn idles(world: &mut World) {
    world.advance(Duration::from_secs(2));
    let commits = world.runtime().stats.commits;
    for _ in 0..5 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(world.runtime().stats.commits, commits);
    assert!(!world.runtime().animating);
}

/// The key `action` has by default on this platform.
pub(super) fn chord_of(action: Action) -> KeyEvent {
    match Keymap::from_setting(None, attn_testkit::platform()).binding(&action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{action:?} has no single chord: {other:?}"),
    }
}

/// How the app names the key `action` has by default on this platform.
pub(super) fn label_of(action: Action) -> String {
    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    let binding = keymap.binding(&action).expect("bound");
    keymap.label(binding)
}

pub(super) fn press(world: &mut World, action: Action) {
    let ev = chord_of(action);
    world.gesture(|app| app.key(ev));
}

pub(super) fn key(world: &mut World, key: Key, mods: Mods) {
    world.gesture(|app| app.key(KeyEvent { key, mods }));
}

#[test]
fn a_browser_tile_opens_its_page_at_the_stored_address_over_its_page_area_less_what_a_drawer_covers()
 {
    let (mut world, engine) = start(START);

    assert_eq!(engine.asked().first(), Some(&Asked::Open(START.into())));
    let rect = page_rect(&world);
    let shown = engine.shown().expect("the page shows");
    assert_eq!(shown.frame, rect);
    assert_eq!(shown.visible, rect);
    assert_eq!(address(&world), START);

    world.gesture(|app| app.click(Target::key("titlebar.automations")));
    let drawer = world.screen().bounds(Target::key("automations")).unwrap();
    let shown = engine
        .shown()
        .expect("the page still shows beside the drawer");
    assert_eq!(
        shown.frame, rect,
        "the page keeps its size under the drawer"
    );
    assert_eq!(
        shown.visible,
        [rect[0], rect[1], drawer[0] - rect[0], rect[3]],
        "only the part left of the drawer shows"
    );

    world.gesture(|app| app.click(Target::key("titlebar.automations")));
    assert_eq!(engine.shown().expect("the page shows").visible, rect);
    rest(&mut world);
}

#[test]
fn a_page_stays_where_it_moved_goes_in_place_where_the_daemon_points_its_tile_and_closes_with_the_tile()
 {
    let (mut world, engine) = start(START);
    engine.take();

    let (pushed, replaced) = ("https://start.example/b", "https://start.example/c");
    for url in [pushed, replaced] {
        page_says(
            &mut world,
            Heard::Located {
                page: page_id(),
                url: url.into(),
            },
        );
    }
    lay_out(&mut world, with_browser(pushed), 2);
    lay_out(&mut world, with_browser(replaced), 3);

    let asked = engine.take();
    assert!(
        !asked.iter().any(|a| matches!(a, Asked::Navigate(_))),
        "{asked:?}"
    );
    assert_eq!(stored(&world), vec![pushed, replaced]);
    assert_eq!(address(&world), replaced);

    let elsewhere = "https://elsewhere.example/";
    lay_out(&mut world, with_browser(elsewhere), 4);
    assert_eq!(engine.take(), vec![Asked::Navigate(elsewhere.into())]);
    assert_eq!(address(&world), elsewhere);

    lay_out(&mut world, pane("a"), 5);
    assert_eq!(engine.take(), vec![Asked::Close]);
    rest(&mut world);
}

#[test]
fn the_tile_stores_its_location_once_while_the_daemon_has_not_answered_and_again_after_a_refusal_or_a_dropped_link()
 {
    let daemon = daemon(with_browser(START));
    let refused = "https://second.example/";
    daemon.on("desktop_update_tile", move |r| {
        if r["tile_params"] == refused {
            json!({"event": "desktop_update_tile_result", "request_id": r["request_id"],
                   "success": false, "error": "persist failed"})
        } else {
            Value::Null
        }
    });
    let (mut world, _engine) = start_on(daemon);
    let url = "https://first.example/";

    for located in [refused, refused, url, url] {
        page_says(
            &mut world,
            Heard::Located {
                page: page_id(),
                url: located.into(),
            },
        );
    }
    assert_eq!(stored(&world), vec![refused, refused, url]);

    world.reconnect();
    world.open_desktop();
    page_says(
        &mut world,
        Heard::Located {
            page: page_id(),
            url: url.into(),
        },
    );
    assert_eq!(stored(&world), vec![refused, refused, url, url]);
    rest(&mut world);
}

#[test]
fn the_page_hides_under_the_command_palette_and_the_settings_dialog_and_shows_again_after() {
    let (mut world, engine) = start(START);
    assert!(engine.shown().is_some());

    press(&mut world, Action::UiCommandPalette);
    assert_eq!(engine.shown(), None, "the palette covers the page");
    key(&mut world, Key::Escape, Mods::default());
    assert!(
        engine.shown().is_some(),
        "the page comes back when the palette closes"
    );

    press(&mut world, Action::UiOpenSettings);
    assert_eq!(engine.shown(), None, "the settings dialog covers the page");
    key(&mut world, Key::Escape, Mods::default());
    assert!(
        engine.shown().is_some(),
        "the page comes back when settings close"
    );
    rest(&mut world);
}

#[test]
fn an_agents_action_runs_on_the_page_and_the_daemon_hears_its_answer_or_why_it_failed() {
    let (mut world, engine) = start(START);
    world.daemon.emit(BrowserControlRequestMessage {
        request_id: "click-1".into(),
        desktop_id: DESKTOP.into(),
        tile_id: TILE.into(),
        action: "click".into(),
        selector: Some("#go".into()),
        params: Some(json!({"button": "left"}).to_string()),
        ..BrowserControlRequestMessage::new()
    });
    world.settle();

    let control = engine.controls().pop().expect("the page runs the action");
    assert_eq!(control.action, "click");
    assert_eq!(
        control.params,
        json!({"button": "left", "selector": "#go"})
            .as_object()
            .unwrap()
            .clone()
    );
    assert_eq!(result(&world, "click-1"), None);

    page_says(
        &mut world,
        Heard::Answered {
            request_id: control.request_id,
            result: Ok("true".into()),
        },
    );
    assert_eq!(result(&world, "click-1"), Some(answered("click-1", "true")));

    ask(&mut world, "text-1", "get_text", json!({}));
    let control = engine.controls().pop().unwrap();
    page_says(
        &mut world,
        Heard::Answered {
            request_id: control.request_id,
            result: Err("no element matches #go".into()),
        },
    );
    assert_eq!(
        result(&world, "text-1"),
        Some(failed("text-1", "no element matches #go"))
    );

    ask(&mut world, "html-1", "get_html", json!({}));
    let control = engine.controls().pop().unwrap();
    let huge = format!("\"{}\"", "x".repeat(24 * 1024 * 1024));
    let size = huge.len();
    page_says(
        &mut world,
        Heard::Answered {
            request_id: control.request_id,
            result: Ok(huge),
        },
    );
    assert_eq!(
        result(&world, "html-1"),
        Some(failed(
            "html-1",
            &format!(
                "serialized browser control result is {size} bytes; the maximum supported result is 25165824 bytes"
            )
        ))
    );

    world.daemon.emit(BrowserControlRequestMessage {
        request_id: "far-1".into(),
        desktop_id: "work/desktop_9".into(),
        tile_id: TILE.into(),
        action: "get_text".into(),
        ..BrowserControlRequestMessage::new()
    });
    world.settle();
    assert_eq!(
        result(&world, "far-1"),
        Some(failed(
            "far-1",
            "the browser tile on desktop work/desktop_9 is not loaded: attn loads a tile only in the profile its window shows. Ask the user to open that desktop once, then retry."
        ))
    );
    rest(&mut world);
}

#[test]
fn navigate_and_reload_move_the_page_in_the_window_and_refuse_an_address_that_is_not_the_web() {
    let (mut world, engine) = start(START);
    engine.take();

    ask(
        &mut world,
        "nav-1",
        "navigate",
        json!({"url": "https://next.example/"}),
    );
    assert_eq!(
        result(&world, "nav-1"),
        Some(answered("nav-1", r#"{"success":true}"#))
    );
    assert!(
        engine
            .take()
            .contains(&Asked::Navigate("https://next.example/".into()))
    );
    assert_eq!(address(&world), "https://next.example/");

    ask(
        &mut world,
        "nav-2",
        "navigate",
        json!({"url": "https://next.example/"}),
    );
    assert_eq!(
        result(&world, "nav-2"),
        Some(answered("nav-2", r#"{"success":true}"#))
    );
    assert!(
        !engine
            .take()
            .iter()
            .any(|a| matches!(a, Asked::Navigate(_))),
        "the page is there already"
    );

    ask(
        &mut world,
        "nav-3",
        "navigate",
        json!({"url": "file:///etc/passwd"}),
    );
    assert_eq!(
        result(&world, "nav-3"),
        Some(failed(
            "nav-3",
            "only http and https browser URLs are supported"
        ))
    );

    ask(&mut world, "reload-1", "reload", json!({}));
    assert_eq!(
        result(&world, "reload-1"),
        Some(answered("reload-1", r#"{"success":true}"#))
    );
    assert!(engine.take().contains(&Asked::Reload));

    ask(&mut world, "handle-1", "get_window_handles", json!({}));
    assert_eq!(
        result(&world, "handle-1"),
        Some(answered(
            "handle-1",
            r#"["browser-work-desktop_1-tile-browser"]"#
        ))
    );
    rest(&mut world);
}

#[test]
fn wait_for_asks_the_page_until_its_element_is_ready_or_its_time_runs_out() {
    let (mut world, engine) = start(START);

    ask(
        &mut world,
        "wait-1",
        "wait_for",
        json!({"selector": "#done", "timeout": 1000}),
    );
    let first = engine.controls().pop().expect("the page is asked at once");
    assert_eq!(first.action, "wait_for");
    page_says(
        &mut world,
        Heard::Answered {
            request_id: first.request_id.clone(),
            result: Ok(r#"{"ready":false,"value":null}"#.into()),
        },
    );
    assert_eq!(engine.controls().len(), 1, "the next probe waits its turn");

    world.advance(Duration::from_millis(50));
    let second = engine.controls().pop().unwrap();
    assert_eq!(engine.controls().len(), 2);
    page_says(
        &mut world,
        Heard::Answered {
            request_id: second.request_id,
            result: Ok(r#"{"ready":true,"value":{"found":1}}"#.into()),
        },
    );
    assert_eq!(
        result(&world, "wait-1"),
        Some(answered("wait-1", r#"{"found":1}"#))
    );

    ask(
        &mut world,
        "wait-2",
        "wait_for",
        json!({"selector": "#never", "timeout": 200, "state": "visible"}),
    );
    for _ in 0..10 {
        if let Some(probe) = engine
            .controls()
            .pop()
            .filter(|c| c.request_id.starts_with("wait-2"))
        {
            page_says(
                &mut world,
                Heard::Answered {
                    request_id: probe.request_id,
                    result: Ok(r#"{"ready":false}"#.into()),
                },
            );
        }
        world.advance(Duration::from_millis(50));
    }
    assert_eq!(
        result(&world, "wait-2"),
        Some(failed(
            "wait-2",
            "wait_for timed out waiting for visible (timeoutMs=200, hostTimeoutMs=200)"
        ))
    );

    ask(
        &mut world,
        "wait-3",
        "wait_for",
        json!({"selector": "#here", "timeout": 0}),
    );
    let once = engine
        .controls()
        .pop()
        .expect("a wait with no time asks the page once");
    assert_eq!(once.request_id, "wait-3");
    page_says(
        &mut world,
        Heard::Answered {
            request_id: once.request_id,
            result: Ok(r#"{"ready":true,"value":true}"#.into()),
        },
    );
    assert_eq!(result(&world, "wait-3"), Some(answered("wait-3", "true")));
    rest(&mut world);
}

#[test]
fn a_wait_answers_at_its_own_time_when_the_page_never_answers_a_probe_and_ignores_the_late_answer()
{
    let (mut world, engine) = start(START);

    ask(
        &mut world,
        "wait-lost",
        "wait_for",
        json!({"using": "text", "value": "Other heading", "timeout": 300, "state": "visible"}),
    );
    let probe = engine.controls().pop().expect("the page is asked at once");
    world.advance(Duration::from_millis(299));
    assert_eq!(result(&world, "wait-lost"), None);
    world.advance(Duration::from_millis(1));
    assert_eq!(
        result(&world, "wait-lost"),
        Some(failed(
            "wait-lost",
            "wait_for timed out waiting for visible (timeoutMs=300, hostTimeoutMs=300)"
        ))
    );
    assert_eq!(
        engine.controls().len(),
        1,
        "no probe follows the unanswered one"
    );

    page_says(
        &mut world,
        Heard::Answered {
            request_id: probe.request_id,
            result: Ok(r#"{"ready":true,"value":true}"#.into()),
        },
    );
    let answers = world
        .daemon
        .sent_of("browser_control_result")
        .into_iter()
        .filter(|r| r["request_id"] == "wait-lost")
        .count();
    assert_eq!(answers, 1, "the daemon hears one answer for the wait");
    rest(&mut world);
}

#[test]
fn a_dialog_the_page_opens_during_an_agents_action_is_the_agents_to_read_type_into_and_close() {
    let (mut world, engine) = start(START);
    let closed: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
    let prompt = |closed: &Rc<RefCell<Vec<Option<String>>>>| {
        let closed = closed.clone();
        Alert {
            kind: AlertKind::Prompt,
            message: "Your name?".into(),
            default_text: Some("Ada".into()),
            close: Box::new(move |answer| closed.borrow_mut().push(answer)),
        }
    };

    assert!(
        browser::page_alert(&page_id(), prompt(&closed)).is_some(),
        "with no action running the person answers"
    );

    ask(&mut world, "click-1", "click", json!({"selector": "#ask"}));
    let click = engine.controls().pop().unwrap();
    assert!(
        browser::page_alert(&page_id(), prompt(&closed)).is_none(),
        "the agent answers it"
    );
    world.gesture(|app| app.update(|_, _| {}));
    assert_eq!(
        result(&world, "click-1"),
        Some(answered("click-1", "null")),
        "the dialog ends the action"
    );
    page_says(
        &mut world,
        Heard::Answered {
            request_id: click.request_id,
            result: Ok("true".into()),
        },
    );
    assert_eq!(
        world.daemon.sent_of("browser_control_result").len(),
        1,
        "the late answer is dropped"
    );

    ask(&mut world, "text-1", "get_alert_text", json!({}));
    assert_eq!(
        result(&world, "text-1"),
        Some(answered("text-1", r#""Your name?""#))
    );
    ask(
        &mut world,
        "type-1",
        "send_alert_text",
        json!({"text": "Grace"}),
    );
    assert_eq!(result(&world, "type-1"), Some(answered("type-1", "null")));
    ask(&mut world, "accept-1", "accept_alert", json!({}));
    assert_eq!(
        result(&world, "accept-1"),
        Some(answered("accept-1", "null"))
    );
    assert_eq!(*closed.borrow(), vec![Some("Grace".to_owned())]);

    ask(&mut world, "dismiss-1", "dismiss_alert", json!({}));
    assert_eq!(
        result(&world, "dismiss-1"),
        Some(failed("dismiss-1", "no such alert"))
    );
    rest(&mut world);
}

/// The profile's current desktop becomes `current`, beside the browser's desktop and two
/// empty ones.
fn current_becomes(current: &str) -> ProfileArrangementChangedMessage {
    let empty = |id: &str| Desktop {
        id: id.into(),
        profile_id: ProfileID::new("work"),
        order_key: id.into(),
        revision: 1,
        ..Desktop::default()
    };
    ProfileArrangementChangedMessage {
        profile: Profile {
            current_desktop_id: current.into(),
            ..profile()
        },
        desktops: vec![
            desktop(with_browser(START), 1),
            empty("work/desktop_2"),
            empty("work/desktop_3"),
        ],
        ..ProfileArrangementChangedMessage::new()
    }
}

pub(super) fn switch_to(world: &mut World, current: &str) {
    world.daemon.emit(current_becomes(current));
    world.settle();
}

#[test]
fn a_page_hides_with_its_tile_when_another_desktop_takes_the_window() {
    let (mut world, engine) = start(START);
    assert!(engine.shown().is_some());
    world.deliver_one_frame(current_becomes("work/desktop_2"));
    assert_eq!(engine.shown(), None);
}

#[test]
fn a_page_no_agent_used_stays_open_while_its_desktop_is_the_previous_one_and_closes_one_switch_later()
 {
    let (mut world, engine) = start(START);
    let opened = |engine: &Engine| {
        engine
            .asked()
            .iter()
            .filter(|a| **a == Asked::Open(START.into()))
            .count()
    };
    let closed = |engine: &Engine| {
        engine
            .asked()
            .iter()
            .filter(|a| **a == Asked::Close)
            .count()
    };
    assert_eq!((opened(&engine), closed(&engine)), (1, 0));

    switch_to(&mut world, "work/desktop_2");
    assert_eq!(closed(&engine), 0, "the previous desktop keeps its page");

    switch_to(&mut world, "work/desktop_3");
    assert_eq!(
        closed(&engine),
        1,
        "a desktop two switches back lets its page go"
    );

    switch_to(&mut world, DESKTOP);
    assert_eq!(
        opened(&engine),
        2,
        "the page opens again when its desktop is current"
    );
    rest(&mut world);
}

fn desktop_id(number: usize) -> String {
    format!("work/desktop_{number}")
}

pub(super) fn page_of(number: usize) -> PageId {
    PageId::Tile(TileKey {
        desktop: desktop_id(number),
        tile: TILE.into(),
    })
}

/// The work profile shows its desktop `current` of `count`, each with an agent's pane and a
/// browser tile.
pub(super) fn show_of_many(world: &mut World, current: usize, count: usize) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            current_desktop_id: desktop_id(current),
            ..profile()
        },
        desktops: (1..=count)
            .map(|number| Desktop {
                id: desktop_id(number),
                order_key: format!("{number:03}"),
                shortcut_slot: None,
                panes: Vec::new(),
                ..desktop(browser_at(START), 1)
            })
            .collect(),
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

/// The window shows another profile, whose one desktop is empty.
pub(super) fn profile_home() -> Profile {
    Profile {
        id: ProfileID::new("home"),
        name: "Home".into(),
        current_desktop_id: "home/desktop_1".into(),
        ..Profile::default()
    }
}

pub(super) fn show_profile_home(world: &mut World) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile_home(),
        desktops: vec![Desktop {
            id: "home/desktop_1".into(),
            profile_id: ProfileID::new("home"),
            order_key: "1".into(),
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

/// An agent reads the page of desktop `number`, and hears `text`.
fn agent_reads(world: &mut World, engine: &Engine, number: usize, text: &str) {
    let id = format!("read-{number}-{text}");
    agent_asks(world, number, &id, "get_url");
    let controlled =
        (engine.of(&page_of(number)).into_iter().rev()).find_map(|asked| match asked {
            Asked::Control(control) => Some(control.request_id),
            _ => None,
        });
    assert_eq!(
        controlled.as_ref(),
        Some(&id),
        "desktop {number}'s own page is asked"
    );
    page_says(
        world,
        Heard::Answered {
            request_id: id.clone(),
            result: Ok(text.into()),
        },
    );
    assert_eq!(result(world, &id), Some(answered(&id, text)));
}

fn agent_asks(world: &mut World, number: usize, id: &str, action: &str) {
    world.daemon.emit(BrowserControlRequestMessage {
        request_id: id.into(),
        desktop_id: desktop_id(number),
        tile_id: TILE.into(),
        action: action.into(),
        ..BrowserControlRequestMessage::new()
    });
    world.settle();
}

fn times(engine: &Engine, number: usize, asked: &Asked) -> usize {
    (engine.of(&page_of(number)).iter())
        .filter(|a| *a == asked)
        .count()
}

fn unloaded(why: &str) -> String {
    format!(
        "attn unloaded the browser tile's page to free memory: {why}. What was typed or open in it is lost, so start over from a snapshot."
    )
}

#[test]
fn agents_keep_driving_their_pages_on_two_desktops_while_the_person_visits_others_and_another_profile()
 {
    let (mut world, engine) = start(START);
    show_of_many(&mut world, 1, 5);
    agent_reads(&mut world, &engine, 1, "one");
    show_of_many(&mut world, 2, 5);
    agent_reads(&mut world, &engine, 2, "two");
    for current in [3, 4, 5] {
        show_of_many(&mut world, current, 5);
        agent_reads(&mut world, &engine, 1, &format!("one-from-{current}"));
        agent_reads(&mut world, &engine, 2, &format!("two-from-{current}"));
        assert_eq!(engine.shown_of(&page_of(1)), None, "nothing shows");
    }
    assert_eq!(
        times(&engine, 3, &Asked::Close),
        1,
        "a page no agent used is let go two switches later"
    );

    show_profile_home(&mut world);
    agent_reads(&mut world, &engine, 1, "one-from-home");
    agent_reads(&mut world, &engine, 2, "two-from-home");

    show_of_many(&mut world, 1, 5);
    assert!(engine.shown_of(&page_of(1)).is_some());
    for number in [1, 2] {
        assert_eq!(times(&engine, number, &Asked::Open(START.into())), 1);
        assert_eq!(times(&engine, number, &Asked::Close), 0);
        assert_eq!(times(&engine, number, &Asked::Reload), 0);
    }

    show_profile_home(&mut world);
    show_of_many(&mut world, 1, 1);
    assert_eq!(
        times(&engine, 2, &Asked::Close),
        1,
        "a tile closed while another profile showed lets its page go"
    );
    idles(&mut world);
}

#[test]
fn an_agent_opens_a_tile_the_person_has_not_visited_without_showing_its_desktop() {
    let (mut world, engine) = start(START);
    show_of_many(&mut world, 1, 3);
    assert_eq!(times(&engine, 3, &Asked::Open(START.into())), 0);
    agent_reads(&mut world, &engine, 3, "three");
    assert_eq!(times(&engine, 3, &Asked::Open(START.into())), 1);
    assert_eq!(engine.shown_of(&page_of(3)), None);
    assert!(
        engine.shown_of(&page_of(1)).is_some(),
        "desktop 1 still shows"
    );
    idles(&mut world);
}

#[test]
fn past_eight_kept_pages_the_one_unused_longest_unloads_and_its_agent_hears_why_once() {
    let (mut world, engine) = start(START);
    show_of_many(&mut world, 12, 12);
    show_of_many(&mut world, 11, 12);
    let let_go_before = times(&engine, 1, &Asked::Close);
    agent_asks(&mut world, 1, "wait-long", "get_text");
    for number in 2..=9 {
        world.advance(Duration::from_secs(1));
        agent_reads(&mut world, &engine, number, "read");
    }
    assert_eq!(
        times(&engine, 1, &Asked::Close),
        let_go_before,
        "a page a verb runs on goes last"
    );
    assert_eq!(times(&engine, 2, &Asked::Close), 1);
    assert_eq!(
        (3..=9)
            .map(|n| times(&engine, n, &Asked::Close))
            .sum::<usize>(),
        0
    );

    let why = unloaded(
        "attn keeps at most 8 pages that agents use on other desktops, and this one was unused longest",
    );
    agent_asks(&mut world, 2, "again", "get_url");
    assert_eq!(
        result(&world, "again"),
        Some(failed("again", &format!("{why} It is loading again.")))
    );
    assert_eq!(
        times(&engine, 2, &Asked::Open(START.into())),
        2,
        "the page loads again for the agent to start over"
    );
    agent_reads(&mut world, &engine, 2, "fresh");
    idles(&mut world);
}

#[test]
fn a_kept_page_no_agent_uses_for_eight_hours_unloads_and_its_agent_hears_why() {
    const HOUR: Duration = Duration::from_secs(3600);
    let (mut world, engine) = start(START);
    show_of_many(&mut world, 1, 4);
    agent_reads(&mut world, &engine, 1, "one");
    for current in [2, 3, 4] {
        show_of_many(&mut world, current, 4);
    }
    world.advance(HOUR * 7);
    assert_eq!(times(&engine, 1, &Asked::Close), 0);
    agent_reads(&mut world, &engine, 1, "again");
    world.advance(HOUR * 7);
    assert_eq!(
        times(&engine, 1, &Asked::Close),
        0,
        "a verb starts the time over"
    );
    world.advance(HOUR + Duration::from_secs(1));
    assert_eq!(times(&engine, 1, &Asked::Close), 1);

    show_of_many(&mut world, 1, 4);
    agent_asks(&mut world, 1, "late", "get_url");
    assert_eq!(
        result(&world, "late"),
        Some(failed(
            "late",
            &format!(
                "{} It is loading again.",
                unloaded("no agent had used it for 8 hours")
            )
        )),
        "the agent hears it even after the person's visit loaded the page again"
    );
    rest(&mut world);
}

#[test]
fn an_agent_hears_why_its_page_unloaded_while_another_profile_shows() {
    let (mut world, engine) = start(START);
    show_of_many(&mut world, 1, 1);
    agent_reads(&mut world, &engine, 1, "one");
    show_profile_home(&mut world);
    world.advance(Duration::from_secs(8 * 3600 + 1));
    assert_eq!(times(&engine, 1, &Asked::Close), 1);
    agent_asks(&mut world, 1, "late", "get_url");
    let why = unloaded("no agent had used it for 8 hours");
    assert_eq!(
        result(&world, "late"),
        Some(failed(
            "late",
            &format!(
                "the browser tile on desktop work/desktop_1 is not loaded: {why} attn loads a tile only in the profile its window shows. Ask the user to open that desktop once, then retry."
            )
        ))
    );
    show_of_many(&mut world, 1, 1);
    agent_reads(&mut world, &engine, 1, "back");
    rest(&mut world);
}

#[test]
fn a_popped_out_page_an_agent_uses_moves_to_the_main_window_when_another_profile_closes_its_window()
{
    let (mut world, engine, _) = start_popped_out(START);
    agent_reads(&mut world, &engine, 1, "popped");
    show_profile_home(&mut world);
    assert!(world.tile_windows().iter().all(|window| !window.shown));
    assert_eq!(engine.shown(), None);
    assert_eq!(times(&engine, 1, &Asked::BringHome), 1);
    agent_reads(&mut world, &engine, 1, "home");
    idles(&mut world);
}

#[test]
fn a_dialog_from_an_agents_page_the_person_does_not_see_waits_for_the_agent_and_goes_when_it_shows()
{
    let (mut world, engine) = start(START);
    show_of_many(&mut world, 1, 3);
    let answers: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
    let confirm = || {
        let answers = answers.clone();
        Alert {
            kind: AlertKind::Confirm,
            message: "Leave?".into(),
            default_text: None,
            close: Box::new(move |answer| answers.borrow_mut().push(answer)),
        }
    };
    agent_reads(&mut world, &engine, 1, "one");
    assert!(
        browser::page_alert(&page_of(1), confirm()).is_some(),
        "on the desktop the person sees, the person gets the dialog"
    );
    show_of_many(&mut world, 2, 3);
    assert!(browser::page_alert(&page_of(1), confirm()).is_none());
    agent_asks(&mut world, 1, "text", "get_alert_text");
    assert_eq!(result(&world, "text"), Some(answered("text", "\"Leave?\"")));
    agent_asks(&mut world, 1, "accept", "accept_alert");
    assert_eq!(*answers.borrow(), vec![Some(String::new())]);

    assert!(browser::page_alert(&page_of(1), confirm()).is_none());
    show_of_many(&mut world, 1, 3);
    assert_eq!(*answers.borrow(), vec![Some(String::new()), None]);
    world.cover(true);
    world.settle();
    assert!(
        browser::page_alert(&page_of(1), confirm()).is_none(),
        "nor does a dialog show while attn's window is covered"
    );
    world.cover(false);
    world.settle();
    rest(&mut world);
}

#[test]
fn each_desktops_browser_tile_shows_its_own_page_and_goes_where_its_own_address_says() {
    const OTHER: &str = "work/desktop_2";
    let other_page = PageId::Tile(TileKey {
        desktop: OTHER.into(),
        tile: TILE.into(),
    });
    let desktops = |current: &str| ProfileArrangementChangedMessage {
        profile: Profile {
            current_desktop_id: current.into(),
            ..profile()
        },
        desktops: vec![
            desktop(with_browser(START), 1),
            Desktop {
                id: OTHER.into(),
                name: "Desktop 2".into(),
                shortcut_slot: Some(2),
                order_key: "2".into(),
                tree_json: row(vec![pane("b"), browser_at("https://other.example/")]).to_string(),
                active_pane_id: "b".into(),
                panes: vec![DesktopPane {
                    desktop_id: OTHER.into(),
                    pane_id: "b".into(),
                    runtime_id: attn_protocol::TerminalID::new("r-b"),
                    session_id: attn_protocol::SessionID::new("s-a"),
                    kind: attn_protocol::LayoutPaneKind::Agent,
                    ..DesktopPane::default()
                }],
                ..desktop(row(vec![pane("b")]), 1)
            },
        ],
        ..ProfileArrangementChangedMessage::new()
    };
    let (mut world, engine) = start(START);
    world.daemon.emit(desktops(DESKTOP));
    world.settle();
    world.daemon.emit(desktops(OTHER));
    world.settle();

    assert!(
        engine.of(&page_id()).contains(&Asked::Open(START.into())),
        "the first desktop's page stays open as the previous desktop's"
    );
    assert_eq!(
        engine.shown(),
        None,
        "the first desktop's page hides while the second desktop shows"
    );
    assert!(
        engine.shown_of(&other_page).is_some(),
        "the second desktop's page shows in its own tile"
    );

    engine.take();
    press(&mut world, Action::BrowserOpenTile);
    assert_eq!(
        focused(&world),
        Some(format!("tile.{TILE}.address.{OTHER}"))
    );
    world.gesture(|app| app.type_text("third.example"));
    key(&mut world, Key::Enter, Mods::default());
    assert!(
        !engine
            .take()
            .iter()
            .any(|asked| matches!(asked, Asked::Navigate(_))),
        "the first desktop's page stays where it was"
    );
    assert!(
        engine
            .of(&other_page)
            .contains(&Asked::Navigate("https://third.example".into()))
    );

    world.daemon.emit(desktops(DESKTOP));
    world.settle();
    assert!(
        engine.shown().is_some(),
        "back on the first desktop, its page shows in its tile"
    );
    assert_eq!(
        engine.shown_of(&other_page),
        None,
        "the second desktop's page hides while the first desktop shows"
    );
    rest(&mut world);
}

#[test]
fn a_click_in_the_page_gives_it_the_keyboard_and_the_window_takes_back_only_the_keys_attn_binds() {
    let (mut world, engine) = start(START);
    engine.take();

    page_says(&mut world, Heard::Focused { page: page_id() });
    assert!(
        !engine.take().contains(&Asked::Focus(false)),
        "the page keeps the keyboard it took"
    );

    assert!(browser::claims_key(&chord_of(Action::SessionClose)));
    assert!(browser::claims_key(&chord_of(Action::UiCommandPalette)));
    for edit in ["mod+c", "mod+v", "mod+x", "mod+a", "mod+z", "mod+shift+z"] {
        let ev = key_event(&rune::Chord::parse(edit).unwrap());
        assert!(!browser::claims_key(&ev), "the page keeps {edit}");
    }
    assert!(!browser::claims_key(&KeyEvent {
        key: Key::Text("w".into()),
        mods: Mods::default()
    }));
    for action in [
        Action::TerminalFind,
        Action::TerminalLabelIds,
        Action::UiActionMenu,
        Action::TerminalSplitVertical,
    ] {
        press(&mut world, action);
    }
    assert_eq!(shortcut_records(&world), Vec::<String>::new());

    world.gesture(|app| app.click(Target::key("tile.a")));
    assert!(
        engine.take().contains(&Asked::Focus(false)),
        "a click elsewhere takes the keyboard back"
    );
    rest(&mut world);
}

#[test]
fn the_browser_keys_reload_zoom_and_walk_the_history_of_the_focused_page_instead_of_their_attn_actions()
 {
    let (mut world, engine) = start(START);
    page_says(&mut world, Heard::Focused { page: page_id() });
    engine.take();

    for (action, asked) in [
        (Action::SessionRefreshPrs, Asked::Reload),
        (Action::SessionHistoryBack, Asked::Back),
        (Action::SessionHistoryForward, Asked::Forward),
        (Action::UiIncreaseFontSize, Asked::Zoom(Zoom::In)),
        (Action::UiDecreaseFontSize, Asked::Zoom(Zoom::Out)),
        (Action::UiResetFontSize, Asked::Zoom(Zoom::ActualSize)),
    ] {
        press(&mut world, action.clone());
        assert_eq!(engine.take(), vec![asked], "{}", action.id());
    }
    assert!(world.daemon.sent_of("refresh_prs").is_empty());
    assert_eq!(shortcut_records(&world), Vec::<String>::new());

    world.gesture(|app| app.click(Target::key("tile.a")));
    engine.take();
    press(&mut world, Action::SessionHistoryBack);
    assert!(
        !engine.take().contains(&Asked::Back),
        "without a focused page the key is attn's again"
    );
    assert_eq!(shortcut_records(&world), vec!["session.historyBack"]);
    rest(&mut world);
}

#[test]
fn a_leader_sequence_from_a_focused_page_acts_on_the_page_for_a_browser_key_and_reaches_attn_for_any_other()
 {
    let rebound = r#"{"version":1,"overrides":{
        "session.historyBack":{"leader":{"key":"y","meta":true,"shift":true},"then":{"key":"b"}},
        "ui.increaseFontSize":{"leader":{"key":"y","meta":true,"shift":true},"then":{"key":"i"}},
        "ui.actionMenu":{"leader":{"key":"y","meta":true,"shift":true},"then":{"key":"j"}}}}"#;
    let (mut world, engine) = start_on(daemon_with(
        with_browser(START),
        &[("keybindings_config", rebound)],
    ));
    page_says(&mut world, Heard::Focused { page: page_id() });
    engine.take();

    let leader = key_event(&rune::Chord::parse("mod+shift+y").unwrap());
    assert!(browser::claims_key(&leader), "the window takes the leader");
    for (then, asked) in [("b", Asked::Back), ("i", Asked::Zoom(Zoom::In))] {
        world.gesture(|app| app.key(leader.clone()));
        world.gesture(|app| app.type_text(then));
        assert!(engine.take().contains(&asked), "{then} after the leader");
    }
    assert_eq!(shortcut_records(&world), Vec::<String>::new());
    assert!(world.daemon.sent_of("set_setting").is_empty());

    world.gesture(|app| app.key(leader));
    world.gesture(|app| app.type_text("j"));
    assert_eq!(shortcut_records(&world), vec!["ui.actionMenu"]);
    rest(&mut world);
}

fn step_key(name: &str) -> String {
    format!("tile.{TILE}.{name}")
}

/// Whether Back and Forward take a press in the window's screen.
fn steps_offered(screen: &attn_testkit::Screen) -> [bool; 2] {
    ["back", "forward"].map(|name| !screen.get(Target::key(step_key(name))).is("disabled"))
}

fn history(back: bool, forward: bool) -> Heard {
    Heard::History {
        page: page_id(),
        history: History { back, forward },
    }
}

#[test]
fn back_and_forward_take_a_press_only_while_the_shown_page_has_somewhere_to_go() {
    let (mut world, engine) = start(START);
    assert_eq!(steps_offered(&world.screen()), [false, false]);
    world.gesture(|app| app.click(Target::key(step_key("back"))));
    assert!(!engine.take().contains(&Asked::Back));
    let writes = world.daemon.sent_of("desktop_update_tile").len();

    page_says(&mut world, history(true, false));
    assert_eq!(steps_offered(&world.screen()), [true, false]);
    world.gesture(|app| app.click(Target::key(step_key("back"))));
    assert!(engine.take().contains(&Asked::Back));

    page_says(&mut world, history(false, true));
    assert_eq!(steps_offered(&world.screen()), [false, true]);
    world.gesture(|app| app.click(Target::key(step_key("forward"))));
    assert!(engine.take().contains(&Asked::Forward));
    assert_eq!(
        world.daemon.sent_of("desktop_update_tile").len(),
        writes,
        "a page's history is not the tile's to store"
    );

    rest(&mut world);
}

#[test]
fn back_with_command_opens_the_earlier_page_in_a_tab_behind_even_from_a_pinned_one() {
    let (mut world, engine) = start_pinned();
    *engine.beside.borrow_mut() = [Some(DOCS.into()), None];
    page_says(&mut world, history(true, false));
    engine.take();

    let command = Mods {
        shift: false,
        ..command_shift()
    };
    world.gesture(|app| app.hold(command));
    world.gesture(|app| app.click(Target::key(step_key("back"))));
    world.gesture(|app| app.hold(Mods::default()));
    let asked = engine.take();
    assert!(!asked.contains(&Asked::Back));
    assert_eq!(tab_asks(asked), [Asked::OpenTab(DOCS.into())]);
    assert_eq!(open_tabs(), holds(&[&format!("*{MAIL}"), DOCS], 0));
}

#[test]
fn a_popped_out_tile_offers_the_steps_its_page_has_and_takes_them_in_its_window() {
    let (mut world, engine, window) = start_popped_out(START);
    assert_eq!(steps_offered(&world.tile_screen(&window)), [false, false]);
    page_says(&mut world, history(true, false));
    assert_eq!(steps_offered(&world.tile_screen(&window)), [true, false]);
    engine.take();
    world.tile_gesture(&window, |app| app.click(Target::key(step_key("back"))));
    assert!(engine.take().contains(&Asked::Back));
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn close_from_a_focused_page_closes_the_browser_tile_it_targets() {
    let (mut world, _engine) = start(START);
    page_says(&mut world, Heard::Focused { page: page_id() });
    let shown = world.daemon.sent_of("desktop_show_leaf");
    assert_eq!(
        shown.last().map(|s| s["leaf_id"].clone()),
        Some(json!(TILE)),
        "the page's tile becomes the active one"
    );
    arrange(&mut world, desktop_on(with_browser(START), 2, TILE));

    press(&mut world, Action::SessionClose);
    let removed = world.daemon.sent_of("desktop_remove_leaf");
    assert_eq!(removed.len(), 1, "{removed:?}");
    assert_eq!(removed[0]["leaf_id"], TILE);
    rest(&mut world);
}

#[test]
fn a_click_in_the_address_field_makes_close_act_on_its_browser_tile() {
    let (mut world, _engine) = start(START);
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.address.{DESKTOP}"))));
    press(&mut world, Action::SessionClose);
    let removed = world.daemon.sent_of("desktop_remove_leaf");
    assert_eq!(removed.len(), 1, "{removed:?}");
    assert_eq!(removed[0]["leaf_id"], TILE);
    rest(&mut world);
}

const OTHER: &str = "https://other.example/";

pub(super) fn tabs(urls: &[&str], shown: usize) -> Heard {
    Heard::Tabs {
        page: page_id(),
        tabs: tabs_at(urls),
        shown,
        agents: shown,
    }
}

/// A tab at each of `urls`, with an id and a title of its own.
fn tabs_at(urls: &[&str]) -> Vec<Tab> {
    (urls.iter().enumerate())
        .map(|(i, url)| Tab {
            id: format!("tab-{i}"),
            title: format!("Title of {url}"),
            url: (*url).into(),
            name: String::new(),
            pinned: false,
        })
        .collect()
}

fn strip_key() -> String {
    format!("tile.{TILE}.tabs.{DESKTOP}")
}

#[test]
fn a_link_opens_in_a_new_tab_with_command_or_the_middle_button_and_in_the_default_browser_with_shift_command()
 {
    assert_eq!(browser::link_opens(false, false, false), LinkOpens::InPlace);
    assert_eq!(browser::link_opens(false, true, false), LinkOpens::InPlace);
    assert_eq!(browser::link_opens(true, false, false), LinkOpens::InNewTab);
    assert_eq!(browser::link_opens(false, false, true), LinkOpens::InNewTab);
    assert_eq!(
        browser::link_opens(true, true, false),
        LinkOpens::InDefaultBrowser
    );
    assert_eq!(
        browser::link_opens(true, true, true),
        LinkOpens::InDefaultBrowser
    );
}

#[test]
fn a_tab_the_page_opens_shows_in_a_strip_whose_tabs_and_keys_switch_it_and_close_closes_the_shown_tab_first()
 {
    let (mut world, engine) = start(START);
    engine.take();
    assert!(world.screen().find(Target::key(strip_key())).is_none());

    page_says(
        &mut world,
        Heard::OpenTab {
            page: page_id(),
            url: OTHER.into(),
            opener_url: Some(START.into()),
        },
    );
    assert_eq!(engine.take(), vec![Asked::OpenTab(OTHER.into())]);
    assert_eq!(
        engine.take_tab_openers(),
        vec![(OTHER.into(), Some(START.into()))]
    );
    page_says(&mut world, tabs(&[START, OTHER], 0));
    assert!(world.screen().find(Target::key(strip_key())).is_some());
    let behind = world
        .screen()
        .find(Target::key(format!("{}.1", strip_key())))
        .expect("the new tab shows in the strip");
    assert_eq!(
        behind.name.as_deref(),
        Some("Title of https://other.example/")
    );
    assert_eq!(address(&world), START, "the page stays where it is");

    world.gesture(|app| app.click(Target::key(format!("{}.1", strip_key()))));
    assert!(engine.take().contains(&Asked::SelectTab(1)));
    page_says(&mut world, tabs(&[START, OTHER], 1));
    page_says(
        &mut world,
        Heard::Located {
            page: page_id(),
            url: OTHER.into(),
        },
    );
    assert_eq!(address(&world), OTHER);
    assert_eq!(stored(&world).last().map(String::as_str), Some(OTHER));

    page_says(&mut world, Heard::Focused { page: page_id() });
    arrange(&mut world, desktop_on(with_browser(OTHER), 2, TILE));
    engine.take();
    assert!(browser::claims_key(&chord_of(Action::BrowserNextTab)));
    press(&mut world, Action::BrowserNextTab);
    assert_eq!(engine.take(), vec![Asked::SelectTab(0)], "next wraps");
    press(&mut world, Action::BrowserPreviousTab);
    assert_eq!(engine.take(), vec![Asked::SelectTab(0)]);

    press(&mut world, Action::SessionClose);
    assert!(engine.take().contains(&Asked::CloseTab(1)));
    assert!(world.daemon.sent_of("desktop_remove_leaf").is_empty());

    page_says(&mut world, tabs(&[START], 0));
    assert!(world.screen().find(Target::key(strip_key())).is_none());
    press(&mut world, Action::SessionClose);
    let removed = world.daemon.sent_of("desktop_remove_leaf");
    assert_eq!(removed.len(), 1, "{removed:?}");
    rest(&mut world);
}

fn popped_out(url: &str) -> Value {
    let mut popped = browser_at(url);
    popped["window"] = json!({"x": 10.0, "y": 20.0, "width": 500.0, "height": 400.0});
    row(vec![pane("a"), popped])
}

/// The app with a scripted web engine, its browser tile popped out at `url`, and the key of the
/// tile window that shows it.
pub(super) fn start_popped_out(url: &str) -> (World, Engine, String) {
    let (world, engine) = start_on(daemon(popped_out(url)));
    let windows = world.tile_windows();
    assert_eq!(windows.len(), 1, "{windows:?}");
    let key = windows[0].key.clone();
    (world, engine, key)
}

fn tile_address(world: &World, window: &str) -> String {
    world
        .tile_screen(window)
        .find(Target::key(format!("tile.{TILE}.address.{DESKTOP}")))
        .expect("the tile window shows the address field")
        .value
        .unwrap_or_default()
}

#[test]
fn a_popped_out_browser_tile_shows_its_page_in_its_window_where_agents_act_on_it() {
    let (mut world, engine, window) = start_popped_out(START);

    let asked = engine.asked();
    assert_eq!(asked.first(), Some(&Asked::Open(START.into())));
    let placed = asked
        .iter()
        .position(|a| matches!(a, Asked::Place(Some(at)) if at.window.is_some()));
    let focused = asked.iter().position(|a| *a == Asked::Focus(true));
    assert!(
        placed.is_some() && focused > placed,
        "the page takes the window's keyboard once it is in the window: {asked:?}"
    );
    let shown = engine.shown().expect("the page shows in the tile window");
    assert_eq!(shown.window.as_deref(), Some(window.as_str()));
    let [x, y, w, h] = shown.frame;
    assert!(
        x >= 0.0 && y > 0.0 && w > 0.0 && h > 0.0 && x + w <= 500.0 && y + h <= 400.0,
        "the page fills the tile window under its header: {shown:?}"
    );
    assert_eq!(shown.visible, shown.frame);
    assert_eq!(tile_address(&world, &window), START);
    assert!(
        world
            .tile_screen(&window)
            .find(Target::key(format!("tile.{TILE}.reload")))
            .is_some()
    );

    ask(&mut world, "shot", "screenshot", json!({}));
    assert_eq!(
        engine.controls(),
        vec![Control {
            request_id: "shot".into(),
            action: "screenshot".into(),
            params: serde_json::Map::new(),
        }]
    );
    page_says(
        &mut world,
        Heard::Answered {
            request_id: "shot".into(),
            result: Ok("\"cGFnZQ==\"".into()),
        },
    );
    assert_eq!(
        result(&world, "shot"),
        Some(answered("shot", "\"cGFnZQ==\""))
    );

    ask(
        &mut world,
        "go",
        "navigate",
        json!({"url": "https://agent.example/"}),
    );
    assert!(
        engine
            .asked()
            .contains(&Asked::Navigate("https://agent.example/".into()))
    );
    assert_eq!(
        result(&world, "go"),
        Some(answered("go", "{\"success\":true}"))
    );
    assert_eq!(tile_address(&world, &window), "https://agent.example/");

    page_says(
        &mut world,
        Heard::Located {
            page: page_id(),
            url: "https://link.example/".into(),
        },
    );
    assert_eq!(tile_address(&world, &window), "https://link.example/");
    assert_eq!(stored(&world), vec!["https://link.example/"]);
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn a_popped_out_browser_tile_shows_its_tabs_in_its_window_and_close_there_closes_the_shown_tab() {
    let (mut world, engine, window) = start_popped_out(START);
    page_says(&mut world, tabs(&[START, OTHER], 0));
    assert!(
        world
            .tile_screen(&window)
            .find(Target::key(strip_key()))
            .is_some()
    );
    engine.take();
    world.tile_gesture(&window, |app| {
        app.click(Target::key(format!("{}.1", strip_key())))
    });
    assert!(engine.take().contains(&Asked::SelectTab(1)));
    page_says(&mut world, tabs(&[START, OTHER], 1));
    world.tile_gesture(&window, |app| app.middle_click(strip_tab(0)));
    assert_eq!(tab_asks(engine.take()), [Asked::CloseTab(0)]);
    page_says(&mut world, tabs(&[START, OTHER], 1));
    world.tile_gesture(&window, |app| app.key(chord_of(Action::SessionClose)));
    assert!(engine.take().contains(&Asked::CloseTab(1)));
    assert!(world.tile_windows().len() == 1, "the tile stays out");
    rest(&mut world);
}

#[test]
fn the_page_follows_its_area_when_the_window_resizes() {
    let (mut world, engine) = start(START);
    let before = engine.shown().expect("the page shows").frame;

    world.resize((1800.0, 1000.0));
    let rect = page_rect(&world);
    assert_ne!(rect, before, "the page area resized with the window");
    assert_eq!(engine.shown().expect("the page shows").frame, rect);
    rest(&mut world);
}

#[test]
fn an_idle_window_with_a_page_open_commits_nothing() {
    let (mut world, _engine) = start(START);
    rest(&mut world);
    let commits = world.runtime().stats.commits;

    for _ in 0..5 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(
        world.runtime().stats.commits,
        commits,
        "where the page shows changed nothing, so the window runs no view"
    );
}

#[test]
fn an_idle_window_with_a_page_of_two_tabs_commits_nothing() {
    let (mut world, _engine) = start(START);
    page_says(&mut world, tabs(&[START, OTHER], 0));
    assert!(world.screen().find(Target::key(strip_key())).is_some());
    rest(&mut world);
    let commits = world.runtime().stats.commits;

    for _ in 0..5 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(world.runtime().stats.commits, commits);
}

const THIRD: &str = "https://third.example/";

/// A browser tile that stores a tab at each of `urls` and shows the one at `shown`.
fn browser_with_tabs(urls: &[&str], shown: usize) -> Value {
    let mut browser = browser_at(urls[shown]);
    browser["tabs"] = json!(
        tabs_at(urls)
            .iter()
            .map(|tab| json!({"id": tab.id, "url": tab.url, "title": tab.title}))
            .collect::<Vec<_>>()
    );
    browser["tab_shown"] = json!(shown);
    browser
}

/// The tabs the app last asked the daemon to store, as (url, title) pairs, and the shown
/// one's index.
fn told_tabs(world: &World) -> Option<(Vec<(String, String)>, u64)> {
    let sent = world.daemon.sent_of("desktop_update_tile");
    let last = sent.last()?;
    let tabs = last["tile_tabs"].as_array()?;
    let pairs = (tabs.iter())
        .map(|t| {
            let s = |k: &str| t[k].as_str().unwrap_or_default().to_owned();
            (s("url"), s("title"))
        })
        .collect();
    Some((pairs, last["tile_tab_shown"].as_u64().unwrap_or(0)))
}

fn tab_row_key(desktop: &str, id: &str) -> String {
    format!("sidebar.tile.{desktop}.{TILE}.tab.{id}")
}

fn titled(urls: &[&str], titles: &[&str], shown: usize) -> Heard {
    let mut tabs = tabs_at(urls);
    for (tab, title) in tabs.iter_mut().zip(titles) {
        tab.title = (*title).into();
    }
    Heard::Tabs {
        page: page_id(),
        tabs,
        shown,
        agents: shown,
    }
}

/// What the window asked the engine to load, open, show or close, leaving out where the
/// page shows.
fn tab_asks(asked: Vec<Asked>) -> Vec<Asked> {
    (asked.into_iter())
        .filter(|a| {
            matches!(
                a,
                Asked::Restore(..)
                    | Asked::Open(_)
                    | Asked::OpenTab(_)
                    | Asked::InsertTab(..)
                    | Asked::SelectTab(_)
                    | Asked::CloseTab(_)
                    | Asked::PinTab(..)
                    | Asked::Navigate(_)
                    | Asked::NavigateBehind(..)
                    | Asked::ReloadBehind
                    | Asked::Close
            )
        })
        .collect()
}

/// The ids of the sidebar's tab rows of the browser tile on `desktop`, top to bottom, and
/// which of them the tile shows.
fn tab_rows(world: &World, desktop: &str) -> (Vec<String>, Option<String>) {
    let prefix = format!("sidebar.tile.{desktop}.{TILE}.tab.");
    let mut rows: Vec<_> = (world.runtime().elements().into_iter())
        .filter(|e| !e.exiting)
        .filter_map(|e| {
            Some((
                e.rect[1],
                e.key.as_deref()?.strip_prefix(&prefix)?.to_owned(),
            ))
        })
        .filter(|(_, id)| !id.contains('.'))
        .collect();
    rows.sort_by(|a, b| a.0.total_cmp(&b.0));
    let ids: Vec<String> = rows.into_iter().map(|(_, id)| id).collect();
    let shown = ids.iter().find(|id| {
        let row = world.screen().find(Target::key(tab_row_key(desktop, id)));
        row.and_then(|row| row.value).as_deref() == Some("shown")
    });
    (ids.clone(), shown.cloned())
}

#[test]
fn a_tile_that_stores_three_tabs_opens_them_loading_only_the_shown_one_and_tells_the_daemon_each_change()
 {
    let three = [START, OTHER, THIRD];
    let stores = |tabs: &[&str], shown: usize, revision| {
        desktop(
            row(vec![pane("a"), browser_with_tabs(tabs, shown)]),
            revision,
        )
    };
    let (mut world, engine) = start_on(daemon(row(vec![pane("a"), browser_with_tabs(&three, 1)])));
    assert_eq!(
        tab_asks(engine.take()),
        vec![
            Asked::Restore(tabs_at(&three), 1),
            Asked::Open(OTHER.into())
        ],
        "the page opens with the three tabs and loads only the shown one"
    );
    page_says(&mut world, tabs(&three, 1));
    assert!(
        world.daemon.sent_of("desktop_update_tile").is_empty(),
        "the tabs the daemon stores are not told back"
    );
    assert!(world.screen().find(Target::key(strip_key())).is_some());
    assert_eq!(
        tab_rows(&world, DESKTOP),
        (
            vec!["tab-0".into(), "tab-1".into(), "tab-2".into()],
            Some("tab-1".into())
        ),
        "the sidebar has a row per tab under the tile, in order"
    );

    world.gesture(|app| app.click(Target::key(tab_row_key(DESKTOP, "tab-2"))));
    assert_eq!(
        tab_asks(engine.take()),
        vec![Asked::SelectTab(2)],
        "a press on a tab's row shows that tab, which loads it"
    );
    page_says(
        &mut world,
        Heard::Located {
            page: page_id(),
            url: THIRD.into(),
        },
    );
    page_says(&mut world, tabs(&three, 2));
    let sent = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(sent.len(), 1, "the address comes with the tabs: {sent:?}");
    assert!(sent[0].get("tile_params").is_none(), "{sent:?}");
    assert_eq!(sent[0]["tile_tab_shown"], 2);
    assert_eq!(sent[0]["tile_tabs"][2]["id"], "tab-2");
    page_says(
        &mut world,
        Heard::Located {
            page: page_id(),
            url: START.into(),
        },
    );
    page_says(&mut world, tabs(&three, 0));
    arrange(&mut world, stores(&three, 2, 2));
    arrange(&mut world, stores(&three, 0, 3));
    assert_eq!(
        tab_asks(engine.take()),
        vec![],
        "the daemon's echoes go nowhere, the one the page moved past too"
    );
    assert_eq!(tab_rows(&world, DESKTOP).1, Some("tab-0".into()));

    page_says(
        &mut world,
        Heard::OpenTab {
            page: page_id(),
            url: "https://fourth.example/".into(),
            opener_url: None,
        },
    );
    assert_eq!(
        tab_asks(engine.take()),
        vec![Asked::OpenTab("https://fourth.example/".into())]
    );
    let four = [START, OTHER, THIRD, "https://fourth.example/"];
    page_says(&mut world, tabs(&four, 0));
    let urls = |world: &World| {
        told_tabs(world).map(|(tabs, shown)| {
            (
                tabs.into_iter().map(|(url, _)| url).collect::<Vec<_>>(),
                shown,
            )
        })
    };
    assert_eq!(
        urls(&world),
        Some((four.map(String::from).to_vec(), 0)),
        "opening a tab tells it"
    );

    page_says(
        &mut world,
        tabs(&[START, THIRD, "https://fourth.example/"], 1),
    );
    assert_eq!(
        urls(&world),
        Some((
            vec![START.into(), THIRD.into(), "https://fourth.example/".into()],
            1
        )),
        "closing a tab tells it"
    );

    let count = |world: &World| world.daemon.sent_of("desktop_update_tile").len();
    let before = count(&world);
    let titles = |t: &str| [START, THIRD, "https://fourth.example/"].map(|u| format!("{t} {u}"));
    let renamed = |world: &mut World, t: &str| {
        let titles = titles(t);
        page_says(
            world,
            titled(
                &[START, THIRD, "https://fourth.example/"],
                &titles.each_ref().map(String::as_str),
                1,
            ),
        );
    };
    renamed(&mut world, "loading");
    assert_eq!(
        count(&world),
        before + 1,
        "a title the page takes as it loads tells at once"
    );
    renamed(&mut world, "loaded");
    assert_eq!(count(&world), before + 1, "the next waits a second");
    world.advance(Duration::from_secs(2));
    assert_eq!(count(&world), before + 2);
    world.advance(Duration::from_secs(40));
    renamed(&mut world, "first");
    assert_eq!(
        count(&world),
        before + 3,
        "a first title long past the load tells at once"
    );
    renamed(&mut world, "second");
    world.advance(Duration::from_secs(2));
    renamed(&mut world, "third");
    assert_eq!(count(&world), before + 3, "more titles soon after wait");
    world.advance(Duration::from_secs(29));
    assert_eq!(
        count(&world),
        before + 4,
        "the titles that waited tell once their time comes"
    );
    assert_eq!(
        told_tabs(&world).map(|(tabs, _)| tabs[0].1.clone()),
        Some(format!("third {START}")),
        "with the newest titles"
    );

    page_says(&mut world, tabs(&[THIRD], 0));
    assert_eq!(
        urls(&world),
        Some((vec![THIRD.into()], 0)),
        "closing down to one tab clears the stored list"
    );
    assert!(world.screen().find(Target::key(strip_key())).is_none());
    rest(&mut world);
}

#[test]
fn the_tile_stores_its_tabs_once_while_the_daemon_has_not_answered_again_after_a_dropped_link_and_a_refused_list_after_a_change()
 {
    let daemon = daemon(with_browser(START));
    daemon.on("desktop_update_tile", |r| {
        if r["tile_tabs"][1]["url"] == OTHER {
            json!({"event": "desktop_update_tile_result", "request_id": r["request_id"],
                   "success": false, "error": "persist failed"})
        } else {
            Value::Null
        }
    });
    let (mut world, _engine) = start_on(daemon);
    let sent = |world: &World| world.daemon.sent_of("desktop_update_tile").len();

    page_says(&mut world, tabs(&[START, OTHER], 0));
    page_says(&mut world, tabs(&[START, OTHER], 0));
    assert_eq!(sent(&world), 1, "tabs the daemon refused wait for a change");
    page_says(&mut world, tabs(&[START, THIRD], 0));
    page_says(&mut world, tabs(&[START, THIRD], 0));
    assert_eq!(
        sent(&world),
        2,
        "tabs the daemon has not answered are told once"
    );

    world.reconnect();
    world.open_desktop();
    page_says(&mut world, tabs(&[START, THIRD], 0));
    assert_eq!(sent(&world), 3, "and again after the link dropped");
    rest(&mut world);
}

/// The profile's current desktop becomes `current`, beside the browser's desktop, laid out as
/// `tree`, and two empty ones.
fn switch_with(world: &mut World, current: &str, tree: Value, revision: i64) {
    let empty = |id: &str| Desktop {
        id: id.into(),
        profile_id: ProfileID::new("work"),
        name: id.into(),
        order_key: id.into(),
        revision: 1,
        ..Desktop::default()
    };
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            current_desktop_id: current.into(),
            ..profile()
        },
        desktops: vec![
            desktop(tree, revision),
            empty("work/desktop_2"),
            empty("work/desktop_3"),
        ],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

#[test]
fn a_page_freed_by_a_desktop_switch_comes_back_with_its_tabs_and_a_tab_row_opens_it_on_that_tab() {
    let three = [START, OTHER, THIRD];
    let stored = |shown| row(vec![pane("a"), browser_with_tabs(&three, shown)]);
    let (mut world, engine) = start_on(daemon(stored(1)));
    page_says(&mut world, tabs(&three, 1));
    switch_with(&mut world, "work/desktop_2", stored(1), 1);
    switch_with(&mut world, "work/desktop_3", stored(1), 1);
    engine.take();
    switch_with(&mut world, DESKTOP, stored(1), 1);
    assert_eq!(
        tab_asks(engine.take()),
        vec![
            Asked::Restore(tabs_at(&three), 1),
            Asked::Open(OTHER.into())
        ],
        "the page opens again with its three tabs, the same one shown"
    );

    switch_with(&mut world, "work/desktop_2", stored(1), 1);
    switch_with(&mut world, "work/desktop_3", stored(1), 1);
    assert_eq!(tab_asks(engine.take()), vec![Asked::Close]);
    assert_eq!(
        tab_rows(&world, DESKTOP).0,
        vec!["tab-0", "tab-1", "tab-2"],
        "a freed page keeps its rows"
    );
    world.daemon.on("desktop_update_tile", move |r| {
        let shown = r["tile_tab_shown"].as_u64().unwrap_or(0) as usize;
        let arrangement = message(ProfileArrangementChangedMessage {
            profile: Profile {
                current_desktop_id: "work/desktop_3".into(),
                ..profile()
            },
            desktops: vec![desktop(row(vec![pane("a"), browser_with_tabs(&three, shown)]), 2)],
            ..ProfileArrangementChangedMessage::new()
        });
        vec![
            arrangement,
            json!({"event": "desktop_update_tile_result", "request_id": r["request_id"], "success": true}),
        ]
    });
    world.gesture(|app| app.click(Target::key(tab_row_key(DESKTOP, "tab-0"))));
    let sent = world.daemon.sent_of("desktop_update_tile");
    assert_eq!(
        sent.last().map(|r| r["tile_tab_shown"].clone()),
        Some(json!(0)),
        "{sent:?}"
    );
    switch_with(&mut world, DESKTOP, stored(0), 3);
    assert_eq!(
        tab_asks(engine.take()),
        vec![
            Asked::Restore(tabs_at(&three), 0),
            Asked::Open(START.into())
        ],
        "the page opens on the pressed tab and loads only it"
    );
    rest(&mut world);
}

fn browser_row(desktop: &str) -> String {
    format!("sidebar.tile.{desktop}.{TILE}")
}

fn fold_button(desktop: &str) -> Target {
    Target::key(format!("{}.fold", browser_row(desktop)))
}

const SECOND_DESKTOP: &str = "work/desktop_2";

/// The browser's desktop laid out as `first`, and a second one whose agent `s-b` stands beside
/// what `second` adds.
fn two_desktops(first: Value, second: Vec<Value>) -> Vec<Desktop> {
    let beside = Desktop {
        id: SECOND_DESKTOP.into(),
        name: "Desktop 2".into(),
        shortcut_slot: Some(2),
        order_key: "2".into(),
        panes: vec![DesktopPane {
            desktop_id: SECOND_DESKTOP.into(),
            pane_id: "a".into(),
            runtime_id: attn_protocol::TerminalID::new("r-b"),
            session_id: attn_protocol::SessionID::new("s-b"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }],
        ..desktop(row([vec![pane("a")], second].concat()), 1)
    };
    vec![desktop(first, 1), beside]
}

fn launched_with(prefs: &Path, desktops: Vec<Desktop>) -> World {
    scripted();
    let state = InitialStateMessage {
        desktops: Some(desktops),
        ..initial_state(pane("a"), &[])
    };
    let mut opened = rune::prefs::Prefs::at(prefs);
    opened
        .set(
            attn_app::whats_new::SEEN_PREF,
            &attn_app::whats_new::RELEASE.to_owned(),
        )
        .unwrap();
    World::start_sized_with_prefs(daemon_of(state), (1600.0, 900.0), opened)
}

fn rearranged(
    world: &mut World,
    desktops: Vec<Desktop>,
    moved: Option<Vec<attn_protocol::LeafMoved>>,
) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops,
        moved_leaves: moved,
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

#[test]
fn a_browser_rows_chevron_folds_its_tabs_for_that_tile_alone_and_a_relaunch_keeps_the_fold() {
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("prefs.json");
    let mut mail = browser_with_tabs(&[START, OTHER, THIRD], 0);
    mail["tabs"][1]["title"] = json!("(3) Inbox");
    mail["tabs"][1]["name"] = json!("📬");
    mail["tabs"][1]["pinned"] = json!(true);
    let here = row(vec![pane("a"), mail]);
    let there = browser_with_tabs(&[START, OTHER], 1);
    let both = || two_desktops(here.clone(), vec![there.clone()]);
    let value = |world: &World, desktop: &str| {
        let row = world.screen().find(Target::key(browser_row(desktop)));
        row.expect("the browser's row shows").value
    };

    let mut world = launched_with(&prefs, both());
    assert_eq!(tab_rows(&world, DESKTOP).0.len(), 3, "unfolded at first");
    let moves = |world: &World| {
        let sent = world.daemon.sent();
        let presence = json!("set_client_presence");
        sent.iter().filter(|r| r["cmd"] != presence).count()
    };
    let sent = moves(&world);
    world.gesture(|app| app.click(fold_button(SECOND_DESKTOP)));
    assert_eq!(tab_rows(&world, SECOND_DESKTOP).0, Vec::<String>::new());
    assert_eq!(value(&world, SECOND_DESKTOP).as_deref(), Some("2 tabs"));
    assert_eq!(moves(&world), sent, "the chevron stays where the person is");
    assert_eq!(
        tab_rows(&world, DESKTOP).0.len(),
        3,
        "the other tile's stay"
    );
    world.gesture(|app| app.click(fold_button(DESKTOP)));
    assert_eq!(value(&world, DESKTOP).as_deref(), Some("3 tabs, unread"));
    world.gesture(|app| app.click(fold_button(SECOND_DESKTOP)));
    assert_eq!(tab_rows(&world, SECOND_DESKTOP).0.len(), 2);
    drop(world);

    let mut world = launched_with(&prefs, both());
    assert_eq!(tab_rows(&world, DESKTOP).0, Vec::<String>::new());
    assert_eq!(tab_rows(&world, SECOND_DESKTOP).0.len(), 2);
    world.gesture(|app| app.click(Target::key(browser_row(SECOND_DESKTOP))));
    let shown = world.daemon.sent_of("desktop_show_leaf").pop();
    assert_eq!(
        shown.map(|r| (r["desktop_id"].clone(), r["leaf_id"].clone())),
        Some((json!(SECOND_DESKTOP), json!(TILE))),
        "a press on the row itself goes to the browser"
    );
    assert_eq!(tab_rows(&world, SECOND_DESKTOP).0.len(), 2);
}

#[test]
fn a_fold_goes_with_its_browser_tile_to_another_desktop_and_ends_when_the_tile_closes() {
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("prefs.json");
    let browser = browser_with_tabs(&[START, OTHER], 0);
    let beside = || row(vec![pane("a"), browser.clone()]);
    let mut world = launched_with(&prefs, two_desktops(beside(), vec![]));
    world.gesture(|app| app.click(fold_button(DESKTOP)));
    assert_eq!(tab_rows(&world, DESKTOP).0, Vec::<String>::new());

    let moved = attn_protocol::LeafMoved {
        from_desktop_id: DESKTOP.into(),
        from_leaf_id: TILE.into(),
        to_desktop_id: SECOND_DESKTOP.into(),
        to_leaf_id: TILE.into(),
    };
    rearranged(
        &mut world,
        two_desktops(pane("a"), vec![browser.clone()]),
        Some(vec![moved]),
    );
    assert!(world.screen().find(fold_button(SECOND_DESKTOP)).is_some());
    assert_eq!(tab_rows(&world, SECOND_DESKTOP).0, Vec::<String>::new());

    rearranged(&mut world, two_desktops(pane("a"), vec![]), None);
    rearranged(
        &mut world,
        two_desktops(pane("a"), vec![browser.clone()]),
        None,
    );
    assert_eq!(
        tab_rows(&world, SECOND_DESKTOP).0.len(),
        2,
        "the next browser on the desktop, which takes the same id, starts unfolded"
    );
}

/// Presses Tab from the browser's address field until the keyboard has gone round the window, and
/// gives the stops in the sidebar that belong to the browser tile.
fn tab_stops_of_the_browser_row(world: &mut World) -> Vec<String> {
    let address = Target::key(format!("tile.{TILE}.address.{DESKTOP}"));
    world.gesture(|app| app.click(address));
    let focused = |world: &World| world.screen().focused().and_then(|node| node.key);
    let start = focused(world);
    let mut stops = Vec::new();
    for _ in 0..200 {
        key(world, Key::Tab, Mods::default());
        let at = focused(world);
        if at == start {
            return stops;
        }
        stops.extend(at.filter(|key| key.starts_with(&browser_row(DESKTOP))));
    }
    panic!("Tab never came back to the address field: {stops:?}");
}

#[test]
fn the_keyboard_folds_a_browsers_tabs_from_its_chevron_and_then_walks_past_them() {
    let (mut world, _engine) = start_on(daemon(row(vec![
        pane("a"),
        browser_with_tabs(&[START, OTHER], 0),
    ])));
    let chevron = format!("{}.fold", browser_row(DESKTOP));
    let rows = ["tab-0", "tab-1"].map(|id| tab_row_key(DESKTOP, id));
    let stops = tab_stops_of_the_browser_row(&mut world);
    assert!(rows.iter().all(|row| stops.contains(row)), "{stops:?}");
    assert!(stops.contains(&chevron), "{stops:?}");

    while world.screen().focused().and_then(|node| node.key).as_ref() != Some(&chevron) {
        key(&mut world, Key::Tab, Mods::default());
    }
    key(&mut world, Key::Text(" ".into()), Mods::default());
    assert_eq!(tab_rows(&world, DESKTOP).0, Vec::<String>::new());
    assert_eq!(
        world.screen().focused().and_then(|node| node.key),
        Some(chevron.clone()),
        "the chevron keeps the keyboard"
    );
    let stops = tab_stops_of_the_browser_row(&mut world);
    assert!(stops.contains(&chevron), "{stops:?}");
    assert!(!rows.iter().any(|row| stops.contains(row)), "{stops:?}");
    rest(&mut world);
}

#[test]
fn an_idle_window_with_a_page_of_restored_tabs_commits_nothing() {
    let (mut world, engine) = start_on(daemon(row(vec![
        pane("a"),
        browser_with_tabs(&[START, OTHER, THIRD], 1),
    ])));
    page_says(&mut world, tabs(&[START, OTHER, THIRD], 1));
    assert_eq!(tab_rows(&world, DESKTOP).0.len(), 3);
    rest(&mut world);
    engine.take();
    let commits = world.runtime().stats.commits;

    for _ in 0..5 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(world.runtime().stats.commits, commits);
    assert_eq!(
        tab_asks(engine.take()),
        vec![],
        "the other tabs stay unloaded"
    );
}

#[test]
fn a_page_in_a_call_says_so_and_stays_loaded_while_the_person_visits_other_desktops() {
    let (mut world, engine) = start(START);
    let capture = |microphone| {
        Heard::Captures(Capture {
            tab: 1,
            tile: TileKey {
                desktop: DESKTOP.into(),
                tile: TILE.into(),
            },
            site: "https://calls.example".into(),
            devices: Devices {
                camera: false,
                microphone,
            },
        })
    };
    page_says(&mut world, capture(true));
    let using = format!("tile.{TILE}.capturing.{DESKTOP}.1.title");
    let said = world.screen().find(Target::key(using)).and_then(|n| n.name);
    assert_eq!(
        said.as_deref(),
        Some("calls.example is using your microphone")
    );
    rest(&mut world);
    for current in ["work/desktop_2", "work/desktop_3"] {
        switch_to(&mut world, current);
    }
    rest(&mut world);
    assert_eq!(times(&engine, 1, &Asked::Close), 0);
    page_says(&mut world, capture(false));
    assert_eq!(times(&engine, 1, &Asked::Close), 1);
}

#[test]
fn a_question_in_a_popped_out_tile_takes_its_answer_in_the_window_opened_long_after_the_app() {
    let (mut world, engine) = start(START);
    world.advance(Duration::from_secs(3600));
    lay_out(&mut world, popped_out(START), 2);
    let window = world.tile_windows()[0].key.clone();
    page_says(
        &mut world,
        Heard::Asked(Question {
            id: 1,
            profile: "work".into(),
            tile: TileKey {
                desktop: DESKTOP.into(),
                tile: TILE.into(),
            },
            site: "https://calls.example".into(),
            inside: None,
            wish: Wish::Capture(Devices {
                camera: true,
                microphone: true,
            }),
        }),
    );
    let allow = format!("tile.{TILE}.permission.{DESKTOP}.allow");
    world.tile_gesture(&window, |app| app.click(Target::key(allow.clone())));
    assert_eq!(engine.take_answers(), []);
    world.advance(Duration::from_secs(1));
    world.tile_gesture(&window, |app| app.click(Target::key(allow)));
    assert_eq!(engine.take_answers(), [(1, true)]);
}

#[test]
fn a_popped_out_page_follows_its_area_when_its_tile_window_resizes() {
    let (mut world, engine, window) = start_popped_out(START);
    let before = engine.shown().expect("the page shows").frame;

    world.resize_tile_window(&window, (700.0, 600.0));
    let rect = area_in(world.tile_runtime(&window));
    assert_ne!(rect, before, "the page area resized with the tile window");
    let shown = engine.shown().expect("the page shows in the tile window");
    assert_eq!(shown.window.as_deref(), Some(window.as_str()));
    assert_eq!(shown.frame, rect);
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn the_address_field_reload_and_browser_keys_of_a_popped_out_tile_act_on_its_page() {
    let (mut world, engine, window) = start_popped_out(START);
    engine.take();

    for (typed, url) in [
        ("localhost:3000/app", "http://localhost:3000/app"),
        ("127.0.0.1:8080", "http://127.0.0.1:8080"),
        ("example.com:8443/x", "https://example.com:8443/x"),
        ("http://plain.example", "http://plain.example"),
    ] {
        world.tile_gesture(&window, |app| {
            app.click(Target::key(format!("tile.{TILE}.address.{DESKTOP}")))
        });
        world.tile_gesture(&window, |app| app.press("mod+a"));
        world.tile_gesture(&window, |app| app.type_text(typed));
        world.tile_gesture(&window, |app| {
            app.key(KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            })
        });
        assert!(
            engine.take().contains(&Asked::Navigate(url.into())),
            "{url}"
        );
        assert_eq!(tile_address(&world, &window), url);
    }

    world.tile_gesture(&window, |app| {
        app.click(Target::key(format!("tile.{TILE}.reload")))
    });
    assert!(engine.take().contains(&Asked::Reload));
    let sidebar = format!("sidebar.tile.{DESKTOP}.{TILE}.reload");
    assert!(
        world
            .screen()
            .get(Target::key(sidebar.clone()))
            .name
            .is_some_and(|name| name.starts_with("Reload ")),
    );
    world.gesture(|app| app.click(Target::key(sidebar)));
    assert!(engine.take().contains(&Asked::Reload));

    page_says(&mut world, Heard::Focused { page: page_id() });
    engine.take();
    let back = chord_of(Action::SessionHistoryBack);
    world.tile_gesture(&window, |app| app.key(back));
    assert!(engine.take().contains(&Asked::Back));
    assert_eq!(shortcut_records(&world), Vec::<String>::new());
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn a_browser_tile_brought_back_from_its_window_shows_the_same_page_on_its_desktop() {
    let (mut world, engine, window) = start_popped_out(START);
    page_says(
        &mut world,
        Heard::Located {
            page: page_id(),
            url: "https://link.example/".into(),
        },
    );
    engine.take();

    lay_out(&mut world, with_browser("https://link.example/"), 2);
    let asked = engine.asked();
    assert!(
        !asked
            .iter()
            .any(|a| matches!(a, Asked::Open(_) | Asked::Close | Asked::Navigate(_))),
        "the page moves back as it was: {asked:?}"
    );
    let shown = engine.shown().expect("the page shows on its desktop");
    assert_eq!(shown.window, None);
    assert_eq!(shown.frame, page_rect(&world));
    assert_eq!(address(&world), "https://link.example/");
    assert!(!world.tile_windows()[0].shown, "{window} hid");
    page_says(
        &mut world,
        Heard::Located {
            page: page_id(),
            url: "https://two.example/".into(),
        },
    );
    engine.take();

    lay_out(&mut world, popped_out("https://link.example/"), 3);
    assert_eq!(
        tile_address(&world, &window),
        "https://two.example/",
        "the window shows where the page went while its tile was on its desktop"
    );
    let shown = engine
        .shown()
        .expect("the page shows in the tile window again");
    assert_eq!(shown.window.as_deref(), Some(window.as_str()));
    assert!(
        !engine
            .asked()
            .iter()
            .any(|a| matches!(a, Asked::Open(_) | Asked::Close | Asked::Navigate(_)))
    );
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn a_press_on_a_control_in_another_tile_takes_the_keys_off_the_address_field() {
    let (mut world, _engine) = start(START);
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.address.{DESKTOP}"))));
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(format!("tile.{TILE}.address.{DESKTOP}").as_str())
    );

    world.gesture(|app| app.click(Target::key("tile.a.id")));
    world.gesture(|app| app.type_text("zz"));

    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("terminal.r-a")
    );
    assert_eq!(address(&world), START);
    assert_eq!(
        world.automate("state", json!({"of": "window"})).unwrap()["keyboard"]["pane"],
        "a"
    );
    rest(&mut world);
}

const NOTES: &str = "https://example.com/notes";

/// The app with a scripted web engine and a browser tile at `START`, with Asks open on an ask
/// that links to `NOTES`.
fn start_on_an_ask_with_a_web_link() -> (World, Engine) {
    let (mut world, engine) = start(START);
    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("work"),
        asks: vec![super::asks::ask(
            "a-notes",
            "s-a",
            "Notes",
            5,
            vec![super::asks::prose(&format!(
                "Read [the notes]({NOTES}) first."
            ))],
        )],
        ..AsksUpdatedMessage::new()
    });
    world.settle();
    super::asks::open_sheet(&mut world);
    (world, engine)
}

#[test]
fn a_web_link_in_an_ask_opens_in_the_panels_own_page_and_the_browser_tile_keeps_its_page() {
    let (mut world, engine) = start_on_an_ask_with_a_web_link();
    assert_eq!(engine.shown(), None, "Asks covers the browser tile's page");
    engine.take();

    world.gesture(|app| app.click(Target::key(NOTES)));
    world.settle();

    assert!(world.opened_links().is_empty(), "no system browser");
    assert_eq!(engine.of(&PageId::Asks)[0], Asked::Open(NOTES.into()));
    let shown = engine
        .shown_of(&PageId::Asks)
        .expect("the panel's page shows");
    let [x, y, w, h] = world.rect("asks.panel.page").map(|v| v as f32);
    assert_eq!(shown.frame, [x, y, w, h], "over the panel's page area");
    let [px, py, pw, ph] = world.rect("asks.panel").map(|v| v as f32);
    assert!(
        x > px && x + w < px + pw && y > py && y + h < py + ph,
        "the page {:?} clear of the panel's edges and the sheet's corner {:?}",
        [x, y, w, h],
        [px, py, pw, ph]
    );
    assert_eq!(
        world
            .screen()
            .find(Target::key("asks.panel.tab.0"))
            .and_then(|tab| tab.name)
            .as_deref(),
        Some("example.com")
    );
    assert_eq!(engine.take(), [], "the tile's page is not asked anything");
    world.advance(Duration::from_secs(2));
    assert!(
        !world.runtime().animating,
        "the shown page paints nothing of the window's"
    );

    page_says(
        &mut world,
        Heard::Located {
            page: PageId::Asks,
            url: "https://example.com/notes/next".into(),
        },
    );
    page_says(&mut world, Heard::Focused { page: PageId::Asks });
    assert!(
        !engine.of(&PageId::Asks).contains(&Asked::Focus(false)),
        "the page keeps the keyboard it took though the sheet holds focus"
    );
    press(&mut world, Action::SessionRefreshPrs);
    assert_eq!(engine.of(&PageId::Asks).last(), Some(&Asked::Reload));
    world.gesture(|app| app.press("tab"));
    assert_eq!(
        engine.of(&PageId::Asks).last(),
        Some(&Asked::Focus(false)),
        "moving the sheet's focus takes the keyboard back"
    );

    let let_go = |engine: &Engine| {
        (engine.of(&PageId::Asks).iter())
            .filter(|asked| **asked == Asked::Focus(false))
            .count()
    };
    world.gesture(|app| app.click(Target::key("asks.note.field")));
    page_says(&mut world, Heard::Focused { page: PageId::Asks });
    let before = let_go(&engine);
    world.gesture(|app| app.click(Target::key("asks.note.field")));
    assert_eq!(
        let_go(&engine),
        before + 1,
        "a click on the sheet's focused control takes the keyboard back"
    );

    press(&mut world, Action::DockAsks);
    world.settle();
    assert_eq!(engine.of(&PageId::Asks).last(), Some(&Asked::Close));
    assert!(
        stored(&world).is_empty(),
        "the tile stores nothing the panel browsed"
    );
    let tile = engine.take();
    assert!(
        !tile
            .iter()
            .any(|asked| matches!(asked, Asked::Navigate(_) | Asked::Open(_))),
        "the tile's page stays where it was: {tile:?}"
    );
    assert!(
        matches!(tile.last(), Some(Asked::Place(Some(_)))),
        "and shows again once Asks closes: {tile:?}"
    );
}

#[test]
fn a_command_click_on_an_asks_web_link_or_embedded_page_link_opens_the_default_browser() {
    const PROMPT_URL: &str = "https://example.com/prompt";
    const DOC_URL: &str = "https://example.com/from-doc";
    const PAGE_LINK: &str = "https://example.com/from-page";
    let daemon = daemon(with_browser(START));
    daemon.on("tile_document_read", move |request| {
        message(TileDocumentReadResultMessage {
            request_id: request["request_id"].as_str().map(str::to_owned),
            success: true,
            content: Some(format!("Panel link to [the guide]({DOC_URL}).")),
            ..TileDocumentReadResultMessage::new()
        })
    });
    let (mut world, engine) = start_on(daemon);
    let mut ask = super::asks::ask(
        "a-notes",
        "s-a",
        "Notes",
        5,
        vec![
            super::asks::prose(&format!(
                "Read [the notes]({NOTES}) and [the doc](/tmp/doc.md)."
            )),
            super::asks::question(
                "q1",
                "one",
                &format!("Check [the prompt]({PROMPT_URL})?"),
                &["Yes", "No"],
            ),
        ],
    );
    ask.references = Some(vec![AskReference {
        kind: attn_protocol::AskReferenceKind::File,
        text: "/tmp/doc.md".into(),
        path: "/tmp/doc.md".into(),
        host: None,
        line: 1,
    }]);
    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("work"),
        asks: vec![ask],
        ..AsksUpdatedMessage::new()
    });
    world.settle();
    super::asks::open_sheet(&mut world);
    engine.take();

    let cmd = Mods {
        cmd: true,
        logo: crate::wire::mac(),
        ctrl: !crate::wire::mac(),
        ..Mods::default()
    };
    let cmd_click = |world: &mut World, href: &str| {
        let target = Target::key(href);
        world.gesture(|app| app.hold(cmd));
        world.gesture(|app| app.click(target));
        world.gesture(|app| app.hold(Mods::default()));
        world.settle();
    };

    cmd_click(&mut world, NOTES);
    assert_eq!(world.opened_links(), [NOTES]);
    assert!(
        engine.of(&PageId::Asks).is_empty(),
        "Command-clicking an ask prose link opens no panel page"
    );

    cmd_click(&mut world, PROMPT_URL);
    assert_eq!(world.opened_links(), [PROMPT_URL]);
    assert!(
        engine.of(&PageId::Asks).is_empty(),
        "Command-clicking an inline prompt link opens no panel page"
    );

    world.gesture(|app| app.click(Target::key("/tmp/doc.md")));
    world.settle();
    cmd_click(&mut world, DOC_URL);
    assert_eq!(world.opened_links(), [DOC_URL]);
    assert!(
        engine.of(&PageId::Asks).is_empty(),
        "Command-clicking a link in the panel's markdown opens no panel page"
    );

    world.gesture(|app| app.click(Target::key(NOTES)));
    world.settle();
    assert!(world.opened_links().is_empty());
    assert_eq!(engine.of(&PageId::Asks)[0], Asked::Open(NOTES.into()));

    let before = engine.of(&PageId::Asks).len();
    page_says(
        &mut world,
        Heard::OpenExternal {
            url: PAGE_LINK.into(),
        },
    );
    assert_eq!(world.opened_links(), [PAGE_LINK]);
    assert_eq!(
        engine.of(&PageId::Asks).len(),
        before,
        "an external open from the embedded page does not navigate the panel"
    );

    world.gesture(|app| app.click(Target::key("asks.panel.close-tab")));
    world.settle();
    assert_eq!(engine.of(&PageId::Asks).last(), Some(&Asked::Close));

    let after_close = engine.of(&PageId::Asks).len();
    let hint_chord = chord_of(Action::TerminalLabelIds);
    let hint_mods = hint_chord.mods;
    world.gesture(|app| app.hold(hint_mods));
    world.gesture(|app| app.key(hint_chord));
    world.settle();
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Command('s'),
            mods: hint_mods,
        })
    });
    world.gesture(|app| app.hold(Mods::default()));
    world.settle();
    assert!(
        world.opened_links().is_empty(),
        "opening a link via the label-ids chord while holding Command still opens in the panel"
    );
    assert!(
        engine.of(&PageId::Asks)[after_close..].contains(&Asked::Open(NOTES.into())),
        "the label-ids chord opened the web link in the panel: {:?}",
        &engine.of(&PageId::Asks)[after_close..]
    );

    world.advance(Duration::from_secs(2));
    let wake = world
        .runtime()
        .wake_deadline()
        .map(|at| at - world.now().as_secs_f64());
    assert!(
        !world.runtime().animating && wake.is_none_or(|s| s > 25.0),
        "Asks panel repaints while idle: animating={} wake={wake:?}",
        world.runtime().animating
    );

    let pages = engine.of(&PageId::Asks).len();
    world.gesture(|app| app.hold(Mods { shift: true, ..cmd }));
    world.gesture(|app| app.click(Target::key(PROMPT_URL)));
    world.gesture(|app| app.hold(Mods::default()));
    world.settle();
    assert!(world.opened_links().is_empty());
    assert_eq!(stored(&world), [PROMPT_URL]);
    assert_eq!(
        engine.of(&PageId::Asks)[pages..],
        [Asked::Close],
        "Command-Shift-clicking an ask's link never navigates the panel: its page closes with the sheet"
    );
    assert!(world.screen().find(Target::key("asks.ask")).is_none());
    assert!(engine.shown().is_some(), "the browser tile's page shows");
}

const LINKS: &[u8] = b"see https://example.test/page. \x1b]8;;https://hidden.test/a\x1b\\docs\x1b]8;;\x1b\\ \x1b]8;;tel:+15550100\x1b\\call\x1b]8;;\x1b\\ /tmp\r\n";
const PRINTED: u16 = 10;
const HYPERLINK: u16 = 32;
const PHONE: u16 = 37;
const PATH: u16 = 42;

/// The app with a web engine beside a terminal that printed `LINKS`.
fn start_with_links(daemon: Daemon) -> (World, Engine) {
    let (mut world, engine) = start_on(daemon);
    world.daemon.emit_frame(output_frame_to("r-a", 1, LINKS));
    world.settle();
    (world, engine)
}

/// Clicks the terminal's first row at column `col` with the link key held, and Shift too.
pub(super) fn link_click(world: &mut World, col: u16, shift: bool) {
    let mods = Mods {
        logo: crate::wire::mac(),
        cmd: true,
        ctrl: !crate::wire::mac(),
        shift,
        ..Mods::default()
    };
    let (rect, _) = world
        .runtime()
        .presented("terminal.r-a")
        .expect("r-a is drawn");
    let metrics = attn_term::Metrics::of(attn_term::FONT_SIZE);
    let (x, y) = (
        rect[0] + (f32::from(col) + 0.5) * metrics.cell_w,
        rect[1] + 0.5 * metrics.cell_h,
    );
    world.advance(Duration::from_secs(1));
    world.gesture(|app| app.runtime.physical_input(PhysicalInput::Modifiers(mods)));
    world.gesture(|app| {
        app.runtime.pointer_down(x, y);
        app.runtime.pointer_up(x, y);
    });
    let none = PhysicalInput::Modifiers(Mods::default());
    world.gesture(|app| app.runtime.physical_input(none));
}

pub(super) fn docks(daemon: &Daemon) {
    for cmd in ["desktop_dock_tile", "desktop_show_leaf"] {
        daemon.on(cmd, move |r| {
            json!({"event": format!("{cmd}_result"), "request_id": r["request_id"], "success": true})
        });
    }
}

#[test]
fn a_shifted_web_link_click_docks_a_browser_tile_beside_the_terminal_and_any_other_link_click_opens_the_link()
 {
    let folder = std::fs::canonicalize("/tmp").unwrap();
    let folder = attn_term::links::file_url(&folder.to_string_lossy());
    for (col, url) in [
        (PRINTED, "https://example.test/page"),
        (HYPERLINK, "https://hidden.test/a"),
    ] {
        let daemon = daemon(row(vec![pane("a")]));
        docks(&daemon);
        let (mut world, _) = start_with_links(daemon);

        link_click(&mut world, col, false);
        assert_eq!(world.opened_links(), [url]);
        assert!(world.daemon.sent_of("desktop_dock_tile").is_empty());

        link_click(&mut world, col, true);
        assert_eq!(world.opened_links(), Vec::<String>::new());
        let docked = world.daemon.sent_of("desktop_dock_tile");
        assert_eq!(docked.len(), 1);
        assert_eq!(docked[0]["desktop_id"], DESKTOP);
        assert_eq!(docked[0]["tile_id"], TILE);
        assert_eq!(docked[0]["tile_kind"], "browser");
        assert_eq!(docked[0]["tile_params"], url);
        assert_eq!(docked[0]["anchor_id"], "a");
        assert_eq!(docked[0]["edge"], "right");
        assert_eq!(
            world.daemon.sent_of("desktop_show_leaf")[0]["leaf_id"],
            TILE
        );

        for (link, opens) in [(PHONE, "tel:+15550100"), (PATH, folder.as_str())] {
            for shift in [false, true] {
                link_click(&mut world, link, shift);
                assert_eq!(world.opened_links(), [opens]);
            }
        }
        assert_eq!(world.daemon.sent_of("desktop_dock_tile").len(), 1);
        rest(&mut world);
    }
}

#[test]
fn a_command_shift_click_on_a_markdown_web_link_opens_it_in_the_desktops_browser_tile() {
    const URL: &str = "https://example.test/docs";
    let mut document = tile("m", "markdown");
    document["tile_params"] = json!({ "path": "/work/a/plan.md" }).to_string().into();
    let daemon = daemon(row(vec![pane("a"), document.clone()]));
    docks(&daemon);
    let (mut world, _engine) = start_on(daemon);
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: "/work/a/plan.md".into(),
        content: format!("Read [the docs]({URL})."),
        ..DesktopTileContentMessage::new()
    });
    world.settle();
    let held = |shift: bool| Mods {
        cmd: true,
        logo: crate::wire::mac(),
        ctrl: !crate::wire::mac(),
        shift,
        ..Mods::default()
    };
    let click = |world: &mut World, mods: Option<Mods>| {
        if let Some(mods) = mods {
            world.gesture(|app| app.hold(mods));
        }
        world.gesture(|app| app.click(Target::key(URL)));
        world.gesture(|app| app.hold(Mods::default()));
        world.settle();
    };

    click(&mut world, None);
    assert_eq!(world.opened_links(), [URL]);
    click(&mut world, Some(held(false)));
    assert_eq!(world.opened_links(), [URL]);
    assert!(world.daemon.sent_of("desktop_dock_tile").is_empty());

    click(&mut world, Some(held(true)));
    assert!(world.opened_links().is_empty());
    let docked = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(docked.len(), 1);
    assert_eq!(docked[0]["desktop_id"], DESKTOP);
    assert_eq!(docked[0]["tile_id"], TILE);
    assert_eq!(docked[0]["tile_kind"], "browser");
    assert_eq!(docked[0]["tile_params"], URL);
    assert!(docked[0].get("anchor_id").is_none_or(Value::is_null));
    assert_eq!(docked[0]["edge"], "right");

    lay_out(
        &mut world,
        row(vec![pane("a"), document, browser_at(START)]),
        2,
    );
    world.gesture(|app| app.right_click(Target::key(URL)));
    assert_eq!(
        super::markdown::link_menu(&world),
        [
            ("Open link".to_owned(), true),
            ("Open in default browser".to_owned(), true),
            ("Open in browser tile".to_owned(), true),
            ("Copy link".to_owned(), true),
        ]
    );
    super::terminal_blocks::pick(&mut world, "open-tile");
    assert!(world.opened_links().is_empty());
    assert_eq!(stored(&world), [URL]);
    assert_eq!(world.daemon.sent_of("desktop_dock_tile").len(), 1);
    rest(&mut world);
}

fn command_shift() -> Mods {
    Mods {
        cmd: true,
        logo: crate::wire::mac(),
        ctrl: !crate::wire::mac(),
        shift: true,
        ..Mods::default()
    }
}

const OVER_TILES: &str = "https://example.test/over-tiles";

fn command_shift_click(world: &mut World, target: Target) {
    world.gesture(|app| app.hold(command_shift()));
    world.gesture(|app| app.click(target));
    world.gesture(|app| app.hold(Mods::default()));
    world.settle();
    lay_out(world, row(vec![pane("a"), browser_at(OVER_TILES)]), 2);
}

#[test]
fn a_command_shift_click_on_a_notebook_link_saves_the_note_and_leaves_the_notebook_for_the_browser_tile()
 {
    use super::notebook::{Disk, NOTEBOOK, open_fullscreen, type_at_end};

    let index = format!("# Index\n\n[docs]({OVER_TILES})\n\nMore\n");
    let disk = Disk::with(&[("knowledge/index.md", &index)]);
    let daemon = daemon_with(
        row(vec![pane("a")]),
        &[("notebook.root.effective", NOTEBOOK)],
    );
    disk.serve(&daemon);
    daemon.on(
        "fs_watch",
        |request| json!({ "event": "fs_watch_result", "success": true, "root": request["root"] }),
    );
    daemon.on(
        "fs_unwatch",
        |request| json!({ "event": "fs_unwatch_result", "success": true, "root": request["root"] }),
    );
    docks(&daemon);
    let (mut world, engine) = start_on(daemon);
    open_fullscreen(&mut world);
    type_at_end(&mut world, "typed before leaving");
    assert_eq!(disk.get("knowledge/index.md"), Some(index));
    let [x, y, _, height] = world
        .screen()
        .bounds(Target::key("notebook.editor.line.2"))
        .expect("the link's line is on screen");

    world.gesture(|app| app.hold(command_shift()));
    world.gesture(|app| app.click_at((x + 2.0, y + height / 2.0)));
    world.gesture(|app| app.hold(Mods::default()));
    world.settle();
    lay_out(&mut world, row(vec![pane("a"), browser_at(OVER_TILES)]), 2);

    assert!(
        disk.get("knowledge/index.md")
            .is_some_and(|saved| saved.contains("typed before leaving"))
    );
    assert!(
        world
            .screen()
            .find(Target::key("notebook.editor"))
            .is_none()
    );
    assert!(engine.shown().is_some(), "the tile's page shows");
    rest(&mut world);
}

#[test]
fn a_command_shift_click_on_a_link_in_a_seed_closes_the_full_garden_over_the_browser_tile() {
    let mut seed = super::garden::seed("s-linked1", "a seed with a link");
    seed.body = format!("Read [the docs]({OVER_TILES}).");
    let mut initial = initial_state(row(vec![pane("a")]), &[]);
    initial.seeds_total = Some(1);
    initial.seeds = Some(vec![seed.clone()]);
    let sessions = initial.sessions.clone().unwrap_or_default();
    let daemon = daemon_of(initial);
    super::garden::attach_garden_handlers(&daemon, vec![seed], sessions, Vec::new());
    docks(&daemon);
    let (mut world, engine) = start_on(daemon);
    world.gesture(|app| app.key(chord_of(Action::BoardOpen)));
    super::garden::list_all(&mut world);
    world.gesture(|app| app.click(Target::role("button").name("Expand the garden")));
    super::garden::open_row(&mut world, "a seed with a link");
    world.settle();

    command_shift_click(&mut world, Target::key(OVER_TILES));

    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("The garden"))
            .is_none()
    );
    assert!(engine.shown().is_some(), "the tile's page shows");
    rest(&mut world);
}

const PULL_REQUEST: &str = "https://github.com/northwind/atlas/pull/418";
const REVIEWED: &str = "https://github.com/northwind/atlas/pull/412";

/// Clicks `target` plain, with Command and with Command and Shift, and checks that only the last
/// asks for a browser tile at `url` and that the others open the default browser.
fn only_command_shift_docks(world: &mut World, target: &Target, url: &str) {
    let command = Mods {
        shift: false,
        ..command_shift()
    };
    for mods in [Mods::default(), command] {
        world.gesture(|app| app.hold(mods));
        world.gesture(|app| app.click(target.clone()));
        world.gesture(|app| app.hold(Mods::default()));
        world.settle();
        assert_eq!(world.opened_links(), [url], "{target:?} with {mods:?}");
    }
    let docked = world.daemon.sent_of("desktop_dock_tile").len();
    world.gesture(|app| app.hold(command_shift()));
    world.gesture(|app| app.click(target.clone()));
    world.gesture(|app| app.hold(Mods::default()));
    world.settle();
    assert!(world.opened_links().is_empty(), "{target:?}");
    let sent = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(sent.len(), docked + 1, "{target:?}");
    assert_eq!(sent[docked]["tile_kind"], "browser");
    assert_eq!(sent[docked]["tile_params"], url);
}

fn with_session_pull_requests() -> Daemon {
    let daemon = daemon_of(session_pull_requests());
    docks(&daemon);
    daemon
}

fn session_pull_requests() -> InitialStateMessage {
    let mut initial = initial_state(row(vec![pane("a")]), &[]);
    let pull_request = |number: i64, state: &str| attn_protocol::SessionPullRequest {
        repository: "github.com/northwind/atlas".into(),
        number,
        url: format!("https://github.com/northwind/atlas/pull/{number}"),
        title: Some(format!("Change {number}")),
        created_at: "2026-08-30T12:00:00Z".into(),
        state: state.into(),
        ..attn_protocol::SessionPullRequest::default()
    };
    let agent = &mut initial.sessions.as_mut().expect("the agent")[0];
    agent.pull_requests = Some(vec![pull_request(418, "open"), pull_request(377, "merged")]);
    agent.automation = Some(attn_protocol::AutomationProvenance {
        definition_id: 1,
        definition_name: "Requested PR review".into(),
        run_id: "run-1".into(),
        trigger_type: "manual".into(),
        pull_request: Some(attn_protocol::PullRequestProvenance {
            repository: "github.com/northwind/atlas".into(),
            number: 412,
            url: REVIEWED.into(),
            ..attn_protocol::PullRequestProvenance::default()
        }),
        ..attn_protocol::AutomationProvenance::default()
    });
    initial
}

#[test]
fn a_pull_request_opens_from_the_header_and_its_card_in_the_browser_tile_with_command_and_shift() {
    let (mut world, engine) = start_on(with_session_pull_requests());
    only_command_shift_docks(
        &mut world,
        &Target::key("tile.a.automation.target"),
        REVIEWED,
    );
    let card = "tile.a.details.popover";
    let merged = "https://github.com/northwind/atlas/pull/377";
    for (piece, url) in [("title", PULL_REQUEST), ("pr.1", merged)] {
        world.gesture(|app| app.click(Target::key("tile.a.details")));
        only_command_shift_docks(&mut world, &Target::key(format!("{card}.{piece}")), url);
        assert!(world.screen().find(Target::key(card)).is_none(), "{piece}");
    }

    world.gesture(|app| app.click(Target::key("tile.a.details")));
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(world.opened_links(), [PULL_REQUEST]);
    assert!(world.screen().find(Target::key(card)).is_some());
    let docked = world.daemon.sent_of("desktop_dock_tile").len();
    key(&mut world, Key::Enter, command_shift());
    world.settle();
    assert!(world.opened_links().is_empty());
    let sent = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(sent.len(), docked + 1);
    assert_eq!(sent[docked]["tile_params"], PULL_REQUEST);
    lay_out(&mut world, with_browser(PULL_REQUEST), 2);
    assert!(engine.shown().is_some(), "the tile's page shows");
    rest(&mut world);
}

#[test]
fn a_pull_request_in_the_chain_card_opens_in_the_browser_tile_with_command_and_shift() {
    let mut initial = session_pull_requests();
    let agents = initial.sessions.as_mut().expect("the agent");
    agents[0].dispatcher_session_id = Some(attn_protocol::SessionID::new("s-b"));
    agents.push(Session {
        id: attn_protocol::SessionID::new("s-b"),
        label: "dispatcher".into(),
        ..agents[0].clone()
    });
    agents[1].dispatcher_session_id = None;
    let daemon = daemon_of(initial);
    docks(&daemon);
    let (mut world, _engine) = start_on(daemon);
    let link = Target::key("tile.a.role.popover.picked.p");

    world.gesture(|app| app.click(Target::key("tile.a.role")));
    world.gesture(|app| app.click(link.clone()));
    assert_eq!(world.opened_links(), [PULL_REQUEST]);
    assert!(world.daemon.sent_of("desktop_dock_tile").is_empty());

    world.gesture(|app| app.click(Target::key("tile.a.role")));
    command_shift_click(&mut world, link);
    assert!(world.opened_links().is_empty());
    let docked = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(docked.len(), 1);
    assert_eq!(docked[0]["tile_params"], PULL_REQUEST);
    rest(&mut world);
}

#[test]
fn a_command_shift_click_on_a_pull_request_on_home_visits_it_and_shows_the_browser_tile() {
    let mut initial = initial_state(row(vec![pane("a")]), &[]);
    initial.prs = Some(vec![attn_protocol::PR {
        id: "p1".into(),
        number: 418,
        role: attn_protocol::PRRole::Reviewer,
        title: "Change 418".into(),
        repo: "northwind/atlas".into(),
        author: "someone".into(),
        reason: "review_requested".into(),
        url: PULL_REQUEST.into(),
        host: "github.com".into(),
        state: "waiting".into(),
        ..attn_protocol::PR::default()
    }]);
    let daemon = daemon_of(initial);
    daemon.on("pr_visited", |_| ());
    docks(&daemon);
    let engine = scripted();
    let mut world = World::start_sized(daemon, (1600.0, 900.0));

    only_command_shift_docks(&mut world, &Target::key("home.pr.p1.role"), PULL_REQUEST);
    assert_eq!(world.daemon.sent_of("pr_visited").len(), 3);
    lay_out(
        &mut world,
        row(vec![pane("a"), browser_at(PULL_REQUEST)]),
        2,
    );
    assert!(engine.shown().is_some(), "the tile's page shows");
    rest(&mut world);
}

#[test]
fn the_links_a_seed_shows_beside_its_text_open_in_the_browser_tile_with_command_and_shift() {
    const RUN: &str = "https://ci.example.test/run/9";
    const DESIGN: &str = "https://example.test/design";
    let mut seed = super::garden::seed("s-merge11", "a seed that waits on a merge");
    seed.harvest_when = Some(attn_protocol::SeedHarvestCondition {
        pull_request: "github.com:northwind/atlas#418".into(),
        url: PULL_REQUEST.into(),
        ..attn_protocol::SeedHarvestCondition::default()
    });
    seed.checks = Some(vec![attn_protocol::SeedCheck {
        id: "C1".into(),
        text: "The run is green".into(),
        state: "reported".into(),
        report: Some(attn_protocol::SeedCheckReport {
            summary: "Green".into(),
            evidence: vec![attn_protocol::SeedCheckEvidence {
                url: Some(RUN.into()),
                ..attn_protocol::SeedCheckEvidence::default()
            }],
            ..attn_protocol::SeedCheckReport::default()
        }),
        ..attn_protocol::SeedCheck::default()
    }]);
    let mut initial = initial_state(row(vec![pane("a")]), &[("garden_v2_enabled", "true")]);
    initial.seeds_total = Some(1);
    initial.seeds = Some(vec![seed.clone()]);
    let sessions = initial.sessions.clone().unwrap_or_default();
    let daemon = daemon_of(initial);
    super::garden::attach_garden_handlers(&daemon, vec![seed.clone()], sessions, Vec::new());
    daemon.on("seed_document_get", move |r| {
        message(attn_protocol::SeedDocumentGetResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            document: Some(attn_protocol::SeedDocument {
                seed: seed.clone(),
                references: vec![attn_protocol::SeedLinkedDocument {
                    kind: "url".into(),
                    url: Some(DESIGN.into()),
                    ..attn_protocol::SeedLinkedDocument::default()
                }],
                ..attn_protocol::SeedDocument::default()
            }),
            ..attn_protocol::SeedDocumentGetResultMessage::new()
        })
    });
    docks(&daemon);
    let (mut world, _engine) = start_on(daemon);
    world.gesture(|app| app.key(chord_of(Action::BoardOpen)));
    super::garden::list_all(&mut world);
    super::garden::open_row(&mut world, "a seed that waits on a merge");
    world.settle();

    for (link, url) in [
        (
            Target::role("link").name("harvests when northwind/atlas#418 merges"),
            PULL_REQUEST,
        ),
        (Target::key("garden.check.C1.evidence.0"), RUN),
        (Target::key("garden.reference.0.open"), DESIGN),
    ] {
        super::garden::bring_into_view(&mut world, &link);
        only_command_shift_docks(&mut world, &link, url);
    }
    rest(&mut world);
}

#[test]
fn a_link_sent_to_a_popped_out_browser_tile_leaves_the_asks_sheet_open() {
    let (mut world, _engine, _window) = start_popped_out(START);
    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("work"),
        asks: vec![super::asks::ask(
            "a-notes",
            "s-a",
            "Notes",
            5,
            vec![super::asks::question(
                "q1",
                "one",
                &format!("Check [the prompt]({OVER_TILES})?"),
                &["Yes", "No"],
            )],
        )],
        ..AsksUpdatedMessage::new()
    });
    world.settle();
    super::asks::open_sheet(&mut world);

    world.gesture(|app| app.hold(command_shift()));
    world.gesture(|app| app.click(Target::key(OVER_TILES)));
    world.gesture(|app| app.hold(Mods::default()));
    world.settle();

    assert_eq!(stored(&world), [OVER_TILES]);
    assert!(world.screen().find(Target::key("asks.ask")).is_some());
    assert!(!world.runtime().animating);
}

pub(super) fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

#[test]
fn the_browser_key_docks_a_browser_tile_without_an_address_and_the_typed_one_opens_its_page() {
    let daemon = daemon(row(vec![pane("a")]));
    docks(&daemon);
    let (mut world, engine) = start_on(daemon);

    press(&mut world, Action::BrowserOpenTile);
    let docked = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(docked.len(), 1);
    assert_eq!(docked[0]["desktop_id"], DESKTOP);
    assert_eq!(docked[0]["tile_id"], TILE);
    assert_eq!(docked[0]["tile_kind"], "browser");
    assert_eq!(docked[0]["edge"], "right");
    assert!(docked[0].get("tile_params").is_none_or(Value::is_null));
    lay_out(&mut world, row(vec![pane("a"), tile(TILE, "browser")]), 2);
    assert_eq!(
        focused(&world),
        Some(format!("tile.{TILE}.address.{DESKTOP}"))
    );
    assert_eq!(address(&world), "");
    assert!(engine.asked().is_empty(), "{:?}", engine.asked());

    world.gesture(|app| app.type_text("example.com/docs"));
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(stored(&world), ["https://example.com/docs"]);
    lay_out(&mut world, with_browser("https://example.com/docs"), 3);
    assert_eq!(
        engine.asked().first(),
        Some(&Asked::Open("https://example.com/docs".into()))
    );
    assert!(world.daemon.sent_of("desktop_dock_tile").len() == 1);
    rest(&mut world);
}

#[test]
fn browser_page_in_the_launcher_leaves_it_for_the_address_field_of_the_desktops_browser() {
    for (row_of, opens) in [
        ("new-session", vec![pane("a")]),
        ("new-session", vec![pane("a"), tile(TILE, "browser")]),
        ("launcher", vec![]),
    ] {
        for by_key in [true, false] {
            let daemon = daemon(match opens.is_empty() {
                true => Value::Null,
                false => row(opens.clone()),
            });
            docks(&daemon);
            let (mut world, _engine) = start_on(daemon);
            if opens.is_empty() {
                let empty = Desktop {
                    tree_json: String::new(),
                    panes: vec![],
                    active_pane_id: String::new(),
                    ..desktop(row(vec![pane("a")]), 2)
                };
                arrange(&mut world, empty);
                world.gesture(|app| app.click(Target::key("launcher.path.field")));
            } else {
                press(&mut world, Action::SessionNew);
            }
            let browser = Target::key(format!("{row_of}.kind.browser"));
            assert_eq!(
                world.screen().get(browser.clone()).name.as_deref(),
                Some("Browser page")
            );
            if by_key {
                world.gesture(|app| app.press("alt+p"));
            } else {
                world.gesture(|app| app.click(browser));
            }
            world.settle();
            let docked = world.daemon.sent_of("desktop_dock_tile").len();
            let had_one = opens.len() == 2;
            assert_eq!(docked, usize::from(!had_one), "{row_of} {by_key}");
            if !had_one {
                let tree = match opens.is_empty() {
                    true => row(vec![tile(TILE, "browser")]),
                    false => row(vec![pane("a"), tile(TILE, "browser")]),
                };
                lay_out(&mut world, tree, 3);
            }
            assert!(world.screen().find(Target::key("new-session")).is_none());
            assert_eq!(
                focused(&world),
                Some(format!("tile.{TILE}.address.{DESKTOP}")),
                "{row_of} {by_key}"
            );
            rest(&mut world);
        }
    }
}

#[test]
fn opening_a_popped_out_browser_gives_its_window_the_keyboard_with_the_address_selected() {
    #[derive(Debug)]
    enum Open {
        MainShortcut,
        Palette,
        TileShortcut,
    }

    for open in [Open::MainShortcut, Open::Palette, Open::TileShortcut] {
        let (mut world, engine, window) = start_popped_out(START);
        let frame = world.tile_windows()[0].frame;
        match open {
            Open::TileShortcut => {
                page_says(&mut world, Heard::Focused { page: page_id() });
            }
            Open::MainShortcut | Open::Palette => {
                world.move_tile_window(&window, frame);
                assert_eq!(world.keyboard_window(), None);
            }
        }
        engine.take();

        match open {
            Open::MainShortcut => press(&mut world, Action::BrowserOpenTile),
            Open::Palette => {
                world
                    .daemon
                    .on("get_command_usage", |r| super::palette::history(r, vec![]));
                world.daemon.on("record_command_usage", |r| {
                    json!({"event": "record_command_usage_result", "request_id": r["request_id"], "success": true})
                });
                press(&mut world, Action::UiCommandPalette);
                world.gesture(|app| app.type_text("Open the browser"));
                assert_eq!(
                    world.screen().active_option().and_then(|n| n.name),
                    Some("Open the browser".into()),
                    "{}",
                    world.screen()
                );
                key(&mut world, Key::Enter, Mods::default());
            }
            Open::TileShortcut => {
                let shortcut = chord_of(Action::BrowserOpenTile);
                world.keystrokes(|app| app.key(shortcut));
            }
        }

        assert_eq!(
            world.tile_screen(&window).focused().and_then(|n| n.key),
            Some(format!("tile.{TILE}.address.{DESKTOP}")),
            "{open:?}"
        );
        assert_eq!(world.keyboard_window(), Some(window.as_str()), "{open:?}");
        assert_eq!(world.tile_windows()[0].frame, frame);
        assert!(world.daemon.sent_of("desktop_dock_tile").is_empty());
        let asked = engine.take();
        assert!(asked.contains(&Asked::Focus(false)), "{open:?}: {asked:?}");
        world.keystrokes(|app| app.type_text("other.example"));
        world.keystrokes(|app| app.press("Enter"));
        assert!(
            engine
                .take()
                .contains(&Asked::Navigate("https://other.example".into()))
        );
        rest(&mut world);
        assert!(world.tile_windows_are_at_rest());
    }
}

fn notice(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name)
}

#[test]
fn evicting_or_closing_a_page_or_changing_or_closing_a_tab_settles_in_flight_waits_and_dismisses_alerts()
 {
    let (mut world, engine) = start(START);
    let closed: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
    let prompt = |closed: &Rc<RefCell<Vec<Option<String>>>>, msg: &str| {
        let closed = closed.clone();
        Alert {
            kind: AlertKind::Prompt,
            message: msg.into(),
            default_text: Some("Ada".into()),
            close: Box::new(move |answer| closed.borrow_mut().push(answer)),
        }
    };

    ask(
        &mut world,
        "wait-evict",
        "wait_for",
        json!({"selector": "#later", "timeout": 10000}),
    );
    let first = engine.controls().pop().expect("wait probed");
    page_says(
        &mut world,
        Heard::Answered {
            request_id: first.request_id,
            result: Ok(r#"{"ready":false,"value":null}"#.into()),
        },
    );
    ask(
        &mut world,
        "click-evict",
        "click",
        json!({"selector": "#go"}),
    );
    engine.take();

    switch_to(&mut world, "work/desktop_2");
    assert_eq!(result(&world, "wait-evict"), None);
    assert_eq!(result(&world, "click-evict"), None);

    switch_to(&mut world, "work/desktop_3");
    assert_eq!(result(&world, "wait-evict"), None, "the page stays");
    lay_out(&mut world, pane("a"), 2);
    assert_eq!(
        result(&world, "wait-evict"),
        Some(failed("wait-evict", "the browser tile closed"))
    );
    assert_eq!(
        result(&world, "click-evict"),
        Some(failed("click-evict", "the browser tile closed"))
    );
    engine.take();
    world.advance(Duration::from_millis(200));
    assert!(
        engine.controls().is_empty(),
        "an evicted wait sends no further probes"
    );

    switch_to(&mut world, DESKTOP);
    ask(
        &mut world,
        "click-tab0",
        "click",
        json!({"selector": "#ask"}),
    );
    assert!(browser::page_alert_in_tab(&page_id(), 0, prompt(&closed, "Tab 0?")).is_none());
    world.gesture(|app| app.update(|_, _| {}));
    assert_eq!(
        result(&world, "click-tab0"),
        Some(answered("click-tab0", "null"))
    );
    browser::set_shown_tab(&page_id(), 1);
    ask(&mut world, "alert-on-tab1", "get_alert_text", json!({}));
    assert_eq!(
        result(&world, "alert-on-tab1"),
        Some(failed("alert-on-tab1", "no such alert")),
        "tab 0's alert does not leak onto tab 1"
    );
    ask(
        &mut world,
        "wait-close",
        "wait_for",
        json!({"selector": "#never", "timeout": 10000}),
    );
    lay_out(&mut world, pane("a"), 2);
    assert_eq!(
        *closed.borrow(),
        vec![None],
        "closing the tile dismisses every tab's open alert"
    );
    assert_eq!(
        result(&world, "wait-close"),
        Some(failed("wait-close", "the browser tile closed"))
    );

    lay_out(&mut world, with_browser(START), 3);
    page_says(&mut world, tabs(&[START, OTHER], 0));
    ask(
        &mut world,
        "wait-switch",
        "wait_for",
        json!({"selector": "#later", "timeout": 10000}),
    );
    let probe = engine.controls().pop().expect("wait probed");
    page_says(
        &mut world,
        Heard::Answered {
            request_id: probe.request_id,
            result: Ok(r#"{"ready":false,"value":null}"#.into()),
        },
    );
    engine.take();
    press(&mut world, Action::BrowserNextTab);
    assert_eq!(
        result(&world, "wait-switch"),
        Some(failed(
            "wait-switch",
            "the browser tab changed while waiting"
        ))
    );
    engine.take();
    world.advance(Duration::from_millis(200));
    assert!(
        engine.controls().is_empty(),
        "a wait abandoned by switching tabs does not probe the new tab"
    );

    let tab_closed: Rc<RefCell<Vec<Option<String>>>> = Rc::default();
    arrange(&mut world, desktop_on(with_browser(START), 4, TILE));
    page_says(&mut world, tabs(&[START, OTHER], 0));
    ask(
        &mut world,
        "click-close-tab",
        "click",
        json!({"selector": "#ask"}),
    );
    assert!(browser::page_alert(&page_id(), prompt(&tab_closed, "Closing?")).is_none());
    world.gesture(|app| app.update(|_, _| {}));
    ask(
        &mut world,
        "wait-close-tab",
        "wait_for",
        json!({"selector": "#later", "timeout": 10000}),
    );
    engine.take();
    press(&mut world, Action::SessionClose);
    assert!(engine.take().contains(&Asked::CloseTab(0)));
    assert_eq!(
        *tab_closed.borrow(),
        vec![None],
        "closing a tab dismisses its open alert"
    );
    assert_eq!(
        result(&world, "wait-close-tab"),
        Some(failed("wait-close-tab", "the browser tab closed"))
    );
    idles(&mut world);
}

#[test]
fn sending_a_link_to_a_popped_out_browser_tile_from_home_focuses_its_window_without_leaving_home() {
    let engine = Engine::default();
    browser::use_host(Box::new(Scripted(engine.clone())));
    let mut world = World::start_sized(daemon(popped_out(START)), (1600.0, 900.0));
    let windows = world.tile_windows();
    assert_eq!(windows.len(), 1, "{windows:?}");
    let window = windows[0].key.clone();
    assert_eq!(
        world.automate("state", json!({"of": "window"})).unwrap()["view"],
        "Home"
    );

    world.daemon.emit(AsksUpdatedMessage {
        profile_id: ProfileID::new("work"),
        asks: vec![super::asks::ask(
            "a-home",
            "s-a",
            "Notes",
            5,
            vec![super::asks::question(
                "q1",
                "one",
                &format!("Check [the prompt]({OVER_TILES})?"),
                &["Yes", "No"],
            )],
        )],
        ..AsksUpdatedMessage::new()
    });
    world.settle();
    super::asks::open_sheet(&mut world);
    let shows_before = world.daemon.sent_of("desktop_show_leaf").len();

    world.gesture(|app| app.hold(command_shift()));
    world.gesture(|app| app.click(Target::key(OVER_TILES)));
    world.gesture(|app| app.hold(Mods::default()));
    world.settle();

    assert_eq!(stored(&world), [OVER_TILES]);
    assert_eq!(
        world.automate("state", json!({"of": "window"})).unwrap()["view"],
        "Home",
        "main window stays on Home"
    );
    assert_eq!(
        world.daemon.sent_of("desktop_show_leaf").len(),
        shows_before,
        "popped-out tile does not request desktop_show_leaf"
    );
    assert_eq!(
        world.keyboard_window(),
        Some(window.as_str()),
        "popped-out tile window receives focus"
    );
    assert!(world.screen().find(Target::key("asks.ask")).is_some());
    assert!(!world.runtime().animating);
}

#[test]
fn a_popped_out_browser_retries_placement_until_its_window_is_adopted() {
    let engine = Engine::default();
    engine.refuse_tile_place.set(true);
    browser::use_host(Box::new(Scripted(engine.clone())));
    let mut world = World::start_sized(daemon(popped_out(START)), (1600.0, 900.0));
    world.open_desktop();
    let window = world.tile_windows()[0].key.clone();

    assert_eq!(
        engine.shown(),
        None,
        "unadopted window placement is not cached"
    );

    engine.refuse_tile_place.set(false);
    world.gesture(|app| app.update(|_, _| {}));
    world.settle();

    let shown = engine
        .shown()
        .expect("page places once its tile window is adopted");
    assert_eq!(shown.window.as_deref(), Some(window.as_str()));
    assert_eq!(tile_address(&world, &window), START);
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn step_tab_ignores_home_and_popped_out_tiles_in_the_main_window_and_steps_a_non_default_browser_tile()
 {
    let (mut world, engine, window) = start_popped_out(START);
    page_says(&mut world, tabs(&[START, OTHER], 0));
    engine.take();

    press(&mut world, Action::BrowserNextTab);
    assert!(
        !engine
            .take()
            .iter()
            .any(|asked| matches!(asked, Asked::SelectTab(_))),
        "main window ignores popped-out browser tile"
    );

    world.tile_gesture(&window, |app| app.key(chord_of(Action::BrowserNextTab)));
    assert!(
        engine.take().contains(&Asked::SelectTab(1)),
        "tile window steps its own browser tabs"
    );
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());

    const CUSTOM_TILE: &str = "browser-custom";
    let custom_page = PageId::Tile(TileKey {
        desktop: DESKTOP.into(),
        tile: CUSTOM_TILE.into(),
    });
    let mut custom = tile(CUSTOM_TILE, "browser");
    custom["tile_params"] = json!(START);
    let (mut world, engine) = start_on(daemon(row(vec![pane("a"), custom])));
    page_says(
        &mut world,
        Heard::Tabs {
            page: custom_page.clone(),
            tabs: vec![
                Tab {
                    id: "t1".into(),
                    title: "One".into(),
                    url: START.into(),
                    name: String::new(),
                    pinned: false,
                },
                Tab {
                    id: "t2".into(),
                    title: "Two".into(),
                    url: OTHER.into(),
                    name: String::new(),
                    pinned: false,
                },
            ],
            shown: 0,
            agents: 0,
        },
    );
    let before = engine.of(&custom_page).len();
    press(&mut world, Action::BrowserNextTab);
    assert_eq!(
        &engine.of(&custom_page)[before..],
        &[Asked::SelectTab(1)],
        "non-default browser tile ID steps tabs on desktop"
    );

    world.gesture(|app| app.click(Target::key("sidebar.home")));
    assert_eq!(
        world.automate("state", json!({"of": "window"})).unwrap()["view"],
        "Home"
    );
    let on_home = engine.of(&custom_page).len();
    press(&mut world, Action::BrowserNextTab);
    press(&mut world, Action::BrowserPreviousTab);
    assert_eq!(
        engine.of(&custom_page).len(),
        on_home,
        "step_tab is ignored on View::Home"
    );
    rest(&mut world);
}

/// Types over the address field's text and presses Enter.
pub(super) fn enter_address(world: &mut World, typed: &str) {
    world.gesture(|app| app.click(Target::key(address_key())));
    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.type_text(typed));
    key(world, Key::Enter, Mods::default());
}

fn google(words: &str) -> Entered {
    Entered::Search(format!("https://www.google.com/search?q={words}"))
}

#[test]
fn enter_in_the_address_field_opens_an_address_and_searches_for_anything_else() {
    let (mut world, engine) = start(START);
    engine.take();
    for (typed, goes) in [
        ("bliss.co", "https://bliss.co"),
        (
            "capital of peru & chile",
            "https://www.google.com/search?q=capital%20of%20peru%20%26%20chile",
        ),
    ] {
        enter_address(&mut world, typed);
        let gone = (engine.take().into_iter())
            .filter(|asked| matches!(asked, Asked::Navigate(_)))
            .collect::<Vec<_>>();
        assert_eq!(gone, [Asked::Navigate(goes.into())], "{typed}");
        assert_eq!(address(&world), goes);
    }

    for (typed, url) in [
        ("https://bliss.co/a?b=c#d", "https://bliss.co/a?b=c#d"),
        ("HTTP://bliss.co", "http://bliss.co"),
        ("http:foo", "http://foo"),
        ("  bliss.co  ", "https://bliss.co"),
        ("bliss.co.", "https://bliss.co."),
        ("bliss.co/docs", "https://bliss.co/docs"),
        ("bliss.co?q=1", "https://bliss.co?q=1"),
        ("bliss.co:8443", "https://bliss.co:8443"),
        ("münchen.de", "https://münchen.de"),
        ("हिन्दी.com", "https://हिन्दी.com"),
        ("github.io", "https://github.io"),
        ("bbc.co.uk", "https://bbc.co.uk"),
        ("readme.md", "https://readme.md"),
        (
            "en.wikipedia.org/wiki/Jim Beam",
            "https://en.wikipedia.org/wiki/Jim%20Beam",
        ),
        ("http://foo/bar baz", "http://foo/bar%20baz"),
        ("user:pass@foo.com", "https://user:pass@foo.com"),
        ("localhost", "http://localhost"),
        ("localhost:3000", "http://localhost:3000"),
        ("app.localhost:3000/x", "http://app.localhost:3000/x"),
        ("127.0.0.1", "http://127.0.0.1"),
        ("192.168.1.1", "http://192.168.1.1"),
        ("10.0.0.1:8080/admin", "http://10.0.0.1:8080/admin"),
        ("[2001:db8::1]:3000", "http://[2001:db8::1]:3000"),
        ("foo:81", "http://foo:81"),
        ("foo/", "http://foo/"),
        ("foo/bar/", "http://foo/bar/"),
        ("foo/path?query", "http://foo/path?query"),
        ("printer.local", "http://printer.local"),
        ("foo.test", "http://foo.test"),
    ] {
        assert_eq!(
            browser::entered(typed),
            Entered::Open(url.into()),
            "{typed}"
        );
    }
    for (typed, words) in [
        ("weather", "weather"),
        ("test", "test"),
        ("node.js", "node.js"),
        ("browser.tabs.closeButtons", "browser.tabs.closeButtons"),
        ("and/or", "and%2For"),
        ("foo/bar baz", "foo%2Fbar%20baz"),
        ("what is bliss.co", "what%20is%20bliss.co"),
        ("bliss.co pricing", "bliss.co%20pricing"),
        ("see https://bliss.co/a", "see%20https%3A%2F%2Fbliss.co%2Fa"),
        (
            "see https://medium.com/@author",
            "see%20https%3A%2F%2Fmedium.com%2F%40author",
        ),
        (
            "see https://localhost:3000/@vite/client",
            "see%20https%3A%2F%2Flocalhost%3A3000%2F%40vite%2Fclient",
        ),
        (
            "see https://[::1]:3000/@vite/client",
            "see%20https%3A%2F%2F%5B%3A%3A1%5D%3A3000%2F%40vite%2Fclient",
        ),
        ("site:medium.com/@author", "site%3Amedium.com%2F%40author"),
        (
            "https://bliss.co is down",
            "https%3A%2F%2Fbliss.co%20is%20down",
        ),
        ("site:bliss.co", "site%3Abliss.co"),
        ("site:bliss.co @name", "site%3Abliss.co%20%40name"),
        ("note: buy milk", "note%3A%20buy%20milk"),
        ("data: what is it", "data%3A%20what%20is%20it"),
        ("erika@bliss.co", "erika%40bliss.co"),
        ("bliss.co:abc", "bliss.co%3Aabc"),
        ("bliss.co:123456", "bliss.co%3A123456"),
        ("co.uk", "co.uk"),
        (".example", ".example"),
        ("foo.invalid", "foo.invalid"),
        ("c++", "c%2B%2B"),
        ("3.14", "3.14"),
        ("1.2/45", "1.2%2F45"),
        ("10:30", "10%3A30"),
        ("192.168.0.256", "192.168.0.256"),
        ("l'été à Paris", "l%27%C3%A9t%C3%A9%20%C3%A0%20Paris"),
        ("?bliss.co", "bliss.co"),
    ] {
        assert_eq!(browser::entered(typed), google(words), "{typed}");
    }
    for typed in [
        "https://user:pa#ss@bliss.co",
        "https://user:pa?ss@bliss.co",
        "https://user:pa/ss@bliss.co",
        "https:///user:pass@bliss.co:99999",
        "https:/user:pass@bliss.co:99999",
        "https://user:pass@bliss.co:99999",
        "https://:pass@bliss.co:99999",
        "https://token:@bliss.co:99999",
        "https://ghp_1234567890abcdef@github.com:99999",
        "user:pass@bliss.co:99999",
        "user:pa/ss@bliss.co",
        ":pass@bliss.co:99999",
        "token:@bliss.co:99999",
        "git clone https://user:pass@bliss.co/repo",
        "git clone https://ghp_1234567890abcdef@github.com/org/repo",
        "git clone https:///ghp_1234567890abcdef@github.com/org/repo",
        "DATABASE_URL=postgres://user:pass@db/app",
        "DATABASE_URL=postgres://user:pa/ss@db/app",
        "REDIS_URL=redis://:mysecret@redis.internal:6379",
        "REDIS_URL=redis://:my/secret@redis.internal:6379",
        "curl https://sk_live_secret:@api.stripe.com/v1/charges",
        "?user:pass@bliss.co",
        "/Users/someone/notes.txt",
        "~/notes.txt",
        "file:///etc/hosts",
        "javascript:alert(1)",
        "data:text/html,hi",
        "https://",
    ] {
        let refused = matches!(browser::entered(typed), Entered::Refused(_));
        assert!(refused, "{typed} is neither opened nor searched for");
    }
}

#[test]
fn go_to_address_refuses_non_web_schemes_and_hostless_urls_with_a_notice() {
    let (mut world, engine) = start(START);
    engine.take();

    for (typed, expected_notice) in [
        (
            "file:///etc/hosts",
            "only http and https browser URLs are supported",
        ),
        (
            "javascript:alert(1)",
            "only http and https browser URLs are supported",
        ),
        ("https://", "url host is required"),
    ] {
        enter_address(&mut world, typed);

        assert!(
            !engine
                .take()
                .iter()
                .any(|asked| matches!(asked, Asked::Navigate(_))),
            "{typed} must not navigate"
        );
        assert!(
            stored(&world).is_empty(),
            "{typed} must not be stored to daemon"
        );
        assert!(
            notice(&world).is_some_and(|text| text.contains(expected_notice)),
            "{typed} notice = {:?}",
            notice(&world)
        );
    }

    ask(
        &mut world,
        "nav-empty-host",
        "navigate",
        json!({"url": "https://"}),
    );
    assert_eq!(
        result(&world, "nav-empty-host"),
        Some(failed("nav-empty-host", "url host is required"))
    );

    assert!(browser::validate_web_url("http://[::1]:3000/a").is_ok());
    assert!(browser::validate_web_url("https://example.com:8443/x").is_ok());
    assert!(browser::validate_web_url("https:///path").is_err());
    assert!(browser::validate_web_url("https://:8080").is_err());
    world.advance(Duration::from_secs(7));
    assert!(world.runtime_is_at_rest());
}

fn frame_window() -> Heard {
    Heard::FrameWindow {
        tile: TileKey {
            desktop: DESKTOP.into(),
            tile: TILE.into(),
        },
        url: OTHER.into(),
        opener_url: Some(START.into()),
    }
}

#[test]
fn a_frames_new_window_opens_a_tab_behind_the_page_and_a_flood_of_them_stops_at_the_limit() {
    let (mut world, engine) = start(START);
    engine.take();

    page_says(&mut world, frame_window());
    assert_eq!(engine.take(), vec![Asked::OpenTab(OTHER.into())]);
    assert_eq!(
        engine.take_tab_openers(),
        vec![(OTHER.into(), Some(START.into()))]
    );
    page_says(&mut world, tabs(&[START, OTHER], 0));
    assert_eq!(address(&world), START, "the page stays where it is");
    engine.take();

    for _ in 0..1000 {
        browser::hear(frame_window());
    }
    world.gesture(|app| app.update(|_, _| {}));
    assert_eq!(
        engine.take(),
        vec![Asked::OpenTab(OTHER.into()); browser::FRAME_TAB_LIMIT - 2],
        "one press's worth of requests fills the tile up to the limit"
    );
    engine.take_tab_openers();

    page_says(
        &mut world,
        Heard::OpenTab {
            page: page_id(),
            url: OTHER.into(),
            opener_url: Some(START.into()),
        },
    );
    assert_eq!(
        engine.take(),
        vec![Asked::OpenTab(OTHER.into())],
        "the person's own command-click still opens a tab"
    );
    assert_eq!(
        engine.take_tab_openers(),
        vec![(OTHER.into(), Some(START.into()))]
    );
}

#[test]
fn a_newly_opened_background_tab_reports_its_requested_url_before_webkit_navigates() {
    assert_eq!(browser::tab_url(None, OTHER), OTHER);
    assert_eq!(browser::tab_url(Some(""), OTHER), OTHER);
    assert_eq!(browser::tab_url(Some("about:blank"), OTHER), OTHER);
    assert_eq!(
        browser::tab_url(Some("https://loaded.example/"), OTHER),
        "https://loaded.example/"
    );

    let (mut world, engine, window) = start_popped_out(START);
    engine.take();
    page_says(
        &mut world,
        Heard::OpenTab {
            page: page_id(),
            url: OTHER.into(),
            opener_url: None,
        },
    );
    assert_eq!(engine.take(), vec![Asked::OpenTab(OTHER.into())]);

    let initial_tabs = Heard::Tabs {
        page: page_id(),
        tabs: vec![
            Tab {
                id: "t1".into(),
                title: "Start".into(),
                url: START.into(),
                name: String::new(),
                pinned: false,
            },
            Tab {
                id: "t2".into(),
                title: String::new(),
                url: browser::tab_url(None, OTHER),
                name: String::new(),
                pinned: false,
            },
        ],
        shown: 0,
        agents: 0,
    };
    page_says(&mut world, initial_tabs.clone());
    let behind = world
        .tile_screen(&window)
        .find(Target::key(format!("{}.1", strip_key())))
        .expect("background tab shows in the strip");
    assert_eq!(
        behind.name.as_deref(),
        Some(OTHER),
        "a newly opened background tab uses its requested URL as its label"
    );

    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
    let tile_commits = world.tile_runtime(&window).stats.commits;
    page_says(&mut world, initial_tabs);
    assert_eq!(
        world.tile_runtime(&window).stats.commits,
        tile_commits,
        "identical tabs heard again does not redraw the popped-out tile window"
    );
}

/// The engine telling its tabs with `""` for an empty one, the shown one's index, and the index
/// of the one agents act on.
fn tabs_with_empty(urls: &[&str], shown: usize, agents: usize) -> Heard {
    let mut tabs = tabs_at(urls);
    for tab in tabs.iter_mut().filter(|tab| tab.url.is_empty()) {
        tab.title = String::new();
    }
    Heard::Tabs {
        page: page_id(),
        tabs,
        shown,
        agents,
    }
}

pub(super) fn address_key() -> String {
    format!("tile.{TILE}.address.{DESKTOP}")
}

fn opens_new_tab(asked: Vec<Asked>) -> bool {
    tab_asks(asked) == [Asked::OpenTab(String::new()), Asked::SelectTab(1)]
}

fn launcher_shows(world: &World) -> bool {
    world.screen().find(Target::role("dialog")).is_some()
}

#[test]
fn the_new_tab_key_opens_an_empty_tab_from_the_browser_tile_and_a_terminal_everywhere_else() {
    type Take = fn(&mut World);
    let from_the_tile: [(&str, Take); 3] = [
        ("page", |world| {
            page_says(world, Heard::Focused { page: page_id() });
            arrange(world, desktop_on(with_browser(START), 2, TILE));
        }),
        ("address", |world| {
            world.gesture(|app| app.click(Target::key(address_key())));
        }),
        ("strip", |world| {
            page_says(world, tabs(&[START, OTHER], 0));
            world.gesture(|app| app.click(Target::key(format!("{}.0", strip_key()))));
        }),
    ];
    for (place, take_keys) in from_the_tile {
        let (mut world, engine) = start(START);
        take_keys(&mut world);
        engine.take();
        assert!(browser::claims_key(&chord_of(Action::BrowserNewTab)));
        press(&mut world, Action::BrowserNewTab);
        let asked = tab_asks(engine.take());
        assert_eq!(
            asked.first(),
            Some(&Asked::OpenTab(String::new())),
            "{place}"
        );
        assert!(
            matches!(asked[1..], [Asked::SelectTab(_)]),
            "{place}: {asked:?}"
        );
        assert_eq!(focused(&world), Some(address_key()), "{place}");
        assert!(!launcher_shows(&world), "{place}");
        assert_eq!(shortcut_records(&world), ["browser.newTab"], "{place}");
    }

    let (mut world, engine) = start(START);
    world.gesture(|app| app.click(Target::key("tile.a")));
    engine.take();
    press(&mut world, Action::SessionNewTerminal);
    assert!(tab_asks(engine.take()).is_empty());
    assert!(launcher_shows(&world), "{}", world.screen());
    assert_eq!(shortcut_records(&world), ["session.newTerminal"]);
}

#[test]
fn the_new_tab_and_new_terminal_keys_each_follow_their_own_setting() {
    let rebound = |action: &str| {
        format!(
            r#"{{"version":1,"overrides":{{"{action}":{{"key":"y","meta":true,"shift":true}}}}}}"#
        )
    };
    let new_key = key_event(&rune::Chord::parse("mod+shift+y").unwrap());
    let shared = chord_of(Action::BrowserNewTab);
    for (action, tab_key, terminal_key) in [
        ("browser.newTab", &new_key, &shared),
        ("session.newTerminal", &shared, &new_key),
    ] {
        let setting = rebound(action);
        let start = || {
            start_on(daemon_with(
                with_browser(START),
                &[("keybindings_config", setting.as_str())],
            ))
        };
        let (mut world, engine) = start();
        world.gesture(|app| app.click(Target::key(address_key())));
        engine.take();
        world.gesture(|app| app.key(tab_key.clone()));
        assert!(opens_new_tab(engine.take()), "{action}");

        let (mut world, engine) = start();
        world.gesture(|app| app.click(Target::key(address_key())));
        engine.take();
        world.gesture(|app| app.key(terminal_key.clone()));
        assert!(tab_asks(engine.take()).is_empty(), "{action}");
        assert!(launcher_shows(&world), "{action}");

        let (mut world, engine) = start();
        world.gesture(|app| app.click(Target::key("tile.a")));
        engine.take();
        world.gesture(|app| app.key(tab_key.clone()));
        assert!(tab_asks(engine.take()).is_empty(), "{action}");
        assert!(!launcher_shows(&world), "{action}");
    }
}

#[test]
fn the_new_tab_button_of_a_page_with_one_tab_shows_an_empty_tab_that_loads_the_typed_address() {
    let (mut world, engine) = start(START);
    engine.take();
    assert!(world.screen().find(Target::key(strip_key())).is_none());
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.new-tab"))));
    assert!(opens_new_tab(engine.take()));
    page_says(&mut world, tabs_with_empty(&[START, ""], 1, 0));

    let named = |world: &World, index: usize| {
        let tab = Target::key(format!("{}.{index}", strip_key()));
        world.screen().find(tab).and_then(|tab| tab.name)
    };
    assert_eq!(named(&world, 1).as_deref(), Some("New tab"));
    assert_eq!(address(&world), "");
    assert_eq!(star(&world), None, "an empty tab has no page to star");
    assert_eq!(focused(&world), Some(address_key()));
    assert_eq!(
        engine.shown(),
        None,
        "the tile's background shows, not a page"
    );
    assert!(stored(&world).is_empty(), "a restart drops the empty tab");

    engine.take();
    press(&mut world, Action::BrowserNewTab);
    assert!(
        tab_asks(engine.take()).is_empty(),
        "one empty tab is enough"
    );

    key(&mut world, Key::Escape, Mods::default());
    assert!(tab_asks(engine.take()).is_empty(), "Escape keeps the tabs");
    assert_eq!(named(&world, 0), Some(format!("Title of {START}")));

    world.gesture(|app| app.click(Target::key(address_key())));
    world.gesture(|app| app.type_text("other.example/"));
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(tab_asks(engine.take()), [Asked::Navigate(OTHER.into())]);
    page_says(&mut world, tabs(&[START, OTHER], 1));
    assert_eq!(address(&world), OTHER);
    assert!(engine.shown().is_some(), "the page shows again");
    let (told, shown) = told_tabs(&world).expect("the new tab is stored");
    assert_eq!((told.len(), shown), (2, 1));
    rest(&mut world);
}

#[test]
fn closing_an_empty_tab_leaves_the_others_and_closing_the_last_web_tab_leaves_a_tile_without_an_address()
 {
    let (mut world, engine) = start(START);
    page_says(&mut world, Heard::Focused { page: page_id() });
    arrange(&mut world, desktop_on(with_browser(START), 2, TILE));
    press(&mut world, Action::BrowserNewTab);
    page_says(&mut world, tabs_with_empty(&[START, ""], 1, 0));
    engine.take();

    press(&mut world, Action::SessionClose);
    assert_eq!(tab_asks(engine.take()), [Asked::CloseTab(1)]);
    page_says(&mut world, tabs(&[START], 0));
    assert!(world.daemon.sent_of("desktop_remove_leaf").is_empty());
    assert!(stored(&world).is_empty(), "the stored page never changed");

    page_says(&mut world, tabs_with_empty(&[START, ""], 0, 0));
    press(&mut world, Action::SessionClose);
    assert_eq!(tab_asks(engine.take()), [Asked::CloseTab(0)]);
    page_says(&mut world, tabs_with_empty(&[""], 0, 0));
    assert_eq!(
        stored(&world),
        [""],
        "a restart does not bring the closed page back"
    );
    arrange(&mut world, desktop_on(with_browser(""), 3, TILE));
    assert_eq!(tab_asks(engine.take()), [Asked::Close]);
    assert_eq!(address(&world), "");

    press(&mut world, Action::SessionClose);
    assert_eq!(world.daemon.sent_of("desktop_remove_leaf").len(), 1);
    rest(&mut world);
}

#[test]
fn agents_act_on_the_web_tab_behind_the_persons_empty_tab() {
    let (mut world, engine) = start(START);
    page_says(&mut world, tabs(&[START, OTHER], 1));
    ask(
        &mut world,
        "waits",
        "wait_for",
        json!({"using": "css", "value": "h1", "timeout": 60_000}),
    );
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.new-tab"))));
    page_says(&mut world, tabs_with_empty(&[START, OTHER, ""], 2, 1));
    world.gesture(|app| app.type_text("half typed"));
    engine.take();
    assert_eq!(result(&world, "waits"), None, "the wait goes on");
    let (told, shown) = told_tabs(&world).expect("the two web tabs are stored");
    assert_eq!((told.len(), shown), (2, 1));

    ask(&mut world, "reads", "snapshot", json!({}));
    assert_eq!(engine.controls().len(), 1);
    ask(&mut world, "again", "reload", json!({}));
    ask(&mut world, "goes", "navigate", json!({"url": THIRD}));
    let behind = |asked: &Asked| matches!(asked, Asked::ReloadBehind | Asked::NavigateBehind(..));
    let asked: Vec<_> = engine.take().into_iter().filter(behind).collect();
    assert_eq!(
        asked,
        [Asked::ReloadBehind, Asked::NavigateBehind(1, THIRD.into())]
    );

    lay_out(
        &mut world,
        row(vec![
            pane("a"),
            browser_with_tabs(&[START, "https://opened.example/"], 1),
        ]),
        2,
    );
    assert!(
        (engine.take()).contains(&Asked::NavigateBehind(1, "https://opened.example/".into())),
        "an address an agent's open stores loads behind the empty tab too"
    );
    assert_eq!(address(&world), "half typed");
    assert_eq!(focused(&world), Some(address_key()));
}

#[test]
fn agents_verbs_stay_on_the_last_web_tab_shown_while_an_empty_one_shows() {
    let page = page_id();
    let tabs = [(7, false), (8, false), (9, true)].map(|(id, empty)| Followed {
        id,
        empty,
        pinned: false,
    });
    assert_eq!(browser::follow_shown_tab(&page, &tabs, 0), 0);
    assert_eq!(browser::follow_shown_tab(&page, &tabs, 2), 0);
    assert_eq!(browser::follow_shown_tab(&page, &tabs[1..], 1), 0);
    assert_eq!(browser::follow_shown_tab(&page, &tabs[2..], 0), 0);
}

#[test]
fn agents_verbs_follow_the_shown_tab_when_it_is_pinned_and_links_keep_the_last_unpinned_one() {
    let page = page_id();
    let mut tabs =
        [(1, true), (2, true), (3, false), (4, false), (5, false)].map(|(id, pinned)| Followed {
            id,
            empty: false,
            pinned,
        });
    let follow = |tabs: &[Followed], shown| {
        let agents = browser::follow_shown_tab(&page, tabs, shown);
        (agents, browser::links_tab(&page, tabs, shown))
    };
    assert_eq!(follow(&tabs, 1), (1, Some(2)), "links take the nearest");
    assert_eq!(follow(&tabs, 4), (4, Some(4)));
    assert_eq!(follow(&tabs, 0), (0, Some(4)), "links stay on the last");
    assert_eq!(follow(&tabs[..2], 1), (1, None), "every tab is pinned");
    tabs[2].empty = true;
    assert_eq!(follow(&tabs[..3], 0), (0, None));
    assert_eq!(follow(&tabs[..3], 2), (0, None), "behind the empty tab");
}

#[test]
fn a_pinned_tab_moves_behind_the_other_pinned_ones_and_the_shown_tab_stays_shown() {
    for shown in 0..4 {
        for index in 0..4 {
            for pinned in [false, true] {
                let mut tabs = vec![("a", true), ("b", true), ("c", false), ("d", false)];
                let (was, moved) = (tabs[shown].0, tabs[index].0);
                tabs[index].1 = pinned;
                let mut now = shown;
                browser::move_behind_pinned(&mut tabs, &mut now, index, |tab| tab.1);
                assert_eq!(tabs[now].0, was, "{shown} {index} {pinned}");
                assert!(tabs.is_sorted_by_key(|tab| !tab.1), "{tabs:?}");
                let last_pinned = tabs.iter().rfind(|tab| tab.1).map(|tab| tab.0);
                assert!(!pinned || last_pinned == Some(moved), "{tabs:?}");
            }
        }
    }
}

const MAIL: &str = "https://mail.example/";

/// A browser tile whose page at [`MAIL`] is its only tab, pinned with the tile's own button.
fn start_pinned() -> (World, Engine) {
    let (mut world, engine) = start(MAIL);
    page_says(&mut world, Heard::Focused { page: page_id() });
    arrange(&mut world, desktop_on(with_browser(MAIL), 2, TILE));
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.pin-tab"))));
    assert!(engine.take().contains(&Asked::PinTab(0, true)));
    engine_tells(&mut world);
    (world, engine)
}

/// The addresses of the page's tabs, `*` before a pinned one, and the shown one's index.
fn open_tabs() -> (Vec<String>, usize) {
    let open = OPEN.with_borrow(|open| open[&page_id()].clone());
    let tabs = (open.tabs.iter())
        .map(|tab| format!("{}{}", if tab.pinned { "*" } else { "" }, tab.url))
        .collect();
    (tabs, open.shown)
}

fn holds(tabs: &[&str], shown: usize) -> (Vec<String>, usize) {
    (tabs.iter().map(|&tab| tab.to_owned()).collect(), shown)
}

/// The tile as the daemon keeps it after the last tabs the window stored.
fn stored_layout(world: &World) -> Value {
    let last = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
    let shown = last["tile_tab_shown"].as_u64().unwrap() as usize;
    let mut browser = browser_at(last["tile_tabs"][shown]["url"].as_str().unwrap());
    browser["tabs"] = last["tile_tabs"].clone();
    browser["tab_shown"] = json!(shown);
    browser
}

/// The daemon storing an open of `url`, as it does before it asks the window to navigate.
fn daemon_opens(world: &mut World, revision: i64, tabs: &[(&str, &str, bool)], shown: usize) {
    let mut browser = browser_at(tabs[shown].1);
    browser["tabs"] = json!(
        (tabs.iter())
            .map(|(id, url, pinned)| json!({"id": id, "url": url, "pinned": pinned}))
            .collect::<Vec<_>>()
    );
    browser["tab_shown"] = json!(shown);
    arrange(
        world,
        desktop_on(row(vec![pane("a"), browser]), revision, TILE),
    );
}

fn assert_on_whole_points(at: &Placement, area: [f32; 4]) {
    let edges = |[x, y, w, h]: [f32; 4]| [x, y, x + w, y + h];
    for rect in [at.frame, at.visible] {
        for (drawn, laid_out) in edges(rect).into_iter().zip(edges(area)) {
            assert_eq!(drawn.fract(), 0.0, "{at:?} for {area:?}");
            assert!((drawn - laid_out).abs() <= 0.501, "{at:?} for {area:?}");
        }
    }
}

#[test]
fn a_page_sits_on_the_whole_points_nearest_its_area_at_any_window_size_and_text_scale() {
    for (setting, scale) in [("1", 1.0), ("1.1", 1.1)] {
        let settings = [("uiScale", setting)];
        let (mut world, engine) = start_on(daemon_with(with_browser(START), &settings));
        for height in [900.0, 899.7, 899.4] {
            world.resize((1600.3, height));
            let area = page_rect(&world).map(|v| v * scale);
            assert_on_whole_points(&engine.shown().expect("the page shows"), area);
        }

        let (world, engine) = start_on(daemon_with(popped_out(START), &settings));
        let window = world.tile_windows()[0].key.clone();
        let area = area_in(world.tile_runtime(&window)).map(|v| v * scale);
        assert_on_whole_points(&engine.shown().expect("the page shows"), area);
    }
}

#[test]
fn an_only_tab_pins_by_button_key_and_strip_and_keeps_its_strip_and_its_stored_tab() {
    let (mut world, engine) = start_pinned();
    let pin_of = |world: &World| {
        let pin = Target::key(format!("{}.0.pin", strip_key()));
        world.screen().find(pin).and_then(|pin| pin.name)
    };
    assert_eq!(pin_of(&world).as_deref(), Some("Unpin tab"));
    let header_pin = Target::key(format!("tile.{TILE}.pin-tab"));
    assert!(world.screen().find(header_pin.clone()).is_none());
    let last = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
    assert_eq!(last["tile_tabs"].as_array().map(Vec::len), Some(1));
    assert_eq!(last["tile_tabs"][0]["pinned"], json!(true));
    assert_eq!(last["tile_tabs"][0]["url"], json!(MAIL));

    press(&mut world, Action::BrowserTogglePin);
    assert!(engine.take().contains(&Asked::PinTab(0, false)));
    engine_tells(&mut world);
    assert!(world.screen().find(Target::key(strip_key())).is_none());
    assert!(world.screen().find(header_pin).is_some());
    let last = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
    assert_eq!(last["tile_tabs"][0]["pinned"], Value::Null);

    press(&mut world, Action::BrowserTogglePin);
    engine_tells(&mut world);
    world.gesture(|app| app.click(Target::key(format!("{}.0.pin", strip_key()))));
    assert_eq!(open_tabs(), holds(&[MAIL], 0), "the strip's pin unpins");
    engine_tells(&mut world);
    rest(&mut world);
}

#[test]
fn a_pinned_tab_follows_its_own_page_and_comes_back_alone_after_a_restart() {
    let (mut world, _engine) = start_pinned();
    let inbox = "https://mail.example/#inbox/1";
    with_open(&page_id(), |open| open.tabs[0].url = inbox.into());
    engine_tells(&mut world);
    let last = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
    assert_eq!(last["tile_params"], Value::Null, "the pin is stored too");
    assert_eq!(last["tile_tabs"][0]["url"], json!(inbox));
    let tree = row(vec![pane("a"), stored_layout(&world)]);
    drop(world);

    let (mut world, engine) = start_on(daemon(tree));
    let asked = tab_asks(engine.take());
    assert_eq!(asked, [Asked::Open(inbox.into())]);
    assert_eq!(open_tabs(), holds(&[&format!("*{inbox}")], 0));
    engine_tells(&mut world);
    assert!(world.screen().find(Target::key(strip_key())).is_some());
    assert_eq!(tab_rows(&world, DESKTOP).0, Vec::<String>::new());
    assert!(world.screen().find(fold_button(DESKTOP)).is_none());
    rest(&mut world);
}

fn strip_tab(index: usize) -> Target {
    Target::key(format!("{}.{index}", strip_key()))
}

fn name_field() -> Target {
    Target::key(format!("tile.{TILE}.name.{DESKTOP}"))
}

fn picks_in_the_menu_of(world: &mut World, target: Target, item: &str) {
    world.gesture(|app| app.right_click(target));
    let menu = world.runtime().popup_menu().expect("a menu is open");
    assert!(menu.find(item).is_some(), "the menu offers {item}");
    world.gesture(|app| app.runtime.resolve_popup(Some(item)).unwrap());
}

/// Types `name` over the name in the field, which opens with the name selected.
fn names_it(world: &mut World, name: &str) {
    assert!(world.screen().find(name_field()).is_some());
    if name.is_empty() {
        key(world, Key::Backspace, Mods::default());
    } else {
        world.gesture(|app| app.type_text(name));
    }
    key(world, Key::Enter, Mods::default());
    assert!(world.screen().find(name_field()).is_none());
}

fn name_shown(world: &World, target: Target) -> Option<String> {
    world.screen().find(target).and_then(|shown| shown.name)
}

fn page_is_titled(world: &mut World, title: &str) {
    with_open(&page_id(), |open| open.tabs[0].title = title.into());
    engine_tells(world);
}

#[test]
fn a_renamed_pinned_tab_keeps_its_name_and_stands_small_until_it_is_unpinned() {
    let (mut world, _engine) = start_pinned();
    page_is_titled(&mut world, "Inbox of everything - Mail");
    let named = |world: &World| name_shown(world, strip_tab(0));
    let stored_name = |world: &World| {
        let last = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
        last["tile_tabs"][0]["name"].clone()
    };
    let wide = world.rect(&format!("{}.0", strip_key()))[2];
    assert_eq!(stored_name(&world), Value::Null);

    picks_in_the_menu_of(&mut world, strip_tab(0), "rename");
    names_it(&mut world, "📬");
    engine_tells(&mut world);
    assert_eq!(named(&world).as_deref(), Some("📬"));
    assert_eq!(stored_name(&world), json!("📬"), "a rename alone is stored");
    let small = world.rect(&format!("{}.0", strip_key()));
    assert!(small[2] < 48.0 && small[2] < wide / 3.0, "{small:?}");
    assert!(small[2] >= 32.0 && small[3] >= 24.0, "{small:?}");
    rest(&mut world);

    page_is_titled(&mut world, "(3) Inbox");
    with_open(&page_id(), |open| open.tabs[0].url = OTHER.into());
    engine_tells(&mut world);
    assert_eq!(named(&world).as_deref(), Some("📬"));
    let mut layout = stored_layout(&world);
    let id = layout["tabs"][0]["id"].as_str().unwrap().to_owned();
    let other = json!({"id": "tab-other", "url": THIRD});
    layout["tabs"].as_array_mut().unwrap().push(other);
    let tree = row(vec![pane("a"), layout]);
    drop(world);

    let (mut world, _engine) = start_on(daemon(tree));
    engine_tells(&mut world);
    assert_eq!(named(&world).as_deref(), Some("📬"), "after a restart");
    let in_the_sidebar = Target::key(tab_row_key(DESKTOP, &id));
    let row = name_shown(&world, in_the_sidebar);
    assert_eq!(row.as_deref(), Some("Show pinned tab 📬"));

    picks_in_the_menu_of(&mut world, strip_tab(0), "rename");
    names_it(&mut world, "");
    engine_tells(&mut world);
    page_is_titled(&mut world, "Inbox");
    assert_eq!(named(&world).as_deref(), Some("Inbox"));
    assert_eq!(stored_name(&world), Value::Null);

    world.gesture(|app| {
        app.click(strip_tab(0));
        app.click(strip_tab(0));
    });
    names_it(&mut world, "Mail");
    engine_tells(&mut world);
    assert_eq!(named(&world).as_deref(), Some("Mail"));

    picks_in_the_menu_of(&mut world, strip_tab(0), "unpin");
    engine_tells(&mut world);
    assert_eq!(open_tabs(), holds(&[OTHER, THIRD], 0));
    assert_eq!(
        stored_name(&world),
        Value::Null,
        "the name goes with the pin"
    );
    rest(&mut world);
}

#[test]
fn escape_leaves_a_name_as_it_was_and_going_to_another_field_saves_it() {
    let (mut world, _engine) = start_pinned();
    page_is_titled(&mut world, "Inbox");
    let named = |world: &World| name_shown(world, strip_tab(0));

    picks_in_the_menu_of(&mut world, strip_tab(0), "rename");
    world.gesture(|app| app.type_text("Wrong"));
    key(&mut world, Key::Escape, Mods::default());
    assert!(world.screen().find(name_field()).is_none());
    engine_tells(&mut world);
    assert_eq!(named(&world).as_deref(), Some("Inbox"));

    picks_in_the_menu_of(&mut world, strip_tab(0), "rename");
    world.gesture(|app| {
        app.runtime
            .ime(rune::Ime::Preedit("´".into(), None, Vec::new()))
    });
    key(&mut world, Key::Escape, Mods::default());
    assert!(
        world.screen().find(name_field()).is_some(),
        "Esc while an accent is composed leaves the field open"
    );
    world.gesture(|app| app.runtime.ime(rune::Ime::Commit("é".into())));
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.address.{DESKTOP}"))));
    assert!(world.screen().find(name_field()).is_none());
    engine_tells(&mut world);
    assert_eq!(named(&world).as_deref(), Some("é"));
}

#[test]
fn a_right_click_in_the_name_field_pastes_into_the_name_being_typed() {
    let (mut world, _engine) = start_pinned();
    picks_in_the_menu_of(&mut world, strip_tab(0), "rename");
    world.gesture(|app| app.type_text("A"));
    world.clipboard.set_text("B");
    world.gesture(|app| app.right_click(name_field()));
    world.gesture(|app| app.click(Target::role("menu-item").name("Paste")));
    names_it(&mut world, "C");
    engine_tells(&mut world);
    assert_eq!(name_shown(&world, strip_tab(0)).as_deref(), Some("ABC"));
}

#[test]
fn renaming_the_next_tab_or_showing_it_saves_the_name_typed_so_far() {
    let mut browser = browser_at(MAIL);
    browser["tabs"] = json!([
        {"id": "tab-a", "url": MAIL, "title": "Mail", "pinned": true},
        {"id": "tab-b", "url": OTHER, "title": "Other", "pinned": true},
    ]);
    let stored = json!([{"url": DOCS, "name": "Docs"}]).to_string();
    let tree = row(vec![pane("a"), browser]);
    let (mut world, _engine) = start_on(daemon_with(tree, &[(FAVORITES, &stored)]));
    engine_tells(&mut world);
    let names = |world: &World| [0, 1].map(|tab| name_shown(world, strip_tab(tab)).unwrap());

    picks_in_the_menu_of(&mut world, strip_tab(0), "rename");
    world.gesture(|app| app.type_text("A"));
    picks_in_the_menu_of(&mut world, strip_tab(1), "rename");
    names_it(&mut world, "B");
    engine_tells(&mut world);
    assert_eq!(names(&world), ["A", "B"]);

    picks_in_the_menu_of(&mut world, strip_tab(0), "rename");
    world.gesture(|app| app.type_text("C"));
    world.gesture(|app| {
        app.click(strip_tab(1));
        app.click(strip_tab(1));
    });
    names_it(&mut world, "D");
    engine_tells(&mut world);
    assert_eq!(names(&world), ["C", "D"]);

    picks_in_the_menu_of(&mut world, strip_tab(0), "rename");
    world.gesture(|app| app.type_text("E"));
    picks_in_the_menu_of(&mut world, Target::key(favorite_key(0)), "rename");
    names_it(&mut world, "F");
    engine_tells(&mut world);
    assert_eq!(names(&world), ["E", "D"]);
    let set = world.daemon.sent_of("set_setting").pop().unwrap();
    assert!(set["value"].as_str().unwrap().contains("\"name\":\"F\""));

    picks_in_the_menu_of(&mut world, strip_tab(0), "rename");
    world.gesture(|app| app.type_text("G"));
    world.gesture(|app| app.click(strip_tab(1)));
    assert!(world.screen().find(name_field()).is_none());
    engine_tells(&mut world);
    assert_eq!(names(&world), ["G", "D"]);
}

#[test]
fn links_leave_a_pinned_tab_and_reuse_one_other_tab() {
    let (mut world, engine) = start_pinned();
    let id = OPEN.with_borrow(|open| open[&page_id()].tabs[0].id.clone());
    let pinned = format!("*{MAIL}");

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![{
            let mut browser = browser_at(OTHER);
            browser["tabs"] = json!([
                {"id": id, "url": MAIL, "pinned": true},
                {"id": "minted", "url": OTHER},
            ]);
            browser["tab_shown"] = json!(1);
            desktop_on(row(vec![pane("a"), browser]), 3, TILE)
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    ask(&mut world, "open", "navigate", json!({"url": OTHER}));
    assert_eq!(
        tab_asks(engine.take()),
        [Asked::OpenTab(OTHER.into()), Asked::SelectTab(1)],
        "the stored address and the request open one tab"
    );
    assert_eq!(address(&world), OTHER);
    engine_tells(&mut world);
    let (_, shown) = told_tabs(&world).expect("both tabs are stored");
    assert_eq!(shown, 1);

    let changed = |id| Some(failed(id, "the browser tab changed while waiting"));
    waits_for_an_element(&mut world, "on-the-other");
    world.gesture(|app| app.click(Target::key(format!("{}.0", strip_key()))));
    engine_tells(&mut world);
    assert_eq!(result(&world, "on-the-other"), changed("on-the-other"));
    assert_eq!(address(&world), MAIL);
    waits_for_an_element(&mut world, "on-the-pinned");
    engine.take();
    ask(&mut world, "next", "navigate", json!({"url": THIRD}));
    assert_eq!(result(&world, "on-the-pinned"), changed("on-the-pinned"));
    assert_eq!(
        tab_asks(engine.take()),
        [Asked::NavigateBehind(1, THIRD.into()), Asked::SelectTab(1)]
    );
    assert_eq!(open_tabs(), holds(&[&pinned, THIRD], 1));
    engine_tells(&mut world);

    ask(&mut world, "in-place", "navigate", json!({"url": OTHER}));
    assert_eq!(tab_asks(engine.take()), [Asked::Navigate(OTHER.into())]);
    assert_eq!(open_tabs(), holds(&[&pinned, OTHER], 1));
}

#[test]
fn the_same_link_shows_its_tab_again_each_time_the_person_went_back_to_the_pinned_one() {
    let (mut world, engine) = start_pinned();
    let id = OPEN.with_borrow(|open| open[&page_id()].tabs[0].id.clone());
    let revision = Cell::new(3);
    let stores = |world: &World, tabs: Value, shown: u64| {
        let url = tabs[shown as usize]["url"].as_str().unwrap().to_owned();
        let mut browser = browser_at(&url);
        browser["tabs"] = tabs;
        browser["tab_shown"] = json!(shown);
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: profile(),
            desktops: vec![desktop_on(
                row(vec![pane("a"), browser]),
                revision.replace(revision.get() + 1),
                TILE,
            )],
            ..ProfileArrangementChangedMessage::new()
        });
    };
    let echoed = Cell::new(world.daemon.sent_of("desktop_update_tile").len());
    let echo_in_one_frame = |world: &mut World| {
        let sent = world.daemon.sent_of("desktop_update_tile");
        for update in &sent[echoed.replace(sent.len())..] {
            let shown = update["tile_tab_shown"].as_u64().unwrap();
            stores(world, update["tile_tabs"].clone(), shown);
        }
        world.gesture(|app| app.update(|_, _| {}));
    };
    let link = |world: &mut World| {
        let tabs = json!([
            {"id": id, "url": MAIL, "pinned": true},
            {"id": "minted", "url": OTHER},
        ]);
        stores(world, tabs, 1);
        world.gesture(|app| app.update(|_, _| {}));
    };

    link(&mut world);
    let opened = OPEN.with_borrow(|open| open[&page_id()].clone());
    for shown in [0, 1] {
        browser::hear(Heard::Tabs {
            page: page_id(),
            tabs: opened.tabs.clone(),
            shown,
            agents: 1,
        });
    }
    world.gesture(|app| app.update(|_, _| {}));
    echo_in_one_frame(&mut world);

    world.gesture(|app| app.click(Target::key(format!("{}.0", strip_key()))));
    engine_tells(&mut world);
    echo_in_one_frame(&mut world);
    engine.take();

    link(&mut world);
    assert_eq!(tab_asks(engine.take()), [Asked::SelectTab(1)]);
}

#[test]
fn opening_the_pinned_tabs_own_address_opens_another_tab_and_a_reload_then_acts_there() {
    let (mut world, engine) = start_pinned();
    engine.take();
    ask(&mut world, "open", "navigate", json!({"url": MAIL}));
    assert_eq!(
        tab_asks(engine.take()),
        [Asked::OpenTab(MAIL.into()), Asked::SelectTab(1)]
    );
    engine_tells(&mut world);
    ask(&mut world, "reload", "reload", json!({}));
    assert!(engine.take().contains(&Asked::Reload));

    world.gesture(|app| app.click(Target::key(format!("{}.0", strip_key()))));
    engine_tells(&mut world);
    engine.take();
    ask(&mut world, "again", "navigate", json!({"url": MAIL}));
    ask(&mut world, "behind", "reload", json!({}));
    assert_eq!(
        tab_asks(engine.take()),
        [Asked::SelectTab(1)],
        "a page already there only shows"
    );
    assert!(result(&world, "behind").is_some_and(|r| r["success"] == true));
}

#[test]
fn a_link_fills_an_empty_tab_before_it_adds_one() {
    let (mut world, engine) = start_pinned();
    press(&mut world, Action::BrowserNewTab);
    engine_tells(&mut world);
    engine.take();
    ask(&mut world, "fills", "navigate", json!({"url": OTHER}));
    assert_eq!(tab_asks(engine.take()), [Asked::Navigate(OTHER.into())]);
    assert_eq!(open_tabs(), holds(&[&format!("*{MAIL}"), OTHER], 1));
    engine_tells(&mut world);

    with_open(&page_id(), |open| {
        open.tabs[1].url.clear();
        open.shown = 0;
    });
    engine_tells(&mut world);
    engine.take();
    page_says(
        &mut world,
        Heard::OpenLink {
            tile: TileKey {
                desktop: DESKTOP.into(),
                tile: TILE.into(),
            },
            url: THIRD.into(),
        },
    );
    assert_eq!(
        tab_asks(engine.take()),
        [Asked::SelectTab(1), Asked::Navigate(THIRD.into())]
    );
    engine_tells(&mut world);
    assert_eq!(address(&world), THIRD);
}

#[test]
fn a_stored_layout_that_shows_the_pinned_tab_never_navigates_another_one() {
    let (mut world, engine) = start_pinned();
    let id = OPEN.with_borrow(|open| open[&page_id()].tabs[0].id.clone());
    ask(&mut world, "open", "navigate", json!({"url": OTHER}));
    engine_tells(&mut world);
    engine.take();
    let tabs = [(id.as_str(), MAIL, true), ("minted", THIRD, false)];
    daemon_opens(&mut world, 3, &tabs, 1);
    assert_eq!(tab_asks(engine.take()), [Asked::Navigate(THIRD.into())]);
    daemon_opens(&mut world, 4, &tabs, 0);
    assert_eq!(tab_asks(engine.take()), []);
    assert_eq!(open_tabs(), holds(&[&format!("*{MAIL}"), THIRD], 1));
}

#[test]
fn an_agent_reads_and_acts_on_the_pinned_page_on_screen_but_cannot_step_it_through_its_history() {
    let (mut world, engine) = start_with_tabs(&[MAIL, OTHER], 0, &[0]);
    for (action, params) in [
        ("snapshot", json!({})),
        ("click", json!({"selector": "a"})),
        ("type", json!({"selector": "input", "text": "x"})),
        ("perform_actions", json!({"actions": []})),
    ] {
        ask(&mut world, action, action, params);
        let asked = engine.controls().pop().expect("the page is asked");
        assert_eq!(asked.action, action);
        let open = OPEN.with_borrow(|open| open[&page_id()].clone());
        assert_eq!(open.agents, 0, "{action} runs on the pinned page");
    }
    engine.take();
    ask(&mut world, "reload", "reload", json!({}));
    assert_eq!(engine.take(), [Asked::Reload]);
    for action in ["back", "forward"] {
        ask(&mut world, action, action, json!({}));
        let why = result(&world, action).expect("an answer")["error"].clone();
        assert!(why.as_str().unwrap_or_default().contains("pinned"), "{why}");
    }
    assert_eq!(engine.take(), []);
}

#[test]
fn an_agents_open_behind_an_empty_tab_leaves_the_pinned_page_and_moves_its_verbs_with_it() {
    let (mut world, engine) = start_with_tabs(&[MAIL, OTHER], 0, &[0]);
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.new-tab"))));
    engine_tells(&mut world);
    waits_for_an_element(&mut world, "waits");
    let agents = || OPEN.with_borrow(|open| open[&page_id()].agents);
    assert_eq!(agents(), 0, "the pinned page the person left");
    engine.take();
    ask(&mut world, "open", "navigate", json!({"url": MAIL}));
    assert_eq!(
        tab_asks(engine.take()),
        [Asked::NavigateBehind(1, MAIL.into())],
        "the pinned page's own address opens beside it"
    );
    assert_eq!(
        result(&world, "waits"),
        Some(failed("waits", "the browser tab changed while waiting"))
    );
    assert_eq!(agents(), 1);
    ask(&mut world, "reload", "reload", json!({}));
    assert_eq!(tab_asks(engine.take()), [Asked::ReloadBehind]);
    ask(&mut world, "again", "navigate", json!({"url": MAIL}));
    assert_eq!(tab_asks(engine.take()), [], "it is there already");
    assert_eq!(open_tabs(), holds(&[&format!("*{MAIL}"), MAIL, ""], 2));
}

#[test]
fn the_person_moves_a_pinned_tab_by_typing_and_by_history() {
    let (mut world, engine) = start_pinned();
    engine.take();
    press(&mut world, Action::SessionHistoryBack);
    assert!(engine.take().contains(&Asked::Back));
    press(&mut world, Action::BrowserOpenTile);
    world.gesture(|app| app.type_text("other.example/"));
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(tab_asks(engine.take()), [Asked::Navigate(OTHER.into())]);
    assert_eq!(open_tabs(), holds(&[&format!("*{OTHER}")], 0));
}

#[test]
fn close_says_a_pinned_tab_is_pinned_docked_and_popped_out() {
    let (mut world, engine) = start_pinned();
    engine.take();
    press(&mut world, Action::SessionClose);
    assert_eq!(tab_asks(engine.take()), []);
    assert!(notice(&world).is_some_and(|said| said.contains("pinned")));
    assert!(world.daemon.sent_of("desktop_remove_leaf").is_empty());

    let (mut world, engine, window) = start_popped_out(MAIL);
    page_says(&mut world, Heard::Focused { page: page_id() });
    world.tile_gesture(&window, |app| app.key(chord_of(Action::BrowserTogglePin)));
    assert!(engine.take().contains(&Asked::PinTab(0, true)));
    engine_tells(&mut world);
    world.tile_gesture(&window, |app| app.key(chord_of(Action::SessionClose)));
    assert_eq!(tab_asks(engine.take()), []);
    let screen = world.tile_screen(&window).to_string();
    assert!(screen.contains("tab is pinned"), "{screen}");
    assert!(world.daemon.sent_of("desktop_remove_leaf").is_empty());
}

/// A control of one of the tile's tabs, by the tab's id: in the strip, and in the sidebar.
type Closer = fn(&mut World, &str);

fn strip_place(world: &World, id: &str) -> String {
    let open = OPEN.with_borrow(|open| open[&page_id()].clone());
    let at = (open.tabs.iter().position(|tab| tab.id == id)).expect("the tab is open");
    let place = format!("{}.{at}", strip_key());
    assert!(world.screen().find(Target::key(&place)).is_some());
    place
}

const CLOSERS: [(&str, Closer); 4] = [
    ("the X in the strip", |world, id| {
        let close = format!("{}.close", strip_place(world, id));
        world.gesture(|app| app.click(Target::key(close)));
    }),
    ("a middle click in the strip", |world, id| {
        let tab = strip_place(world, id);
        world.gesture(|app| app.middle_click(Target::key(tab)));
    }),
    ("the X in the sidebar", |world, id| {
        let close = format!("{}.close", tab_row_key(DESKTOP, id));
        world.gesture(|app| app.click(Target::key(close)));
    }),
    ("a middle click in the sidebar", |world, id| {
        world.gesture(|app| app.middle_click(Target::key(tab_row_key(DESKTOP, id))));
    }),
];

/// The browser holding `urls` as tabs `tab-0`, `tab-1` and so on, the ones in `pinned` pinned.
fn start_with_tabs(urls: &[&str], shown: usize, pinned: &[usize]) -> (World, Engine) {
    let mut browser = browser_with_tabs(urls, shown);
    for &at in pinned {
        browser["tabs"][at]["pinned"] = json!(true);
    }
    let (mut world, engine) = start_on(daemon(row(vec![pane("a"), browser])));
    engine_tells(&mut world);
    engine.take();
    (world, engine)
}

fn waits_for_an_element(world: &mut World, id: &str) {
    ask(
        world,
        id,
        "wait_for",
        json!({"using": "css", "value": "h1", "timeout": 60_000}),
    );
    assert_eq!(result(world, id), None);
}

#[test]
fn an_x_and_a_middle_click_close_the_shown_tab_or_one_behind_it_in_the_strip_and_the_sidebar() {
    for (closer, close) in CLOSERS {
        let (mut world, engine) = start_with_tabs(&[START, OTHER, THIRD], 1, &[]);
        waits_for_an_element(&mut world, "waits");

        close(&mut world, "tab-0");
        assert_eq!(tab_asks(engine.take()), [Asked::CloseTab(0)], "{closer}");
        engine_tells(&mut world);
        assert_eq!(open_tabs(), holds(&[OTHER, THIRD], 0), "{closer}");
        assert_eq!(address(&world), OTHER, "{closer}");
        assert_eq!(
            result(&world, "waits"),
            None,
            "{closer}: the agent waits on the tab that stays"
        );

        close(&mut world, "tab-1");
        assert_eq!(tab_asks(engine.take()), [Asked::CloseTab(0)], "{closer}");
        assert_eq!(
            result(&world, "waits"),
            Some(failed("waits", "the browser tab closed")),
            "{closer}"
        );
        engine_tells(&mut world);
        assert_eq!(open_tabs(), holds(&[THIRD], 0), "{closer}");
        assert!(
            world.screen().find(Target::key(strip_key())).is_none(),
            "{closer}: the last tab stands without a strip"
        );
        assert!(world.daemon.sent_of("desktop_remove_leaf").is_empty());
        rest(&mut world);
    }
}

#[test]
fn an_agent_waiting_behind_an_empty_tab_hears_that_its_tab_closed() {
    let (mut world, engine) = start_with_tabs(&[MAIL, START, OTHER], 1, &[0]);
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.new-tab"))));
    engine_tells(&mut world);
    waits_for_an_element(&mut world, "waits");
    engine.take();

    world.gesture(|app| app.middle_click(strip_tab(2)));
    assert_eq!(tab_asks(engine.take()), [Asked::CloseTab(2)]);
    engine_tells(&mut world);
    assert_eq!(result(&world, "waits"), None);

    world.gesture(|app| app.middle_click(strip_tab(1)));
    assert_eq!(tab_asks(engine.take()), [Asked::CloseTab(1)]);
    assert_eq!(
        result(&world, "waits"),
        Some(failed("waits", "the browser tab closed"))
    );
}

#[test]
fn a_pinned_tab_has_no_x_and_a_middle_click_only_says_that_it_is_pinned() {
    let in_strip = format!("{}.0", strip_key());
    for tab in [in_strip, tab_row_key(DESKTOP, "tab-0")] {
        let (mut world, engine) = start_with_tabs(&[MAIL, START], 0, &[0]);
        let x = Target::key(format!("{tab}.close"));
        assert!(world.screen().find(x).is_none(), "{tab}");
        world.gesture(|app| app.middle_click(Target::key(&tab)));
        assert_eq!(tab_asks(engine.take()), [], "{tab}");
        let said = notice(&world);
        assert!(said.is_some_and(|said| said.contains("pinned")), "{tab}");
    }
}

#[test]
fn the_sidebar_closes_a_tab_of_a_page_that_is_not_loaded_without_going_there() {
    let away = |shown| {
        let mut browser = browser_with_tabs(&[MAIL, START, OTHER, THIRD], shown);
        browser["tabs"][0]["pinned"] = json!(true);
        let stored = || row(vec![pane("a"), browser.clone()]);
        let (mut world, engine) = start_on(daemon(stored()));
        engine_tells(&mut world);
        switch_with(&mut world, "work/desktop_2", stored(), 1);
        switch_with(&mut world, "work/desktop_3", stored(), 1);
        assert_eq!(tab_asks(engine.take()).last(), Some(&Asked::Close));
        (world, engine)
    };
    let stores = |world: &World| world.daemon.sent_of("desktop_update_tile");

    let (mut world, _engine) = away(1);
    let before = stores(&world).len();
    world.gesture(|app| app.middle_click(Target::key(tab_row_key(DESKTOP, "tab-0"))));
    assert_eq!(stores(&world).len(), before, "the pinned tab stays");
    assert!(notice(&world).is_some_and(|said| said.contains("pinned")));

    for (was, closed, kept, shown) in [
        (2, "tab-1", ["tab-0", "tab-2", "tab-3"], "tab-2"),
        (3, "tab-3", ["tab-0", "tab-1", "tab-2"], "tab-2"),
    ] {
        let (mut world, engine) = away(was);
        let x = format!("{}.close", tab_row_key(DESKTOP, closed));
        world.gesture(|app| app.click(Target::key(x)));
        let last = stores(&world).pop().expect("the tabs are stored");
        let ids: Vec<_> = (last["tile_tabs"].as_array().unwrap().iter())
            .map(|tab| tab["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids, kept, "{closed}");
        let at = last["tile_tab_shown"].as_u64().unwrap() as usize;
        assert_eq!(ids[at], shown, "{closed}");
        assert_eq!(tab_asks(engine.take()), [], "{closed}");
        assert!(world.daemon.sent_of("desktop_show_leaf").is_empty());
    }
}

/// The desktops of a daemon that docks, changes, shows and removes browser tiles as asked, each
/// with the browser tiles beside its agent.
struct Desktops {
    browsers: [Vec<Value>; 2],
    current: usize,
    revision: i64,
}

const DESKTOPS: [&str; 2] = [DESKTOP, SECOND_DESKTOP];

impl Desktops {
    fn laid_out(&self) -> Vec<Desktop> {
        let [first, second] = self.browsers.clone();
        let mut desktops = two_desktops(row([vec![pane("a")], first].concat()), second);
        for desktop in &mut desktops {
            desktop.revision = self.revision;
        }
        desktops
    }

    fn change(&mut self, r: &Value) {
        let on = DESKTOPS.iter().position(|id| r["desktop_id"] == *id);
        let on = on.expect("a desktop the test has");
        let browsers = &mut self.browsers[on];
        let id = r["tile_id"].as_str().or(r["leaf_id"].as_str()).unwrap();
        let at = browsers.iter().position(|tile| tile["tile_id"] == id);
        match r["cmd"].as_str().unwrap() {
            "desktop_dock_tile" => {
                assert_eq!(at, None, "the desktop has no such tile yet");
                browsers.push(tile(id, "browser"));
            }
            "desktop_update_tile" => {
                let stored = &mut browsers[at.expect("the tile is there")];
                if r["tile_tabs"].is_array() {
                    let shown = r["tile_tab_shown"].as_u64().unwrap_or(0) as usize;
                    stored["tile_params"] = r["tile_tabs"][shown]["url"].clone();
                    stored["tabs"] = r["tile_tabs"].clone();
                    stored["tab_shown"] = json!(shown);
                } else {
                    stored["tile_params"] = r["tile_params"].clone();
                }
            }
            "desktop_remove_leaf" => drop(browsers.remove(at.expect("the tile is there"))),
            "desktop_show_leaf" => self.current = on,
            other => panic!("{other} changes no desktop"),
        }
        self.revision += 1;
    }
}

/// The app on the first of two desktops, over a daemon that keeps what the app changes.
fn start_with_desktops(first: Vec<Value>, second: Vec<Value>) -> (World, Engine) {
    let kept = Desktops {
        browsers: [first, second],
        current: 0,
        revision: 1,
    };
    let state = InitialStateMessage {
        desktops: Some(kept.laid_out()),
        ..initial_state(pane("a"), &[])
    };
    let daemon = daemon_of(state);
    let kept = std::sync::Arc::new(std::sync::Mutex::new(kept));
    for cmd in [
        "desktop_dock_tile",
        "desktop_update_tile",
        "desktop_remove_leaf",
        "desktop_show_leaf",
    ] {
        let kept = kept.clone();
        daemon.on(cmd, move |r| {
            let mut kept = kept.lock().unwrap();
            kept.change(r);
            let arranged = ProfileArrangementChangedMessage {
                profile: Profile {
                    current_desktop_id: DESKTOPS[kept.current].into(),
                    ..profile()
                },
                desktops: kept.laid_out(),
                ..ProfileArrangementChangedMessage::new()
            };
            let answer = json!({
                "event": format!("{cmd}_result"),
                "request_id": r["request_id"],
                "success": true,
            });
            vec![attn_testkit::push(arranged), answer]
        });
    }
    let (mut world, engine) = start_on(daemon);
    if OPEN.with_borrow(|open| open.contains_key(&page_id())) {
        engine_tells(&mut world);
    }
    engine.take();
    (world, engine)
}

fn page_on(desktop: &str, tile: &str) -> PageId {
    PageId::Tile(TileKey {
        desktop: desktop.into(),
        tile: tile.into(),
    })
}

fn new_tile_on(desktop: &str) -> PageId {
    page_on(desktop, attn_protocol::go_values::BROWSER_TILE_ID)
}

fn tabs_of(page: &PageId) -> Option<(Vec<String>, usize)> {
    let open = OPEN.with_borrow(|open| open.get(page).cloned())?;
    let tabs = (open.tabs.iter())
        .map(|tab| format!("{}{}", if tab.pinned { "*" } else { "" }, tab.url))
        .collect();
    Some((tabs, open.shown))
}

fn closes(world: &mut World, index: usize) {
    world.gesture(|app| app.middle_click(strip_tab(index)));
    engine_tells(world);
}

fn reopens(world: &mut World) {
    press(world, Action::BrowserReopenTab);
    engine_tells(world);
}

fn reopens_from_the_palette(world: &mut World) {
    world.daemon.on("get_command_usage", |r| {
        message(attn_protocol::GetCommandUsageResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            ..attn_protocol::GetCommandUsageResultMessage::new()
        })
    });
    super::palette::run_command(world, "Reopen closed tab");
}

fn garden_shows(world: &World) -> bool {
    let screen = world.screen();
    ["dialog", "region"]
        .into_iter()
        .any(|role| screen.find(Target::role(role).name("The garden")).is_some())
}

#[test]
fn the_reopen_key_brings_a_closed_tab_back_from_the_browser_tile_and_opens_the_garden_elsewhere() {
    type Take = fn(&mut World);
    let from_the_tile: [(&str, Take); 3] = [
        ("page", |world| {
            page_says(world, Heard::Focused { page: page_id() });
        }),
        ("address", |world| {
            world.gesture(|app| app.click(Target::key(address_key())));
        }),
        ("strip", |world| {
            world.gesture(|app| app.click(strip_tab(0)));
        }),
    ];
    for (place, take_keys) in from_the_tile {
        let browser = browser_with_tabs(&[START, OTHER, THIRD], 0);
        let (mut world, engine) = start_with_desktops(vec![browser], vec![]);
        closes(&mut world, 1);
        take_keys(&mut world);
        engine.take();
        assert!(browser::claims_key(&chord_of(Action::BrowserReopenTab)));
        reopens(&mut world);
        assert_eq!(open_tabs(), holds(&[START, OTHER, THIRD], 1), "{place}");
        assert_eq!(address(&world), OTHER, "{place}");
        assert!(!garden_shows(&world), "{place}");
        rest(&mut world);

        press(&mut world, Action::BrowserReopenTab);
        assert_eq!(open_tabs(), holds(&[START, OTHER, THIRD], 1), "{place}");
        let said = notice(&world);
        assert!(
            said.is_some_and(|said| said.contains("No closed")),
            "{place}"
        );
        assert!(!garden_shows(&world), "{place}");
        assert_eq!(shortcut_records(&world), ["browser.reopenTab"; 2]);
    }

    let browser = browser_with_tabs(&[START, OTHER, THIRD], 0);
    let (mut world, _engine) = start_with_desktops(vec![browser], vec![]);
    closes(&mut world, 1);
    world.gesture(|app| app.click(Target::key("tile.a")));
    press(&mut world, Action::BoardOpen);
    assert!(garden_shows(&world), "{}", world.screen());
    assert_eq!(open_tabs(), holds(&[START, THIRD], 0));
    assert_eq!(shortcut_records(&world), ["board.open"]);

    let browser = browser_with_tabs(&[START, OTHER, THIRD], 0);
    let (mut world, _engine) = start_with_desktops(vec![browser], vec![]);
    closes(&mut world, 1);
    page_says(&mut world, Heard::Focused { page: page_id() });
    world.gesture(|app| app.click(Target::key("titlebar.garden")));
    assert!(garden_shows(&world));
    press(&mut world, Action::BoardOpen);
    assert_eq!(
        shortcut_records(&world),
        ["board.open"],
        "a garden opened over the browser has the keyboard"
    );
    assert_eq!(open_tabs(), holds(&[START, THIRD], 0));
}

#[test]
fn a_page_leaves_a_notice_in_view_and_fills_its_place_once_the_notice_goes() {
    const ONE_FRAME: Duration = Duration::from_millis(17);
    let (mut world, engine) = start_with_desktops(vec![browser_at(START)], vec![]);
    page_says(&mut world, Heard::Focused { page: page_id() });
    engine.take();
    press(&mut world, Action::BrowserReopenTab);
    let card = (world.runtime().elements().into_iter())
        .find(|e| e.key.as_deref() == Some("notice.card"))
        .expect("the notice shows");
    let shown = engine.shown().expect("the page is placed again");
    assert_eq!(shown.holes, [card.rect]);

    for _ in 0..3 {
        world.next_frame();
    }
    while notice(&world).is_some() {
        world.play(ONE_FRAME);
    }
    world.settle();
    let shown = engine.shown().expect("the page is placed again");
    assert!(shown.holes.is_empty(), "the page fills its place again");
    rest(&mut world);
}

#[test]
fn closed_tabs_come_back_newest_first_each_at_its_old_place() {
    let urls = [START, OTHER, THIRD, DOCS];
    let (mut world, _engine) = start_with_desktops(vec![browser_with_tabs(&urls, 3)], vec![]);
    closes(&mut world, 0);
    closes(&mut world, 2);
    closes(&mut world, 0);
    assert_eq!(open_tabs(), holds(&[THIRD], 0));
    waits_for_an_element(&mut world, "waits");
    page_says(&mut world, Heard::Focused { page: page_id() });

    reopens(&mut world);
    assert_eq!(open_tabs(), holds(&[OTHER, THIRD], 0));
    assert_eq!(
        result(&world, "waits"),
        Some(failed("waits", "the browser tab changed while waiting"))
    );
    reopens(&mut world);
    assert_eq!(open_tabs(), holds(&[OTHER, THIRD, DOCS], 2));
    reopens(&mut world);
    assert_eq!(open_tabs(), holds(&urls, 0));
    rest(&mut world);
}

#[test]
fn two_quick_closes_take_the_tabs_the_person_pointed_at_and_both_come_back() {
    let urls = [START, OTHER, THIRD, DOCS];
    let (mut world, _engine) = start_with_desktops(vec![browser_with_tabs(&urls, 3)], vec![]);
    world.gesture(|app| app.middle_click(strip_tab(0)));
    world.gesture(|app| app.middle_click(strip_tab(1)));
    engine_tells(&mut world);
    assert_eq!(open_tabs(), holds(&[THIRD, DOCS], 1));
    page_says(&mut world, Heard::Focused { page: page_id() });
    reopens(&mut world);
    reopens(&mut world);
    assert_eq!(open_tabs(), holds(&urls, 0));
}

#[test]
fn only_the_ten_newest_closes_come_back() {
    let urls: Vec<String> = (0..12).map(|n| format!("https://{n}.example/")).collect();
    let urls: Vec<&str> = urls.iter().map(String::as_str).collect();
    let (mut world, _engine) = start_with_desktops(vec![browser_with_tabs(&urls, 11)], vec![]);
    for _ in 0..11 {
        closes(&mut world, 0);
    }
    page_says(&mut world, Heard::Focused { page: page_id() });
    for _ in 0..11 {
        reopens(&mut world);
    }
    assert_eq!(open_tabs(), holds(&urls[1..], 0));
}

#[test]
fn an_empty_tab_does_not_come_back() {
    let (mut world, _engine) = start_with_desktops(vec![browser_at(START)], vec![]);
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.new-tab"))));
    engine_tells(&mut world);
    closes(&mut world, 1);
    page_says(&mut world, Heard::Focused { page: page_id() });
    press(&mut world, Action::BrowserReopenTab);
    assert!(notice(&world).is_some_and(|said| said.contains("No closed")));
    assert_eq!(open_tabs(), holds(&[START], 0));

    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.new-tab"))));
    engine_tells(&mut world);
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.close"))));
    reopens_from_the_palette(&mut world);
    assert_eq!(tabs_of(&new_tile_on(DESKTOP)), Some(holds(&[START], 0)));
}

#[test]
fn a_closed_tile_comes_back_from_the_palette_with_all_its_tabs_pins_and_names() {
    let mut browser = browser_with_tabs(&[MAIL, START, OTHER], 1);
    browser["tabs"][0]["pinned"] = json!(true);
    browser["tabs"][0]["name"] = json!("Post");
    let (mut world, _engine) = start_with_desktops(vec![browser], vec![]);
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.close"))));
    assert_eq!(world.daemon.sent_of("desktop_remove_leaf").len(), 1);
    assert_eq!(tabs_of(&page_id()), None);

    reopens_from_the_palette(&mut world);
    let new = new_tile_on(DESKTOP);
    assert_eq!(
        tabs_of(&new),
        Some(holds(&[&format!("*{MAIL}"), START, OTHER], 1))
    );
    let names = OPEN.with_borrow(|open| open[&new].tabs[0].name.clone());
    assert_eq!(names, "Post");
    engine_tells_of(&mut world, new);
    rest(&mut world);
}

#[test]
fn a_closed_tile_comes_back_without_the_tabs_that_show_no_web_page() {
    let (mut world, _engine) = start_with_desktops(vec![browser_at(START)], vec![]);
    let held = Heard::Tabs {
        page: page_id(),
        tabs: tabs_at(&[START, "about:blank", OTHER, ""]),
        shown: 3,
        agents: 0,
    };
    page_says(&mut world, held);
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.close"))));
    reopens_from_the_palette(&mut world);
    let back = tabs_of(&new_tile_on(DESKTOP));
    assert_eq!(back, Some(holds(&[START, OTHER], 0)));
}

#[test]
fn closing_the_last_tab_closes_the_tile_and_the_palette_brings_both_back() {
    let (mut world, _engine) = start_with_desktops(vec![browser_at(START)], vec![]);
    world.gesture(|app| app.click(Target::key(address_key())));
    press(&mut world, Action::SessionClose);
    assert_eq!(tabs_of(&page_id()), None);
    reopens_from_the_palette(&mut world);
    assert_eq!(tabs_of(&new_tile_on(DESKTOP)), Some(holds(&[START], 0)));
}

#[test]
fn a_tab_whose_tile_is_gone_joins_the_browser_tile_that_is_there() {
    let mut away = browser_with_tabs(&[MAIL, OTHER, THIRD], 1);
    away["tabs"][0]["pinned"] = json!(true);
    let (mut world, _engine) = start_with_desktops(vec![browser_at(START)], vec![away]);
    let x = |tab: &str| Target::key(format!("{}.close", tab_row_key(SECOND_DESKTOP, tab)));
    world.gesture(|app| app.click(x("tab-1")));
    let tile = format!("{}.close", browser_row(SECOND_DESKTOP));
    world.gesture(|app| app.click(Target::key(tile)));
    assert_eq!(world.daemon.sent_of("desktop_remove_leaf").len(), 1);

    page_says(&mut world, Heard::Focused { page: page_id() });
    reopens(&mut world);
    let pinned = format!("*{MAIL}");
    let joined = tabs_of(&page_id());
    assert_eq!(joined, Some(holds(&[&pinned, START, THIRD], 2)));
    reopens(&mut world);
    let joined = tabs_of(&page_id());
    assert_eq!(joined, Some(holds(&[&pinned, START, THIRD, OTHER], 3)));
    assert!(world.daemon.sent_of("desktop_dock_tile").is_empty());
}

#[test]
fn quick_presses_bring_every_closed_tab_back_to_a_tile_whose_page_is_not_loaded() {
    let away = browser_with_tabs(&[START, OTHER, THIRD], 2);
    let (mut world, _engine) = start_with_desktops(vec![browser_at(DOCS)], vec![away]);
    for tab in ["tab-0", "tab-1"] {
        let row = Target::key(tab_row_key(SECOND_DESKTOP, tab));
        world.gesture(|app| app.middle_click(row));
    }
    page_says(&mut world, Heard::Focused { page: page_id() });
    world.gesture(|app| {
        app.key(chord_of(Action::BrowserReopenTab));
        app.key(chord_of(Action::BrowserReopenTab));
    });
    let page = page_on(SECOND_DESKTOP, TILE);
    assert_eq!(tabs_of(&page), Some(holds(&[START, OTHER, THIRD], 0)));
    assert_eq!(open_tabs(), holds(&[DOCS], 0));
}

#[test]
fn a_tab_comes_back_to_its_tile_on_the_desktop_it_moved_to() {
    let browser = browser_with_tabs(&[START, OTHER, THIRD], 0);
    let (mut world, _engine) = start_on(daemon_of(InitialStateMessage {
        desktops: Some(two_desktops(row(vec![pane("a"), browser.clone()]), vec![])),
        ..initial_state(pane("a"), &[])
    }));
    engine_tells(&mut world);
    closes(&mut world, 1);
    let moved = attn_protocol::LeafMoved {
        from_desktop_id: DESKTOP.into(),
        from_leaf_id: TILE.into(),
        to_desktop_id: SECOND_DESKTOP.into(),
        to_leaf_id: TILE.into(),
    };
    let there = browser_with_tabs(&[START, THIRD], 0);
    rearranged(
        &mut world,
        two_desktops(pane("a"), vec![there]),
        Some(vec![moved]),
    );
    reopens_from_the_palette(&mut world);
    let stored = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
    assert_eq!(stored["desktop_id"], SECOND_DESKTOP);
    let (told, shown) = told_tabs(&world).unwrap();
    let urls: Vec<_> = told.iter().map(|(url, _)| url.as_str()).collect();
    assert_eq!((urls, shown), (vec![START, OTHER, THIRD], 1));
}

#[test]
fn a_refused_close_or_reopen_loses_and_invents_nothing() {
    let refuses = |world: &World, cmd: &'static str| {
        world.daemon.on(cmd, move |r| {
            json!({"event": format!("{cmd}_result"), "request_id": r["request_id"],
                "success": false, "error": "the disk is full"})
        });
    };
    let (mut world, _engine) = start_with_desktops(vec![browser_at(START)], vec![]);
    refuses(&world, "desktop_remove_leaf");
    world.gesture(|app| app.click(Target::key(address_key())));
    press(&mut world, Action::SessionClose);
    press(&mut world, Action::BrowserReopenTab);
    assert!(notice(&world).is_some_and(|said| said.contains("No closed")));

    let (mut world, _engine) = start_with_desktops(vec![browser_at(START)], vec![]);
    world.gesture(|app| app.click(Target::key(address_key())));
    press(&mut world, Action::SessionClose);
    refuses(&world, "desktop_dock_tile");
    for _ in 0..2 {
        reopens_from_the_palette(&mut world);
        assert!(notice(&world).is_some_and(|said| said.contains("the disk is full")));
    }
    assert_eq!(world.daemon.sent_of("desktop_dock_tile").len(), 2);
}

#[test]
fn a_tab_closed_in_one_profile_does_not_come_back_in_another() {
    let browser = browser_with_tabs(&[START, OTHER], 0);
    let (mut world, _engine) = start_with_desktops(vec![browser], vec![]);
    closes(&mut world, 1);
    show_profile_home(&mut world);
    reopens_from_the_palette(&mut world);
    assert!(notice(&world).is_some_and(|said| said.contains("No closed")));
    assert!(world.daemon.sent_of("desktop_dock_tile").is_empty());
}

#[test]
fn the_reopen_key_of_a_popped_out_browser_tile_brings_the_tab_back_in_its_window() {
    let (mut world, _engine, window) = start_popped_out(START);
    page_says(&mut world, tabs(&[START, OTHER], 1));
    page_says(&mut world, Heard::Focused { page: page_id() });
    world.tile_gesture(&window, |app| app.key(chord_of(Action::SessionClose)));
    engine_tells(&mut world);
    assert_eq!(open_tabs(), holds(&[START], 0));
    world.tile_gesture(&window, |app| app.key(chord_of(Action::BrowserReopenTab)));
    engine_tells(&mut world);
    assert_eq!(open_tabs(), holds(&[START, OTHER], 1));
    assert_eq!(tile_address(&world, &window), OTHER);

    world.tile_gesture(&window, |app| app.key(chord_of(Action::BrowserReopenTab)));
    let said = world
        .tile_screen(&window)
        .find(Target::key("notice.text"))
        .and_then(|n| n.name);
    assert!(said.is_some_and(|said| said.contains("No closed")));
    assert!(!garden_shows(&world));
}

#[test]
fn the_new_tab_key_and_button_of_a_popped_out_browser_tile_open_an_empty_tab_in_its_window() {
    type Open = fn(&mut attn_testkit::Driver);
    let open_from: [(&str, Open); 2] = [
        ("key", |app| app.key(chord_of(Action::BrowserNewTab))),
        ("button", |app| {
            app.click(Target::key(format!("tile.{TILE}.new-tab")))
        }),
    ];
    for (way, open) in open_from {
        let (mut world, engine, window) = start_popped_out(START);
        page_says(&mut world, Heard::Focused { page: page_id() });
        engine.take();
        world.tile_gesture(&window, open);
        assert!(opens_new_tab(engine.take()), "{way}");
        page_says(&mut world, tabs_with_empty(&[START, ""], 1, 0));
        assert_eq!(tile_address(&world, &window), "", "{way}");
        assert_eq!(
            world.tile_screen(&window).focused().and_then(|n| n.key),
            Some(address_key()),
            "{way}"
        );
        assert_eq!(engine.shown(), None, "{way}");

        engine.take();
        world.tile_gesture(&window, |app| app.type_text("other.example/"));
        world.tile_gesture(&window, |app| app.press("Enter"));
        assert_eq!(
            tab_asks(engine.take()),
            [Asked::Navigate(OTHER.into())],
            "{way}"
        );
        page_says(&mut world, tabs(&[START, OTHER], 1));
        assert_eq!(tile_address(&world, &window), OTHER, "{way}");
        let shown = engine.shown().and_then(|at| at.window);
        assert_eq!(shown.as_ref(), Some(&window), "{way}");
        rest(&mut world);
        assert!(world.tile_windows_are_at_rest(), "{way}");
    }
}

#[test]
fn a_browser_tile_popped_out_and_docked_again_keeps_showing_its_empty_tab() {
    let (mut world, engine) = start(START);
    world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.new-tab"))));
    page_says(&mut world, tabs_with_empty(&[START, ""], 1, 0));

    arrange(&mut world, desktop_on(popped_out(START), 8, TILE));
    let window = world.tile_windows()[0].key.clone();
    assert_eq!(tile_address(&world, &window), "");
    let strip = world.tile_screen(&window).find(Target::key(strip_key()));
    assert!(strip.is_some(), "the window lists both tabs");
    assert_eq!(engine.shown(), None);

    arrange(&mut world, desktop_on(with_browser(START), 9, TILE));
    assert_eq!(address(&world), "");
    assert_eq!(engine.shown(), None);
    page_says(&mut world, tabs_with_empty(&[START, ""], 0, 0));
    assert!(engine.shown().is_some(), "the web tab shows once picked");
    rest(&mut world);
}

const FAVORITES: &str = "browser.favorites";
const DOCS: &str = "https://docs.example/";

fn favorite_key(index: usize) -> String {
    format!("tile.{TILE}.favorites.{DESKTOP}.{index}")
}

/// The names in the favorites bar, in order.
fn favorites_shown(world: &World) -> Vec<String> {
    (0..)
        .map_while(|index| world.screen().find(Target::key(favorite_key(index))))
        .filter_map(|link| link.name)
        .collect()
}

pub(super) fn click_favorite(world: &mut World, index: usize, mods: Mods) {
    world.gesture(|app| app.hold(mods));
    world.gesture(|app| app.click(Target::key(favorite_key(index))));
    world.gesture(|app| app.hold(Mods::default()));
}

fn star(world: &World) -> Option<String> {
    let star = Target::key(format!("tile.{TILE}.favorite"));
    world.screen().find(star).and_then(|star| star.name)
}

/// A daemon that keeps the settings the window writes, on a desktop with a browser tile.
fn keeping_settings(settings: &[(&str, &str)]) -> Daemon {
    let daemon = daemon_with(with_browser(MAIL), settings);
    let kept: HashMap<String, String> = (settings.iter())
        .map(|&(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
    let kept = std::sync::Mutex::new(kept);
    daemon.on("set_setting", move |r| {
        let mut settings = kept.lock().unwrap();
        let text = |field: &str| r[field].as_str().unwrap().to_owned();
        settings.insert(text("key"), text("value"));
        json!({
            "event": "settings_updated",
            "request_id": r["request_id"],
            "success": true,
            "profile_id": r["profile_id"],
            "changed_key": r["key"],
            "settings": *settings,
        })
    });
    daemon
}

#[test]
fn the_star_adds_and_removes_the_shown_page_and_the_bar_hides_without_favorites() {
    let (mut world, _engine) = start_on(keeping_settings(&[]));
    with_open(&page_id(), |open| open.tabs[0].title = "Inbox".into());
    engine_tells(&mut world);
    assert_eq!(favorites_shown(&world), Vec::<String>::new());
    let without = page_rect(&world);

    let press_star = |world: &mut World| {
        world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.favorite"))));
        world.settle();
    };
    assert_eq!(star(&world).as_deref(), Some("Add to favorites"));
    press_star(&mut world);
    let set = world.daemon.sent_of("set_setting").pop().unwrap();
    assert_eq!(set["key"], json!(FAVORITES));
    assert_eq!(set["profile_id"], json!("work"));
    assert_eq!(favorites_shown(&world), ["Inbox"]);
    assert_eq!(star(&world).as_deref(), Some("Remove from favorites"));
    assert!(
        page_rect(&world)[1] > without[1],
        "the bar is over the page"
    );
    rest(&mut world);

    page_says(
        &mut world,
        Heard::Located {
            page: page_id(),
            url: OTHER.into(),
        },
    );
    assert_eq!(star(&world).as_deref(), Some("Add to favorites"));
    assert_eq!(favorites_shown(&world), ["Inbox"]);
    press_star(&mut world);
    assert_eq!(favorites_shown(&world).len(), 2);
    press_star(&mut world);
    assert_eq!(favorites_shown(&world), ["Inbox"]);

    world.gesture(|app| app.click(Target::key(format!("{}.remove", favorite_key(0)))));
    world.settle();
    assert_eq!(favorites_shown(&world), Vec::<String>::new());
    assert_eq!(page_rect(&world), without);
}

#[test]
fn a_renamed_favorite_takes_its_pages_title_back_when_its_name_is_emptied() {
    let stored = json!([{"url": DOCS, "name": "The docs"}, {"url": THIRD, "name": "Third"}]);
    let (mut world, engine) = start_on(keeping_settings(&[(FAVORITES, &stored.to_string())]));
    engine.take();
    let kept = |world: &World| -> Value {
        let set = world.daemon.sent_of("set_setting").pop().unwrap();
        serde_json::from_str(set["value"].as_str().unwrap()).unwrap()
    };
    let favorite = || Target::key(favorite_key(0));

    picks_in_the_menu_of(&mut world, favorite(), "rename");
    names_it(&mut world, "📚");
    world.settle();
    assert_eq!(favorites_shown(&world), ["📚", "Third"]);
    let renamed = json!([
        {"url": DOCS, "name": "📚", "title": "The docs"}, {"url": THIRD, "name": "Third"},
    ]);
    assert_eq!(kept(&world), renamed);
    assert_eq!(tab_asks(engine.take()), [], "renaming opens nothing");

    picks_in_the_menu_of(&mut world, favorite(), "rename");
    names_it(&mut world, "D");
    world.settle();
    assert_eq!(favorites_shown(&world), ["D", "Third"]);

    picks_in_the_menu_of(&mut world, favorite(), "rename");
    names_it(&mut world, "");
    world.settle();
    assert_eq!(favorites_shown(&world), ["The docs", "Third"]);
    assert_eq!(kept(&world), stored);

    picks_in_the_menu_of(&mut world, favorite(), "remove");
    world.settle();
    assert_eq!(favorites_shown(&world), ["Third"]);
    rest(&mut world);
}

#[test]
fn a_favorite_opens_here_beside_a_pinned_tab_or_behind_with_command() {
    let stored = json!([{"url": DOCS, "name": "Docs"}, {"url": THIRD, "name": "Third"}]);
    let (mut world, engine) = start_on(keeping_settings(&[(FAVORITES, &stored.to_string())]));
    assert_eq!(favorites_shown(&world), ["Docs", "Third"]);
    engine.take();

    click_favorite(&mut world, 0, Mods::default());
    assert_eq!(tab_asks(engine.take()), [Asked::Navigate(DOCS.into())]);
    assert_eq!(address(&world), DOCS);
    engine_tells(&mut world);

    let command = Mods {
        shift: false,
        ..command_shift()
    };
    click_favorite(&mut world, 1, command);
    assert_eq!(tab_asks(engine.take()), [Asked::OpenTab(THIRD.into())]);
    assert_eq!(open_tabs(), holds(&[DOCS, THIRD], 0));
    engine_tells(&mut world);
    assert_eq!(address(&world), DOCS);

    let (mut world, engine) = start_pinned();
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some([(FAVORITES.to_owned(), stored.to_string())].into()),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.settle();
    engine.take();
    click_favorite(&mut world, 0, Mods::default());
    engine_tells(&mut world);
    click_favorite(&mut world, 1, Mods::default());
    assert_eq!(
        open_tabs(),
        holds(&[&format!("*{MAIL}"), THIRD], 1),
        "both favorites opened in the one other tab"
    );
}

#[test]
fn a_tile_without_an_address_opens_a_favorite_and_offers_no_star() {
    let stored = json!([{"url": DOCS, "name": "Docs"}]).to_string();
    let tree = row(vec![pane("a"), browser_at("")]);
    let (mut world, engine) = start_on(daemon_with(tree, &[(FAVORITES, &stored)]));
    assert_eq!(star(&world), None);
    click_favorite(&mut world, 0, Mods::default());
    let updates = world.daemon.sent_of("desktop_update_tile");
    let opened = tab_asks(engine.take());
    assert!(
        opened.contains(&Asked::Navigate(DOCS.into()))
            || updates.iter().any(|u| u["tile_params"] == json!(DOCS)),
        "{opened:?} {updates:?}"
    );
}

#[test]
fn many_favorites_scroll_in_their_bar_and_leave_the_page_its_room() {
    let many: Vec<_> = (0..40)
        .map(|n| json!({"url": format!("{DOCS}{n}"), "name": format!("A long page name {n}")}))
        .collect();
    let (world, _engine) = start_on(keeping_settings(&[(FAVORITES, &json!(many).to_string())]));
    let key = format!("tile.{TILE}.favorites.{DESKTOP}");
    let bar = (world.runtime().elements().into_iter())
        .find(|e| e.key.as_deref() == Some(key.as_str()))
        .unwrap()
        .rect;
    let page = page_rect(&world);
    assert_eq!((bar[0], bar[2]), (page[0], page[2]), "as wide as its tile");
    assert!(bar[3] < 40.0, "one line: {bar:?}");
}

#[test]
fn a_profiles_favorites_go_with_it_and_nothing_is_stored_until_the_next_ones_are_heard() {
    let stored = json!([{"url": DOCS, "name": "Docs"}]).to_string();
    let (mut world, _engine) = start_on(keeping_settings(&[(FAVORITES, &stored)]));
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile_home(),
        desktops: vec![Desktop {
            id: "home/desktop_1".into(),
            profile_id: ProfileID::new("home"),
            ..desktop(with_browser(OTHER), 1)
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    let bar = Target::key(format!("tile.{TILE}.favorites.home/desktop_1"));
    assert!(world.screen().find(bar.clone()).is_none());
    assert_eq!(star(&world).as_deref(), Some("Add to favorites"));
    let press_star = |world: &mut World| {
        world.gesture(|app| app.click(Target::key(format!("tile.{TILE}.favorite"))));
        world.settle();
    };
    press_star(&mut world);
    assert!(world.daemon.sent_of("set_setting").is_empty());

    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        profile_id: Some(ProfileID::new("home")),
        settings: Some([(FAVORITES.to_owned(), String::new())].into()),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.settle();
    press_star(&mut world);
    let set = world.daemon.sent_of("set_setting").pop().unwrap();
    assert_eq!(set["profile_id"], json!("home"));
    assert!(world.screen().find(bar).is_some());
}

#[test]
fn a_popped_out_tile_stars_its_page_and_opens_a_favorite_in_its_window() {
    let (mut world, engine, window) = start_popped_out(MAIL);
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some(
            [(
                FAVORITES.to_owned(),
                json!([{"url": DOCS, "name": "Docs"}]).to_string(),
            )]
            .into(),
        ),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.settle();
    engine.take();
    let star = Target::key(format!("tile.{TILE}.favorite"));
    world.tile_gesture(&window, |app| app.click(star));
    let set = world.daemon.sent_of("set_setting").pop().unwrap();
    assert!(set["value"].as_str().unwrap().contains(MAIL));
    world.tile_gesture(&window, |app| app.click(Target::key(favorite_key(0))));
    assert_eq!(tab_asks(engine.take()), [Asked::Navigate(DOCS.into())]);

    world.tile_gesture(&window, |app| app.right_click(Target::key(favorite_key(0))));
    world.tile_gesture(&window, |app| {
        app.runtime.resolve_popup(Some("rename")).unwrap()
    });
    world.tile_gesture(&window, |app| app.type_text("📚"));
    let enter = KeyEvent {
        key: Key::Enter,
        mods: Mods::default(),
    };
    world.tile_gesture(&window, |app| app.key(enter));
    let set = world.daemon.sent_of("set_setting").pop().unwrap();
    assert!(set["value"].as_str().unwrap().contains("📚"));
}

fn download(profile: &str, id: u32, state: DownloadState) -> Heard {
    Heard::Download(Download {
        profile: profile.into(),
        id,
        tile: TileKey {
            desktop: format!("{profile}/desktop_1"),
            tile: TILE.into(),
        },
        name: format!("report-{id}.html"),
        state,
    })
}

fn arriving(received: i64) -> DownloadState {
    DownloadState::Running {
        received,
        total: Some(8 << 20),
    }
}

fn saved(id: u32) -> DownloadState {
    DownloadState::Saved(format!("/downloads/report-{id}.html").into())
}

fn on_shelf(world: &World, id: u32) -> bool {
    let row = format!("tile.{TILE}.downloads.{DESKTOP}.{id}");
    world.screen().find(Target::key(row)).is_some()
}

fn press_on_shelf(world: &mut World, id: u32, button: &str) {
    let key = format!("tile.{TILE}.downloads.{DESKTOP}.{id}.{button}");
    world.gesture(|app| app.click(Target::key(key)));
}

#[test]
fn a_download_shows_under_its_page_until_the_person_cancels_it_or_has_had_time_to_open_it() {
    let (mut world, engine) = start(START);
    let whole = page_rect(&world);

    page_says(&mut world, download("work", 1, arriving(1 << 20)));
    page_says(&mut world, download("work", 2, arriving(0)));
    assert!(on_shelf(&world, 1) && on_shelf(&world, 2));
    assert!(
        page_rect(&world)[3] < whole[3],
        "the shelf stands below the page"
    );
    press_on_shelf(&mut world, 1, "cancel");
    page_says(&mut world, download("work", 1, DownloadState::Cancelled));
    assert!(!on_shelf(&world, 1));

    page_says(&mut world, download("work", 2, saved(2)));
    press_on_shelf(&mut world, 2, "open");
    assert_eq!(notice(&world), None);
    press_on_shelf(&mut world, 2, "show");
    let said = notice(&world).expect("a file that is gone is said to be");
    assert!(said.contains("report-2.html"), "{said}");
    let path = PathBuf::from("/downloads/report-2.html");
    assert_eq!(
        engine.files.take(),
        [
            FileAsked::Cancel("work".into(), 1),
            FileAsked::Open(path.clone()),
            FileAsked::Show(path),
        ]
    );

    world.advance(Duration::from_secs(20));
    assert!(!on_shelf(&world, 2));
    assert_eq!(page_rect(&world), whole);

    let failed = DownloadState::Failed("the connection was lost.".into());
    page_says(&mut world, download("work", 3, failed));
    world.advance(Duration::from_secs(60));
    assert!(on_shelf(&world, 3), "a failure stays until it is dismissed");
    press_on_shelf(&mut world, 3, "dismiss");
    assert!(!on_shelf(&world, 3));
    rest(&mut world);
}

#[test]
fn a_download_out_of_sight_says_how_it_ended_once_and_only_in_its_own_profile() {
    let (mut world, _engine) = start(START);
    page_says(&mut world, download("work", 1, arriving(0)));
    for current in ["work/desktop_2", "work/desktop_3"] {
        switch_to(&mut world, current);
    }
    page_says(&mut world, download("home", 7, saved(7)));
    assert_eq!(
        notice(&world),
        None,
        "another profile's file is not told here"
    );

    page_says(&mut world, download("work", 1, saved(1)));
    let said = notice(&world).expect("the window says the file is saved");
    assert!(said.contains("report-1.html"), "{said}");
    world.advance(Duration::from_secs(30));
    assert_eq!(notice(&world), None);

    switch_to(&mut world, DESKTOP);
    assert!(on_shelf(&world, 1), "it waits on its shelf to be opened");
    assert!(!on_shelf(&world, 7));
    assert_eq!(notice(&world), None);
    world.advance(Duration::from_secs(20));
    assert!(!on_shelf(&world, 1));

    page_says(&mut world, download("work", 2, arriving(0)));
    lay_out(&mut world, pane("a"), 9);
    let said = notice(&world).expect("closing the tile says the file goes on");
    assert!(said.contains("report-2.html"), "{said}");
    world.advance(Duration::from_secs(30));
    page_says(&mut world, download("work", 2, saved(2)));
    assert!(notice(&world).is_some_and(|said| said.contains("report-2.html")));
    world.advance(Duration::from_secs(30));

    show_profile_home(&mut world);
    let said = notice(&world).expect("its own profile tells the file once it is shown");
    assert!(said.contains("report-7.html"), "{said}");
    world.advance(Duration::from_secs(30));
    rest(&mut world);
}

#[test]
fn an_unconfirmed_download_waits_for_a_settled_save_or_discards_without_notifying_saved() {
    let (mut world, engine) = start(START);
    let confirming = |why: &str| DownloadState::Confirming(why.into());

    ask(
        &mut world,
        "nav-1",
        "navigate",
        json!({ "url": "https://agent.example/file.pdf" }),
    );
    assert_eq!(
        engine.person_navigations.take(),
        Vec::<String>::new(),
        "an agent navigation is never marked as initiated by the person"
    );
    press(&mut world, Action::BrowserOpenTile);
    world.gesture(|app| app.type_text("https://person.example/file.pdf"));
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(
        engine.person_navigations.take(),
        ["https://person.example/file.pdf"],
        "a navigation entered in the address bar is marked as initiated by the person"
    );

    page_says(
        &mut world,
        download("work", 1, confirming("This file type can run on your Mac.")),
    );
    assert!(on_shelf(&world, 1));
    press_on_shelf(&mut world, 1, "save");
    assert_eq!(
        engine.files.take(),
        [],
        "a press meant for what was there before the shelf saves nothing"
    );
    press_on_shelf(&mut world, 1, "discard");
    assert_eq!(
        engine.files.take(),
        [FileAsked::Confirm("work".into(), 1, false)],
        "discard takes a press at once"
    );
    page_says(&mut world, download("work", 1, DownloadState::Cancelled));
    assert!(!on_shelf(&world, 1));

    page_says(
        &mut world,
        download(
            "work",
            2,
            confirming("Offered by the page without a click."),
        ),
    );
    world.advance(Duration::from_secs(1));
    press_on_shelf(&mut world, 2, "save");
    assert_eq!(
        engine.files.take(),
        [FileAsked::Confirm("work".into(), 2, true)]
    );
    page_says(&mut world, download("work", 2, arriving(512)));
    page_says(&mut world, download("work", 2, saved(2)));
    assert!(on_shelf(&world, 2));
    world.advance(Duration::from_secs(20));
    assert!(!on_shelf(&world, 2));

    page_says(
        &mut world,
        download("work", 3, confirming("This file type can run on your Mac.")),
    );
    switch_to(&mut world, "work/desktop_2");
    world.advance(Duration::from_secs(30));
    assert_eq!(
        notice(&world),
        None,
        "an unconfirmed download out of sight is never reported as saved"
    );
    assert_eq!(engine.files.take(), []);

    switch_to(&mut world, DESKTOP);
    assert!(
        on_shelf(&world, 3),
        "it still waits for the person's decision"
    );
    lay_out(&mut world, pane("a"), 9);
    assert_eq!(
        engine.files.take(),
        [FileAsked::Confirm("work".into(), 3, false)],
        "closing the tile discards an unconfirmed download"
    );
    assert_eq!(notice(&world), None);
    rest(&mut world);
}

fn finds(world: &mut World, words: &str) -> Vec<(String, Option<String>)> {
    if world.screen().find(Target::key("palette.field")).is_none() {
        press(world, Action::UiActionMenu);
    }
    world.gesture(|app| {
        app.press("mod+a");
        app.type_text(words);
    });
    let rows = world.screen().all(Target::role("list-box-option"));
    (rows.into_iter())
        .filter(|row| (row.key.as_deref()).is_some_and(|key| key.starts_with("palette.row.tile:")))
        .map(|row| (row.name.unwrap_or_default(), row.description))
        .collect()
}

fn row_saying(name: &str, detail: &str) -> Vec<(String, Option<String>)> {
    vec![(name.to_owned(), Some(detail.to_owned()))]
}

const CHAT: &str = "https://chat.example/client/T1";
const CHAT_TITLE: &str = "general (Channel) - Acme - Slack";

/// A browser tile with a page of plans shown, a pinned chat renamed to an emoji and a mail behind.
fn plans_chat_and_mail() -> Value {
    let mut browser = browser_with_tabs(&[CHAT, START, MAIL], 1);
    browser["tabs"][0]["name"] = json!("💬");
    browser["tabs"][0]["title"] = json!(CHAT_TITLE);
    browser["tabs"][0]["pinned"] = json!(true);
    browser["tabs"][1]["title"] = json!("Plans");
    browser["tabs"][2]["title"] = json!("Inbox - me@mail.example - Mail");
    browser
}

#[test]
fn the_palette_finds_a_tab_behind_the_shown_one_by_name_title_or_address_and_shows_it() {
    let (mut world, engine) = start_on(daemon(row(vec![pane("a"), plans_chat_and_mail()])));
    engine_tells(&mut world);
    let chat = row_saying("💬", CHAT_TITLE);
    for words in ["💬", "general acme", "chat.example/client"] {
        assert_eq!(finds(&mut world, words), chat, "{words}");
    }
    let mail_site = MAIL.split('/').nth(2).unwrap();
    let mail = row_saying("Inbox - me@mail.example - Mail", mail_site);
    assert_eq!(finds(&mut world, "inbox"), mail);
    assert_eq!(finds(&mut world, "web").len(), 3, "each tab of the tile");
    assert_eq!(finds(&mut world, "no such page"), vec![]);

    engine.take();
    finds(&mut world, "inbox");
    key(&mut world, Key::Enter, Mods::default());
    assert_eq!(tab_asks(engine.take()), vec![Asked::SelectTab(2)]);
    assert!(world.screen().find(Target::key("palette.field")).is_none());
    rest(&mut world);
}

#[test]
fn the_palette_finds_a_tab_on_a_desktop_whose_page_is_not_loaded_and_goes_there() {
    let dir = tempfile::tempdir().unwrap();
    let there = two_desktops(pane("a"), vec![plans_chat_and_mail()]);
    let mut world = launched_with(&dir.path().join("prefs.json"), there);
    assert_eq!(finds(&mut world, "slack"), row_saying("💬", CHAT_TITLE));
    key(&mut world, Key::Enter, Mods::default());
    let stored = world.daemon.sent_of("desktop_update_tile").pop().unwrap();
    assert_eq!(
        (&stored["desktop_id"], &stored["tile_tab_shown"]),
        (&json!(SECOND_DESKTOP), &json!(0))
    );
    let shown = world.daemon.sent_of("desktop_show_leaf").pop().unwrap();
    assert_eq!(
        (&shown["desktop_id"], &shown["leaf_id"]),
        (&json!(SECOND_DESKTOP), &json!(TILE))
    );
}

#[test]
fn the_palette_finds_the_only_tab_of_a_browser_by_its_own_name_and_its_pages_title() {
    let mut mail = browser_at(MAIL);
    let title = "Inbox of everything";
    mail["tabs"] =
        json!([{"id": "tab-0", "url": MAIL, "title": title, "name": "📬", "pinned": true}]);
    mail["tab_shown"] = json!(0);
    let (mut world, _engine) = start_on(daemon(row(vec![pane("a"), mail])));
    for words in ["📬", "everything"] {
        assert_eq!(finds(&mut world, words), row_saying("📬", title), "{words}");
    }
}

fn page_is_at(world: &mut World, index: usize, url: &str, title: &str) {
    with_open(&page_id(), |open| {
        open.tabs[index].url = url.into();
        open.tabs[index].title = title.into();
    });
    engine_tells(world);
}

/// What the chat's pinned tab says is unread, in the strip and in its sidebar row.
fn unread_in_chat(world: &World) -> [Option<String>; 2] {
    let said = |target| world.screen().find(target).and_then(|shown| shown.value);
    [
        said(strip_tab(0)),
        said(Target::key(tab_row_key(DESKTOP, "tab-0"))),
    ]
}

fn both(said: &str) -> [Option<String>; 2] {
    [Some(said.to_owned()), Some(said.to_owned())]
}

fn start_with_a_chat_behind() -> World {
    let (mut world, _engine) = start_on(daemon(row(vec![pane("a"), plans_chat_and_mail()])));
    engine_tells(&mut world);
    world
}

#[test]
fn a_pinned_tab_says_at_once_what_its_pages_title_says_is_unread() {
    let mut world = start_with_a_chat_behind();
    let list = "https://mail.google.com/mail/u/0/#inbox";
    let one_mail = "https://mail.google.com/mail/u/0/#inbox/FMfcgzQXJWDsKxZwLmNpRtVbCdFgHjKl";
    for (url, title, said) in [
        (CHAT, "general (Channel) - Acme - Slack", None),
        (CHAT, "* general (Channel) - Acme - Slack", Some("unread")),
        (
            CHAT,
            "! Ada (DM) - Acme - 1 new item - Slack",
            Some("1 unread"),
        ),
        (
            CHAT,
            "general (Channel) - Acme - 3 new items - Slack",
            Some("3 unread"),
        ),
        (CHAT, "general (Channel) - Acme - Slack", None),
        (
            list,
            "Inbox (12) - me@acme.example - Acme Mail",
            Some("12 unread"),
        ),
        (
            list,
            "Inbox (1,234) - me@acme.example - Gmail",
            Some("99+ unread"),
        ),
        (one_mail, "Offsite (12) - me@acme.example - Gmail", None),
        (list, "Inbox - me@acme.example - Gmail", None),
        (CHAT, "(5+) Messages", Some("5+ unread")),
        (CHAT, "(0) Messages", None),
        (CHAT, "(draft) Messages", None),
        (CHAT, "Rocky (1976) - Films", None),
        (CHAT, "* Notes", None),
    ] {
        page_is_at(&mut world, 0, url, title);
        let said = said.map(str::to_owned);
        assert_eq!(unread_in_chat(&world), [said.clone(), said], "{title}");
    }
    rest(&mut world);
}

#[test]
fn an_unpinned_tab_shows_no_unread_mark_but_its_folded_browser_row_does_until_all_is_read() {
    let mut world = start_with_a_chat_behind();
    let folded = |world: &World| {
        let row = world.screen().find(Target::key(browser_row(DESKTOP)));
        row.expect("the browser's row shows").value
    };
    page_is_at(&mut world, 2, MAIL, "(3) Inbox");
    let mail = Target::key(tab_row_key(DESKTOP, "tab-2"));
    assert_eq!(world.screen().find(mail).unwrap().value, None);
    world.gesture(|app| app.click(fold_button(DESKTOP)));
    assert_eq!(folded(&world).as_deref(), Some("3 tabs, unread"));
    page_is_at(&mut world, 2, MAIL, "Inbox");
    assert_eq!(folded(&world).as_deref(), Some("3 tabs"));
}

#[test]
fn a_browsers_only_tab_says_what_is_unread_on_the_browsers_row_once_it_is_pinned() {
    let (mut world, _engine) = start_pinned();
    let value = |world: &World| {
        let row = world.screen().find(Target::key(browser_row(DESKTOP)));
        row.expect("the browser's row shows").value
    };
    let stored = row(vec![pane("a"), stored_layout(&world)]);
    lay_out(&mut world, stored, 3);
    page_is_titled(&mut world, "(3) Inbox");
    assert_eq!(value(&world).as_deref(), Some("3 unread"));
    page_is_titled(&mut world, "Inbox");
    assert_eq!(value(&world), None);
}

#[test]
fn a_title_that_flashes_its_count_leaves_a_steady_mark_until_the_person_goes_to_the_tab() {
    let mut world = start_with_a_chat_behind();
    let flashes = |world: &mut World| {
        for title in [
            "2 notifications",
            "Telegram Web",
            "2 notifications",
            "Telegram Web",
        ] {
            page_is_at(world, 0, CHAT, title);
            assert_eq!(unread_in_chat(world), both("2 unread"), "{title}");
        }
    };
    flashes(&mut world);
    world.gesture(|app| app.click(strip_tab(0)));
    engine_tells(&mut world);
    assert_eq!(unread_in_chat(&world), [None, None], "showing the tab");

    flashes(&mut world);
    page_says(&mut world, Heard::Focused { page: page_id() });
    assert_eq!(unread_in_chat(&world), [None, None], "going into its page");
}

#[test]
fn going_to_a_tab_while_its_title_shows_the_flashing_count_clears_the_mark_once_the_flashing_stops()
{
    let arrivals: [fn(&mut World); 2] = [
        |world| world.gesture(|app| app.click(strip_tab(0))),
        |world| {
            world.gesture(|app| app.click(strip_tab(0)));
            engine_tells(world);
            page_is_at(world, 0, CHAT, "Telegram Web");
            page_is_at(world, 0, CHAT, "2 notifications");
            assert_eq!(unread_in_chat(world), both("2 unread"), "it flashes again");
            page_says(world, Heard::Focused { page: page_id() });
        },
    ];
    for arrive in arrivals {
        let mut world = start_with_a_chat_behind();
        page_is_at(&mut world, 0, CHAT, "2 notifications");
        arrive(&mut world);
        engine_tells(&mut world);
        engine_tells(&mut world);
        page_is_at(&mut world, 0, CHAT, "Telegram Web");
        assert_eq!(unread_in_chat(&world), [None, None]);
    }
}

#[test]
fn coming_back_to_a_flashing_tab_its_browser_shows_already_clears_the_mark() {
    let arrivals: [fn(&mut World); 3] = [
        |world| world.gesture(|app| app.click(Target::key(tab_row_key(DESKTOP, "tab-0")))),
        |world| world.gesture(|app| app.click(strip_tab(0))),
        |world| {
            finds(world, "💬");
            key(world, Key::Enter, Mods::default());
        },
    ];
    for (by, arrive) in arrivals.into_iter().enumerate() {
        for last in ["Telegram Web", "2 notifications"] {
            let mut browser = plans_chat_and_mail();
            browser["tab_shown"] = json!(0);
            let (mut world, _engine) = start_on(daemon(row(vec![pane("a"), browser])));
            for title in ["2 notifications", "Telegram Web", last] {
                page_is_at(&mut world, 0, CHAT, title);
            }
            let [strip, _] = unread_in_chat(&world);
            assert_eq!(strip.as_deref(), Some("2 unread"), "{by} {last}");
            arrive(&mut world);
            page_is_at(&mut world, 0, CHAT, "Telegram Web");
            let [strip, _] = unread_in_chat(&world);
            assert_eq!(strip, None, "{by} {last}");
            rest(&mut world);
        }
    }
}

#[test]
fn a_tab_whose_page_is_not_loaded_says_what_was_unread_when_it_last_was() {
    let dir = tempfile::tempdir().unwrap();
    let mut browser = plans_chat_and_mail();
    browser["tabs"][0]["title"] = json!("general (Channel) - Acme - 3 new items - Slack");
    let there = two_desktops(pane("a"), vec![browser]);
    let world = launched_with(&dir.path().join("prefs.json"), there);
    let row = Target::key(tab_row_key(SECOND_DESKTOP, "tab-0"));
    let said = world.screen().find(row).unwrap().value;
    assert_eq!(said.as_deref(), Some("3 unread"));
}
