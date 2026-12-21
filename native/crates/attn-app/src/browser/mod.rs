pub mod chrome;
pub mod engine;
pub mod extensions;
mod host;
mod view;

#[cfg(target_os = "macos")]
pub mod cef;
#[cfg(target_os = "macos")]
mod cookie_key;
#[cfg(target_os = "macos")]
mod keychain;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "macos")]
pub mod safe_storage;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_client::{Desktop, Facts, Reply, TileKey};
use attn_protocol::{
    BrowserControlRequestMessage, BrowserControlResultMessage, BrowserTab, DesktopDockTileMessage,
    DesktopUpdateTileMessage,
};
use rune::{TextEdit, Tx};
use serde_json::{Map, Value};

pub use host::{
    Alert, AlertKind, BrowserHost, Chromium, Control, Heard, PageEdit, PageId, Pick, PickLayer,
    Placement, Proposal, Proposed, Tab, TileEngine, add_extension, chromium_claims_key,
    chromium_profile, claims_key, follow_shown_tab, forget_tab, hear, hosts_pages, page_alert,
    page_alert_in_tab, page_edit, quit, remove_extension, sends_comments, set_shown_tab, use_host,
    use_hosts,
};
pub(crate) use view::{address_input, page_area, page_key, page_slot};

use crate::State;
use crate::desktop::layout::{LeafKind, Node};
use crate::keymap::PageKey;
use crate::requests::Answer;
use crate::requests::Refused;

pub(crate) const KIND: &str = "browser";
pub(crate) const CHROMIUM: &str = "browser_chromium_enabled";
const TILE_ID: &str = attn_protocol::go_values::BROWSER_TILE_ID;

const MAX_RESULT_BYTES: usize = 24 * 1024 * 1024;
const _: () =
    assert!(MAX_RESULT_BYTES < attn_protocol::go_values::MAX_TRUSTED_APP_WS_READ_BYTES as usize);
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
/// A frame opens no further tab once its tile holds this many. One press lets a frame ask for 1000
/// windows with `window.open` (WebKit, macOS 26.5.2), and the daemon stores at most 256 tabs.
pub const FRAME_TAB_LIMIT: usize = 32;
/// How many pages agents used stay loaded beyond those of the current and the previous desktop and
/// of the popped-out tiles.
const KEPT_PAGES: usize = 8;
/// How long such a page stays after its last verb, or after its desktop was last the current or
/// the previous one: long enough for an upload or a job left to run overnight.
const KEPT_HOURS: f64 = 8.0;
const KEPT_SECS: f64 = KEPT_HOURS * 3600.0;

#[derive(Default)]
pub struct Browsers {
    pages: HashMap<TileKey, Page>,
    addresses: HashMap<TileKey, TextEdit>,
    tabs: HashMap<TileKey, Tabs>,
    focused: Option<PageId>,
    asks: Option<AsksPage>,
    out: Option<Out>,
    placed_at: Option<u64>,
    waits: HashMap<String, Wait>,
    unloaded: HashMap<TileKey, String>,
    revision: u64,
    wanted: Wanted,
    engine: Option<TileEngine>,
    extensions: HashMap<String, ProfileExtensions>,
}

/// How Chromium took a profile's extensions in this run of the app.
#[derive(Default)]
struct ProfileExtensions {
    refused: Option<String>,
    waiting: HashSet<extensions::ExtensionId>,
}

#[derive(Default)]
struct Wanted {
    of: Arc<Vec<Desktop>>,
    profile: String,
    loaded: (Option<String>, Option<String>),
    tiles: Vec<(TileKey, Holds)>,
}

#[derive(Clone, PartialEq)]
enum Holds {
    Web(String),
    Artifact(String),
}

struct Page {
    profile: String,
    agent_used: bool,
    last_used: f64,
    in_tile_window: bool,
    away: bool,
    url: String,
    stored: String,
    shown: Option<Placement>,
    reported: Option<Placement>,
    sent: Vec<String>,
    told: Told,
    /// The id of the shown tab while that one is empty.
    empty: Option<String>,
    /// The id of the tab agents' verbs act on, once the engine has told the page's tabs.
    agents_tab: Option<String>,
}

impl Page {
    fn agent_navigates(&mut self, page: &PageId, url: &str) {
        url.clone_into(&mut self.url);
        host::with_host(|h| match self.empty {
            Some(_) => h.navigate_behind(page, url),
            None => h.navigate(page, url),
        });
    }
}

#[derive(Default)]
struct Told {
    tabs: Option<Tabs>,
    settling_until: f64,
    titled_at: Option<f64>,
    due: Option<(Tabs, f64)>,
}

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

    fn same_but_titles(&self, other: &Tabs) -> bool {
        self.shown == other.shown
            && self.tabs.len() == other.tabs.len()
            && (self.tabs.iter().zip(&other.tabs)).all(|(a, b)| a.id == b.id && a.url == b.url)
    }

    /// The tabs a restart brings back: all but the empty ones, showing the one agents act on.
    fn without_empty(&self, agents: usize) -> Option<Tabs> {
        let shown = self.tabs.get(agents).filter(|tab| !tab.is_empty())?;
        let tabs: Vec<Tab> = (self.tabs.iter())
            .filter(|tab| !tab.is_empty())
            .cloned()
            .collect();
        let shown = tabs.iter().position(|tab| tab.id == shown.id)?;
        Some(Tabs { tabs, shown })
    }
}

struct AsksPage {
    url: String,
    shown: Option<Placement>,
}

struct Out {
    page: TileKey,
    at: Option<Placement>,
    placed: bool,
}

struct Wait {
    page: TileKey,
    params: Map<String, Value>,
    until: f64,
    next: Option<f64>,
    asked_ms: f64,
    host_ms: f64,
}

impl Wait {
    fn asks_once(&self) -> bool {
        self.host_ms == 0.0
    }

    fn probe_outlived_its_time(&self, now: f64) -> bool {
        self.next.is_none() && !self.asks_once() && now >= self.until
    }

    fn next_look(&self, now: f64) -> f64 {
        (now + WAIT_PROBE_SECS).min(self.until)
    }
}

impl Browsers {
    pub(crate) fn address(&self, page: &TileKey) -> Option<&TextEdit> {
        self.addresses.get(page)
    }

    pub(crate) fn address_mut(&mut self, page: &TileKey) -> &mut TextEdit {
        self.revision += 1;
        self.addresses.entry(page.clone()).or_default()
    }

    pub(crate) fn tabs(&self, page: &TileKey) -> Option<&Tabs> {
        self.tabs.get(page)
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The engine browser tiles' pages run on until the app quits, once the app knows.
    pub(crate) fn tile_engine(&self) -> Option<&TileEngine> {
        self.engine.as_ref()
    }

    /// Why Chromium refused `profile`'s extensions the last time attn wrote them.
    pub(crate) fn extensions_refused(&self, profile: &str) -> Option<&str> {
        self.extensions.get(profile)?.refused.as_deref()
    }

    /// Whether extension `id` of `profile` waits for Chromium's next start to run.
    pub(crate) fn extension_waits(&self, profile: &str, id: &extensions::ExtensionId) -> bool {
        self.extensions
            .get(profile)
            .is_some_and(|taken| taken.waiting.contains(id))
    }
}

fn wanted(state: &mut State) -> Vec<(TileKey, String, bool)> {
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
    (state.browser.wanted.tiles.iter())
        .filter_map(|(key, holds)| match holds {
            Holds::Web(url) => Some((key.clone(), url.clone(), false)),
            Holds::Artifact(link) => crate::artifact::tile::page_url(state, key, link)
                .map(|url| (key.clone(), url, true)),
        })
        .collect()
}

fn tiles_of(facts: &Facts, current: Option<&str>, previous: Option<&str>) -> Vec<(TileKey, Holds)> {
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
                .filter_map(|leaf| {
                    let LeafKind::Tile {
                        kind,
                        params: Some(params),
                        ..
                    } = &leaf.kind
                    else {
                        return None;
                    };
                    let holds = match kind.as_str() {
                        _ if params.is_empty() => return None,
                        KIND => Holds::Web(params.clone()),
                        crate::artifact::tile::KIND => Holds::Artifact(params.clone()),
                        _ => return None,
                    };
                    let key = TileKey {
                        desktop: desktop.id.clone(),
                        tile: leaf.id.clone(),
                    };
                    Some((key, holds))
                })
                .collect()
        })
        .collect()
}

pub(crate) fn follow(
    state: &mut State,
    vis: &crate::visibility::SurfaceVisibility,
    tx: &mut Tx,
) -> bool {
    if !hosts_pages() {
        return false;
    }
    if state.window.tile.is_some() {
        return follow_out(state, vis, tx);
    }
    let mut changed = choose_tile_engine(state);
    if state.browser.engine.is_some() {
        changed |= keep_pages(state, tx);
        mark_away(state, vis.window_visible);
    }
    changed |= keep_asks_page(state);
    if changed {
        place_again(state);
    }
    changed |= heard(state, tx);
    tell_due_tabs(state, tx);
    changed |= probe_waits(state, tx);
    place_pages(state, vis, tx);
    hand_keys(state, tx);
    changed
}

fn choose_tile_engine(state: &mut State) -> bool {
    if !state.facts.profile_settings_ready {
        return false;
    }
    let chromium_on = attn_client::setting::on(&state.facts.settings, CHROMIUM);
    if state.browser.engine.is_some() {
        if !chromium_on && state.browser.engine == Some(TileEngine::Stopped) {
            host::forgive_chromium();
        }
        return false;
    }
    state.browser.engine = host::choose_tile_engine(chromium_on);
    state.browser.revision += 1;
    true
}

pub(crate) fn address_tile(focused: Option<&str>) -> Option<&str> {
    Some(focused?.strip_prefix("tile.")?.split_once(".address.")?.0)
}

fn keep_pages(state: &mut State, tx: &mut Tx) -> bool {
    let now = tx.clock();
    let mut wanted = wanted(state);
    let mut changed = false;
    let mut addressed = Vec::new();
    let mut beyond = Vec::new();
    let selected = &state.facts.profiles.selected;
    for (key, page) in &mut state.browser.pages {
        if page.profile == *selected && wanted.iter().any(|(w, _, _)| w == key) {
            page.last_used = now;
        } else {
            beyond.push(key.clone());
        }
    }
    let (mut kept, gone): (Vec<TileKey>, Vec<TileKey>) =
        (beyond.into_iter()).partition(|key| outlives_its_desktop(state, key));
    for key in gone {
        close_page(state, &key, "the browser tile closed");
        changed = true;
    }
    kept.sort_by(|a, b| {
        let use_of = |key| {
            (
                host::acting(&PageId::Tile(TileKey::clone(key))),
                state.browser.pages[key].last_used,
            )
        };
        let ((a_acting, a_used), (b_acting, b_used)) = (use_of(a), use_of(b));
        b_acting.cmp(&a_acting).then(b_used.total_cmp(&a_used))
    });
    for (place, key) in kept.into_iter().enumerate() {
        let until = state.browser.pages[&key].last_used + KEPT_SECS;
        let why = if place >= KEPT_PAGES {
            format!(
                "attn keeps at most {KEPT_PAGES} pages that agents use on other desktops, and this one was unused longest"
            )
        } else if now >= until {
            format!("no agent had used it for {KEPT_HOURS} hours")
        } else {
            tx.wake_at(until);
            if let Some(url) = stored_url(state, &key) {
                wanted.push((key, url, false));
            }
            continue;
        };
        let why = format!(
            "attn unloaded the browser tile's page to free memory: {why}. What was typed or open in it is lost, so start over from a snapshot."
        );
        if !close_page(state, &key, &why) {
            state.browser.unloaded.insert(key, why);
        }
        changed = true;
    }
    for (key, url, artifact) in wanted {
        let Some(page) = state.browser.pages.get_mut(&key) else {
            open_page(state, &key, &url, now);
            if !artifact {
                addressed.push((key, url));
            }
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
            page.agent_navigates(&PageId::Tile(key.clone()), &url);
            if !artifact && page.empty.is_none() {
                addressed.push((key, url));
            }
            changed = true;
        }
    }
    for (page, url) in addressed {
        show_address(state, &page, &url);
    }
    if !state.browser.unloaded.is_empty() {
        let mut unloaded = std::mem::take(&mut state.browser.unloaded);
        unloaded.retain(|key, _| {
            holds_web_page(state, key) || !state.facts.desktops.iter().any(|d| d.id == key.desktop)
        });
        state.browser.unloaded = unloaded;
    }
    changed
}

fn mark_away(state: &mut State, window_visible: bool) {
    let current = (state.facts.current_desktop().map(|d| d.id.clone())).filter(|_| window_visible);
    let turned: Vec<(TileKey, bool)> = (state.browser.pages.iter())
        .map(|(key, page)| {
            let elsewhere = Some(&key.desktop) != current.as_ref() && !popped_out(state, key);
            (key.clone(), page.agent_used && elsewhere, page.away)
        })
        .filter(|(_, away, was)| away != was)
        .map(|(key, away, _)| (key, away))
        .collect();
    for (key, away) in turned {
        host::set_away(&PageId::Tile(key.clone()), away);
        if let Some(page) = state.browser.pages.get_mut(&key) {
            page.away = away;
        }
    }
}

/// Whether an agent used the page and its tile is still there, as far as the app knows: it holds
/// only the selected profile's desktops.
fn outlives_its_desktop(state: &State, key: &TileKey) -> bool {
    let page = &state.browser.pages[key];
    let profiles = &state.facts.profiles;
    page.agent_used
        && if page.profile == profiles.selected {
            holds_web_page(state, key)
        } else {
            profiles.all.iter().any(|known| known.id == page.profile)
                && !state.facts.desktops.iter().any(|d| d.id == key.desktop)
        }
}

fn holds_web_page(state: &State, key: &TileKey) -> bool {
    has_tile(state, key) && stored_url(state, key).is_some_and(|url| !url.is_empty())
}

fn open_page(state: &mut State, key: &TileKey, url: &str, now: f64) {
    let stored = stored_tabs(state, key);
    let restored = stored.clone().unwrap_or_else(|| Tabs::one(Tab::at(url)));
    let profile = state.facts.profiles.selected.clone();
    host::with_host(|h| {
        h.open(
            &PageId::Tile(key.clone()),
            &profile,
            &restored.tabs,
            restored.shown,
        )
    });
    state.browser.revision += 1;
    state.browser.pages.insert(
        key.clone(),
        Page {
            profile,
            agent_used: false,
            last_used: now,
            in_tile_window: false,
            away: false,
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
            empty: None,
            agents_tab: None,
        },
    );
}

/// Closes the page and tells the verbs that run on it why; true when any did.
fn close_page(state: &mut State, key: &TileKey, why: &str) -> bool {
    let page = PageId::Tile(key.clone());
    let mut abandoned = host::forget(&page);
    for wait_id in take_waits(state, key) {
        if !abandoned.contains(&wait_id) {
            abandoned.push(wait_id);
        }
    }
    let told = !abandoned.is_empty();
    for request_id in abandoned {
        answer(state, request_id, Err(why.to_owned()));
    }
    host::with_host(|h| h.close(&page));
    let browsers = &mut state.browser;
    browsers.pages.remove(key);
    browsers.addresses.remove(key);
    browsers.tabs.remove(key);
    browsers.revision += 1;
    browsers.focused.take_if(|f| *f == page);
    told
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

fn keep_asks_page(state: &mut State) -> bool {
    let kept = crate::asks::panel::has_web(state);
    let shown = crate::asks::panel::shown_web(state);
    let profile = state.facts.profiles.selected.as_str();
    let browsers = &mut state.browser;
    match (browsers.asks.as_mut(), kept, shown) {
        (Some(_), false, _) => {
            let _ = host::forget(&PageId::Asks);
            host::with_host(|h| h.close(&PageId::Asks));
            browsers.asks = None;
            browsers.focused.take_if(|f| *f == PageId::Asks);
            state.window.focus.leave_asks_webview();
            true
        }
        (None, true, Some(url)) => {
            host::with_host(|h| h.open(&PageId::Asks, profile, &[Tab::at(&url)], 0));
            browsers.asks = Some(AsksPage { url, shown: None });
            true
        }
        (Some(page), true, Some(url)) if page.url != url => {
            if is_artifact(&page.url) == is_artifact(&url) {
                host::with_host(|h| h.navigate(&PageId::Asks, &url));
            } else {
                let _ = host::forget(&PageId::Asks);
                host::with_host(|h| h.close(&PageId::Asks));
                host::with_host(|h| h.open(&PageId::Asks, profile, &[Tab::at(&url)], 0));
                page.shown = None;
                browsers.focused.take_if(|f| *f == PageId::Asks);
                state.window.focus.leave_asks_webview();
            }
            page.url = url;
            true
        }
        _ => false,
    }
}

fn is_artifact(url: &str) -> bool {
    crate::artifact::is_page(url)
}

fn follow_asks_page(state: &mut State) {
    let shown = crate::asks::panel::shown_web(state);
    if let (Some(page), Some(url)) = (state.browser.asks.as_mut(), shown) {
        page.url = url;
    }
}

fn show_address(state: &mut State, page: &TileKey, url: &str) {
    state.browser.address_mut(page).replace_text(url);
    let shown = url.to_owned();
    let to = page.clone();
    state.window.desk.windows.to_window(
        &page.desktop,
        &page.tile,
        Box::new(move |state: &mut State, _: &mut Tx| {
            state.browser.address_mut(&to).replace_text(shown);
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
            } if holds_artifact(state, &page) => {
                crate::artifact::located(state, &PageId::Tile(page.clone()), &url);
                follow_artifact_page(state, &page);
                to_artifact_window(state, &page, move |state, page, _| {
                    crate::artifact::located(state, page, &url);
                });
                changed = true;
            }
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
                match (&page, took) {
                    (PageId::Asks, Some(id)) => crate::asks::panel::saw(state, id, version),
                    (PageId::Asks, None) => {}
                    (PageId::Tile(key), _) => {
                        follow_artifact_page(state, key);
                        to_artifact_window(state, key, move |state, page, _| {
                            crate::artifact::served(state, page, &url, version);
                        });
                    }
                }
                follow_asks_page(state);
                changed = true;
            }
            Heard::Picked {
                page: PageId::Tile(key),
                pick,
            } if popped_out(state, &key) => {
                to_artifact_window(state, &key, move |state, page, tx| {
                    crate::artifact::comments::picked(state, page, pick, tx);
                });
            }
            Heard::Picked { page, pick } => {
                changed |= crate::artifact::comments::picked(state, &page, pick, tx)
            }
            Heard::PickLayerLoaded {
                page: PageId::Tile(key),
            } if popped_out(state, &key) => {
                to_artifact_window(state, &key, |state, page, _| {
                    crate::artifact::comments::layer_loaded(state, page);
                });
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
                if state.browser.asks.is_some() {
                    let ret = crate::focus::FocusReturn::from_tx(tx);
                    state
                        .window
                        .focus
                        .push_asks_panel(crate::focus::FocusScope::WebView(PageId::Asks), ret);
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
            Heard::OpenTab {
                page: PageId::Tile(page),
                url,
            } if holds_artifact(state, &page) => open_external(state, &url, tx),
            Heard::OpenTab { page, url } => host::with_host(|h| h.open_tab(&page, Tab::at(&url))),
            Heard::FrameWindow { tile, url } => host::with_host(|h| {
                let page = PageId::Tile(tile);
                if h.tab_count(&page) < FRAME_TAB_LIMIT {
                    h.open_tab(&page, Tab::at(&url));
                }
            }),
            Heard::Tabs {
                page: PageId::Tile(page),
                ..
            } if holds_artifact(state, &page) => {}
            Heard::Tabs {
                page: PageId::Tile(page),
                tabs,
                shown,
                agents,
            } => changed |= tabs_heard(state, page, Tabs { tabs, shown }, agents, tx),
            Heard::Tabs {
                page: PageId::Asks, ..
            } => {}
            Heard::TileEngineFailed { why } => {
                state.browser.engine = Some(TileEngine::Failed(why));
                state.browser.revision += 1;
                changed = true;
            }
            Heard::ExtensionsSettled { profile, result } => {
                let taken = state.browser.extensions.entry(profile).or_default();
                match result {
                    Ok(waiting) => {
                        taken.refused = None;
                        taken.waiting.extend(waiting);
                    }
                    Err(why) => taken.refused = Some(why),
                }
                changed = true;
            }
            Heard::ExtensionAdded { profile, result } => {
                if result.is_ok() {
                    host::extensions_changed(&profile);
                }
                crate::settings::extension_added(state, &profile, result);
                changed = true;
            }
            Heard::ChromeSites {
                profile,
                from,
                result,
            } => {
                crate::settings::chrome_sites_read(state, &profile, &from, result);
                changed = true;
            }
            Heard::ChromeImported { profile, result } => {
                crate::settings::chrome_imported(state, &profile, result);
                changed = true;
            }
        }
    }
    changed
}

fn holds_artifact(state: &State, page: &TileKey) -> bool {
    crate::artifact::shown(state, &PageId::Tile(page.clone())).is_some()
}

fn follow_artifact_page(state: &mut State, page: &TileKey) {
    let shown = crate::artifact::shown(state, &PageId::Tile(page.clone())).map(|s| s.url());
    if let (Some(known), Some(url)) = (state.browser.pages.get_mut(page), shown) {
        known.url.clone_from(&url);
        known.stored = url;
    }
}

fn to_artifact_window(
    state: &State,
    page: &TileKey,
    heard: impl FnOnce(&mut State, &PageId, &mut Tx) + Send + 'static,
) {
    if !popped_out(state, page) {
        return;
    }
    let shown = PageId::Tile(page.clone());
    state.window.desk.windows.to_window(
        &page.desktop,
        &page.tile,
        Box::new(move |state: &mut State, tx: &mut Tx| heard(state, &shown, tx)),
    );
}

fn open_external(state: &mut State, url: &str, tx: &mut Tx) {
    if let Err(why) = tx.open_url(url) {
        state
            .window
            .notify(format!("Could not open {url}: {why}"), tx);
    }
}

fn tabs_heard(state: &mut State, page: TileKey, heard: Tabs, agents: usize, tx: &mut Tx) -> bool {
    if let Some(known) = state.browser.pages.get_mut(&page) {
        let shown = heard.tabs.get(heard.shown).filter(|tab| tab.is_empty());
        let empty = shown.map(|tab| tab.id.clone());
        let agents_tab = heard.tabs.get(agents);
        if let Some(tab) = agents_tab.filter(|_| empty.is_some()) {
            known.url.clone_from(&tab.url);
        }
        known.agents_tab = agents_tab.map(|tab| tab.id.clone());
        if known.empty != empty {
            known.empty = empty;
            if known.empty.is_some() {
                show_address(state, &page, "");
            }
            place_again(state);
        }
    }
    match heard.without_empty(agents) {
        Some(stored) => tell_tabs(state, &page, stored, tx),
        None => {
            if let Some(known) = state.browser.pages.get_mut(&page) {
                known.told = Told::default();
            }
            store_address(state, page.clone(), String::new(), tx);
        }
    }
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
    let to = (state.browser.tabs.get(page)).and_then(|strip| strip.tabs.get(index));
    let agents_tab = (state.browser.pages.get(page)).and_then(|known| known.agents_tab.as_ref());
    let agents_stay = to.is_some_and(|to| to.is_empty() || Some(&to.id) == agents_tab);
    if !agents_stay {
        fail_waits(state, page, "the browser tab changed while waiting");
    }
    host::with_host(|h| h.select_tab(&PageId::Tile(page.clone()), index));
}

/// Shows an empty tab in the browser tile with its address field ready: a new one, or the shown
/// one when it is empty already, as a tile without an address is.
pub(crate) fn new_tab(state: &mut State, page: &TileKey, tx: &mut Tx) {
    focus_address_field(state, page, tx);
    if state.window.tile.is_none() {
        return open_empty_tab(state, page);
    }
    let page = page.clone();
    crate::desktop::to_main(
        state,
        Box::new(move |state: &mut State, _: &mut Tx| open_empty_tab(state, &page)),
    );
}

fn open_empty_tab(state: &mut State, page: &TileKey) {
    if !(state.browser.pages.get(page)).is_some_and(|known| known.empty.is_none()) {
        return;
    }
    let id = PageId::Tile(page.clone());
    host::with_host(|h| {
        h.open_tab(&id, Tab::empty());
        h.select_tab(&id, h.tab_count(&id).saturating_sub(1));
    });
}

/// The browser tile that has the keyboard in this window: in its page, its address field, its tab
/// strip or its header.
pub(crate) fn tile_with_keys(state: &State, tx: &Tx) -> Option<TileKey> {
    use crate::focus::ActiveFocus;
    if !hosts_pages() {
        return None;
    }
    let page = match crate::focus::active(state, tx) {
        ActiveFocus::WebView(PageId::Tile(page)) => page,
        ActiveFocus::Tile(holder) => TileKey {
            desktop: holder.desktop,
            tile: holder.pane,
        },
        ActiveFocus::Field | ActiveFocus::Control => tile_of_control(state, tx.focused()?)?,
        _ => return None,
    };
    has_tile(state, &page).then_some(page)
}

fn tile_of_control(state: &State, control: &str) -> Option<TileKey> {
    let in_tile = |tile: &str| {
        (control.strip_prefix("tile."))
            .and_then(|rest| rest.strip_prefix(tile))
            .is_some_and(|rest| rest.starts_with('.'))
    };
    if state.window.tile.is_some() {
        let (desktop, tile) = crate::desktop::tile_window_leaf(state)?;
        return in_tile(&tile).then_some(TileKey { desktop, tile });
    }
    let desktop = state.facts.current_desktop()?;
    let leaf =
        (desktop.leaves().into_iter()).find(|leaf| leaf.window.is_none() && in_tile(&leaf.id))?;
    Some(TileKey {
        desktop: desktop.id.clone(),
        tile: leaf.id.clone(),
    })
}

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
    if strip.tabs[index].is_empty() {
        host::with_host(|h| h.close_tab(&id, index));
        return true;
    }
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

pub(crate) fn close_shown_tab_out(state: &mut State) -> bool {
    let Some(page) = state.browser.out.as_ref().map(|out| out.page.clone()) else {
        return false;
    };
    close_shown_tab(state, &page)
}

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

fn page_focused(state: &mut State, page: TileKey, tx: &mut Tx) -> bool {
    let Some(known) = state.browser.pages.get(&page) else {
        return false;
    };
    let Some(at) = &known.shown else {
        return false;
    };
    if at.window.is_some() {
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

fn place_pages(state: &mut State, vis: &crate::visibility::SurfaceVisibility, tx: &mut Tx) {
    let (out, keys): (Vec<TileKey>, Vec<TileKey>) = state
        .browser
        .pages
        .keys()
        .cloned()
        .partition(|key| popped_out(state, key));
    for key in out {
        let known = &state.browser.pages[&key];
        let at = known.reported.clone().filter(|_| known.empty.is_none());
        if show(state, &key, at.clone()) {
            notify_placed(state, key, at);
        }
    }
    for key in &keys {
        if let Some(page) = state.browser.pages.get_mut(key)
            && std::mem::take(&mut page.in_tile_window)
        {
            page.shown = None;
            host::with_host(|h| h.bring_home(&PageId::Tile(key.clone())));
        }
    }
    let asks = state.browser.asks.is_some();
    if !vis.window_visible {
        for key in keys {
            let _ = show(state, &key, None);
        }
        if asks {
            let _ = show_asks(state, None);
        }
        return;
    }
    if (keys.is_empty() && !asks) || in_place(state) {
        return;
    }
    state.browser.placed_at = Some(rune::commit_generation());
    for key in keys {
        tx.read_element(view::page_key(&key), move |state: &mut State, area, tx| {
            let covered = crate::visibility::covered(state, tx).tiles;
            let at = placement(state, area, covered).filter(|_| !on_empty_tab(state, &key));
            let moved = show(state, &key, at);
            shown(state, moved, tx);
        });
    }
    if asks {
        tx.read_element(crate::asks::panel::PAGE, |state: &mut State, area, tx| {
            let at = placement(state, area, crate::visibility::covered(state, tx).asks);
            let moved = show_asks(state, at);
            shown(state, moved, tx);
        });
    }
}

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

fn in_place(state: &State) -> bool {
    state.browser.placed_at == Some(rune::commit_generation())
}

fn still(state: &mut State, area: Option<&rune::ElementInfo>) {
    if area.is_some_and(|e| e.moving) {
        place_again(state);
    }
}

pub(crate) fn place_again(state: &mut State) {
    state.browser.placed_at = None;
}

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
        page.in_tile_window |= at.as_ref().is_some_and(|at| at.window.is_some());
        page.shown = at;
        true
    } else {
        page.shown = None;
        false
    }
}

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

fn reported(state: &mut State, page: TileKey, at: Option<Placement>) {
    let Some(known) = state.browser.pages.get_mut(&page) else {
        return;
    };
    known.reported = at.clone();
    let empty = known.empty.is_some();
    let at = at.filter(|_| !empty);
    if !popped_out(state, &page) {
        return;
    }
    if show(state, &page, at.clone()) || empty {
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
    let strip_unheard = tabs.is_some() && !state.browser.tabs.contains_key(&page);
    if arrived || strip_unheard {
        if let Some(address) = address {
            *state.browser.address_mut(&page) = TextEdit::new(&address);
        }
        set_tabs(state, page.clone(), tabs);
    }
    hand_keys(state, tx);
}

fn follow_out(state: &mut State, vis: &crate::visibility::SurfaceVisibility, tx: &mut Tx) -> bool {
    let page = crate::desktop::tile_window_leaf(state)
        .filter(|(desktop, leaf)| has_page(state, desktop, leaf))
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
    if !vis.window_visible {
        if let Some(out) = state.browser.out.as_mut()
            && out.at.take().is_some()
        {
            report(state, page, None);
        }
        hand_keys(state, tx);
        return false;
    }
    if !in_place(state) {
        report_out(state, page, tx);
    }
    hand_keys(state, tx);
    false
}

fn report_out(state: &mut State, page: TileKey, tx: &mut Tx) {
    let window = state.window.tile.as_ref().map(|tile| tile.key().to_owned());
    state.browser.placed_at = Some(rune::commit_generation());
    tx.read_element(view::page_key(&page), move |state: &mut State, area, tx| {
        still(state, area.as_ref());
        let covered = crate::visibility::covered(state, tx).tiles;
        let zoom = crate::settings::text_scale(&state.facts.settings);
        let at = area
            .filter(|e| !covered && !e.inert && e.opacity > 0.0)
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

fn has_page(state: &State, desktop: &str, leaf: &str) -> bool {
    let page = TileKey {
        desktop: desktop.to_owned(),
        tile: leaf.to_owned(),
    };
    leaf_of(state, &page).is_some_and(|leaf| match leaf.kind {
        LeafKind::Tile { kind, params, .. } => {
            (kind == KIND || kind == crate::artifact::tile::KIND)
                && params.is_some_and(|p| !p.is_empty())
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
    if state.browser.engine.is_some() && !state.browser.pages.contains_key(&page) {
        keep_pages(state, tx);
        if !state.browser.pages.contains_key(&page) && holds_web_page(state, &page) {
            let url = stored_url(state, &page).unwrap_or_default();
            open_page(state, &page, &url, tx.clock());
            show_address(state, &page, &url);
            place_again(state);
        }
    }
    let unloaded = state.browser.unloaded.remove(&page);
    let Some(known) = state.browser.pages.get_mut(&page) else {
        let why = format!(
            "the browser tile on desktop {} is not loaded: {}attn loads a tile only in the profile its window shows. Ask the user to open that desktop once, then retry.",
            request.desktop_id,
            unloaded.map(|why| format!("{why} ")).unwrap_or_default()
        );
        return answer(state, id, Err(why));
    };
    known.agent_used = true;
    known.last_used = tx.clock();
    if let Some(why) = unloaded.filter(|_| request.action != "navigate") {
        return answer(state, id, Err(format!("{why} It is loading again.")));
    }
    match request.action.as_str() {
        "navigate" => {
            let url = match web_url(&params) {
                Ok(url) => url,
                Err(why) => return answer(state, id, Err(why)),
            };
            if known.url != url {
                known.agent_navigates(&on, &url);
                if known.empty.is_none() {
                    show_address(state, &page, &url);
                }
            }
            answer(state, id, Ok(r#"{"success":true}"#.into()));
        }
        "reload" => {
            host::with_host(|h| match known.empty {
                Some(_) => h.reload_behind(&on),
                None => h.reload(&on),
            });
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
            let now = tx.clock();
            let wait = Wait {
                page,
                params,
                until: now + host_ms / 1000.0,
                next: None,
                asked_ms,
                host_ms,
            };
            if !wait.asks_once() {
                tx.wake_at(wait.next_look(now));
            }
            state.browser.waits.insert(id.clone(), wait);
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

pub fn is_web_url(url: &str) -> bool {
    validate_web_url(url).is_ok()
}

pub(crate) fn is_tracked_url(url: &str) -> bool {
    is_web_url(url) || crate::artifact::is_page(url)
}

pub fn tab_url(reported: Option<&str>, requested: &str) -> String {
    reported
        .filter(|url| is_tracked_url(url))
        .unwrap_or(requested)
        .to_owned()
}

fn probe_waits(state: &mut State, tx: &mut Tx) -> bool {
    let now = tx.clock();
    let mut due = Vec::new();
    let mut overdue = Vec::new();
    for (id, wait) in &state.browser.waits {
        match wait.next {
            Some(next) if now < next => tx.wake_at(next),
            Some(_) => due.push(id.clone()),
            None if wait.probe_outlived_its_time(now) => overdue.push(id.clone()),
            None if !wait.asks_once() => tx.wake_at(wait.next_look(now)),
            None => {}
        }
    }
    for id in due {
        probe(state, &id);
    }
    for id in overdue {
        host::settle(&id);
        time_out(state, id);
    }
    false
}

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
            let next = wait.next_look(now);
            wait.next = Some(next);
            tx.wake_at(next);
        }
        Ok(None) => time_out(state, request_id),
        done => {
            state.browser.waits.remove(&request_id);
            answer(state, request_id, done.map(Option::unwrap_or_default));
        }
    }
}

fn time_out(state: &mut State, request_id: String) {
    let Some(wait) = state.browser.waits.remove(&request_id) else {
        return;
    };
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

fn alerted(state: &mut State, page: &PageId, tab: u64) {
    for request_id in host::interrupt(page, tab) {
        state.browser.waits.remove(&request_id);
        answer(state, request_id, Ok("null".into()));
    }
}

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

pub(crate) fn pick_in(page: &PageId, layer: PickLayer) {
    host::with_host(|h| h.pick(page, layer));
}

pub(crate) fn claim_keys(keymap: &crate::keymap::Keymap) {
    let chord_of = |action| match keymap.binding(action) {
        Some(crate::keymap::Binding::Chord(chord)) => Some(chord),
        _ => None,
    };
    let devtools = chord_of(&crate::Action::BrowserDevTools);
    host::claim_keys(
        keymap
            .claimed_from_pages()
            .filter(|chord| Some(*chord) != devtools)
            .collect(),
        devtools,
        chord_of(&crate::Action::MarkdownSendAnnotations),
    );
}

pub(crate) fn asks_page_lets_go(state: &mut State) {
    state.window.focus.leave_asks_webview();
}

pub(crate) fn asks_page_takes_keys(state: &mut State, tx: &Tx) -> bool {
    if !state
        .browser
        .asks
        .as_ref()
        .is_some_and(|page| page.shown.is_some())
    {
        return false;
    }
    let ret = crate::focus::FocusReturn::from_tx(tx);
    state
        .window
        .focus
        .push_asks_panel(crate::focus::FocusScope::WebView(PageId::Asks), ret);
    state.browser.focused = Some(PageId::Asks);
    host::with_host(|h| h.focus(&PageId::Asks, true));
    true
}

pub(crate) fn asks_page_keys_beside(state: &mut State, key: &str) {
    if state.window.focus.asks_webview() {
        state.window.focus.set_asks_webview_prior(key.to_owned());
    }
}

fn keyboard_page(state: &State, tx: &Tx) -> Option<PageId> {
    let asks_keeps = state.browser.asks.as_ref().is_some_and(|page| {
        page.shown.is_some()
            && state.window.focus.asks_webview()
            && state.window.focus.asks_webview_prior() == tx.focused()
    });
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

pub(crate) fn page_has_keys(state: &State, tx: &Tx) -> bool {
    keyboard_page(state, tx).is_some()
}

pub(crate) fn holds_keys(state: &State) -> bool {
    state.browser.focused.is_some()
}

pub(crate) fn holding_keys(state: &State) -> Option<PageId> {
    state.browser.focused.clone()
}

pub(crate) fn press_page_key(state: &State, action: &crate::action::Action, tx: &Tx) -> bool {
    let (Some(page), Some(key)) = (keyboard_page(state, tx), crate::keymap::page_key(action))
    else {
        return false;
    };
    match key {
        PageKey::Reload => host::with_host(|h| h.reload(&page)),
        PageKey::Back => host::with_host(|h| h.back(&page)),
        PageKey::Forward => host::with_host(|h| h.forward(&page)),
        PageKey::Zoom(toward) => host::with_host(|h| h.zoom(&page, toward)),
        PageKey::DevTools => return toggle_devtools(&page),
    }
    true
}

/// Whether the page runs on Chromium, which alone offers DevTools.
pub(crate) fn inspectable(page: &TileKey) -> bool {
    host::on_chromium(&PageId::Tile(page.clone()))
}

/// Shows or hides DevTools for the page's shown tab; false when its engine has none.
pub(crate) fn toggle_devtools(page: &PageId) -> bool {
    if !host::on_chromium(page) {
        return false;
    }
    host::with_host(|h| h.toggle_devtools(page));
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

fn navigate_to(state: &mut State, page: &TileKey, url: &str, tx: &mut Tx) {
    if on_empty_tab(state, page) {
        fail_waits(state, page, "the browser tab changed while waiting");
    }
    match state.browser.pages.get_mut(page) {
        Some(known) => {
            known.url = url.to_owned();
            host::with_host(|h| h.navigate(&PageId::Tile(page.clone()), url));
        }
        None => store_location(state, page.clone(), url.to_owned(), tx),
    }
    show_address(state, page, url);
}

fn on_empty_tab(state: &State, page: &TileKey) -> bool {
    (state.browser.pages.get(page)).is_some_and(|known| known.empty.is_some())
}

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
    if on_empty_tab(state, &page) {
        navigate_to(state, &page, &url, tx);
        return show_page(state, &page, tx);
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
    has_tile_of(state, page, KIND)
}

pub(crate) fn has_tile_of(state: &State, page: &TileKey, kind: &str) -> bool {
    leaf_of(state, page)
        .is_some_and(|leaf| matches!(leaf.kind, LeafKind::Tile { kind: k, .. } if k == kind))
}

pub(crate) fn show_page(state: &mut State, page: &TileKey, tx: &mut Tx) {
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
    crate::shell::show_desktop(state, tx);
    crate::desktop::show_leaf(state, &page.desktop, &page.tile, tx);
}

pub(crate) fn reload(page: &TileKey) {
    host::with_host(|h| h.reload(&PageId::Tile(page.clone())));
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkOpens {
    InPlace,
    InNewTab,
    InDefaultBrowser,
}

pub fn link_opens(command: bool, shift: bool, middle: bool) -> LinkOpens {
    match (command, shift, middle) {
        (true, true, _) => LinkOpens::InDefaultBrowser,
        (true, false, _) | (false, _, true) => LinkOpens::InNewTab,
        _ => LinkOpens::InPlace,
    }
}
