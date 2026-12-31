use std::collections::HashMap;

use attn_client::TileKey;
use attn_protocol::{DesktopDockTileMessage, DesktopUpdateTileMessage};
use rune::Tx;

use super::{By, KIND, PageId, TAB_CHANGED, TILE_ID, Tab, Tabs, host};
use crate::State;

const KEPT_CLOSES: usize = 10;

/// What the person closed last in each profile, the newest at the end. Only this run of the app
/// knows it: the addresses are not stored or told to anyone.
#[derive(Default)]
pub(super) struct Closes {
    of: HashMap<String, Vec<Closed>>,
    landing: Option<Landing>,
}

/// One close: a tab, or a tile with its tabs.
pub(crate) struct Closed {
    profile: String,
    page: TileKey,
    tabs: Tabs,
    /// Where the tab stood in its tile; `None` for a whole tile.
    at: Option<usize>,
}

/// A tile that takes closed tabs through the daemon, and the presses that came meanwhile, each
/// with the browser tile that had the keyboard.
struct Landing {
    page: TileKey,
    pressed: Vec<Option<TileKey>>,
}

impl Closes {
    pub(super) fn lands_on(&self, page: &TileKey) -> bool {
        (self.landing.as_ref()).is_some_and(|landing| landing.page == *page)
    }
}

impl Closed {
    fn new(state: &State, page: &TileKey, mut tabs: Tabs, at: Option<usize>) -> Closed {
        for tab in &mut tabs.tabs {
            tab.id = uuid::Uuid::new_v4().to_string();
        }
        Closed {
            profile: state.facts.profiles.selected.clone(),
            page: page.clone(),
            tabs,
            at,
        }
    }

    /// Puts the tabs among `held`, and returns the place each took, in order.
    fn put_among(&self, held: &mut Vec<Tab>, in_own_tile: bool) -> Vec<usize> {
        let at = self.at.filter(|_| in_own_tile);
        (self.tabs.tabs.iter())
            .map(|tab| {
                let pinned = held.iter().filter(|held| held.pinned).count();
                let (first, last) = match tab.pinned {
                    true => (0, pinned),
                    false => (pinned, held.len()),
                };
                let to = at.unwrap_or(last).clamp(first, last);
                held.insert(to, tab.clone());
                to
            })
            .collect()
    }

    fn shown_among(&self, held: &[Tab]) -> usize {
        let shown = &self.tabs.tabs[self.tabs.shown].id;
        held.iter().position(|tab| tab.id == *shown).unwrap_or(0)
    }
}

pub(super) fn tab(state: &State, page: &TileKey, tab: &Tab, at: usize) -> Option<Closed> {
    super::web_page(&tab.url).then(|| Closed::new(state, page, Tabs::one(tab.clone()), Some(at)))
}

/// The browser tile's tabs as they are now, for [`remember`] once it closed.
pub(crate) fn tile(state: &State, page: &TileKey) -> Option<Closed> {
    if !super::has_tile(state, page) {
        return None;
    }
    let held = match host::open_tabs(&PageId::Tile(page.clone())) {
        Some(open) => Tabs {
            tabs: open.tabs,
            shown: open.shown,
        },
        None => super::stored_tabs(state, page)
            .or_else(|| Some(Tabs::one(Tab::at(&super::stored_url(state, page)?))))?,
    };
    Some(Closed::new(state, page, web_pages(held)?, None))
}

fn web_pages(mut held: Tabs) -> Option<Tabs> {
    let shown = held.tabs.get(held.shown).map(|tab| tab.id.clone());
    held.tabs.retain(|tab| super::web_page(&tab.url));
    held.shown = (held.tabs.iter())
        .position(|tab| Some(&tab.id) == shown.as_ref())
        .unwrap_or(0);
    (!held.tabs.is_empty()).then_some(held)
}

pub(crate) fn remember(state: &State, closed: Option<Closed>) {
    let Some(closed) = closed else {
        return;
    };
    let mut shared = state.shared.browser.lock().unwrap();
    let closes = shared.closes.of.entry(closed.profile.clone()).or_default();
    closes.push(closed);
    if closes.len() > KEPT_CLOSES {
        closes.remove(0);
    }
}

pub(crate) fn moved(state: &State) {
    let mut shared = state.shared.browser.lock().unwrap();
    for closed in shared.closes.of.values_mut().flatten() {
        let to = (state.facts.moved_tiles.iter()).find(|(from, _)| *from == closed.page);
        if let Some((_, to)) = to {
            closed.page = to.clone();
        }
    }
}

/// Brings back what the person closed last, or says that nothing is left. `keys` is the browser
/// tile that has the keyboard. False where the app shows no pages.
pub(crate) fn reopen_last(state: &mut State, keys: Option<TileKey>, tx: &mut Tx) -> bool {
    if !super::hosts_pages() {
        return false;
    }
    let left = {
        let shared = state.shared.browser.lock().unwrap();
        (shared.closes.of.get(&state.facts.profiles.selected)).is_some_and(|of| !of.is_empty())
    };
    if !left {
        let notice = "No closed browser tab to reopen.".to_owned();
        state.window.notify(notice, tx);
        return true;
    }
    if state.window.tile.is_some() {
        let update = move |state: &mut State, tx: &mut Tx| reopen(state, keys, tx);
        return crate::desktop::to_main(state, Box::new(update));
    }
    reopen(state, keys, tx);
    true
}

fn reopen(state: &mut State, keys: Option<TileKey>, tx: &mut Tx) {
    let Some(current) = state.facts.current_desktop().map(|d| d.id.clone()) else {
        return;
    };
    let closed = {
        let mut shared = state.shared.browser.lock().unwrap();
        if let Some(landing) = &mut shared.closes.landing {
            return landing.pressed.push(keys);
        }
        (shared.closes.of.get_mut(&state.facts.profiles.selected)).and_then(Vec::pop)
    };
    let Some(closed) = closed else {
        return;
    };
    let new = TileKey {
        desktop: current,
        tile: TILE_ID.into(),
    };
    let to = [
        Some(closed.page.clone()),
        keys,
        super::docked_browser_tile(state),
        Some(new.clone()),
    ];
    let to = (to.into_iter().flatten()).find(|page| super::has_tile(state, page));
    match to {
        Some(page) if is_loaded(state, &page) => {
            open_in(state, &page, &closed);
            show(state, &page, tx);
        }
        Some(page) => {
            land(state, &page);
            store_in(state, page, closed, tx);
        }
        None => {
            land(state, &new);
            dock(state, new, closed, tx);
        }
    }
}

fn is_loaded(state: &State, page: &TileKey) -> bool {
    state
        .shared
        .browser
        .lock()
        .unwrap()
        .pages
        .contains_key(page)
}

fn open_in(state: &mut State, page: &TileKey, closed: &Closed) {
    let id = PageId::Tile(page.clone());
    let Some(open) = host::open_tabs(&id) else {
        return;
    };
    let agents = open.agents_tab().id.clone();
    let mut held = open.tabs;
    let places = closed.put_among(&mut held, *page == closed.page);
    let shown = closed.shown_among(&held);
    let tab = held[shown].clone();
    super::with_drivers(state, page, |drivers| drivers.drove(&tab.id, By::Person));
    host::with_host(|h| {
        for (tab, at) in closed.tabs.tabs.iter().zip(places) {
            h.insert_tab(&id, at, tab.clone());
        }
        h.note_person_navigation(&id, &tab.url);
        h.select_tab(&id, shown);
    });
    if host::open_tabs(&id).is_some_and(|open| open.agents_tab().id != agents) {
        super::fail_waits(state, page, TAB_CHANGED);
    }
}

fn show(state: &mut State, page: &TileKey, tx: &mut Tx) {
    if !super::popped_out(state, page) {
        crate::frame::raise_main();
    }
    super::show_page(state, page, tx);
}

fn land(state: &State, page: &TileKey) {
    state.shared.browser.lock().unwrap().closes.landing = Some(Landing {
        page: page.clone(),
        pressed: Vec::new(),
    });
}

/// Puts the tabs in what the daemon keeps of a tile whose page is not open, which opens with them.
fn store_in(state: &mut State, page: TileKey, closed: Closed, tx: &mut Tx) {
    let mut held = super::pages_in(state, &page);
    closed.put_among(&mut held, page == closed.page);
    let tabs = Tabs {
        shown: closed.shown_among(&held),
        tabs: held,
    };
    super::note_person_opens(state, &page, tabs.shown_url());
    let (desktop_id, tile_id) = (page.desktop.clone(), page.tile.clone());
    state.ask(
        |request_id| DesktopUpdateTileMessage {
            request_id,
            desktop_id,
            tile_id,
            tile_tabs: Some(super::wire_tabs(&tabs)),
            tile_tab_shown: Some(tabs.shown as i64),
            ..DesktopUpdateTileMessage::new()
        },
        move |state, answer, tx| match answer.outcome() {
            Ok(_) => landed(state, &page, tx),
            Err(why) => refused(state, closed, why, tx),
        },
        tx,
    );
}

fn dock(state: &mut State, page: TileKey, closed: Closed, tx: &mut Tx) {
    let desktop_id = page.desktop.clone();
    state.ask(
        |request_id| DesktopDockTileMessage {
            request_id,
            desktop_id,
            tile_id: TILE_ID.into(),
            tile_kind: KIND.into(),
            edge: attn_protocol::LayoutDockEdge::Right,
            ..DesktopDockTileMessage::new()
        },
        move |state, answer, tx| match answer.outcome() {
            Ok(_) => store_in(state, page, closed, tx),
            Err(why) => refused(state, closed, why, tx),
        },
        tx,
    );
}

fn end_landing(state: &State) -> Vec<Option<TileKey>> {
    let landing = state.shared.browser.lock().unwrap().closes.landing.take();
    landing.map(|landing| landing.pressed).unwrap_or_default()
}

fn landed(state: &mut State, page: &TileKey, tx: &mut Tx) {
    let pressed = end_landing(state);
    show(state, page, tx);
    for keys in pressed {
        reopen(state, keys, tx);
    }
}

fn refused(state: &mut State, closed: Closed, why: String, tx: &mut Tx) {
    end_landing(state);
    remember(state, Some(closed));
    let notice = format!("Could not reopen the browser tab: {why}");
    state.window.notify(notice, tx);
}
