//! Browser tiles: a desktop's in-app browser, whose page an agent opens and drives with
//! `attn browser` and the person watches, browses and signs in on. The page is a native web
//! view over the window that shows its tile ([`host::BrowserHost`]). The main window owns every
//! page: it decides which exist and where each shows, and answers the daemon's
//! `browser_control_request`s with what the page says. A tile window tells it where its page
//! shows, and hands the page its keyboard.

mod host;
mod view;

#[cfg(target_os = "macos")]
pub mod mac;

use std::collections::HashMap;
use std::sync::Arc;

use attn_client::{Desktop, Facts, Reply, TileKey};
use attn_protocol::{
    BrowserControlRequestMessage, BrowserControlResultMessage, BrowserTab, DesktopDockTileMessage,
    DesktopUpdateTileMessage,
};
use rune::{TextEdit, Tx};
use serde_json::{Map, Value};

pub use host::{
    Alert, AlertKind, BrowserHost, Control, Heard, PageEdit, PageId, Pick, PickLayer, Placement,
    Proposal, Proposed, Tab, claims_key, forget_tab, hear, hosts_pages, page_alert,
    page_alert_in_tab, page_edit, quit, set_shown_tab, use_host,
};
pub(crate) use view::{address_input, page_area, page_slot};

use crate::State;
use crate::desktop::layout::{LeafKind, Node};
use crate::keymap::PageKey;
use crate::requests::Answer;
use crate::requests::Refused;

pub(crate) const KIND: &str = "browser";
/// The id of a desktop's one browser tile, as the daemon names it (`internal/daemon/browser.go`).
const TILE_ID: &str = "tile-browser";

/// The daemon reads at most 32 MiB from the app (`maxTrustedAppWebSocketReadBytes` in
/// `internal/daemon/websocket.go`); a result past this says so instead of ending the connection.
const MAX_RESULT_BYTES: usize = 24 * 1024 * 1024;
/// How often a `wait_for` asks the page again, and how long it waits when the agent gives no
/// timeout.
const WAIT_PROBE_SECS: f64 = 0.05;
const WAIT_DEFAULT_MS: f64 = 5_000.0;
const WAIT_LONGEST_MS: f64 = 120_000.0;
/// How long after a page opens or its tabs change otherwise a change of titles alone stores as
/// often as [`TITLE_SETTLING_REPORT_SECS`], as a load takes its title in a step or two.
const TITLE_SETTLE_SECS: f64 = 10.0;
const TITLE_SETTLING_REPORT_SECS: f64 = 1.0;
/// How often, past that, a page whose title keeps changing, such as one that counts unread mail
/// in it, stores its tabs again.
const TITLE_REPORT_SECS: f64 = 30.0;

/// The window's browser pages, by the tile that shows each.
#[derive(Default)]
pub struct Browsers {
    pages: HashMap<TileKey, Page>,
    /// What each tile's address field holds.
    addresses: HashMap<TileKey, TextEdit>,
    /// Each tile's tabs, as its page last told them, while it has more than one.
    tabs: HashMap<TileKey, Tabs>,
    /// The page that holds the keyboard, until a click or a key gives it back to the window.
    focused: Option<PageId>,
    asks: Option<AsksPage>,
    /// In a tile window, its browser tile's page and where the window shows it.
    out: Option<Out>,
    /// The commit (`rune::commit_generation`) whose frame the pages were last placed from,
    /// while none of them still moved in it; `None` places them again at the next poll.
    placed_at: Option<u64>,
    waits: HashMap<String, Wait>,
    /// Counts changes to what the tiles show of the pages, for the view's memo.
    revision: u64,
    wanted: Wanted,
}

/// The browser tiles `wanted` found, read again only when the desktops or the desktops it
/// loads change, so a frame costs the same however many desktops the profile has.
#[derive(Default)]
struct Wanted {
    of: Arc<Vec<Desktop>>,
    profile: String,
    loaded: (Option<String>, Option<String>),
    tiles: Vec<(TileKey, String)>,
}

struct Page {
    /// The address the page loaded or browsed to.
    url: String,
    /// The address the tile stored when the window last looked: the page goes elsewhere only
    /// when this changes, so storing where it browsed loads nothing.
    stored: String,
    shown: Option<Placement>,
    /// Where the tile window the page's tile popped out into shows it.
    reported: Option<Placement>,
    /// The locations this page asked the daemon to store, oldest first, until the daemon's
    /// copy of the tile shows each: the daemon storing one of these is the page's own echo.
    sent: Vec<String>,
    /// What the page told the daemon of its tabs.
    told: Told,
}

/// What a page told the daemon of its tabs, and what waits to be told.
#[derive(Default)]
struct Told {
    /// The tabs the daemon stores as the page last told them, or found stored when the page
    /// opened; None while it stores one tab.
    tabs: Option<Tabs>,
    /// Until when the page tells each change of titles alone at once.
    settling_until: f64,
    /// When the page last told a change of titles alone, since it last told any other change.
    titled_at: Option<f64>,
    /// A change of titles alone that waits until this runtime second.
    due: Option<(Tabs, f64)>,
}

/// A page's tabs and the one it shows.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tabs {
    pub(crate) tabs: Vec<Tab>,
    pub(crate) shown: usize,
}

impl Tabs {
    fn one(tab: Tab) -> Tabs {
        Tabs {
            tabs: vec![tab],
            shown: 0,
        }
    }

    fn shown_url(&self) -> &str {
        &self.tabs[self.shown].url
    }

    /// The same tabs in the same order showing the same one, titles aside.
    fn same_but_titles(&self, other: &Tabs) -> bool {
        self.shown == other.shown
            && self.tabs.len() == other.tabs.len()
            && (self.tabs.iter().zip(&other.tabs)).all(|(a, b)| a.id == b.id && a.url == b.url)
    }
}

/// The page the Asks panel shows its web tabs in, while the ask on screen has one: its own
/// page, so no browser tile's page goes elsewhere under the person.
struct AsksPage {
    /// The address of the web tab the page last loaded.
    url: String,
    shown: Option<Placement>,
    /// The control of the Asks sheet that had focus when a click gave the page the keyboard:
    /// the sheet always holds focus, so the page keeps the keyboard until that focus moves.
    keys_beside: Option<String>,
}

struct Out {
    page: TileKey,
    /// Where the window last said the page shows.
    at: Option<Placement>,
    /// The main window placed the page in this window, so the page can take its keyboard.
    placed: bool,
}

/// A `wait_for` that asks the page again until its element is ready or its time runs out.
struct Wait {
    page: TileKey,
    params: Map<String, Value>,
    /// Runtime seconds when the wait gives up, and when it asks the page next.
    until: f64,
    next: Option<f64>,
    asked_ms: f64,
    host_ms: f64,
}

impl Browsers {
    pub(crate) fn address(&self, page: &TileKey) -> Option<&TextEdit> {
        self.addresses.get(page)
    }

    pub(crate) fn address_mut(&mut self, page: &TileKey) -> &mut TextEdit {
        self.revision += 1;
        self.addresses.entry(page.clone()).or_default()
    }

    /// The tile's tabs, while its page has more than one.
    pub(crate) fn tabs(&self, page: &TileKey) -> Option<&Tabs> {
        self.tabs.get(page)
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }
}

/// The browser tiles whose pages the main window keeps: those on the current desktop and the
/// one before it, and those popped out into tile windows, each
/// with the address its tile stores.
fn wanted(state: &mut State) -> Vec<(TileKey, String)> {
    if state.window.tile.is_some() {
        return Vec::new();
    }
    let facts = &state.facts;
    let current = facts.current_desktop().map(|d| d.id.as_str());
    let previous = state.window.desk.previous_desktop.as_deref();
    let memo = &mut state.browser.wanted;
    if !Arc::ptr_eq(&memo.of, &facts.desktops)
        || memo.profile != facts.profiles.selected
        || memo.loaded.0.as_deref() != current
        || memo.loaded.1.as_deref() != previous
    {
        memo.tiles = tiles_of(facts, current, previous);
        memo.of = facts.desktops.clone();
        memo.profile.clone_from(&facts.profiles.selected);
        memo.loaded = (current.map(str::to_owned), previous.map(str::to_owned));
    }
    memo.tiles.clone()
}

fn tiles_of(
    facts: &Facts,
    current: Option<&str>,
    previous: Option<&str>,
) -> Vec<(TileKey, String)> {
    facts
        .desktops
        .iter()
        .filter(|d| d.profile_id == facts.profiles.selected)
        .flat_map(|desktop| {
            let Some(tree) = desktop.tree() else {
                return Vec::new();
            };
            let loaded =
                Some(desktop.id.as_str()) == current || Some(desktop.id.as_str()) == previous;
            tree.leaves()
                .into_iter()
                .filter(|leaf| loaded || leaf.window.is_some())
                .filter_map(|leaf| match &leaf.kind {
                    LeafKind::Tile { kind, params, .. } if kind == KIND => Some((
                        TileKey {
                            desktop: desktop.id.clone(),
                            tile: leaf.id.clone(),
                        },
                        params.clone().unwrap_or_default(),
                    )),
                    _ => None,
                })
                .collect()
        })
        .filter(|(_, url)| !url.is_empty())
        .collect()
}

/// Opens, points and frees pages to match the tiles, places each where its tile shows, and
/// takes what the pages said. Runs at the start of every frame; true when the view reads
/// something that changed.
pub(crate) fn follow(state: &mut State, tx: &mut Tx) -> bool {
    if !hosts_pages() {
        return false;
    }
    if state.window.tile.is_some() {
        return follow_out(state, tx);
    }
    let mut changed = keep_pages(state, tx.clock());
    changed |= keep_asks_page(state);
    if changed {
        place_again(state);
    }
    changed |= heard(state, tx);
    tell_due_tabs(state, tx);
    changed |= probe_waits(state, tx);
    place_pages(state, tx);
    hand_keys(state, tx);
    changed
}

/// The browser tile whose address field has the keyboard, so the window's keys act on it.
pub(crate) fn address_tile(focused: Option<&str>) -> Option<&str> {
    Some(focused?.strip_prefix("tile.")?.split_once(".address.")?.0)
}

fn keep_pages(state: &mut State, now: f64) -> bool {
    let wanted = wanted(state);
    let mut changed = false;
    let mut addressed = Vec::new();
    let gone: Vec<TileKey> = state
        .browser
        .pages
        .keys()
        .filter(|key| !wanted.iter().any(|(w, _)| w == *key))
        .cloned()
        .collect();
    for key in gone {
        close_page(state, &key);
        changed = true;
    }
    for (key, url) in wanted {
        let Some(page) = state.browser.pages.get_mut(&key) else {
            open_page(state, &key, &url, now);
            addressed.push((key, url));
            changed = true;
            continue;
        };
        if page.stored == url {
            continue;
        }
        page.stored = url.clone();
        let echo = page.sent.iter().position(|sent| *sent == url);
        match echo {
            Some(at) => drop(page.sent.drain(..=at)),
            None => page.sent.clear(),
        }
        if echo.is_none() && page.url != url {
            host::with_host(|h| h.navigate(&PageId::Tile(key.clone()), &url));
            page.url = url.clone();
            addressed.push((key, url));
            changed = true;
        }
    }
    for (page, url) in addressed {
        show_address(state, &page, &url);
    }
    changed
}

/// Opens the tile's page at `url` with the tabs its tile stores: only the shown one loads.
fn open_page(state: &mut State, key: &TileKey, url: &str, now: f64) {
    let stored = stored_tabs(state, key);
    let restored = stored.clone().unwrap_or_else(|| Tabs::one(Tab::at(url)));
    host::with_host(|h| h.open(&PageId::Tile(key.clone()), &restored.tabs, restored.shown));
    state.browser.pages.insert(
        key.clone(),
        Page {
            url: url.to_owned(),
            stored: url.to_owned(),
            shown: None,
            reported: None,
            sent: Vec::new(),
            told: Told {
                tabs: stored,
                settling_until: now + TITLE_SETTLE_SECS,
                ..Told::default()
            },
        },
    );
}

fn close_page(state: &mut State, key: &TileKey) {
    let page = PageId::Tile(key.clone());
    let mut abandoned = host::forget(&page);
    for wait_id in take_waits(state, key) {
        if !abandoned.contains(&wait_id) {
            abandoned.push(wait_id);
        }
    }
    for request_id in abandoned {
        answer(state, request_id, Err("the browser tile closed".into()));
    }
    host::with_host(|h| h.close(&page));
    let browsers = &mut state.browser;
    browsers.pages.remove(key);
    browsers.addresses.remove(key);
    browsers.tabs.remove(key);
    browsers.revision += 1;
    browsers.focused.take_if(|f| *f == page);
}

fn take_waits(state: &mut State, page: &TileKey) -> Vec<String> {
    let ids: Vec<String> = state
        .browser
        .waits
        .iter()
        .filter(|(_, wait)| wait.page == *page)
        .map(|(id, _)| id.clone())
        .collect();
    for id in &ids {
        state.browser.waits.remove(id);
    }
    ids
}

fn fail_waits(state: &mut State, page: &TileKey, reason: &str) {
    for id in take_waits(state, page) {
        host::settle(&id);
        answer(state, id, Err(reason.to_owned()));
    }
}

/// Opens, points and frees the Asks panel's page to match the web tabs of the ask on screen:
/// it lives while that ask's panel has one, and loads the one the panel shows.
fn keep_asks_page(state: &mut State) -> bool {
    let kept = crate::asks::panel::has_web(state);
    let shown = crate::asks::panel::shown_web(state);
    let browsers = &mut state.browser;
    match (browsers.asks.as_mut(), kept, shown) {
        (Some(_), false, _) => {
            let _ = host::forget(&PageId::Asks);
            host::with_host(|h| h.close(&PageId::Asks));
            browsers.asks = None;
            browsers.focused.take_if(|f| *f == PageId::Asks);
            true
        }
        (None, true, Some(url)) => {
            host::with_host(|h| h.open(&PageId::Asks, &[Tab::at(&url)], 0));
            browsers.asks = Some(AsksPage {
                url,
                shown: None,
                keys_beside: None,
            });
            true
        }
        (Some(page), true, Some(url)) if page.url != url => {
            if is_artifact(&page.url) == is_artifact(&url) {
                host::with_host(|h| h.navigate(&PageId::Asks, &url));
            } else {
                let _ = host::forget(&PageId::Asks);
                host::with_host(|h| h.close(&PageId::Asks));
                host::with_host(|h| h.open(&PageId::Asks, &[Tab::at(&url)], 0));
                page.shown = None;
                page.keys_beside = None;
                browsers.focused.take_if(|f| *f == PageId::Asks);
            }
            page.url = url;
            true
        }
        _ => false,
    }
}

/// Whether `url` is an artifact's, which the page loads with a configuration of its own.
fn is_artifact(url: &str) -> bool {
    crate::artifact::is_page(url)
}

/// The Asks panel's page told the app where its artifact is: its page address follows, so the
/// page loads nothing for it.
fn follow_asks_page(state: &mut State) {
    let shown = crate::asks::panel::shown_web(state);
    if let (Some(page), Some(url)) = (state.browser.asks.as_mut(), shown) {
        page.url = url;
    }
}

/// The page's address field shows `url`, in the tile window the tile popped out into too.
fn show_address(state: &mut State, page: &TileKey, url: &str) {
    *state.browser.address_mut(page) = TextEdit::new(url);
    let shown = TextEdit::new(url);
    let to = page.clone();
    state.window.desk.windows.to_window(
        &page.desktop,
        &page.tile,
        Box::new(move |state: &mut State, _: &mut Tx| {
            *state.browser.address_mut(&to) = shown;
        }),
    );
}

fn heard(state: &mut State, tx: &mut Tx) -> bool {
    let mut changed = false;
    for heard in host::take_heard() {
        match heard {
            Heard::Located {
                page: PageId::Tile(page),
                url,
            } => changed |= located(state, page, url, tx),
            Heard::Located {
                page: PageId::Asks,
                url,
            } => {
                crate::artifact::located(state, &PageId::Asks, &url);
                follow_asks_page(state);
                changed = true;
            }
            Heard::Served { page, url, version } => {
                let took = crate::artifact::served(state, &page, &url, version);
                if let (PageId::Asks, Some(id)) = (&page, took) {
                    crate::asks::panel::saw(state, id, version);
                }
                follow_asks_page(state);
                changed = true;
            }
            Heard::Picked { page, pick } => {
                changed |= crate::artifact::comments::picked(state, &page, pick, tx)
            }
            Heard::PickLayerLoaded { page } => {
                crate::artifact::comments::layer_loaded(state, &page)
            }
            Heard::Proposed {
                page,
                url,
                proposal,
                reply,
            } => {
                let outcome = match page {
                    PageId::Asks => crate::asks::proposals::proposed(state, &url, proposal),
                    PageId::Tile(_) => Err(crate::asks::proposals::NOT_FROM_AN_ASK.to_owned()),
                };
                changed |= outcome.is_ok();
                host::with_host(|h| h.proposed(&page, reply, outcome));
            }
            Heard::Focused {
                page: PageId::Tile(page),
            } => changed |= page_focused(state, page, tx),
            Heard::Focused { page: PageId::Asks } => {
                if let Some(page) = state.browser.asks.as_mut() {
                    page.keys_beside = tx.focused().map(str::to_owned);
                    state.browser.focused = Some(PageId::Asks);
                    changed = true;
                }
            }
            Heard::Answered { request_id, result } => answered(state, request_id, result, tx),
            Heard::Alerted { page, tab } => alerted(state, &page, tab),
            Heard::Abandoned { request_id, reason } => {
                state.browser.waits.remove(&request_id);
                answer(state, request_id, Err(reason));
            }
            Heard::OpenExternal { url }
            | Heard::OpenTab {
                page: PageId::Asks,
                url,
            } => open_external(state, &url, tx),
            Heard::OpenTab { page, url } => host::with_host(|h| h.open_tab(&page, Tab::at(&url))),
            Heard::Tabs {
                page: PageId::Tile(page),
                tabs,
                shown,
            } => changed |= tabs_heard(state, page, Tabs { tabs, shown }, tx),
            Heard::Tabs {
                page: PageId::Asks, ..
            } => {}
        }
    }
    changed
}

fn open_external(state: &mut State, url: &str, tx: &mut Tx) {
    if let Err(why) = tx.open_url(url) {
        state
            .window
            .notify(format!("Could not open {url}: {why}"), tx);
    }
}

/// The tile's page opened, closed, showed or renamed a tab: its strip shows them, in the tile
/// window too while the tile is out, and only while there is more than one, and the daemon
/// stores them, so they come back when the page opens again.
fn tabs_heard(state: &mut State, page: TileKey, heard: Tabs, tx: &mut Tx) -> bool {
    tell_tabs(state, &page, heard.clone(), tx);
    let strip = (heard.tabs.len() > 1).then_some(heard);
    if !set_tabs(state, page.clone(), strip.clone()) {
        return false;
    }
    let to = page.clone();
    state.window.desk.windows.to_window(
        &page.desktop,
        &page.tile,
        Box::new(move |state: &mut State, _: &mut Tx| {
            set_tabs(state, to, strip);
        }),
    );
    true
}

fn set_tabs(state: &mut State, page: TileKey, strip: Option<Tabs>) -> bool {
    let browsers = &mut state.browser;
    if browsers.tabs.get(&page) == strip.as_ref() {
        return false;
    }
    match strip {
        Some(strip) => browsers.tabs.insert(page, strip),
        None => browsers.tabs.remove(&page),
    };
    browsers.revision += 1;
    place_again(state);
    true
}

/// Tells the daemon the page's tabs when they differ from what it stores: a page with one tab
/// tells it its address, or to clear the list it stores, and a change of titles alone waits
/// while the page told one less than [`TITLE_REPORT_SECS`] ago, or
/// [`TITLE_SETTLING_REPORT_SECS`] within [`TITLE_SETTLE_SECS`] of another change.
fn tell_tabs(state: &mut State, page: &TileKey, heard: Tabs, tx: &mut Tx) {
    let Some(known) = state.browser.pages.get_mut(page) else {
        return;
    };
    let told = &mut known.told;
    if told.tabs.as_ref() == Some(&heard) {
        told.due = None;
        return;
    }
    if heard.tabs.len() < 2 && !told.tabs.as_ref().is_some_and(|t| t.tabs.len() > 1) {
        told.due = None;
        return store_address(state, page.clone(), heard.shown_url().to_owned(), tx);
    }
    if !heard.tabs.iter().all(|tab| web_page(&tab.url)) {
        return;
    }
    let now = tx.clock();
    if !told
        .tabs
        .as_ref()
        .is_some_and(|t| t.same_but_titles(&heard))
    {
        told.settling_until = now + TITLE_SETTLE_SECS;
        told.titled_at = None;
    } else {
        let every = if now < told.settling_until {
            TITLE_SETTLING_REPORT_SECS
        } else {
            TITLE_REPORT_SECS
        };
        if let Some(at) = told.titled_at.filter(|at| now < at + every) {
            let due = at + every;
            told.due = Some((heard, due));
            tx.wake_at(due);
            return;
        }
        told.titled_at = Some(now);
    }
    told.due = None;
    store_tabs(state, page.clone(), heard, tx);
}

/// Tells the daemon the title changes that waited, once their time comes.
fn tell_due_tabs(state: &mut State, tx: &mut Tx) {
    let now = tx.clock();
    let mut ready = Vec::new();
    for (key, page) in &mut state.browser.pages {
        let Some((_, due)) = &page.told.due else {
            continue;
        };
        if now < *due {
            tx.wake_at(*due);
            continue;
        }
        if let Some((tabs, _)) = page.told.due.take() {
            page.told.titled_at = Some(now);
            ready.push((key.clone(), tabs));
        }
    }
    for (key, tabs) in ready {
        store_tabs(state, key, tabs, tx);
    }
}

fn web_page(url: &str) -> bool {
    url.split_once("://").is_some_and(|(scheme, _)| {
        scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")
    })
}

/// Asks the daemon to store `tabs` as the tile's, which makes the shown tab's address the
/// tile's: the page counts that address as its own echo, so it goes nowhere. Tabs the daemon
/// never heard, as the link dropped, go again with the page's next tabs; tabs it refused wait
/// for a change, so a refusal does not repeat with each title.
fn store_tabs(state: &mut State, page: TileKey, tabs: Tabs, tx: &mut Tx) {
    let stored = stored_url(state, &page);
    let Some(known) = state.browser.pages.get_mut(&page) else {
        return;
    };
    let shown = tabs.shown_url().to_owned();
    let echo = (known.sent.last().or(stored.as_ref()) != Some(&shown)).then_some(shown);
    if let Some(url) = &echo {
        known.sent.push(url.clone());
    }
    let before = known.told.tabs.replace(tabs.clone());
    let (desktop_id, tile_id) = (page.desktop.clone(), page.tile.clone());
    let (wire, shown) = (wire_tabs(&tabs), tabs.shown);
    state.ask(
        |request_id| DesktopUpdateTileMessage {
            request_id,
            desktop_id,
            tile_id,
            tile_tabs: Some(wire),
            tile_tab_shown: Some(shown as i64),
            ..DesktopUpdateTileMessage::new()
        },
        move |state, answer, _| {
            let unheard = matches!(answer, Answer::NotSent | Answer::Dropped);
            let Err(why) = answer.outcome() else {
                return;
            };
            eprintln!("attn-app: the browser tile's tabs were not stored: {why}");
            let Some(known) = state.browser.pages.get_mut(&page) else {
                return;
            };
            if let Some(url) = echo {
                known.sent.retain(|sent| *sent != url);
            }
            if unheard && known.told.tabs.as_ref() == Some(&tabs) {
                known.told.tabs = before;
            }
        },
        tx,
    );
}

fn wire_tabs(tabs: &Tabs) -> Vec<BrowserTab> {
    (tabs.tabs.iter())
        .map(|tab| BrowserTab {
            id: tab.id.clone(),
            url: tab.url.clone(),
            title: (!tab.title.is_empty()).then(|| tab.title.clone()),
        })
        .collect()
}

/// The tabs the tile stores, while it stores more than one.
fn stored_tabs(state: &State, page: &TileKey) -> Option<Tabs> {
    let LeafKind::Tile {
        tabs, tab_shown, ..
    } = leaf_of(state, page)?.kind
    else {
        return None;
    };
    (tabs.len() > 1).then(|| Tabs {
        tabs: (tabs.into_iter())
            .map(|tab| Tab {
                id: tab.id,
                title: tab.title,
                url: tab.url,
            })
            .collect(),
        shown: tab_shown,
    })
}

/// The person pressed the sidebar row of the tile's stored tab `id`, at `index` of what it
/// stores: the tile shows, with that tab. A page the window holds shows the tab at once; a
/// freed page has the daemon store the tab as the shown one first, so the page opens on it and
/// loads no other.
pub(crate) fn show_stored_tab(
    state: &mut State,
    page: TileKey,
    id: &str,
    index: usize,
    tx: &mut Tx,
) {
    let open = crate::Action::OpenTile {
        desktop: page.desktop.clone(),
        tile: page.tile.clone(),
    };
    if state.browser.pages.contains_key(&page) {
        let live = state.browser.tabs.get(&page);
        if let Some(at) = live.and_then(|strip| strip.tabs.iter().position(|tab| tab.id == id)) {
            show_tab(state, &page, at);
        }
        crate::dispatch(state, open, tx);
        return;
    }
    let stored = stored_tabs(state, &page);
    let Some(stored) = stored.filter(|s| s.tabs.get(index).is_some_and(|t| t.id == id)) else {
        crate::dispatch(state, open, tx);
        return;
    };
    let (desktop_id, tile_id) = (page.desktop.clone(), page.tile.clone());
    state.act(
        |request_id| DesktopUpdateTileMessage {
            request_id,
            desktop_id,
            tile_id,
            tile_tabs: Some(wire_tabs(&stored)),
            tile_tab_shown: Some(index as i64),
            ..DesktopUpdateTileMessage::new()
        },
        Refused::Prefixed("Could not show the tab"),
        move |state, _, tx| {
            crate::dispatch(state, open, tx);
        },
        tx,
    );
}

/// The person pressed a tab of the tile's strip.
pub(crate) fn show_tab(state: &mut State, page: &TileKey, index: usize) {
    if state.window.tile.is_some() {
        let page = page.clone();
        crate::desktop::to_main(
            state,
            Box::new(move |state: &mut State, _: &mut Tx| show_tab(state, &page, index)),
        );
        return;
    }
    if state
        .browser
        .tabs
        .get(page)
        .is_some_and(|strip| strip.shown == index)
    {
        return;
    }
    fail_waits(state, page, "the browser tab changed while waiting");
    host::with_host(|h| h.select_tab(&PageId::Tile(page.clone()), index));
}

/// Closes the tab the tile shows, while it has more than one: false when it has one, so the
/// tile itself closes.
pub(crate) fn close_shown_tab(state: &mut State, page: &TileKey) -> bool {
    let Some(strip) = state.browser.tabs.get(page) else {
        return false;
    };
    if state.window.tile.is_some() {
        let page = page.clone();
        crate::desktop::to_main(
            state,
            Box::new(move |state: &mut State, _: &mut Tx| {
                close_shown_tab(state, &page);
            }),
        );
        return true;
    }
    let index = strip.shown;
    let id = PageId::Tile(page.clone());
    let mut abandoned = host::forget_shown_tab(&id);
    for wait_id in take_waits(state, page) {
        if !abandoned.contains(&wait_id) {
            abandoned.push(wait_id);
        }
    }
    for request_id in abandoned {
        answer(state, request_id, Err("the browser tab closed".into()));
    }
    host::with_host(|h| h.close_tab(&id, index));
    true
}

/// In a tile window showing a browser tile with more than one tab, closes the tab it shows.
pub(crate) fn close_shown_tab_out(state: &mut State) -> bool {
    let Some(page) = state.browser.out.as_ref().map(|out| out.page.clone()) else {
        return false;
    };
    close_shown_tab(state, &page)
}

/// Shows the tab `by` steps along from the shown one, wrapping, in the browser tile the window
/// acts on: the tile window's, else the current desktop's docked browser tile. False when it has
/// one tab or no docked browser tile shows in front.
pub(crate) fn step_tab(state: &mut State, by: isize) -> bool {
    let page = match &state.browser.out {
        Some(out) => out.page.clone(),
        None if state.window.tile.is_some() => return false,
        None => {
            if !state.window.tiles_in_front() {
                return false;
            }
            let Some(page) = docked_browser_tile(state) else {
                return false;
            };
            page
        }
    };
    let Some((shown, count)) = state
        .browser
        .tabs
        .get(&page)
        .map(|strip| (strip.shown, strip.tabs.len()))
    else {
        return false;
    };
    show_tab(state, &page, stepped(shown, count, by));
    true
}

fn docked_browser_tile(state: &State) -> Option<TileKey> {
    let desktop = state.facts.current_desktop()?;
    let tree = desktop.tree()?;
    let acting = state.window.desk.acting_leaf(desktop);
    if let Some(Node::Leaf(leaf)) = tree.find_leaf(&acting)
        && leaf.window.is_none()
        && matches!(&leaf.kind, LeafKind::Tile { kind, .. } if kind == KIND)
    {
        return Some(TileKey {
            desktop: desktop.id.clone(),
            tile: leaf.id.clone(),
        });
    }
    tree.leaves()
        .into_iter()
        .find(|leaf| {
            leaf.window.is_none()
                && matches!(&leaf.kind, LeafKind::Tile { kind, .. } if kind == KIND)
        })
        .map(|leaf| TileKey {
            desktop: desktop.id.clone(),
            tile: leaf.id.clone(),
        })
}

fn stepped(from: usize, count: usize, by: isize) -> usize {
    (from as isize + by).rem_euclid(count as isize) as usize
}

/// The page browsed to `url`: its address field shows it, and the daemon stores it as the
/// tile's address, so the tile comes back there. A page of more than one tab stores it with
/// its tabs instead, so the address of one never lands on another.
fn located(state: &mut State, page: TileKey, url: String, tx: &mut Tx) -> bool {
    let Some(known) = state.browser.pages.get_mut(&page) else {
        return false;
    };
    known.url = url.clone();
    show_address(state, &page, &url);
    if !state.browser.tabs.contains_key(&page) {
        store_address(state, page, url, tx);
    }
    true
}

/// Has the daemon store `url` as the tile's address, unless it stores it or is about to.
fn store_address(state: &mut State, page: TileKey, url: String, tx: &mut Tx) {
    let stored = stored_url(state, &page);
    let Some(known) = state.browser.pages.get(&page) else {
        return;
    };
    if known.sent.last().or(stored.as_ref()) != Some(&url) {
        store_location(state, page, url, tx);
    }
}

fn leaf_of(state: &State, page: &TileKey) -> Option<crate::desktop::layout::Leaf> {
    let desktop = state.facts.desktops.iter().find(|d| d.id == page.desktop)?;
    match desktop.tree()?.find_leaf(&page.tile)? {
        Node::Leaf(leaf) => Some(leaf.clone()),
        _ => None,
    }
}

fn stored_url(state: &State, page: &TileKey) -> Option<String> {
    match leaf_of(state, page)?.kind {
        LeafKind::Tile { params, .. } => params,
        _ => None,
    }
}

fn popped_out(state: &State, page: &TileKey) -> bool {
    leaf_of(state, page).is_some_and(|leaf| leaf.window.is_some())
}

fn store_location(state: &mut State, page: TileKey, url: String, tx: &mut Tx) {
    if let Some(known) = state.browser.pages.get_mut(&page) {
        known.sent.push(url.clone());
    }
    let (desktop_id, tile_id) = (page.desktop.clone(), page.tile.clone());
    let sent = url.clone();
    state.ask(
        |request_id| DesktopUpdateTileMessage {
            request_id,
            desktop_id,
            tile_id,
            tile_params: Some(sent),
            ..DesktopUpdateTileMessage::new()
        },
        move |state, answer, _| {
            let Err(why) = answer.outcome() else {
                return;
            };
            eprintln!("attn-app: the browser tile's location was not stored: {why}");
            if let Some(known) = state.browser.pages.get_mut(&page) {
                known.sent.retain(|sent| *sent != url);
            }
        },
        tx,
    );
}

/// A click in the page gave it the keyboard: its tile becomes the one the window's keys act on,
/// and nothing of the window's keeps focus. A page in a tile window tells that window.
fn page_focused(state: &mut State, page: TileKey, tx: &mut Tx) -> bool {
    let Some(known) = state.browser.pages.get(&page) else {
        return false;
    };
    if known.shown.as_ref().is_some_and(|at| at.window.is_some()) {
        let to = page.clone();
        state.window.desk.windows.to_window(
            &page.desktop,
            &page.tile,
            Box::new(move |state: &mut State, tx: &mut Tx| {
                state.browser.focused = Some(PageId::Tile(to));
                tx.blur();
            }),
        );
        return false;
    }
    state.browser.focused = Some(PageId::Tile(page.clone()));
    tx.blur();
    crate::desktop::activate(state, &page.desktop, &page.tile, tx);
    true
}

/// The page whose tile holds the window's keyboard has it, while no control of the window's
/// has focus, no sequence waits for its second key, and the page shows; any other page gives it
/// back to the window.
fn hand_keys(state: &mut State, tx: &Tx) {
    let wanted = keyboard_page(state, tx).filter(|_| state.window.leader.is_none());
    if wanted == state.browser.focused {
        return;
    }
    if let Some(was) = state.browser.focused.take()
        && shows_here(state, &was)
    {
        host::with_host(|h| h.focus(&was, false));
    }
    if let Some(page) = &wanted {
        host::with_host(|h| h.focus(page, true));
    }
    state.browser.focused = wanted;
}

/// Whether `page` is this window's to show: in a tile window its own page, in the main window
/// the Asks panel's and any page not popped out into a tile window.
fn shows_here(state: &State, page: &PageId) -> bool {
    let PageId::Tile(page) = page else {
        return state.window.tile.is_none();
    };
    if state.window.tile.is_some() {
        return state
            .browser
            .out
            .as_ref()
            .is_some_and(|out| out.page == *page);
    }
    !popped_out(state, page)
}

fn place_pages(state: &mut State, tx: &mut Tx) {
    let (out, keys): (Vec<TileKey>, Vec<TileKey>) = state
        .browser
        .pages
        .keys()
        .cloned()
        .partition(|key| popped_out(state, key));
    for key in out {
        let at = state.browser.pages[&key].reported.clone();
        if show(state, &key, at.clone()) {
            notify_placed(state, key, at);
        }
    }
    let asks = state.browser.asks.is_some();
    if (keys.is_empty() && !asks) || in_place(state) {
        return;
    }
    state.browser.placed_at = Some(rune::commit_generation());
    for key in keys {
        tx.read_element(view::page_key(&key), move |state: &mut State, area, tx| {
            let at = placement(state, area, crate::shell::covered(state).tiles);
            let moved = show(state, &key, at);
            shown(state, moved, tx);
        });
    }
    if asks {
        tx.read_element(crate::asks::panel::PAGE, |state: &mut State, area, tx| {
            let at = placement(state, area, crate::shell::covered(state).asks);
            let moved = show_asks(state, at);
            shown(state, moved, tx);
        });
    }
}

/// Where a page shows over its `area` in the main window as the last frame drew it, clear of the
/// dock: nowhere when `covered` or when the area is hidden, inert or too small to show.
fn placement(
    state: &mut State,
    area: Option<rune::ElementInfo>,
    covered: bool,
) -> Option<Placement> {
    still(state, area.as_ref());
    let dock_left = state.window.width.window - crate::shell::dock_width(state);
    let zoom = crate::settings::text_scale(&state.facts.settings);
    area.filter(|e| !covered && !e.inert && e.opacity > 0.0)
        .map(|mut e| {
            e.visible[2] = e.visible[2].min(dock_left - e.visible[0]);
            e
        })
        .filter(|e| e.visible[2] >= 1.0 && e.visible[3] >= 1.0)
        .map(|e| Placement {
            window: None,
            frame: e.rect.map(|v| v * zoom),
            visible: e.visible.map(|v| v * zoom),
        })
}

fn shown(state: &mut State, moved: bool, tx: &mut Tx) {
    if moved {
        hand_keys(state, tx);
    } else {
        tx.live_only();
    }
}

/// Whether the pages show where the last frame put their areas: no commit since they were
/// placed from a frame in which none of them moved, and no area moved since.
fn in_place(state: &State) -> bool {
    state.browser.placed_at == Some(rune::commit_generation())
}

/// A page whose `area` still moves in the last frame is placed again at the next poll.
fn still(state: &mut State, area: Option<&rune::ElementInfo>) {
    if area.is_some_and(|e| e.moving) {
        place_again(state);
    }
}

/// Places the pages again at the next poll: they changed, or an area moved without a commit
/// (a scroll, or a spring coming to rest).
pub(crate) fn place_again(state: &mut State) {
    state.browser.placed_at = None;
}

/// Shows the page over `at`, or hides it; false when it already showed there or the target
/// window is not ready yet.
fn show(state: &mut State, key: &TileKey, at: Option<Placement>) -> bool {
    let Some(page) = state.browser.pages.get(key) else {
        return false;
    };
    if page.shown == at {
        return false;
    }
    let id = PageId::Tile(key.clone());
    if at.as_ref().is_some_and(|at| at.window.is_some()) {
        state.browser.focused.take_if(|f| *f == id);
    }
    let ok = host::place(&id, at.clone());
    let Some(page) = state.browser.pages.get_mut(key) else {
        return false;
    };
    if ok {
        page.shown = at;
        true
    } else {
        page.shown = None;
        false
    }
}

/// Shows the Asks panel's page over `at`, or hides it; false when it already showed there or the
/// target window is not ready yet.
fn show_asks(state: &mut State, at: Option<Placement>) -> bool {
    let Some(page) = state.browser.asks.as_ref() else {
        return false;
    };
    if page.shown == at {
        return false;
    }
    let ok = host::place(&PageId::Asks, at.clone());
    let Some(page) = state.browser.asks.as_mut() else {
        return false;
    };
    if ok {
        page.shown = at;
        true
    } else {
        page.shown = None;
        false
    }
}

/// A tile window shows `page` over `at` now, or no longer shows it: the main window places it
/// there while the tile is out.
fn reported(state: &mut State, page: TileKey, at: Option<Placement>) {
    let Some(known) = state.browser.pages.get_mut(&page) else {
        return;
    };
    known.reported = at.clone();
    if !popped_out(state, &page) {
        return;
    }
    if show(state, &page, at.clone()) {
        notify_placed(state, page, at);
    }
}

fn notify_placed(state: &State, page: TileKey, at: Option<Placement>) {
    let address = state.browser.address(&page).map(|a| a.text.clone());
    let tabs = state.browser.tabs.get(&page).cloned();
    let (desktop, tile) = (page.desktop.clone(), page.tile.clone());
    state.window.desk.windows.to_window(
        &desktop,
        &tile,
        Box::new(move |state: &mut State, tx: &mut Tx| {
            placed(state, page, at, (address, tabs), tx)
        }),
    );
}

/// In a tile window: the main window placed the page at `at`, or hid it. The first placement
/// brings the main window's address and tabs along, then the page takes the window's keyboard.
fn placed(
    state: &mut State,
    page: TileKey,
    at: Option<Placement>,
    (address, tabs): (Option<String>, Option<Tabs>),
    tx: &mut Tx,
) {
    let Some(out) = state.browser.out.as_mut().filter(|out| out.page == page) else {
        return;
    };
    let arrived = !out.placed && at.is_some();
    out.placed = at.is_some();
    if arrived {
        if let Some(address) = address {
            *state.browser.address_mut(&page) = TextEdit::new(&address);
        }
        set_tabs(state, page.clone(), tabs);
    }
    hand_keys(state, tx);
}

/// In a tile window: tells the main window where the window's page shows, and hands the page
/// the keyboard while no control of the window's has it.
fn follow_out(state: &mut State, tx: &mut Tx) -> bool {
    let page = crate::desktop::tile_window_leaf(state)
        .filter(|(desktop, leaf)| is_browser(state, desktop, leaf))
        .map(|(desktop, tile)| TileKey { desktop, tile });
    if state.browser.out.as_ref().map(|out| &out.page) != page.as_ref() {
        if let Some(gone) = state.browser.out.take()
            && gone.at.is_some()
        {
            report(state, gone.page, None);
        }
        state.browser.focused = None;
        state.browser.addresses.clear();
        state.browser.tabs.clear();
        place_again(state);
        state.browser.out = page.map(|page| Out {
            page,
            at: None,
            placed: false,
        });
    }
    let Some(page) = state.browser.out.as_ref().map(|out| out.page.clone()) else {
        return false;
    };
    if !in_place(state) {
        report_out(state, page, tx);
    }
    hand_keys(state, tx);
    false
}

/// In a tile window: reads where the last frame put the window's page area, and tells the main
/// window when that moved the page.
fn report_out(state: &mut State, page: TileKey, tx: &mut Tx) {
    let window = state.window.tile.as_ref().map(|tile| tile.key().to_owned());
    state.browser.placed_at = Some(rune::commit_generation());
    tx.read_element(view::page_key(&page), move |state: &mut State, area, tx| {
        still(state, area.as_ref());
        let zoom = crate::settings::text_scale(&state.facts.settings);
        let at = area
            .filter(|e| !e.inert && e.opacity > 0.0)
            .filter(|e| e.visible[2] >= 1.0 && e.visible[3] >= 1.0)
            .map(|e| Placement {
                window: window.clone(),
                frame: e.rect.map(|v| v * zoom),
                visible: e.visible.map(|v| v * zoom),
            });
        let Some(out) = state.browser.out.as_mut().filter(|out| out.page == page) else {
            return;
        };
        if out.at == at {
            tx.live_only();
            return;
        }
        out.at = at.clone();
        report(state, page.clone(), at);
    });
}

fn is_browser(state: &State, desktop: &str, leaf: &str) -> bool {
    let page = TileKey {
        desktop: desktop.to_owned(),
        tile: leaf.to_owned(),
    };
    leaf_of(state, &page).is_some_and(|leaf| match leaf.kind {
        LeafKind::Tile { kind, params, .. } => {
            kind == KIND && params.is_some_and(|p| !p.is_empty())
        }
        _ => false,
    })
}

fn report(state: &State, page: TileKey, at: Option<Placement>) {
    crate::desktop::to_main(
        state,
        Box::new(move |state: &mut State, _: &mut Tx| reported(state, page, at)),
    );
}

/// Answers a `browser_control_request`; false for any other reply.
pub(crate) fn receive(state: &mut State, reply: &Reply, tx: &mut Tx) -> bool {
    if reply.event != "browser_control_request" {
        return false;
    }
    if let Some(request) = reply.parse::<BrowserControlRequestMessage>() {
        control(state, request, tx);
    }
    true
}

fn control(state: &mut State, request: BrowserControlRequestMessage, tx: &mut Tx) {
    let page = TileKey {
        desktop: request.desktop_id.clone(),
        tile: request.tile_id.clone(),
    };
    let on = PageId::Tile(page.clone());
    let id = request.request_id.clone();
    let params = match params(&request) {
        Ok(params) => params,
        Err(why) => return answer(state, id, Err(why)),
    };
    if !state.browser.pages.contains_key(&page) {
        keep_pages(state, tx.clock());
    }
    let Some(known) = state.browser.pages.get_mut(&page) else {
        let why = format!(
            "the browser tile on desktop {} is not loaded: attn loads it only while its desktop is the current or the previous one. Ask the user to open that desktop, then retry.",
            request.desktop_id
        );
        return answer(state, id, Err(why));
    };
    match request.action.as_str() {
        "navigate" => {
            let url = match web_url(&params) {
                Ok(url) => url,
                Err(why) => return answer(state, id, Err(why)),
            };
            if known.url != url {
                known.url = url.clone();
                host::with_host(|h| h.navigate(&on, &url));
                show_address(state, &page, &url);
            }
            answer(state, id, Ok(r#"{"success":true}"#.into()));
        }
        "reload" => {
            host::with_host(|h| h.reload(&on));
            answer(state, id, Ok(r#"{"success":true}"#.into()));
        }
        "get_alert_text" => {
            let text = host::alert_text(&on)
                .map(|text| Value::String(text).to_string())
                .ok_or_else(|| "no such alert".to_owned());
            answer(state, id, text);
        }
        "send_alert_text" => {
            let typed = match params.get("text").and_then(Value::as_str) {
                Some(text) if !text.is_empty() => host::type_alert(&on, text),
                _ => return answer(state, id, Err("text must be a non-empty string".into())),
            };
            let result = typed
                .then(|| "null".to_owned())
                .ok_or_else(|| "no prompt alert is open".to_owned());
            answer(state, id, result);
        }
        "accept_alert" | "dismiss_alert" => {
            let closed = host::close_alert(&on, request.action == "accept_alert");
            let result = closed
                .then(|| "null".to_owned())
                .ok_or_else(|| "no such alert".to_owned());
            answer(state, id, result);
        }
        "get_window_handle" => answer(state, id, Ok(Value::String(handle(&page)).to_string())),
        "get_window_handles" => answer(state, id, Ok(Value::from(vec![handle(&page)]).to_string())),
        "wait_for" => {
            let asked_ms = params
                .get("timeout")
                .and_then(Value::as_f64)
                .unwrap_or(WAIT_DEFAULT_MS);
            let host_ms = asked_ms.clamp(0.0, WAIT_LONGEST_MS);
            state.browser.waits.insert(
                id.clone(),
                Wait {
                    page,
                    params,
                    until: tx.clock() + host_ms / 1000.0,
                    next: None,
                    asked_ms,
                    host_ms,
                },
            );
            probe(state, &id);
        }
        action => {
            let request = Control {
                request_id: id,
                action: action.to_owned(),
                params,
            };
            host::run(&on, request);
        }
    }
}

fn params(request: &BrowserControlRequestMessage) -> Result<Map<String, Value>, String> {
    let mut params = match request.params.as_deref() {
        Some(raw) => match serde_json::from_str::<Value>(raw) {
            Ok(Value::Object(object)) => object,
            Ok(_) => return Err("browser params must be a JSON object".into()),
            Err(why) => return Err(format!("decode browser params: {why}")),
        },
        None => Map::new(),
    };
    if let Some(selector) = &request.selector {
        params
            .entry("selector")
            .or_insert_with(|| Value::String(selector.clone()));
    }
    if let Some(text) = &request.text {
        params
            .entry("text")
            .or_insert_with(|| Value::String(text.clone()));
    }
    Ok(params)
}

/// The address a `navigate` names: its `url`, or else its `text`, if it is a valid http or https
/// URL with a host.
fn web_url(params: &Map<String, Value>) -> Result<String, String> {
    let raw = ["url", "text"]
        .iter()
        .find_map(|key| {
            params
                .get(*key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        })
        .ok_or("url must be a non-empty string")?;
    validate_web_url(raw)
}

/// Validates that `raw` is an http or https URL with a non-empty host, matching the daemon's
/// `validateBrowserURL`.
pub fn validate_web_url(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("url must be a non-empty string".into());
    }
    if raw.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("invalid browser URL".into());
    }
    let Some((scheme, rest)) = raw.split_once("://") else {
        return Err("only http and https browser URLs are supported".into());
    };
    let scheme = if scheme.eq_ignore_ascii_case("http") {
        "http"
    } else if scheme.eq_ignore_ascii_case("https") {
        "https"
    } else {
        return Err("only http and https browser URLs are supported".into());
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.bytes().any(|b| b == b' ') {
        return Err("invalid browser URL".into());
    }
    let hostport = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    if let Some(bracketed) = hostport.strip_prefix('[') {
        let Some((inside, after)) = bracketed.split_once(']') else {
            return Err("url host is required".into());
        };
        if inside.is_empty() {
            return Err("url host is required".into());
        }
        if !after.is_empty()
            && !after
                .strip_prefix(':')
                .is_some_and(|port| port.chars().all(|c| c.is_ascii_digit()))
        {
            return Err("invalid browser URL port".into());
        }
    } else {
        let (host, port) = match hostport.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (hostport, None),
        };
        if port.is_some_and(|port| !port.chars().all(|c| c.is_ascii_digit())) {
            return Err("invalid browser URL port".into());
        }
        if host.is_empty() || host.contains([':', '[', ']']) {
            return Err("url host is required".into());
        }
    }
    Ok(format!("{scheme}://{rest}"))
}

/// Whether `url` is an http or https URL with a non-empty host.
pub fn is_web_url(url: &str) -> bool {
    validate_web_url(url).is_ok()
}

pub(crate) fn is_tracked_url(url: &str) -> bool {
    is_web_url(url) || crate::artifact::is_page(url)
}

/// The address a tab reports before and after its engine navigates: `reported` once it is a
/// tracked URL, else `requested`.
pub fn tab_url(reported: Option<&str>, requested: &str) -> String {
    reported
        .filter(|url| is_tracked_url(url))
        .unwrap_or(requested)
        .to_owned()
}

/// Asks the page again for each `wait_for` whose turn came.
fn probe_waits(state: &mut State, tx: &mut Tx) -> bool {
    let now = tx.clock();
    let due: Vec<String> = state
        .browser
        .waits
        .iter()
        .filter_map(|(id, wait)| {
            let next = wait.next?;
            if now < next {
                tx.wake_at(next);
                return None;
            }
            Some(id.clone())
        })
        .collect();
    for id in due {
        probe(state, &id);
    }
    false
}

/// Asks the page whether the element `wait_id` waits for is ready, under the wait's own id.
fn probe(state: &mut State, wait_id: &str) {
    let Some(wait) = state.browser.waits.get_mut(wait_id) else {
        return;
    };
    wait.next = None;
    let request = Control {
        request_id: wait_id.to_owned(),
        action: "wait_for".into(),
        params: wait.params.clone(),
    };
    host::run(&PageId::Tile(wait.page.clone()), request);
}

fn answered(state: &mut State, request_id: String, result: Result<String, String>, tx: &mut Tx) {
    if !host::settle(&request_id) {
        return;
    }
    if !state.browser.waits.contains_key(&request_id) {
        return answer(state, request_id, result);
    }
    let ready = result.map(|raw| {
        let probe: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
        probe
            .get("ready")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            .then(|| {
                probe
                    .get("value")
                    .cloned()
                    .unwrap_or(Value::Null)
                    .to_string()
            })
    });
    let now = tx.clock();
    let wait = state
        .browser
        .waits
        .get_mut(&request_id)
        .expect("a probed wait");
    match ready {
        Ok(None) if now < wait.until => {
            let next = (now + WAIT_PROBE_SECS).min(wait.until);
            wait.next = Some(next);
            tx.wake_at(next);
        }
        Ok(None) => {
            let wait = state
                .browser
                .waits
                .remove(&request_id)
                .expect("a probed wait");
            let state_name = wait
                .params
                .get("state")
                .and_then(Value::as_str)
                .unwrap_or("attached")
                .to_owned();
            answer(
                state,
                request_id,
                Err(format!(
                    "wait_for timed out waiting for {state_name} (timeoutMs={}, hostTimeoutMs={})",
                    wait.asked_ms, wait.host_ms
                )),
            );
        }
        done => {
            state.browser.waits.remove(&request_id);
            answer(state, request_id, done.map(Option::unwrap_or_default));
        }
    }
}

/// A dialog ended the agents' actions on `tab` of `page`: each answers null, as WebDriver's do,
/// and the agent goes on to read or close the dialog.
fn alerted(state: &mut State, page: &PageId, tab: u64) {
    for request_id in host::interrupt(page, tab) {
        state.browser.waits.remove(&request_id);
        answer(state, request_id, Ok("null".into()));
    }
}

/// The name WebDriver's window handles give the page.
fn handle(page: &TileKey) -> String {
    let safe = |part: &str| {
        part.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                    c
                } else {
                    '-'
                }
            })
            .collect::<String>()
    };
    format!("browser-{}-{}", safe(&page.desktop), safe(&page.tile))
}

/// Tells the pick layer of the artifact `page` shows what to do.
pub(crate) fn pick_in(page: &PageId, layer: PickLayer) {
    host::with_host(|h| h.pick(page, layer));
}

/// Tells the pages which keys the window takes from them.
pub(crate) fn claim_keys(keymap: &crate::keymap::Keymap) {
    host::claim_keys(keymap.claimed_from_pages().collect());
}

/// A press on the Asks sheet lands outside the panel's page, which draws over its own area, so
/// the page gives the keyboard back.
pub(crate) fn asks_page_lets_go(state: &mut State) {
    if let Some(page) = state.browser.asks.as_mut() {
        page.keys_beside = None;
    }
}

/// The Asks panel's page takes the keyboard, as a click in it gives it; false while it does not
/// show.
pub(crate) fn asks_page_takes_keys(state: &mut State, tx: &Tx) -> bool {
    let Some(page) = state
        .browser
        .asks
        .as_mut()
        .filter(|page| page.shown.is_some())
    else {
        return false;
    };
    page.keys_beside = tx.focused().map(str::to_owned);
    state.browser.focused = Some(PageId::Asks);
    host::with_host(|h| h.focus(&PageId::Asks, true));
    true
}

/// The Asks sheet moves its focus to `key`: the panel's page keeps the keyboard it holds.
pub(crate) fn asks_page_keys_beside(state: &mut State, key: &str) {
    if let Some(page) = state
        .browser
        .asks
        .as_mut()
        .filter(|p| p.keys_beside.is_some())
    {
        page.keys_beside = Some(key.to_owned());
    }
}

/// The shown page that holds the window's keyboard: the Asks panel's page from a click in it
/// until the sheet's focus moves or the sheet is pressed, else, while no control of the window's has focus, the page of
/// the tile that holds it. The browser keys act on it, also while a sequence waits for its
/// second key.
fn keyboard_page(state: &State, tx: &Tx) -> Option<PageId> {
    let asks_keeps = (state.browser.asks.as_ref())
        .is_some_and(|page| page.shown.is_some() && page.keys_beside.as_deref() == tx.focused());
    if asks_keeps && state.browser.focused == Some(PageId::Asks) {
        return Some(PageId::Asks);
    }
    if tx.focused().is_some() {
        return None;
    }
    let holder = state.window.keyboard.as_ref()?;
    let page = TileKey {
        desktop: holder.desktop.clone(),
        tile: holder.pane.clone(),
    };
    let shown = match &state.browser.out {
        Some(out) => out.page == page && out.placed,
        None => state
            .browser
            .pages
            .get(&page)
            .and_then(|p| p.shown.as_ref())
            .is_some_and(|at| at.window.is_none()),
    };
    shown.then_some(PageId::Tile(page))
}

/// Whether a page on screen holds the window's keyboard, as `keyboard_page` says.
pub(crate) fn page_has_keys(state: &State, tx: &Tx) -> bool {
    keyboard_page(state, tx).is_some()
}

/// Whether a page holds the window's keyboard.
pub(crate) fn holds_keys(state: &State) -> bool {
    state.browser.focused.is_some()
}

/// Runs `action`'s browser key on the page the keyboard is with: false when it is with no page
/// or `action` is no browser key.
pub(crate) fn press_page_key(state: &State, action: &crate::action::Action, tx: &Tx) -> bool {
    let (Some(page), Some(key)) = (keyboard_page(state, tx), crate::keymap::page_key(action))
    else {
        return false;
    };
    host::with_host(|h| match key {
        PageKey::Reload => h.reload(&page),
        PageKey::Back => h.back(&page),
        PageKey::Forward => h.forward(&page),
        PageKey::Zoom(toward) => h.zoom(&page, toward),
    });
    true
}

fn answer(state: &State, request_id: String, result: Result<String, String>) {
    let result = result.and_then(|data| {
        if data.len() > MAX_RESULT_BYTES {
            Err(format!(
                "serialized browser control result is {} bytes; the maximum supported result is {MAX_RESULT_BYTES} bytes",
                data.len()
            ))
        } else {
            Ok(data)
        }
    });
    let (success, data, error) = match result {
        Ok(data) => (true, Some(data), None),
        Err(error) => (false, None, Some(error)),
    };
    let _ = state.daemon.send(&BrowserControlResultMessage {
        request_id,
        success,
        data,
        error,
        ..BrowserControlResultMessage::new()
    });
}

/// The person pressed Enter in the address field: the page goes to what it says, with a scheme
/// added when it names none. Non-web URLs are refused with a notice.
pub(crate) fn go_to_address(state: &mut State, page: &TileKey, tx: &mut Tx) {
    let typed = state
        .browser
        .address(page)
        .map(|a| a.text.trim().to_owned())
        .unwrap_or_default();
    if typed.is_empty() {
        return;
    }
    let normalized = normalize_address(&typed);
    let url = match validate_web_url(&normalized) {
        Ok(url) => url,
        Err(why) => {
            let notice = format!("Could not open {typed}: {why}");
            if state.window.tile.is_some() {
                crate::desktop::to_main(
                    state,
                    Box::new(move |state: &mut State, tx: &mut Tx| state.window.notify(notice, tx)),
                );
            } else {
                state.window.notify(notice, tx);
            }
            return;
        }
    };
    *state.browser.address_mut(page) = TextEdit::new(&url);
    if state.window.tile.is_none() {
        return navigate_to(state, page, &url, tx);
    }
    let page = page.clone();
    crate::desktop::to_main(
        state,
        Box::new(move |state: &mut State, tx: &mut Tx| navigate_to(state, &page, &url, tx)),
    );
}

/// A tile with a page goes to `url`; a tile without an address yet stores it, which opens its
/// page.
fn navigate_to(state: &mut State, page: &TileKey, url: &str, tx: &mut Tx) {
    match state.browser.pages.get_mut(page) {
        Some(known) => {
            known.url = url.to_owned();
            host::with_host(|h| h.navigate(&PageId::Tile(page.clone()), url));
        }
        None => store_location(state, page.clone(), url.to_owned(), tx),
    }
    show_address(state, page, url);
}

/// Opens `url` in the current desktop's browser tile and shows it: the tile it has, or a new one
/// to the right of the active tile. Whether this app shows pages and has a desktop to show it on.
pub(crate) fn open_on_current_desktop(state: &mut State, url: String, tx: &mut Tx) -> bool {
    if !hosts_pages() {
        return false;
    }
    let Some(desktop) = state.facts.current_desktop().map(|d| d.id.clone()) else {
        return false;
    };
    open_beside(state, desktop, None, url, tx);
    true
}

/// Opens `url` in `desktop`'s browser tile and shows it: the tile it has, or a new one to the
/// right of `leaf`, else of the active tile.
pub(crate) fn open_beside(
    state: &mut State,
    desktop: String,
    leaf: Option<String>,
    url: String,
    tx: &mut Tx,
) {
    if state.window.tile.is_some() {
        let target = TileKey {
            desktop: desktop.clone(),
            tile: TILE_ID.into(),
        };
        if !popped_out(state, &target) {
            crate::frame::raise_main();
        }
        let update =
            move |state: &mut State, tx: &mut Tx| open_beside(state, desktop, leaf, url, tx);
        crate::desktop::to_main(state, Box::new(update));
        return;
    }
    let page = TileKey {
        desktop: desktop.clone(),
        tile: TILE_ID.into(),
    };
    let refused = Refused::Prefixed("Could not open the link");
    if !has_tile(state, &page) {
        state.act(
            |request_id| DesktopDockTileMessage {
                request_id,
                desktop_id: desktop,
                tile_id: TILE_ID.into(),
                tile_kind: KIND.into(),
                tile_params: Some(url),
                anchor_id: leaf,
                edge: "right".into(),
                ..DesktopDockTileMessage::new()
            },
            refused,
            move |state, _, tx| show_page(state, &page, tx),
            tx,
        );
        return;
    }
    let stored_already = stored_url(state, &page).as_ref() == Some(&url);
    let sent = url.clone();
    state.act(
        |request_id| DesktopUpdateTileMessage {
            request_id,
            desktop_id: desktop,
            tile_id: TILE_ID.into(),
            tile_params: Some(sent),
            ..DesktopUpdateTileMessage::new()
        },
        refused,
        move |state, _, tx| {
            if stored_already {
                navigate_to(state, &page, &url, tx);
            }
            show_page(state, &page, tx);
        },
        tx,
    );
}

/// Shows the current desktop's browser tile with its address field ready to type: the tile it
/// has, or a new one without an address to the right of the active tile.
pub(crate) fn open_for_address(state: &mut State, tx: &mut Tx) {
    if !hosts_pages() {
        return;
    }
    let Some(desktop) = state.facts.current_desktop().map(|d| d.id.clone()) else {
        return;
    };
    let page = TileKey {
        desktop: desktop.clone(),
        tile: TILE_ID.into(),
    };
    let popped = page.clone();
    if state.window.desk.windows.focus_window(
        &page.desktop,
        &page.tile,
        Box::new(move |state, tx| focus_address_field(state, &popped, tx)),
    ) {
        return;
    }
    crate::frame::raise_main();
    if has_tile(state, &page) {
        return show_address_field(state, &page, tx);
    }
    state.act(
        |request_id| DesktopDockTileMessage {
            request_id,
            desktop_id: desktop,
            tile_id: TILE_ID.into(),
            tile_kind: KIND.into(),
            edge: "right".into(),
            ..DesktopDockTileMessage::new()
        },
        Refused::Prefixed("Could not open the browser"),
        move |state, _, tx| show_address_field(state, &page, tx),
        tx,
    );
}

/// Shows the tile and puts the keyboard in its address field, with the address selected.
fn show_address_field(state: &mut State, page: &TileKey, tx: &mut Tx) {
    show_page(state, page, tx);
    focus_address_field(state, page, tx);
}

fn focus_address_field(state: &mut State, page: &TileKey, tx: &mut Tx) {
    if state.browser.address(page).is_none() {
        let stored = stored_url(state, page).unwrap_or_default();
        *state.browser.address_mut(page) = TextEdit::new(&stored);
    }
    let edit = state.browser.address_mut(page);
    edit.set_selection(0, edit.text.len());
    tx.focus_when_shown(view::address_key(page), false);
}

fn has_tile(state: &State, page: &TileKey) -> bool {
    leaf_of(state, page)
        .is_some_and(|leaf| matches!(leaf.kind, LeafKind::Tile { kind, .. } if kind == KIND))
}

fn show_page(state: &mut State, page: &TileKey, tx: &mut Tx) {
    if popped_out(state, page) {
        state
            .window
            .desk
            .windows
            .focus_window(&page.desktop, &page.tile, Box::new(|_, _| {}));
        return;
    }
    crate::shell::uncover_tiles(state, tx);
    crate::notebook::close_fullscreen(state, tx);
    state.window.show_desktop(tx);
    crate::desktop::show_leaf(state, &page.desktop, &page.tile, tx);
}

/// The person pressed the tile's Reload button.
pub(crate) fn reload(page: &TileKey) {
    host::with_host(|h| h.reload(&PageId::Tile(page.clone())));
}

/// What the address field navigates to for `typed`: as typed when it names a scheme, else
/// over http for this machine and https for any other host.
pub fn normalize_address(typed: &str) -> String {
    let typed = typed.trim();
    if has_scheme(typed) {
        return typed.to_owned();
    }
    let host_end = typed.find(['/', '?', '#']).unwrap_or(typed.len());
    let host = &typed[..host_end];
    let name = match host.strip_prefix('[') {
        Some(rest) => rest.split_once(']').map_or(host, |(inside, _)| inside),
        None => host.rsplit_once(':').map_or(host, |(name, port)| {
            if port.chars().all(|c| c.is_ascii_digit()) {
                name
            } else {
                host
            }
        }),
    };
    let local = name.eq_ignore_ascii_case("localhost") || name == "::1" || is_loopback_v4(name);
    format!("{}://{typed}", if local { "http" } else { "https" })
}

fn has_scheme(typed: &str) -> bool {
    let Some((scheme, rest)) = typed.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    let valid_scheme = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'));
    if !valid_scheme {
        return false;
    }
    if rest.starts_with("//") {
        return true;
    }
    let port_part = rest.split(['/', '?', '#']).next().unwrap_or("");
    !port_part.is_empty() && !port_part.chars().all(|c| c.is_ascii_digit())
}

fn is_loopback_v4(name: &str) -> bool {
    let parts: Vec<&str> = name.split('.').collect();
    parts.len() == 4
        && parts[0] == "127"
        && parts[1..]
            .iter()
            .all(|p| (1..=3).contains(&p.len()) && p.chars().all(|c| c.is_ascii_digit()))
}

/// Where a pressed link opens, as Safari opens it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkOpens {
    InPlace,
    InNewTab,
    InDefaultBrowser,
}

/// Where a link pressed with these keys held, or with the middle button, opens: Shift-Command
/// in the default browser, Command or the middle button in a new tab behind the page, else in
/// place.
pub fn link_opens(command: bool, shift: bool, middle: bool) -> LinkOpens {
    match (command, shift, middle) {
        (true, true, _) => LinkOpens::InDefaultBrowser,
        (true, false, _) | (false, _, true) => LinkOpens::InNewTab,
        _ => LinkOpens::InPlace,
    }
}
