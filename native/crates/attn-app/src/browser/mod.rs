pub(crate) mod adding;
mod address;
pub mod chrome;
pub(crate) mod closed;
mod downloads;
pub mod engine;
pub mod extensions;
pub(crate) mod favorites;
pub(crate) mod find;
mod host;
mod kept;
pub(crate) mod permissions;
mod rename;
mod stuck;
mod suggest;
mod suggestions;
pub(crate) mod unread;
mod view;
pub(crate) mod visits;

#[cfg(target_os = "macos")]
pub mod cef;
#[cfg(target_os = "macos")]
mod cookie_key;
#[cfg(target_os = "macos")]
mod drawing;
#[cfg(target_os = "macos")]
mod keychain;
#[cfg(target_os = "macos")]
pub mod mac;
#[cfg(target_os = "macos")]
pub mod safe_storage;

use crate::reads::Reads as _;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_client::{Desktop, Facts, Reply, TileKey};
use attn_protocol::{
    BrowserControlRequestMessage, BrowserControlResultMessage, BrowserTab, DesktopDockTileMessage,
    DesktopUpdateTileMessage,
};
use rune::{TextEdit, Tx};
use serde_json::{Map, Value};

pub use address::{Entered, entered};
pub use downloads::{Download, DownloadState};
pub use host::{
    Alert, AlertKind, Awaits, BrowserHost, Chromium, Control, Followed, Found, Heard, History,
    OpenTabs, PageEdit, PageId, Pick, PickLayer, Placement, Proposal, Proposed, Seek, Step, Tab,
    TileEngine, chromium_claims_key, chromium_profile, claims_key, finds, follow_shown_tab,
    forget_tab, hear, hosts_pages, links_tab, move_behind_pinned, page_alert, page_alert_in_tab,
    page_edit, quit, sends_comments, set_shown_tab, steps_find, use_host, use_hosts,
};
pub use permissions::{Capture, Devices, MacRefusal, Question, Wish};
pub(crate) use view::{address_input, page_area, page_key, page_slot, pin_label};

use crate::State;
use crate::app_store::AppStore;
use crate::desktop::layout::{LeafKind, Node};
use crate::keymap::PageKey;
use crate::requests::Answer;
use crate::requests::Refused;

pub(crate) const KIND: &str = "browser";
pub(crate) const CHROMIUM: &str = "browser_chromium_enabled";
const RESTART: &str = "browser_restart_enabled";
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
/// The verbs that only read a page. After any other, the page is the agent's rather than the
/// person's.
const READS: [&str; 34] = [
    "snapshot",
    "screenshot",
    "element_screenshot",
    "print_page",
    "wait_for",
    "find_element",
    "find_element_from_element",
    "find_element_from_shadow",
    "find_elements",
    "find_elements_from_element",
    "find_elements_from_shadow",
    "get_active_element",
    "get_alert_text",
    "get_all_cookies",
    "get_cookie",
    "get_element_attribute",
    "get_element_computed_label",
    "get_element_computed_role",
    "get_element_css_value",
    "get_element_property",
    "get_element_rect",
    "get_element_shadow_root",
    "get_element_tag_name",
    "get_element_text",
    "get_source",
    "get_title",
    "get_url",
    "get_window_handle",
    "get_window_handles",
    "is_element_displayed",
    "is_element_enabled",
    "is_element_selected",
    "switch_to_frame",
    "switch_to_parent_frame",
];
const LEAVE_THE_PAGE: [&str; 2] = ["back", "forward"];
const PINNED_FROM_AGENTS: &str = "the browser tab is pinned, so agents cannot take it back or forward. Run `attn browser open <url>` to open a page in another tab, or ask the user to unpin it.";
const TAB_CHANGED: &str = "the browser tab changed while waiting";
/// How many pages agents used stay loaded beyond those of the current and the previous desktop and
/// of the popped-out tiles.
const KEPT_PAGES: usize = 8;
/// How long such a page stays after its last verb, or after its desktop was last the current or
/// the previous one: long enough for an upload or a job left to run overnight.
const KEPT_HOURS: f64 = 8.0;
const KEPT_SECS: f64 = KEPT_HOURS * 3600.0;

#[derive(Default)]
pub(crate) struct SharedBrowser {
    pages: HashMap<TileKey, Page>,
    pub(crate) tabs: HashMap<TileKey, Tabs>,
    unread: unread::Marks,
    addresses: HashMap<TileKey, (u64, String)>,
    waits: HashMap<String, Wait>,
    unloaded: HashMap<TileKey, String>,
    wanted: Wanted,
    engine: Option<TileEngine>,
    extensions: adding::Lists,
    /// The extension whose store page each tile shows.
    offers: HashMap<TileKey, extensions::ExtensionId>,
    pending_reported: HashMap<TileKey, Option<Placement>>,
    downloads: Vec<downloads::Listed>,
    permissions: permissions::Permissions,
    visits: visits::Visits,
    /// The address the person opens in a tile whose page has not taken it yet.
    person_opens: HashMap<TileKey, String>,
    closes: closed::Closes,
    pub(crate) revision: u64,
}

#[derive(Default)]
pub struct Browsers {
    addresses: HashMap<TileKey, (u64, TextEdit)>,
    asks: Option<AsksPage>,
    out: Option<Out>,
    placed_at: Option<Placed>,
    local_revision: u64,
    /// The question in front in each tile.
    fronts: Standing<u64>,
    /// Each download waiting for confirmation, by its profile and id.
    confirming: Standing<(String, u32)>,
    offers: Standing<adding::Asks>,
    /// The tiles that offer to restart the browser.
    stuck: Standing<TileKey>,
    suggestions: Option<suggestions::Suggestions>,
    rename: Option<rename::Rename>,
    finds: find::Finds,
    /// How far down the window the suggestions reach.
    suggestions_end: f32,
    /// The desktops the host last heard the browser tiles of.
    tiles_told: Arc<Vec<Desktop>>,
}

/// How long what asks for a press stands before the press counts, so a page cannot slip it under
/// a press meant for something else.
const SETTLES_SECONDS: f64 = 0.5;

/// What asks for a press in this window, and since when on the window's clock.
struct Standing<K>(Vec<(K, f64)>);

impl<K> Default for Standing<K> {
    fn default() -> Standing<K> {
        Standing(Vec::new())
    }
}

impl<K: PartialEq> Standing<K> {
    fn follow(&mut self, stands: impl Iterator<Item = K>, now: f64) {
        self.0 = stands
            .map(|key| {
                let since = self.0.iter().find(|(held, _)| *held == key);
                let since = since.map_or(now, |(_, since)| *since);
                (key, since)
            })
            .collect();
    }

    fn settled(&self, key: &K, now: f64) -> bool {
        (self.0.iter()).any(|(held, since)| held == key && now >= since + SETTLES_SECONDS)
    }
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
    history: History,
    wait: Option<stuck::Wait>,
    drivers: visits::Drivers,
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

    /// Whether the tile keeps a list of its tabs: a single unpinned tab is only an address.
    fn listed(&self) -> bool {
        self.tabs.len() > 1 || self.tabs.iter().any(|tab| tab.pinned)
    }

    fn same_but_titles(&self, other: &Tabs) -> bool {
        self.shown == other.shown
            && self.tabs.len() == other.tabs.len()
            && (self.tabs.iter().zip(&other.tabs)).all(|(a, b)| {
                a.id == b.id && a.url == b.url && a.name == b.name && a.pinned == b.pinned
            })
    }

    /// The tabs a restart brings back: all but the empty ones, showing the shown one, or the one
    /// agents act on while that is empty.
    fn without_empty(&self, agents: usize) -> Option<Tabs> {
        let shown = [self.shown, agents]
            .into_iter()
            .filter_map(|at| self.tabs.get(at))
            .find(|tab| !tab.is_empty())?;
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
    pub(crate) fn shown_address(
        &self,
        shared: &AppStore,
        page: &TileKey,
        stored: &str,
    ) -> TextEdit {
        let canonical = shared.browser.lock().addresses.get(page).cloned();
        match (self.addresses.get(page), canonical) {
            (Some((local_rev, edit)), Some((shared_rev, _))) if *local_rev == shared_rev => {
                edit.clone()
            }
            (Some((_, edit)), Some((_, url))) => {
                let mut next = edit.clone();
                next.replace_text(&url);
                next
            }
            (None, Some((_, url))) => TextEdit::new(&url),
            (Some((_, edit)), None) => edit.clone(),
            (None, None) => TextEdit::new(stored),
        }
    }

    pub(crate) fn edit_address(&mut self, shared: &AppStore, page: &TileKey) -> &mut TextEdit {
        let canonical = shared.browser.lock().addresses.get(page).cloned();
        self.local_revision += 1;
        let entry = self.addresses.entry(page.clone()).or_default();
        if let Some((shared_rev, url)) = canonical
            && entry.0 != shared_rev
        {
            entry.0 = shared_rev;
            entry.1.replace_text(&url);
        }
        &mut entry.1
    }

    pub(crate) fn typed_address(&self, shared: &AppStore, page: &TileKey) -> String {
        let canonical = shared.browser.lock().addresses.get(page).cloned();
        match (self.addresses.get(page), canonical) {
            (Some((local_rev, edit)), Some((shared_rev, _))) if *local_rev == shared_rev => {
                edit.text.trim().to_owned()
            }
            (Some((_, edit)), None) => edit.text.trim().to_owned(),
            (_, Some((_, url))) => url.trim().to_owned(),
            (None, None) => String::new(),
        }
    }

    pub(crate) fn revision(&self, shared: &AppStore) -> (u64, u64) {
        (shared.browser_revision(), self.local_revision)
    }
}

pub(crate) fn tile_engine(shared: &AppStore) -> Option<TileEngine> {
    shared.browser.lock().engine.clone()
}

/// Changes what every window shows of the browser tiles.
fn share(state: &State, change: impl FnOnce(&mut SharedBrowser)) {
    {
        let mut shared = state.shared.browser.lock();
        change(&mut shared);
        shared.revision += 1;
    }
    state
        .shared
        .wake_peers(state.window.tile.as_ref().map(|tile| tile.key()));
}

fn wanted(state: &mut State) -> Vec<(TileKey, String, bool)> {
    if state.window.tile.is_some() {
        return Vec::new();
    }
    let facts = &state.facts;
    let current = facts.current_desktop().map(|d| d.id.as_str());
    let previous = state.window.desk.previous_desktop.as_deref();
    let tiles = {
        let mut shared = state.shared.browser.lock();
        let memo = &mut shared.wanted;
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
    };
    tiles
        .into_iter()
        .filter_map(|(key, holds)| match holds {
            Holds::Web(url) => Some((key, url, false)),
            Holds::Artifact(link) => {
                crate::artifact::tile::page_url(state, &key, &link).map(|url| (key, url, true))
            }
        })
        .collect()
}

fn tiles_of(facts: &Facts, current: Option<&str>, previous: Option<&str>) -> Vec<(TileKey, Holds)> {
    facts
        .desktops
        .iter()
        .filter(|d| d.profile_id.as_str() == facts.profiles.selected)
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
        permissions::follow_fronts(state, tx.clock());
        downloads::follow_confirming(state, tx.clock());
        adding::follow_asks(state, tx.clock());
        stuck::follow_offers(state, tx.clock());
        return follow_out(state, vis, tx);
    }
    let mut changed = choose_tile_engine(state);
    if state.shared.browser.lock().engine.is_some() {
        changed |= keep_pages(state, tx);
        mark_away(state, vis.window_visible);
    }
    let asks_changed = keep_asks_page(state);
    changed |= asks_changed;
    if changed {
        place_again(state);
    }
    changed |= heard(state, tx);
    changed |= stuck::follow(state, tx);
    permissions::follow_fronts(state, tx.clock());
    downloads::follow_confirming(state, tx.clock());
    adding::follow_asks(state, tx.clock());
    stuck::follow_offers(state, tx.clock());
    tell_due_tabs(state, tx);
    changed |= probe_waits(state, tx);
    place_pages(state, vis, tx);
    changed |= downloads::keep(state, vis, tx);
    if asks_changed {
        sync_focus(state, tx);
    }
    changed
}

fn choose_tile_engine(state: &mut State) -> bool {
    if !state.facts.profile_settings_ready {
        return false;
    }
    let chromium_on = attn_client::setting::on(&state.facts.settings, CHROMIUM);
    let existing = state.shared.browser.lock().engine.clone();
    if let Some(engine) = existing {
        if !chromium_on && engine == TileEngine::Stopped {
            host::forgive_chromium();
        }
        return false;
    }
    let profiles: Vec<String> = (state.facts.profiles.all.iter())
        .map(|known| known.id.as_str().to_owned())
        .collect();
    let chosen = host::choose_tile_engine(chromium_on, &profiles);
    {
        let mut shared = state.shared.browser.lock();
        shared.engine = chosen;
        shared.revision += 1;
    }
    state.shared.wake_peers(None);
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
    {
        let mut shared = state.shared.browser.lock();
        let shared = &mut *shared;
        for (key, page) in &mut shared.pages {
            let here = page.profile == *selected && wanted.iter().any(|(w, _, _)| w == key);
            if here || shared.permissions.capturing(key) {
                page.last_used = now;
            }
            if !here {
                beyond.push(key.clone());
            }
        }
    }
    let (mut kept, gone): (Vec<TileKey>, Vec<TileKey>) =
        (beyond.into_iter()).partition(|key| outlives_its_desktop(state, key));
    for key in gone {
        close_page(state, &key, "the browser tile closed");
        changed = true;
    }
    let (last_used, capturing): (HashMap<TileKey, f64>, HashSet<TileKey>) = {
        let shared = state.shared.browser.lock();
        (
            (kept.iter())
                .filter_map(|key| Some((key.clone(), shared.pages.get(key)?.last_used)))
                .collect(),
            (kept.iter())
                .filter(|key| shared.permissions.capturing(key))
                .cloned()
                .collect(),
        )
    };
    kept.sort_by(|a, b| {
        let use_of = |key| {
            (
                host::acting(&PageId::Tile(TileKey::clone(key))) || capturing.contains(key),
                last_used.get(key).copied().unwrap_or(0.0),
            )
        };
        let ((a_acting, a_used), (b_acting, b_used)) = (use_of(a), use_of(b));
        b_acting.cmp(&a_acting).then(b_used.total_cmp(&a_used))
    });
    for (place, key) in kept.into_iter().enumerate() {
        let until = last_used.get(&key).copied().unwrap_or(0.0) + KEPT_SECS;
        let why = if place >= KEPT_PAGES {
            format!(
                "attn keeps at most {KEPT_PAGES} pages that agents use on other desktops, and this one was unused longest"
            )
        } else if now >= until {
            format!("no agent had used it for {KEPT_HOURS} hours")
        } else {
            if !capturing.contains(&key) {
                tx.wake_at(until);
            }
            if let Some(url) = stored_url(state, &key) {
                wanted.push((key, url, false));
            }
            continue;
        };
        let why = format!(
            "attn unloaded the browser tile's page to free memory: {why}. What was typed or open in it is lost, so start over from a snapshot."
        );
        if !close_page(state, &key, &why) {
            state.shared.browser.lock().unloaded.insert(key, why);
        }
        changed = true;
    }
    for (key, url, artifact) in wanted {
        let action = {
            let mut shared = state.shared.browser.lock();
            let shared = &mut *shared;
            match shared.pages.get_mut(&key) {
                None if shared.closes.lands_on(&key) => None,
                None => Some(None),
                Some(page) if page.stored == url => None,
                Some(page) => {
                    page.stored = url.clone();
                    let echo = page.sent.iter().position(|sent| *sent == url);
                    match echo {
                        Some(at) => drop(page.sent.drain(..=at)),
                        None => page.sent.clear(),
                    }
                    (echo.is_none() && page.url != url).then_some(Some(()))
                }
            }
        };
        match action {
            Some(None) => {
                open_page(state, &key, &url, now);
                if !artifact {
                    addressed.push((key, url));
                }
                changed = true;
            }
            Some(Some(())) => {
                let stored = stored_tabs(state, &key);
                if stored.is_some_and(|stored| stored.tabs[stored.shown].pinned) {
                    continue;
                }
                let shows = open_link(state, &key, &url, By::Agent);
                if !artifact && shows {
                    addressed.push((key, url));
                }
                changed = true;
            }
            None => {}
        }
    }
    if !Arc::ptr_eq(&state.browser.tiles_told, &state.facts.desktops) {
        state.browser.tiles_told = state.facts.desktops.clone();
        let tiles = web_tiles(&state.facts);
        host::with_host(|h| h.keep_tiles(&state.facts.profiles.selected, &tiles));
    }
    for (page, url) in addressed {
        show_address(state, &page, &url);
    }
    let unloaded_keys: Vec<TileKey> = {
        let shared = state.shared.browser.lock();
        if shared.unloaded.is_empty() {
            Vec::new()
        } else {
            shared.unloaded.keys().cloned().collect()
        }
    };
    if !unloaded_keys.is_empty() {
        let drop_keys: Vec<TileKey> = unloaded_keys
            .into_iter()
            .filter(|key| {
                !holds_web_page(state, key)
                    && state.facts.desktops.iter().any(|d| d.id == key.desktop)
            })
            .collect();
        if !drop_keys.is_empty() {
            let mut shared = state.shared.browser.lock();
            for key in drop_keys {
                shared.unloaded.remove(&key);
            }
        }
    }
    changed
}

fn mark_away(state: &mut State, window_visible: bool) {
    let current = (state.facts.current_desktop().map(|d| d.id.clone())).filter(|_| window_visible);
    let turned: Vec<(TileKey, bool)> = {
        let shared = state.shared.browser.lock();
        shared
            .pages
            .iter()
            .filter_map(|(key, page)| {
                let elsewhere = Some(&key.desktop) != current.as_ref() && !popped_out(state, key);
                let away = page.agent_used && elsewhere;
                (away != page.away).then(|| (key.clone(), away))
            })
            .collect()
    };
    for (key, away) in turned {
        host::set_away(&PageId::Tile(key.clone()), away);
        if let Some(page) = state.shared.browser.lock().pages.get_mut(&key) {
            page.away = away;
        }
    }
}

/// Whether an agent used the page, or it is in a call, and its tile is still there, as far as the
/// app knows: it holds only the selected profile's desktops.
fn outlives_its_desktop(state: &State, key: &TileKey) -> bool {
    let used = {
        let shared = state.shared.browser.lock();
        (shared.pages.get(key)).map(|page| {
            let used = page.agent_used || shared.permissions.capturing(key);
            (used, page.profile.clone())
        })
    };
    let Some((used, profile)) = used else {
        return false;
    };
    let profiles = &state.facts.profiles;
    used && if profile == profiles.selected {
        holds_web_page(state, key)
    } else {
        profiles
            .all
            .iter()
            .any(|known| known.id.as_str() == profile)
            && !state.facts.desktops.iter().any(|d| d.id == key.desktop)
    }
}

/// The selected profile's browser tiles that hold a page's address, loaded or not.
fn web_tiles(facts: &Facts) -> Vec<TileKey> {
    (facts.desktops.iter())
        .filter(|desktop| desktop.profile_id.as_str() == facts.profiles.selected)
        .flat_map(|desktop| {
            (desktop.leaves().into_iter())
                .filter(|leaf| {
                    matches!(&leaf.kind, LeafKind::Tile { kind, params: Some(url), .. }
                        if kind == KIND && !url.is_empty())
                })
                .map(|leaf| TileKey {
                    desktop: desktop.id.clone(),
                    tile: leaf.id.clone(),
                })
        })
        .collect()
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
    {
        let mut shared = state.shared.browser.lock();
        let reported = shared.pending_reported.remove(key).flatten();
        let mut drivers = visits::Drivers::default();
        if shared.person_opens.remove(key).as_deref() == Some(url) {
            drivers.drove(&restored.tabs[restored.shown].id, By::Person);
        }
        shared.revision += 1;
        shared.pages.insert(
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
                reported,
                sent: Vec::new(),
                told: Told {
                    tabs: stored,
                    settling_until: now + TITLE_SETTLE_SECS,
                    ..Told::default()
                },
                empty: None,
                agents_tab: None,
                history: History::default(),
                wait: None,
                drivers,
            },
        );
    }
    if host::on_chromium(&PageId::Tile(key.clone())) {
        adding::follow_profile(state, &state.facts.profiles.selected);
    }
    state.shared.wake_peers(None);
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
    {
        let mut shared = state.shared.browser.lock();
        shared.pages.remove(key);
        shared.addresses.remove(key);
        shared.tabs.remove(key);
        shared.offers.remove(key);
        shared.unread.remove(key);
        shared.pending_reported.remove(key);
        shared.person_opens.remove(key);
        shared.permissions.forget_refusal(key);
        shared.revision += 1;
    }
    state.browser.addresses.remove(key);
    find::forget(state, key);
    state.window.ephemeral.focus.leave_webview(&page);
    state
        .shared
        .wake_peers(state.window.tile.as_ref().map(|t| t.key()));
    told
}

fn take_waits(state: &mut State, page: &TileKey) -> Vec<String> {
    let mut shared = state.shared.browser.lock();
    let ids: Vec<String> = shared
        .waits
        .iter()
        .filter(|(_, wait)| wait.page == *page)
        .map(|(id, _)| id.clone())
        .collect();
    for id in &ids {
        shared.waits.remove(id);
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
            state.window.ephemeral.focus.leave_asks_webview();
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
                state.window.ephemeral.focus.leave_asks_webview();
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
    let rev = {
        let mut shared = state.shared.browser.lock();
        let next = shared.addresses.get(page).map_or(1, |(rev, _)| rev + 1);
        shared
            .addresses
            .insert(page.clone(), (next, url.to_owned()));
        shared.revision += 1;
        next
    };
    let entry = state.browser.addresses.entry(page.clone()).or_default();
    entry.0 = rev;
    entry.1.replace_text(url);
    state.browser.local_revision += 1;
    suggestions::close(state);
    state
        .shared
        .wake_peers(state.window.tile.as_ref().map(|t| t.key()));
}

/// Puts the page's address back in its field, selected.
fn restore_address(state: &mut State, page: &TileKey) {
    let shown = (state.shared.browser.lock().addresses.get(page))
        .map(|(_, url)| url.clone())
        .or_else(|| stored_url(state, page))
        .unwrap_or_default();
    let edit = state.browser.edit_address(&state.shared, page);
    edit.replace_text(&shown);
    edit.set_selection(0, shown.len());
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
            Heard::History {
                page: PageId::Tile(page),
                history,
            } => changed |= history_heard(state, &page, history),
            Heard::History {
                page: PageId::Asks, ..
            } => {}
            Heard::Awaits { tile, on } => {
                changed |= stuck::waits(state, &tile, on, tx.clock());
            }
            Heard::Unanswered { tile, on } => changed |= stuck::unanswered(state, &tile, on),
            Heard::Served { page, url, version } => {
                let took = crate::artifact::served(state, &page, &url, version);
                match (&page, took) {
                    (PageId::Asks, Some(id)) => crate::asks::panel::saw(state, id, version),
                    (PageId::Asks, None) => {}
                    (PageId::Tile(key), _) => {
                        follow_artifact_page(state, key);
                    }
                }
                follow_asks_page(state);
                changed = true;
            }
            Heard::Picked {
                page: PageId::Tile(key),
                pick,
            } if popped_out(state, &key) => {
                changed |= crate::artifact::comments::picked_in_pop_out(state, &key, pick);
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
            Heard::FindKey {
                page: PageId::Tile(page),
            } if has_tile(state, &page) => {
                changed |= find::in_its_window(state, &page, tx, |state, tx| {
                    crate::keys::run_shortcut(state, crate::Action::BrowserFind, tx)
                });
            }
            Heard::Found {
                page: PageId::Tile(page),
                tab,
                found,
            } => {
                let on = page.clone();
                changed |= find::in_its_window(state, &page, tx, move |state, _| {
                    find::found(state, &on, &tab, found)
                });
            }
            Heard::NewDocument {
                page: PageId::Tile(page),
                tab,
                reload,
            } => {
                let on = page.clone();
                changed |= find::in_its_window(state, &page, tx, move |state, tx| {
                    find::new_document(state, &on, &tab, reload, tx)
                });
            }
            Heard::DocumentLoaded {
                page: PageId::Tile(page),
                tab,
            } => {
                let on = page.clone();
                changed |= find::in_its_window(state, &page, tx, move |state, _| {
                    find::search_again(state, &on, &tab)
                });
            }
            Heard::FindKey { .. }
            | Heard::Found { .. }
            | Heard::NewDocument { .. }
            | Heard::DocumentLoaded { .. } => {}
            Heard::Pressed { tile, tab } => {
                with_drivers(state, &tile, |drivers| {
                    drivers.drove(&tab, By::Person);
                });
                changed |= unread::seen(state, &tile);
            }
            Heard::Leaves { tile, tab } => with_drivers(state, &tile, |drivers| {
                drivers.leaves(&tab);
            }),
            Heard::Arrived {
                tile,
                tab,
                url,
                title,
                just_loaded,
            } => arrived(state, &tile, &tab, (&url, &title), just_loaded),
            Heard::Focused {
                page: PageId::Tile(page),
            } => {
                changed |= unread::seen(state, &page);
                changed |= page_focused(state, page, tx);
            }
            Heard::Focused { page: PageId::Asks } => {
                if state.browser.asks.is_some() {
                    let ret = crate::focus::FocusReturn::from_tx(tx);
                    state
                        .window
                        .ephemeral
                        .focus
                        .push_asks_panel(crate::focus::FocusScope::WebView(PageId::Asks), ret);
                    changed = true;
                }
            }
            Heard::Answered { request_id, result } => answered(state, request_id, result, tx),
            Heard::Alerted { page, tab } => alerted(state, &page, tab),
            Heard::Abandoned { request_id, reason } => {
                state.shared.browser.lock().waits.remove(&request_id);
                answer(state, request_id, Err(reason));
            }
            Heard::OpenExternal { url }
            | Heard::OpenTab {
                page: PageId::Asks,
                url,
                ..
            } => open_external(state, &url, tx),
            Heard::OpenTab {
                page: PageId::Tile(page),
                url,
                ..
            } if holds_artifact(state, &page) => open_external(state, &url, tx),
            Heard::OpenTab {
                page,
                url,
                opener_url,
            } => host::with_host(|h| h.open_tab_from(&page, Tab::at(&url), opener_url.as_deref())),
            Heard::OpenLink { tile, url } => {
                open_link_here(state, &tile, &url);
                changed = true;
            }
            Heard::FrameWindow {
                tile,
                url,
                opener_url,
            } => host::with_host(|h| {
                let page = PageId::Tile(tile);
                if h.tabs(&page)
                    .is_some_and(|open| open.tabs.len() < FRAME_TAB_LIMIT)
                {
                    h.open_tab_from(&page, Tab::at(&url), opener_url.as_deref());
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
                {
                    let mut shared = state.shared.browser.lock();
                    shared.engine = Some(TileEngine::Failed(why));
                    shared.revision += 1;
                }
                state
                    .shared
                    .wake_peers(state.window.tile.as_ref().map(|t| t.key()));
                changed = true;
            }
            Heard::ExtensionsSettled { profile, result } => {
                adding::settled(state, &profile, result);
                changed = true;
            }
            Heard::Download(download) => {
                downloads::heard(state, download);
                changed = true;
            }
            Heard::Asked(question) => {
                permissions::asked(state, question);
                changed = true;
            }
            Heard::Unasked { id } => {
                permissions::withdrawn(state, id);
                changed = true;
            }
            Heard::Captures(capture) => {
                permissions::captures(state, capture);
                changed = true;
            }
            Heard::MacRefused(refusal) => {
                permissions::mac_refused(state, refusal);
                changed = true;
            }
            Heard::ExtensionAdded { profile, result } => {
                adding::ended(state, &profile, result);
                changed = true;
            }
            Heard::ExtensionPrepared { profile, result } => {
                adding::prepared(state, &profile, result);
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

fn with_drivers(state: &State, page: &TileKey, change: impl FnOnce(&mut visits::Drivers)) {
    if let Some(known) = state.shared.browser.lock().pages.get_mut(page) {
        change(&mut known.drivers);
    }
}

fn arrived(
    state: &State,
    page: &TileKey,
    tab: &str,
    (url, title): (&str, &str),
    just_loaded: bool,
) {
    let (arrival, profile) = {
        let mut shared = state.shared.browser.lock();
        let Some(known) = shared.pages.get_mut(page) else {
            return;
        };
        (
            known.drivers.arrived(tab, url, just_loaded),
            known.profile.clone(),
        )
    };
    match arrival {
        visits::Arrival::New => visits::visited(state, &profile, url, title),
        visits::Arrival::Same => visits::titled(state, &profile, url, title),
        visits::Arrival::NotThePersons => {}
    }
}

fn holds_artifact(state: &State, page: &TileKey) -> bool {
    crate::artifact::with_shown(state, &PageId::Tile(page.clone()), |_| ()).is_some()
}

fn follow_artifact_page(state: &mut State, page: &TileKey) {
    let shown = crate::artifact::with_shown(state, &PageId::Tile(page.clone()), |s| s.url());
    if let Some(url) = shown
        && let Some(known) = state.shared.browser.lock().pages.get_mut(page)
    {
        known.url.clone_from(&url);
        known.stored = url;
    }
}

fn open_external(state: &mut State, url: &str, tx: &mut Tx) {
    if let Err(why) = tx.open_url(url) {
        state
            .window
            .notify(format!("Could not open {url}: {why}"), tx);
    }
}

fn tabs_heard(state: &mut State, page: TileKey, heard: Tabs, agents: usize, tx: &mut Tx) -> bool {
    let (became_empty, empty_changed) = {
        let mut shared = state.shared.browser.lock();
        if let Some(known) = shared.pages.get_mut(&page) {
            known
                .drivers
                .follow(heard.tabs.iter().map(|tab| tab.id.as_str()));
            let shown = heard.tabs.get(heard.shown).filter(|tab| tab.is_empty());
            let empty = shown.map(|tab| tab.id.clone());
            let agents_tab = heard.tabs.get(agents);
            if let Some(tab) = agents_tab.filter(|_| empty.is_some()) {
                known.url.clone_from(&tab.url);
            }
            known.agents_tab = agents_tab.map(|tab| tab.id.clone());
            if known.empty != empty {
                known.empty = empty;
                (known.empty.is_some(), true)
            } else {
                (false, false)
            }
        } else {
            (false, false)
        }
    };
    if became_empty {
        show_address(state, &page, "");
    }
    if empty_changed {
        place_again(state);
    }
    match heard.without_empty(agents) {
        Some(stored) => tell_tabs(state, &page, stored, tx),
        None => {
            if let Some(known) = state.shared.browser.lock().pages.get_mut(&page) {
                known.told = Told::default();
            }
            store_address(state, page.clone(), String::new(), tx);
        }
    }
    let offered = adding::follow(state, &page, &heard);
    let strip = heard.listed().then_some(heard);
    unread::follow(state, &page, strip.as_ref());
    if !set_tabs(state, page, strip) {
        return offered;
    }
    state
        .shared
        .wake_peers(state.window.tile.as_ref().map(|t| t.key()));
    true
}

fn history_heard(state: &mut State, page: &TileKey, history: History) -> bool {
    {
        let mut shared = state.shared.browser.lock();
        let Some(known) = shared.pages.get_mut(page) else {
            return false;
        };
        if known.history == history {
            return false;
        }
        known.history = history;
        shared.revision += 1;
    }
    state
        .shared
        .wake_peers(state.window.tile.as_ref().map(|t| t.key()));
    true
}

fn set_tabs(state: &mut State, page: TileKey, strip: Option<Tabs>) -> bool {
    {
        let mut shared = state.shared.browser.lock();
        if shared.tabs.get(&page) == strip.as_ref() {
            return false;
        }
        match strip {
            Some(strip) => shared.tabs.insert(page, strip),
            None => shared.tabs.remove(&page),
        };
        shared.revision += 1;
    }
    place_again(state);
    true
}

enum TellTabs {
    Skip,
    StoreAddress(String),
    Wake(f64),
    StoreTabs(Tabs),
}

fn tell_tabs(state: &mut State, page: &TileKey, heard: Tabs, tx: &mut Tx) {
    let now = tx.clock();
    let action = {
        let mut shared = state.shared.browser.lock();
        let Some(known) = shared.pages.get_mut(page) else {
            return;
        };
        let told = &mut known.told;
        if told.tabs.as_ref() == Some(&heard) {
            told.due = None;
            TellTabs::Skip
        } else if !heard.listed() && !told.tabs.as_ref().is_some_and(Tabs::listed) {
            told.due = None;
            TellTabs::StoreAddress(heard.shown_url().to_owned())
        } else if !heard.tabs.iter().all(|tab| web_page(&tab.url)) {
            TellTabs::Skip
        } else if !told
            .tabs
            .as_ref()
            .is_some_and(|t| t.same_but_titles(&heard))
        {
            told.settling_until = now + TITLE_SETTLE_SECS;
            told.titled_at = None;
            told.due = None;
            TellTabs::StoreTabs(heard)
        } else {
            let every = if now < told.settling_until {
                TITLE_SETTLING_REPORT_SECS
            } else {
                TITLE_REPORT_SECS
            };
            if let Some(at) = told.titled_at.filter(|at| now < at + every) {
                let due = at + every;
                told.due = Some((heard, due));
                TellTabs::Wake(due)
            } else {
                told.titled_at = Some(now);
                told.due = None;
                TellTabs::StoreTabs(heard)
            }
        }
    };
    match action {
        TellTabs::Skip => {}
        TellTabs::StoreAddress(url) => store_address(state, page.clone(), url, tx),
        TellTabs::Wake(due) => tx.wake_at(due),
        TellTabs::StoreTabs(heard) => store_tabs(state, page.clone(), heard, tx),
    }
}

fn tell_due_tabs(state: &mut State, tx: &mut Tx) {
    let now = tx.clock();
    let mut ready = Vec::new();
    let mut wakes = Vec::new();
    {
        let mut shared = state.shared.browser.lock();
        for (key, page) in &mut shared.pages {
            let Some((_, due)) = &page.told.due else {
                continue;
            };
            if now < *due {
                wakes.push(*due);
                continue;
            }
            if let Some((tabs, _)) = page.told.due.take() {
                page.told.titled_at = Some(now);
                ready.push((key.clone(), tabs));
            }
        }
    }
    for due in wakes {
        tx.wake_at(due);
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
    let (echo, before) = {
        let mut shared = state.shared.browser.lock();
        let Some(known) = shared.pages.get_mut(&page) else {
            return;
        };
        let shown = tabs.shown_url().to_owned();
        let echo = (known.sent.last().or(stored.as_ref()) != Some(&shown)).then_some(shown);
        if let Some(url) = &echo {
            known.sent.push(url.clone());
        }
        let before = known.told.tabs.replace(tabs.clone());
        (echo, before)
    };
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
            let mut shared = state.shared.browser.lock();
            let Some(known) = shared.pages.get_mut(&page) else {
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
            name: (!tab.name.is_empty()).then(|| tab.name.clone()),
            pinned: tab.pinned.then_some(true),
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
    let tabs = Tabs {
        tabs: tabs.into_iter().map(Tab::from).collect(),
        shown: tab_shown,
    };
    tabs.listed().then_some(tabs)
}

/// The web pages a browser tile holds: as its engine has them while they are open, else as stored.
pub(crate) fn pages_in(state: &State, page: &TileKey) -> Vec<Tab> {
    let held = match host::open_tabs(&PageId::Tile(page.clone())) {
        Some(open) => open.tabs,
        None => match leaf_of(state, page).map(|leaf| leaf.kind) {
            Some(LeafKind::Tile { tabs, params, .. }) if tabs.is_empty() => {
                vec![Tab::at(&params.unwrap_or_default())]
            }
            Some(LeafKind::Tile { tabs, .. }) => tabs.into_iter().map(Tab::from).collect(),
            _ => Vec::new(),
        },
    };
    held.into_iter().filter(|tab| !tab.is_empty()).collect()
}

/// Where the tab with this id stands in the tile's open page, or `None` while the page is not open.
fn open_tab_at(state: &State, page: &TileKey, id: &str) -> Option<Option<usize>> {
    let shared = state.shared.browser.lock();
    shared.pages.contains_key(page).then(|| {
        (shared.tabs.get(page)).and_then(|strip| strip.tabs.iter().position(|tab| tab.id == id))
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
    if let Some(live_at) = open_tab_at(state, &page, id) {
        if let Some(at) = live_at {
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
    let agents_stay = {
        let shared = state.shared.browser.lock();
        if shared
            .tabs
            .get(page)
            .is_some_and(|strip| strip.shown == index)
        {
            return;
        }
        let strip = shared.tabs.get(page);
        let to = strip.and_then(|strip| strip.tabs.get(index));
        let agents_id = shared
            .pages
            .get(page)
            .and_then(|known| known.agents_tab.as_ref());
        to.is_some_and(|to| to.is_empty() || Some(&to.id) == agents_id)
    };
    if !agents_stay {
        fail_waits(state, page, TAB_CHANGED);
    }
    host::with_host(|h| h.select_tab(&PageId::Tile(page.clone()), index));
}

/// Shows an empty tab in the browser tile with its address field ready: a new one, or the shown
/// one when it is empty already, as a tile without an address is.
pub(crate) fn new_tab(state: &mut State, page: &TileKey, tx: &mut Tx) {
    focus_address_field(state, page, tx);
    open_empty_tab(state, page);
}

fn open_empty_tab(state: &mut State, page: &TileKey) {
    let can_open = state
        .shared
        .browser
        .lock()
        .pages
        .get(page)
        .is_some_and(|known| known.empty.is_none());
    if !can_open {
        return;
    }
    let id = PageId::Tile(page.clone());
    host::with_host(|h| show_new_tab(h, &id, Tab::empty()));
}

fn show_new_tab(h: &mut dyn BrowserHost, page: &PageId, tab: Tab) {
    h.open_tab(page, tab);
    if let Some(open) = h.tabs(page) {
        h.select_tab(page, open.tabs.len() - 1);
    }
}

/// Whether the tile shows a page without a strip, whose tabs carry the pins.
pub(crate) fn shows_one_page(state: &State, page: &TileKey) -> bool {
    let shared = state.shared.browser.lock();
    shared.pages.contains_key(page) && !shared.tabs.contains_key(page)
}

/// Pins or unpins the tab at `index`, or the shown one. Its name goes with its pin: links load other
/// pages in an unpinned tab, which the name would not fit.
pub(crate) fn toggle_pin(state: &mut State, page: &TileKey, index: Option<usize>, tx: &mut Tx) {
    let id = PageId::Tile(page.clone());
    let open = host::open_tabs(&id);
    let tab = (open.as_ref())
        .and_then(|open| {
            let at = index.unwrap_or(open.shown);
            Some((at, open.tabs.get(at)?))
        })
        .filter(|(_, tab)| web_page(&tab.url));
    let Some((at, tab)) = tab else {
        let notice = "Open a page before you pin its tab.".to_owned();
        return state.window.notify(notice, tx);
    };
    host::with_host(|h| {
        if !tab.name.is_empty() {
            h.name_tab(&id, at, "");
        }
        h.pin_tab(&id, at, !tab.pinned);
    });
}

pub(crate) fn toggle_shown_pin(state: &mut State, tx: &mut Tx) -> bool {
    let Some(page) = tile_in_front(state) else {
        return false;
    };
    toggle_pin(state, &page, None, tx);
    true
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

/// Closes the shown tab, or says why it stays when it is pinned; false when the tile lists no
/// tabs.
pub(crate) fn close_shown_tab(state: &mut State, page: &TileKey, tx: &mut Tx) -> bool {
    let shown = (state.shared.browser.lock().tabs.get(page))
        .map(|strip| strip.tabs[strip.shown].id.clone());
    let Some(id) = shown else {
        return false;
    };
    close_tab(state, page, &id, tx);
    true
}

/// Closes the tab with this id, shown or not, or says why it stays when it is pinned.
pub(crate) fn close_tab(state: &mut State, page: &TileKey, id: &str, tx: &mut Tx) {
    if open_tab_at(state, page, id).is_none() {
        return close_stored_tab(state, page, id, tx);
    }
    let on = PageId::Tile(page.clone());
    let Some(open) = host::open_tabs(&on) else {
        return;
    };
    let Some(index) = open.tabs.iter().position(|tab| tab.id == id) else {
        return;
    };
    if open.tabs[index].pinned {
        return say_pinned(state, tx);
    }
    if open.tabs.len() < 2 {
        return;
    }
    let is_agents = {
        let shared = state.shared.browser.lock();
        shared.pages[page].agents_tab.as_deref() == Some(id)
    };
    if is_agents {
        let mut abandoned = host::forget_agents_tab(&on);
        for wait_id in take_waits(state, page) {
            if !abandoned.contains(&wait_id) {
                abandoned.push(wait_id);
            }
        }
        for request_id in abandoned {
            answer(state, request_id, Err("the browser tab closed".into()));
        }
    }
    let closed = closed::tab(state, page, &open.tabs[index], index);
    closed::remember(state, closed);
    host::with_host(|h| h.close_tab(&on, index));
}

fn say_pinned(state: &mut State, tx: &mut Tx) {
    let notice = "This tab is pinned. Unpin it to close it.".to_owned();
    state.window.notify(notice, tx);
}

/// Closes a tab of a tile whose page is not open, in what the daemon keeps of it.
fn close_stored_tab(state: &mut State, page: &TileKey, id: &str, tx: &mut Tx) {
    let Some(mut stored) = stored_tabs(state, page) else {
        return;
    };
    let Some(index) = stored.tabs.iter().position(|tab| tab.id == id) else {
        return;
    };
    if stored.tabs[index].pinned {
        return say_pinned(state, tx);
    }
    let closed = closed::tab(state, page, &stored.tabs[index], index);
    stored.tabs.remove(index);
    if index < stored.shown {
        stored.shown -= 1;
    }
    stored.shown = stored.shown.min(stored.tabs.len() - 1);
    let (desktop_id, tile_id) = (page.desktop.clone(), page.tile.clone());
    state.act(
        |request_id| DesktopUpdateTileMessage {
            request_id,
            desktop_id,
            tile_id,
            tile_tabs: Some(wire_tabs(&stored)),
            tile_tab_shown: Some(stored.shown as i64),
            ..DesktopUpdateTileMessage::new()
        },
        Refused::Prefixed("Could not close the tab"),
        move |state, _, _| closed::remember(state, closed),
        tx,
    );
}

pub(crate) fn close_shown_tab_out(state: &mut State, tx: &mut Tx) -> bool {
    let Some(page) = state.browser.out.as_ref().map(|out| out.page.clone()) else {
        return false;
    };
    close_shown_tab(state, &page, tx)
}

fn tile_in_front(state: &State) -> Option<TileKey> {
    match &state.browser.out {
        Some(out) => Some(out.page.clone()),
        None if state.window.tile.is_some() || !state.window.tiles_in_front() => None,
        None => docked_browser_tile(state),
    }
}

pub(crate) fn step_tab(state: &mut State, by: isize) -> bool {
    let Some(page) = tile_in_front(state) else {
        return false;
    };
    let Some((shown, count)) = state
        .shared
        .browser
        .lock()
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
    let has_tabs = {
        let mut shared = state.shared.browser.lock();
        let Some(known) = shared.pages.get_mut(&page) else {
            return false;
        };
        known.url = url.clone();
        shared.tabs.contains_key(&page)
    };
    show_address(state, &page, &url);
    if !has_tabs {
        store_address(state, page, url, tx);
    }
    true
}

fn store_address(state: &mut State, page: TileKey, url: String, tx: &mut Tx) {
    let stored = stored_url(state, &page);
    let differs = {
        let shared = state.shared.browser.lock();
        let Some(known) = shared.pages.get(&page) else {
            return;
        };
        known.sent.last().or(stored.as_ref()) != Some(&url)
    };
    if differs {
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
    if let Some(known) = state.shared.browser.lock().pages.get_mut(&page) {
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
            if let Some(known) = state.shared.browser.lock().pages.get_mut(&page) {
                known.sent.retain(|sent| *sent != url);
            }
        },
        tx,
    );
}

fn page_focused(state: &mut State, page: TileKey, tx: &mut Tx) -> bool {
    let in_window = {
        let shared = state.shared.browser.lock();
        let Some(known) = shared.pages.get(&page) else {
            return false;
        };
        let Some(at) = &known.shown else {
            return false;
        };
        at.window.is_some()
    };
    if in_window {
        let to = page.clone();
        state.shared.notify_window(
            &page.desktop,
            &page.tile,
            Box::new(move |state: &mut State, tx: &mut Tx| {
                state
                    .window
                    .ephemeral
                    .focus
                    .push_webview(PageId::Tile(to), crate::focus::FocusReturn::None);
                tx.blur();
                true
            }),
        );
        return false;
    }
    state
        .window
        .ephemeral
        .focus
        .push_webview(PageId::Tile(page.clone()), crate::focus::FocusReturn::None);
    tx.blur();
    crate::desktop::activate(state, &page.desktop, &page.tile, tx);
    true
}

/// The window has the keyboard again, and so does the page in it that had it.
pub(crate) fn window_focused(state: &State) {
    if let Some(PageId::Tile(page)) = state.window.ephemeral.focus.webview() {
        unread::seen(state, page);
    }
}

pub(crate) fn sync_focus(state: &mut State, tx: &Tx) {
    if !hosts_pages() {
        return;
    }
    let wanted = keyboard_page(state, tx).filter(|_| state.window.ephemeral.leader.is_none());
    let current = state.window.ephemeral.focus.webview().cloned();
    if wanted == current {
        return;
    }
    if let Some(was) = current {
        state.window.ephemeral.focus.leave_webview(&was);
        if shows_here(state, &was) {
            host::with_host(|h| h.focus(&was, false));
        }
    }
    if let Some(page) = wanted {
        if page != PageId::Asks {
            state
                .window
                .ephemeral
                .focus
                .push_webview(page.clone(), crate::focus::FocusReturn::None);
        }
        host::with_host(|h| h.focus(&page, true));
        if let PageId::Tile(page) = &page {
            unread::seen(state, page);
        }
    }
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
    let page_keys: Vec<TileKey> = state.shared.browser.lock().pages.keys().cloned().collect();
    let (out, keys): (Vec<TileKey>, Vec<TileKey>) = page_keys
        .into_iter()
        .partition(|key| popped_out(state, key));
    for key in out {
        find::leave(state, &key);
        let id = PageId::Tile(key.clone());
        if state.window.ephemeral.focus.webview() == Some(&id) {
            state.window.ephemeral.focus.leave_webview(&id);
            sync_focus(state, tx);
        } else {
            state.window.ephemeral.focus.leave_webview(&id);
        }
        let at = {
            let shared = state.shared.browser.lock();
            shared
                .pages
                .get(&key)
                .and_then(|known| known.reported.clone().filter(|_| known.empty.is_none()))
        };
        if show(state, &key, at.clone()) {
            let page = key.clone();
            let placed_some = at.is_some();
            state.shared.notify_window(
                &key.desktop,
                &key.tile,
                Box::new(move |state: &mut State, tx: &mut Tx| {
                    if let Some(out) = state.browser.out.as_mut().filter(|out| out.page == page) {
                        out.placed = placed_some;
                    }
                    sync_focus(state, tx);
                    true
                }),
            );
        }
    }
    let brought_home: Vec<TileKey> = {
        let mut shared = state.shared.browser.lock();
        keys.iter()
            .filter(|key| {
                shared.pages.get_mut(*key).is_some_and(|page| {
                    let was = std::mem::take(&mut page.in_tile_window);
                    if was {
                        page.shown = None;
                    }
                    was
                })
            })
            .cloned()
            .collect()
    };
    for key in brought_home {
        let id = PageId::Tile(key);
        find::unmark(&id);
        host::with_host(|h| h.bring_home(&id));
    }
    let asks = state.browser.asks.is_some();
    if !vis.window_visible {
        let mut hid = false;
        for key in keys {
            hid |= show(state, &key, None);
        }
        if asks {
            hid |= show_asks(state, None);
        }
        if hid {
            sync_focus(state, tx);
        }
        return;
    }
    let (keys, away): (Vec<TileKey>, Vec<TileKey>) = keys
        .into_iter()
        .partition(|key| vis.desktop_id.as_ref() == Some(&key.desktop));
    let hid = (away.iter()).fold(false, |hid, key| show(state, key, None) | hid);
    if hid {
        sync_focus(state, tx);
    }
    if (keys.is_empty() && !asks) || in_place(state) {
        return;
    }
    state.browser.placed_at = Some(Placed::now(state));
    for key in keys {
        read_element(tx, view::page_key(&key), move |state, area, over, tx| {
            let covered = crate::visibility::pages_covered(state, tx).tiles;
            let at = placement(state, Some(&key), area, over, covered)
                .filter(|_| !on_empty_tab(state, &key));
            let had = takes_keys_here(state, &key);
            let moved = show(state, &key, at);
            shown(state, moved, had != takes_keys_here(state, &key), tx);
        });
    }
    if asks {
        read_element(
            tx,
            crate::asks::panel::PAGE.to_owned(),
            |state, area, over, tx| {
                let covered = crate::visibility::pages_covered(state, tx).asks;
                let at = placement(state, None, area, over, covered);
                let moved = show_asks(state, at);
                shown(state, moved, moved, tx);
            },
        );
    }
}

/// Reads the element keyed `key` as the next commit lays it out, none when it draws none, and
/// where the notice over it stands.
fn read_element(
    tx: &mut Tx,
    key: String,
    read: impl FnOnce(&mut State, Option<rune::ElementInfo>, Option<[f32; 4]>, &mut Tx) + 'static,
) {
    tx.shown_elements(move |state: &mut State, elements, tx| {
        let drawn =
            |key: &str| (elements.iter()).find(|e| !e.exiting && e.key.as_deref() == Some(key));
        let over = drawn(crate::shell::NOTICE_CARD).map(|card| card.rect);
        read(state, drawn(&key).cloned(), over, tx);
    });
}

fn placement(
    state: &mut State,
    tile: Option<&TileKey>,
    area: Option<rune::ElementInfo>,
    over: Option<[f32; 4]>,
    covered: bool,
) -> Option<Placement> {
    still(state, area.as_ref());
    let dock_left = state.window.width.window - crate::shell::dock_width(state);
    let zoom = crate::settings::text_scale(&state.facts.settings);
    area.filter(|e| !covered && !e.inert && e.opacity > 0.0)
        .map(|mut e| {
            e.visible[2] = e.visible[2].min(dock_left - e.visible[0]);
            if let Some(tile) = tile {
                suggestions::cut(state, tile, &mut e.visible);
            }
            e
        })
        .filter(|e| e.visible[2] >= 1.0 && e.visible[3] >= 1.0)
        .map(|e| {
            let field = tile.and_then(|tile| find::area(state, tile));
            let holes = shows_through(e.visible, [field, over]);
            Placement::on_whole_points(None, &e, holes, zoom)
        })
}

fn shows_through(page: [f32; 4], drawn: [Option<[f32; 4]>; 2]) -> Vec<[f32; 4]> {
    let [left, top, width, height] = page;
    (drawn.into_iter().flatten())
        .filter(|[x, y, w, h]| {
            *x < left + width && left < x + w && *y < top + height && top < y + h
        })
        .collect()
}

/// Follows a page that came, went or moved. `tx` still tells the focus from before the commit that
/// laid the page out, so a page that only moved leaves the keyboard alone.
fn shown(state: &mut State, moved: bool, came_or_went: bool, tx: &mut Tx) {
    if came_or_went {
        sync_focus(state, tx);
    } else if !moved {
        tx.live_only();
    }
}

fn takes_keys_here(state: &State, page: &TileKey) -> bool {
    let shared = state.shared.browser.lock();
    (shared.pages.get(page))
        .and_then(|known| known.shown.as_ref())
        .is_some_and(|at| at.window.is_none())
}

/// What the pages were last placed for. The poll that hears a notice come or go runs before the
/// commit that draws it.
#[derive(PartialEq)]
struct Placed {
    commit: u64,
    notice: Option<String>,
}

impl Placed {
    fn now(state: &State) -> Placed {
        let notice = state.window.ephemeral.notice.as_ref();
        Placed {
            commit: rune::commit_generation(),
            notice: notice.map(|notice| notice.text.clone()),
        }
    }
}

fn in_place(state: &State) -> bool {
    state.browser.placed_at == Some(Placed::now(state))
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
    let same = {
        let shared = state.shared.browser.lock();
        let Some(page) = shared.pages.get(key) else {
            return false;
        };
        page.shown == at
    };
    if same {
        return false;
    }
    let id = PageId::Tile(key.clone());
    if state.window.tile.is_none() && at.as_ref().is_some_and(|at| at.window.is_some()) {
        state.window.ephemeral.focus.leave_webview(&id);
    }
    let ok = host::place(&id, at.clone());
    let mut shared = state.shared.browser.lock();
    let Some(page) = shared.pages.get_mut(key) else {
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

fn apply_out_placement(state: &mut State, page: &TileKey, at: Option<Placement>, tx: &mut Tx) {
    let (exists, empty) = {
        let mut shared = state.shared.browser.lock();
        match shared.pages.get_mut(page) {
            Some(known) => {
                known.reported = at.clone();
                (true, known.empty.is_some())
            }
            None => {
                shared.pending_reported.insert(page.clone(), at.clone());
                (false, false)
            }
        }
    };
    if !exists || !popped_out(state, page) {
        return;
    }
    let shown_at = at.filter(|_| !empty);
    if show(state, page, shown_at.clone()) || empty {
        let placed = shown_at.is_some();
        let had = (state.browser.out.as_mut())
            .filter(|out| out.page == *page)
            .map(|out| std::mem::replace(&mut out.placed, placed));
        if had == Some(placed) && !empty {
            return;
        }
        if state.window.tile.is_some() && shown_at.is_some() {
            let id = PageId::Tile(page.clone());
            state.shared.to_main(Box::new(move |state, tx| {
                state.window.ephemeral.focus.leave_webview(&id);
                sync_focus(state, tx);
            }));
        }
        sync_focus(state, tx);
    }
}

fn follow_out(state: &mut State, vis: &crate::visibility::SurfaceVisibility, tx: &mut Tx) -> bool {
    let page = crate::desktop::tile_window_leaf(state)
        .filter(|(desktop, leaf)| has_page(state, desktop, leaf))
        .map(|(desktop, tile)| TileKey { desktop, tile });
    if state.browser.out.as_ref().map(|out| &out.page) != page.as_ref() {
        if let Some(gone) = state.browser.out.take()
            && gone.at.is_some()
        {
            apply_out_placement(state, &gone.page, None, tx);
        }
        state.window.ephemeral.focus.clear_webview();
        state.browser.addresses.clear();
        place_again(state);
        state.browser.out = page.map(|page| Out {
            page,
            at: None,
            placed: false,
        });
        sync_focus(state, tx);
    }
    let Some(page) = state.browser.out.as_ref().map(|out| out.page.clone()) else {
        return false;
    };
    if !vis.window_visible {
        if let Some(out) = state.browser.out.as_mut()
            && out.at.take().is_some()
        {
            out.placed = false;
            apply_out_placement(state, &page, None, tx);
            sync_focus(state, tx);
        }
        return false;
    }
    if !in_place(state) {
        report_out(state, page, tx);
    }
    false
}

fn report_out(state: &mut State, page: TileKey, tx: &mut Tx) {
    let window = state.window.tile.as_ref().map(|tile| tile.key().to_owned());
    state.browser.placed_at = Some(Placed::now(state));
    read_element(tx, view::page_key(&page), move |state, area, over, tx| {
        still(state, area.as_ref());
        let covered = crate::visibility::pages_covered(state, tx).tiles;
        let zoom = crate::settings::text_scale(&state.facts.settings);
        let at = area
            .filter(|e| !covered && !e.inert && e.opacity > 0.0)
            .map(|mut e| {
                suggestions::cut(state, &page, &mut e.visible);
                e
            })
            .filter(|e| e.visible[2] >= 1.0 && e.visible[3] >= 1.0)
            .map(|e| {
                let holes = shows_through(e.visible, [find::area(state, &page), over]);
                Placement::on_whole_points(window.clone(), &e, holes, zoom)
            });
        let Some(out) = state.browser.out.as_mut().filter(|out| out.page == page) else {
            return;
        };
        if out.at == at {
            tx.live_only();
            return;
        }
        out.at = at.clone();
        apply_out_placement(state, &page, at, tx);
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
    let needs_open = {
        let shared = state.shared.browser.lock();
        shared.engine.is_some() && !shared.pages.contains_key(&page)
    };
    if needs_open {
        keep_pages(state, tx);
        let still_missing = !state.shared.browser.lock().pages.contains_key(&page);
        if still_missing && holds_web_page(state, &page) {
            let url = stored_url(state, &page).unwrap_or_default();
            open_page(state, &page, &url, tx.clock());
            show_address(state, &page, &url);
            place_again(state);
        }
    }
    let now = tx.clock();
    let (unloaded, page_info) = {
        let mut shared = state.shared.browser.lock();
        if !READS.contains(&request.action.as_str()) {
            shared.person_opens.remove(&page);
        }
        let unloaded = shared.unloaded.remove(&page);
        let page_info = shared.pages.get_mut(&page).map(|known| {
            known.agent_used = true;
            known.last_used = now;
        });
        (unloaded, page_info)
    };
    if page_info.is_none() {
        let why = format!(
            "the browser tile on desktop {} is not loaded: {}attn loads a tile only in the profile its window shows. Ask the user to open that desktop once, then retry.",
            request.desktop_id,
            unloaded.map(|why| format!("{why} ")).unwrap_or_default()
        );
        return answer(state, id, Err(why));
    }
    if let Some(why) = unloaded.filter(|_| request.action != "navigate") {
        return answer(state, id, Err(format!("{why} It is loading again.")));
    }
    let open = host::open_tabs(&on);
    let pinned = open.as_ref().is_some_and(|open| open.agents_tab().pinned);
    if pinned && LEAVE_THE_PAGE.contains(&request.action.as_str()) {
        return answer(state, id, Err(PINNED_FROM_AGENTS.into()));
    }
    if request.action != "navigate"
        && !READS.contains(&request.action.as_str())
        && let Some(open) = &open
    {
        let tab = open.agents_tab().id.clone();
        with_drivers(state, &page, |drivers| drivers.drove(&tab, By::Agent));
    }
    match request.action.as_str() {
        "navigate" => {
            let url = match web_url(&params) {
                Ok(url) => url,
                Err(why) => return answer(state, id, Err(why)),
            };
            if open_link(state, &page, &url, By::Agent) {
                show_address(state, &page, &url);
            }
            answer(state, id, Ok(r#"{"success":true}"#.into()));
        }
        "reload" => {
            let behind = open.is_some_and(|open| open.agents != open.shown);
            host::with_host(|h| {
                if behind {
                    h.reload_behind(&on);
                } else {
                    h.reload(&on);
                }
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
            state.shared.browser.lock().waits.insert(id.clone(), wait);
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
    let mut wakes = Vec::new();
    {
        let shared = state.shared.browser.lock();
        for (id, wait) in &shared.waits {
            match wait.next {
                Some(next) if now < next => wakes.push(next),
                Some(_) => due.push(id.clone()),
                None if wait.probe_outlived_its_time(now) => overdue.push(id.clone()),
                None if !wait.asks_once() => wakes.push(wait.next_look(now)),
                None => {}
            }
        }
    }
    for wake in wakes {
        tx.wake_at(wake);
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
    let (page, params) = {
        let mut shared = state.shared.browser.lock();
        let Some(wait) = shared.waits.get_mut(wait_id) else {
            return;
        };
        wait.next = None;
        (wait.page.clone(), wait.params.clone())
    };
    let request = Control {
        request_id: wait_id.to_owned(),
        action: "wait_for".into(),
        params,
    };
    host::run(&PageId::Tile(page), request);
}

fn answered(state: &mut State, request_id: String, result: Result<String, String>, tx: &mut Tx) {
    if !host::settle(&request_id) {
        return;
    }
    if !state.shared.browser.lock().waits.contains_key(&request_id) {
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
    let outcome = {
        let mut shared = state.shared.browser.lock();
        let wait = shared.waits.get_mut(&request_id).expect("a probed wait");
        match ready {
            Ok(None) if now < wait.until => {
                let next = wait.next_look(now);
                wait.next = Some(next);
                Err(Some(next))
            }
            Ok(None) => Err(None),
            done => {
                shared.waits.remove(&request_id);
                Ok(done)
            }
        }
    };
    match outcome {
        Err(Some(next)) => tx.wake_at(next),
        Err(None) => time_out(state, request_id),
        Ok(done) => answer(state, request_id, done.map(Option::unwrap_or_default)),
    }
}

fn time_out(state: &mut State, request_id: String) {
    let Some(wait) = state.shared.browser.lock().waits.remove(&request_id) else {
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
        state.shared.browser.lock().waits.remove(&request_id);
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
    host::claim_keys(host::Claimed {
        by_pages: keymap
            .claimed_from_pages()
            .filter(|chord| Some(*chord) != devtools)
            .collect(),
        devtools,
        commenting: chord_of(&crate::Action::MarkdownSendAnnotations),
        find: chord_of(&crate::Action::BrowserFind),
        find_steps: keymap.scoped_chords(crate::keymap::CommandScope::BrowserFind),
    });
}

pub(crate) fn asks_page_lets_go(state: &mut State, tx: &Tx) {
    if state.window.ephemeral.focus.leave_asks_webview() {
        host::with_host(|h| h.focus(&PageId::Asks, false));
        sync_focus(state, tx);
    }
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
        .ephemeral
        .focus
        .push_asks_panel(crate::focus::FocusScope::WebView(PageId::Asks), ret);
    host::with_host(|h| h.focus(&PageId::Asks, true));
    true
}

pub(crate) fn asks_page_keys_beside(state: &mut State, key: &str) {
    if state.window.ephemeral.focus.asks_webview() {
        state
            .window
            .ephemeral
            .focus
            .set_asks_webview_prior(key.to_owned());
    }
}

fn keyboard_page(state: &State, tx: &Tx) -> Option<PageId> {
    let covered = crate::visibility::pages_covered(state, tx);
    let asks_keeps = !covered.asks
        && state.browser.asks.as_ref().is_some_and(|page| {
            page.shown.is_some()
                && state.window.ephemeral.focus.asks_webview()
                && state.window.ephemeral.focus.asks_webview_prior() == tx.focused()
        });
    if asks_keeps {
        return Some(PageId::Asks);
    }
    if tx.focused().is_some() || !state.window.tiles_in_front() || covered.tiles {
        return None;
    }
    let holder = state.window.keyboard.as_ref()?;
    let page = TileKey {
        desktop: holder.desktop.clone(),
        tile: holder.pane.clone(),
    };
    let shown = match &state.browser.out {
        Some(out) => out.page == page && out.placed,
        None => takes_keys_here(state, &page),
    };
    shown.then_some(PageId::Tile(page))
}

pub(crate) fn page_has_keys(state: &State, tx: &Tx) -> bool {
    keyboard_page(state, tx).is_some()
}

pub(crate) fn holds_keys(state: &State) -> bool {
    state.window.ephemeral.focus.webview().is_some()
}

pub(crate) fn holding_keys(state: &State) -> Option<PageId> {
    state.window.ephemeral.focus.webview().cloned()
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

/// Whether the person can restart the browser of the profile on screen.
pub(crate) fn can_restart(state: &State) -> bool {
    attn_client::setting::on(&state.facts.settings, RESTART) && host::chromium_runs()
}

/// Restarts the browser of the profile on screen; false when it cannot.
pub(crate) fn restart(state: &mut State, tx: &mut Tx) -> bool {
    if !can_restart(state) {
        return false;
    }
    if state.window.tile.is_some() {
        (state.shared).wake_main_for(Box::new(restart));
        return true;
    }
    let profile = state.facts.profiles.selected.clone();
    host::with_host(|h| h.restart(&profile));
    for page in state.shared.browser.lock().pages.values_mut() {
        if page.profile == profile {
            page.shown = None;
            page.wait = None;
        }
    }
    share(state, |_| {});
    place_again(state);
    sync_focus(state, tx);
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

/// Whether the tile's page can open in a window with the buttons of its profile's extensions: one
/// of them runs, and the shown tab is at a web address.
pub(crate) fn offers_window(state: &State, page: &TileKey) -> bool {
    let id = PageId::Tile(page.clone());
    host::on_chromium(&id)
        && adding::any_runs(&state.shared, page)
        && host::open_tabs(&id).is_some_and(|open| web_page(&open.shown_tab().url))
}

/// The browser tile of the desktop on screen, when its page can open in a window.
pub(crate) fn tile_that_offers_window(state: &State) -> Option<TileKey> {
    let page = docked_browser_tile(state).or_else(|| {
        Some(TileKey {
            desktop: state.facts.current_desktop()?.id.clone(),
            tile: TILE_ID.into(),
        })
    });
    page.filter(|page| offers_window(state, page))
}

/// Opens the tile's page in a window of Chromium's own; false when it cannot.
pub(crate) fn open_window(state: &State, page: Option<&TileKey>) -> bool {
    let Some(page) = page.filter(|page| offers_window(state, page)) else {
        return false;
    };
    host::with_host(|h| h.open_window(&PageId::Tile(page.clone())));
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
    if let Some(url) = suggestions::chosen(state, page) {
        return navigate_to(state, page, &url, tx);
    }
    let typed = state.browser.typed_address(&state.shared, page);
    if typed.is_empty() {
        return;
    }
    let url = match entered(&typed) {
        Entered::Open(url) | Entered::Search(url) => url,
        Entered::Refused(why) => {
            let notice = format!("Could not open {typed}: {why}");
            state.window.notify(notice, tx);
            return;
        }
    };
    navigate_to(state, page, &url, tx);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum By {
    Person,
    Agent,
}

/// Opens `url` in the shown tab. While that one is pinned, `url` opens in the unpinned tab that links
/// last had, an empty one or a new one, which then shows. An agent's `url` stays behind an empty tab
/// the person shows. Agents act on the tab at `url` from then on. True when the shown tab is at
/// `url` now and was not before.
fn open_link(state: &mut State, page: &TileKey, url: &str, by: By) -> bool {
    let id = PageId::Tile(page.clone());
    let Some(open) = host::open_tabs(&id) else {
        return false;
    };
    let shown = open.shown_tab();
    let drove = |state: &State, tab: &str| {
        let mut shared = state.shared.browser.lock();
        let by = match shared.person_opens.remove(page) {
            Some(opens) if opens == url => By::Person,
            _ => by,
        };
        if let Some(known) = shared.pages.get_mut(page) {
            known.drivers.drove(tab, by);
        }
    };
    let known_at = {
        let mut shared = state.shared.browser.lock();
        let Some(known) = shared.pages.get_mut(page) else {
            return false;
        };
        std::mem::replace(&mut known.url, url.to_owned()) == url
    };
    if open.links == Some(open.shown) {
        if known_at && by == By::Agent {
            return false;
        }
        drove(state, &shown.id);
        host::with_host(|h| {
            if by == By::Person {
                h.note_person_navigation(&id, url);
            }
            h.navigate(&id, url);
        });
        return true;
    }
    if let Some(at) = open.links {
        let links = &open.tabs[at];
        if shown.is_empty() && by == By::Agent {
            if open.agents != at {
                fail_waits(state, page, TAB_CHANGED);
            } else if known_at {
                return false;
            }
            drove(state, &links.id);
            host::with_host(|h| h.navigate_behind(&id, at, url));
            if let Some(known) = state.shared.browser.lock().pages.get_mut(page) {
                known.agents_tab = Some(links.id.clone());
            }
            return false;
        }
        if shown.pinned {
            fail_waits(state, page, TAB_CHANGED);
            if links.url != url {
                drove(state, &links.id);
            }
            host::with_host(|h| {
                if links.url != url {
                    if by == By::Person {
                        h.note_person_navigation(&id, url);
                    }
                    h.navigate_behind(&id, at, url);
                }
                h.select_tab(&id, at);
            });
            return true;
        }
    }
    fail_waits(state, page, TAB_CHANGED);
    let empty = (shown.is_empty().then_some(open.shown))
        .or_else(|| open.tabs.iter().position(Tab::is_empty));
    let new = Tab::at(url);
    drove(state, empty.map_or(&new.id, |at| &open.tabs[at].id));
    host::with_host(|h| {
        if by == By::Person {
            h.note_person_navigation(&id, url);
        }
        match empty {
            Some(at) => {
                if at != open.shown {
                    h.select_tab(&id, at);
                }
                h.navigate(&id, url);
            }
            None => show_new_tab(h, &id, new),
        }
    });
    true
}

fn navigate_to(state: &mut State, page: &TileKey, url: &str, tx: &mut Tx) {
    if on_empty_tab(state, page) {
        fail_waits(state, page, TAB_CHANGED);
    }
    let existed = {
        let mut shared = state.shared.browser.lock();
        match shared.pages.get_mut(page) {
            Some(known) => {
                known.url = url.to_owned();
                true
            }
            None => false,
        }
    };
    let id = PageId::Tile(page.clone());
    if existed {
        if let Some(open) = host::open_tabs(&id) {
            let tab = &open.shown_tab().id;
            with_drivers(state, page, |drivers| drivers.drove(tab, By::Person));
        }
        host::with_host(|h| h.note_person_navigation(&id, url));
        host::with_host(|h| h.navigate(&id, url));
    } else {
        note_person_opens(state, page, url);
        store_location(state, page.clone(), url.to_owned(), tx);
    }
    show_address(state, page, url);
}

/// The person opens `url` in a tile whose page takes it later, once the daemon has stored it.
fn note_person_opens(state: &State, page: &TileKey, url: &str) {
    host::with_host(|h| h.note_person_navigation(&PageId::Tile(page.clone()), url));
    let mut shared = state.shared.browser.lock();
    shared.person_opens.insert(page.clone(), url.to_owned());
}

fn on_empty_tab(state: &State, page: &TileKey) -> bool {
    state
        .shared
        .browser
        .lock()
        .pages
        .get(page)
        .is_some_and(|known| known.empty.is_some())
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
        note_person_opens(state, &page, &url);
        state.act(
            |request_id| DesktopDockTileMessage {
                request_id,
                desktop_id: desktop,
                tile_id: TILE_ID.into(),
                tile_kind: KIND.into(),
                tile_params: Some(url),
                anchor_id: leaf,
                edge: attn_protocol::LayoutDockEdge::Right,
                ..DesktopDockTileMessage::new()
            },
            refused,
            move |state, _, tx| show_page(state, &page, tx),
            tx,
        );
        return;
    }
    if on_empty_tab(state, &page) {
        open_link_here(state, &page, &url);
        return show_page(state, &page, tx);
    }
    note_person_opens(state, &page, &url);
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
                open_link_here(state, &page, &url);
            }
            show_page(state, &page, tx);
        },
        tx,
    );
}

fn open_link_here(state: &mut State, page: &TileKey, url: &str) {
    if open_link(state, page, url, By::Person) {
        show_address(state, page, url);
    }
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
            edge: attn_protocol::LayoutDockEdge::Right,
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
    let stored = stored_url(state, page).unwrap_or_default();
    let canonical = state.shared.browser.lock().addresses.get(page).cloned();
    let edit = state.browser.edit_address(&state.shared, page);
    if canonical.is_none() && edit.text.is_empty() && !stored.is_empty() {
        *edit = TextEdit::new(&stored);
    }
    edit.set_selection(0, edit.text.len());
    tx.focus_when_shown_and_reveal(view::address_key(page), false);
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
    crate::shell::show_desktop(state, tx);
    crate::desktop::show_leaf(state, &page.desktop, &page.tile, tx);
}

pub(crate) fn history(state: &State, page: &TileKey) -> History {
    let shared = state.shared.browser.lock();
    (shared.pages.get(page)).map_or_else(History::default, |known| known.history)
}

/// Steps the shown tab through its history, or with ⌘ opens the page there in a tab behind it.
pub(crate) fn step(page: &TileKey, step: Step, tx: &mut Tx) {
    if crate::terminal::accelerator(tx.mods()) {
        return open_step_behind(page, step);
    }
    let page = PageId::Tile(page.clone());
    host::with_host(|h| match step {
        Step::Back => h.back(&page),
        Step::Forward => h.forward(&page),
    });
}

pub(crate) fn open_step_behind(page: &TileKey, step: Step) {
    let page = PageId::Tile(page.clone());
    host::with_host(|h| {
        if let Some(url) = h.address_at(&page, step).filter(|url| web_page(url)) {
            h.open_tab(&page, Tab::at(&url));
        }
    });
}

pub(crate) fn reload(page: &TileKey) {
    host::with_host(|h| h.reload(&PageId::Tile(page.clone())));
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
