//! The chat tile: the rows of a chat as the app holds them, read by keyboard. A chat pane on a
//! shown desktop keeps its chat's courier open; the tile lists the chat's rows, and the rows a
//! work row stands for while it is open, in one list it reads by index. Its background jobs stand
//! over its composer, and the keyboard walks on from the newest row into them.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use attn_client::{Chat, Live, Row, RowKind};
use attn_ui::Tokens;
use rune::{El, GrowthSpec, Key, KeyEvent, ScrollSpec, Tx, col};
use rune_kit::ScrollBar;

use crate::State;
use crate::settings::route::{ChipSaid, ChipWords};

mod jobs;
mod rows;
mod state_line;
mod talk;

pub(crate) use state_line::next_change;
pub(crate) use talk::session_of_target;

/// What the window keeps of each chat its tiles show, by session.
#[derive(Default)]
pub(crate) struct Tiles {
    tiles: HashMap<String, Tile>,
    /// What the user writes to each chat and what left for it unanswered, by session, kept
    /// while the session lasts so leaving its desktop loses none of it.
    talks: HashMap<String, talk::Talk>,
    /// Counts each change to what the tiles show.
    revision: u64,
}

/// What a desktop's tiles read of its chats, for the memo that holds them.
pub(crate) type Reads<'a> = (
    u64,
    Option<i64>,
    bool,
    (u64, u64, Vec<ChipSaid>),
    Option<&'a str>,
);

pub(crate) fn reads(state: &State) -> Reads<'_> {
    let chats = &state.window.desk.chats;
    let ticking =
        state_line::next_change(state, state.window.now_ms).map(|_| state.window.now_ms / 1000);
    let connected = state.facts.connection == attn_client::Connection::Connected;
    (
        chats.revision,
        ticking,
        connected,
        (
            state.window.accounts.revision,
            state.logos.revision(),
            chips(state)
                .iter()
                .map(|(_, chip)| chip.said().clone())
                .collect(),
        ),
        chats
            .talks
            .iter()
            .find(|(_, talk)| talk.draft.focused)
            .map(|(session, _)| session.as_str()),
    )
}

#[derive(Default)]
struct Tile {
    /// The chat the list was read from; a new one is read again.
    chat: Option<Arc<Chat>>,
    items: Vec<Item>,
    /// Counts each change to the keys of `items`, so the list knows its keys without reading
    /// each again while a row only changes in place, as an answer does while it streams.
    generation: u64,
    /// The work rows and calls open, by their item's key.
    open: HashSet<String>,
    on: Option<On>,
    /// The chat's background jobs as last read, by id.
    jobs: Vec<String>,
    estimate: f32,
    /// The last revision an item took.
    revisions: u64,
}

/// What the keyboard is on: one of the tile's items, by its key, or one of the chat's background
/// jobs, by its id.
enum On {
    Row(String),
    Job(String),
}

/// A row as the tile lists it: one of the chat's, or one an open work row stands for, keyed
/// `chat.<session>.<row>`, or `chat.<session>.<work row>/<row>` for one a work row stands for.
#[derive(Clone)]
struct Item {
    key: String,
    row: Arc<Row>,
    /// Changes whenever the row does, for the memo that draws it.
    revision: u64,
    within: Option<String>,
}

impl Tile {
    fn follow(&mut self, session: &str, chat: Option<&Arc<Chat>>) -> bool {
        let same = match (&self.chat, chat) {
            (Some(held), Some(chat)) => Arc::ptr_eq(held, chat),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.chat = chat.cloned();
            self.read(session);
        }
        !same
    }

    fn row(&self) -> Option<&str> {
        match &self.on {
            Some(On::Row(key)) => Some(key),
            _ => None,
        }
    }

    fn job(&self) -> Option<&str> {
        match &self.on {
            Some(On::Job(id)) => Some(id),
            _ => None,
        }
    }

    fn read(&mut self, session: &str) {
        let jobs: Vec<String> = (self.chat.iter())
            .flat_map(|chat| jobs::of(chat))
            .map(|job| job.id)
            .collect();
        let ended = (self.job())
            .filter(|on| !jobs.iter().any(|id| id == on))
            .and_then(|on| self.jobs.iter().position(|id| id == on));
        if let Some(was) = ended {
            let takes_its_place = jobs.get(was.min(jobs.len().saturating_sub(1)));
            self.on = takes_its_place.cloned().map(On::Job);
        }
        self.jobs = jobs;
        let Some(chat) = &self.chat else {
            self.generation += 1;
            self.items.clear();
            return;
        };
        let held: HashMap<&str, &Item> = self
            .items
            .iter()
            .map(|item| (item.key.as_str(), item))
            .collect();
        let mut revisions = self.revisions;
        let mut item = |key: String, row: &Arc<Row>, within: Option<String>| {
            let revision = match held.get(key.as_str()) {
                Some(old) if Arc::ptr_eq(&old.row, row) => old.revision,
                _ => {
                    revisions += 1;
                    revisions
                }
            };
            Item {
                key,
                row: row.clone(),
                revision,
                within,
            }
        };
        let mut items = Vec::with_capacity(self.items.len().max(64));
        for row in chat.rows() {
            let id = row.id();
            let key = format!("chat.{session}.{id}");
            items.push(item(key.clone(), row, None));
            let unfolded = (row.kind() == Some(RowKind::Work) && self.open.contains(&key))
                .then(|| chat.unfolded(id))
                .flatten();
            for inner in unfolded.into_iter().flat_map(|unfolded| unfolded.rows()) {
                items.push(item(
                    format!("{key}/{}", inner.id()),
                    inner,
                    Some(key.clone()),
                ));
            }
        }
        drop(held);
        self.revisions = revisions;
        let same_keys = items.len() == self.items.len()
            && items
                .iter()
                .zip(&self.items)
                .all(|(new, old)| new.key == old.key);
        if !same_keys {
            self.generation += 1;
        }
        self.estimate = estimate(&items);
        self.items = items;
    }

    fn at(&self, key: &str) -> Option<usize> {
        self.items.iter().position(|item| item.key == key)
    }
}

/// How tall a row stands before it is measured: the mean of each row's kind's typical height,
/// so the list's height is right from the start (scroll spike, seed s-84dp0k: 0.2% off at
/// most, where one fixed height was 75% off).
fn estimate(items: &[Item]) -> f32 {
    if items.is_empty() {
        return TYPICAL_LINE;
    }
    let total: f32 = items.iter().map(|item| typical(&item.row)).sum();
    total / items.len() as f32
}

/// Each kind's mean height on the scroll spike's 2,409-row history (`scroll-spike-heights.json`
/// on seed s-84dp0k): a person's bubble 36, an answer 45, a notice 15; a call or a work row
/// stands on its 24 point line.
fn typical(row: &Row) -> f32 {
    match row.kind() {
        Some(RowKind::User) => 36.0,
        Some(RowKind::Assistant) => 45.0,
        Some(RowKind::Call | RowKind::Work) => 24.0,
        _ => TYPICAL_LINE,
    }
}

const TYPICAL_LINE: f32 = 15.0;

/// Opens the courier of each chat a pane on a shown desktop holds, closes those no pane shows
/// any more, and reads each shown chat's rows again when the chat changed.
pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let shown: HashSet<String> = crate::desktop::terminal_panes(&state.facts, &state.window)
        .into_iter()
        .filter(|pane| {
            pane.is_chat()
                && crate::launch_tile::launch_of(&state.facts, &pane.session_id).is_none()
        })
        .map(|pane| pane.session_id.clone())
        .collect();
    let chats = &mut state.window.desk.chats;
    let gone: Vec<String> = chats
        .tiles
        .keys()
        .filter(|s| !shown.contains(*s))
        .cloned()
        .collect();
    for session in gone {
        chats.tiles.remove(&session);
        chats.revision += 1;
        state.daemon.close_chat(&session);
    }
    if state.facts.connection == attn_client::Connection::Connected {
        let sessions = &state.facts.sessions;
        chats
            .talks
            .retain(|talking, _| sessions.iter().any(|s| s.id == *talking));
    }
    for session in shown {
        let closed = state
            .facts
            .chats
            .get(&session)
            .is_some_and(|chat| *chat.live() == Live::Closed);
        if !chats.tiles.contains_key(&session) || closed {
            state.daemon.open_chat(&session);
            chats.revision += 1;
        }
        chats.talks.entry(session.clone()).or_default();
        let tile = chats.tiles.entry(session.clone()).or_default();
        if tile.follow(&session, state.facts.chats.get(&session)) {
            chats.revision += 1;
        }
    }
    let held = held(state);
    talk::follow(
        state,
        held.as_ref().map(|(s, p)| (s.as_str(), p.as_str())),
        tx,
    );
    let shown: Vec<String> = state.window.desk.chats.tiles.keys().cloned().collect();
    talk::discover(state, &shown, tx);
    crate::accounts::follow(state, &shown, tx);
    set_up_new(state, tx);
}

/// Opens the model picker on the provider's setup when the chat that holds the keyboard is new
/// and its provider is not ready, as its rows or its provider's listing arrive.
pub(crate) fn set_up_new(state: &mut State, tx: &mut Tx) {
    if let Some((session, _)) = held(state) {
        talk::set_up_new_chat(state, &session, tx);
    }
}

/// The scroll view tile `pane`'s chat reads in.
fn view_key(pane: &str) -> String {
    format!("tile.{pane}.chat")
}

fn list_key(pane: &str) -> String {
    format!("tile.{pane}.chat.rows")
}

/// The chat `pane` shows: its rows, and the strip that says how it stands.
pub(crate) fn body(
    tiles: &Tiles,
    (pane, session, held): (&str, &str, bool),
    (facts, chip): (&attn_client::Facts, Option<&ChipWords>),
    now_ms: i64,
    t: &Tokens,
) -> El {
    let chat = facts.chats.get(session);
    let (Some(chat), Some(tile), Some(talk)) = (
        chat.filter(|chat| chat.held()),
        tiles.tiles.get(session),
        tiles.talks.get(session),
    ) else {
        let said = match chat.map(|chat| chat.live()) {
            Some(Live::Ended(why)) => format!("This chat can't be shown: {why}"),
            _ => "Opening the chat…".to_owned(),
        };
        return col()
            .w_full()
            .h_full()
            .center()
            .child(attn_ui::system::words(
                said,
                attn_ui::system::Type::Body,
                t.text_tertiary,
            ));
    };
    let owned = session.to_owned();
    let keyed = owned.clone();
    let list = attn_ui::blocks::chat_rows(list_key(pane))
        .growth(GrowthSpec::default())
        .virtual_rows(
            tile.items.len(),
            tile.estimate,
            move |s: &State, i| {
                let item = s
                    .window
                    .desk
                    .chats
                    .tiles
                    .get(&keyed)
                    .and_then(|tile| tile.items.get(i));
                Cow::Borrowed(item.map_or("", |item| item.key.as_str()))
            },
            {
                let t = *t;
                move |s: &State, i| rows::build(s, &owned, i, &t)
            },
        )
        .virtual_rows_version(tile.generation);
    let rows = col()
        .key(view_key(pane))
        .role("log")
        .label("Chat")
        .holds_keys(held)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .scroll(ScrollSpec { stick_bottom: true })
        .child(list);
    let on_job = tile.job().map(|job| jobs::line_key(pane, job));
    let harness = (facts.sessions.iter())
        .find(|held| held.id == session)
        .map(|held| held.agent.as_str());
    let rows = match on_job.as_deref().or(tile.row()) {
        Some(item) => rows.active_descendant(item.to_owned()),
        None => rows,
    }
    .scroll_bar_styled(attn_ui::document_scroll_bar(t));
    col()
        .key(format!("tile.{pane}.chat.body"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(t.bg_tile)
        .child(rows)
        .child(state_line::build(pane, chat, (facts, chip), now_ms, t))
        .child(talk::dock(
            (pane, session),
            chat,
            talk,
            chip,
            jobs::card((pane, session), (chat, harness), tile.job(), t),
            t,
        ))
}

/// A chat's model chip and the session it belongs to.
pub(crate) type Chip = (String, ChipWords);

/// The words of the model chip of each chat a tile shows, read with the whole state for the
/// tiles that draw without it.
pub(crate) fn chips(state: &State) -> Vec<Chip> {
    (state.window.desk.chats.tiles.keys())
        .filter_map(|session| {
            let said = crate::settings::route::chip_words_of(state, &talk::model_target(session))?;
            Some((session.clone(), said))
        })
        .collect()
}

/// The chat whose tile holds the keyboard, on screen with nothing over it: its session and
/// pane.
fn held(state: &State) -> Option<(String, String)> {
    if !state.window.tiles_in_front() {
        return None;
    }
    let holder = state.window.keyboard.as_ref()?;
    let desktop = state
        .facts
        .desktops
        .iter()
        .find(|d| d.id == holder.desktop)?;
    let pane = desktop.panes.iter().find(|p| p.pane_id == holder.pane)?;
    pane.is_chat()
        .then(|| (pane.session_id.clone(), pane.pane_id.clone()))
}

/// What a key does to the chat that holds the keyboard.
enum Read {
    Step(isize),
    First,
    Last,
    Page(i32),
    Open,
    Leave,
    /// Words typed while no row field has the keyboard, which start a message.
    Write(String),
    /// The first key of a vim sequence, waiting for its second.
    Pending,
}

fn read_of(
    state: &mut State,
    view: &str,
    writing: bool,
    ev: &KeyEvent,
    tx: &mut Tx,
) -> Option<Read> {
    if ev.mods.cmd || ev.mods.alt {
        return None;
    }
    if let Key::Text(typed) = &ev.key
        && writing
        && !ev.mods.ctrl
    {
        return Some(Read::Write(typed.clone()));
    }
    if !ev.mods.ctrl {
        let plain = match &ev.key {
            Key::Up => Some(Read::Step(-1)),
            Key::Down => Some(Read::Step(1)),
            Key::Home => Some(Read::First),
            Key::End => Some(Read::Last),
            Key::PageUp => Some(Read::Page(-1)),
            Key::PageDown => Some(Read::Page(1)),
            Key::Enter => Some(Read::Open),
            Key::Text(typed) if typed == " " => Some(Read::Open),
            Key::Escape => Some(Read::Leave),
            _ => None,
        };
        if plain.is_some() {
            return plain;
        }
    }
    let vim = crate::vim::enabled(&state.facts.settings);
    if let Key::Text(typed) = &ev.key
        && !ev.mods.ctrl
        && (!vim || typed == "i")
    {
        return Some(Read::Write(if vim { String::new() } else { typed.clone() }));
    }
    if !vim {
        return None;
    }
    match crate::vim::step(&mut state.window.vim_prefix, view, ev, tx) {
        crate::vim::Step::Command(command) => match command {
            crate::vim::Command::LineDown => Some(Read::Step(1)),
            crate::vim::Command::LineUp => Some(Read::Step(-1)),
            crate::vim::Command::Top => Some(Read::First),
            crate::vim::Command::Bottom => Some(Read::Last),
            crate::vim::Command::HalfPageDown => Some(Read::Page(1)),
            crate::vim::Command::HalfPageUp => Some(Read::Page(-1)),
            _ => None,
        },
        crate::vim::Step::Pending => Some(Read::Pending),
        crate::vim::Step::None => None,
    }
}

/// A key the window heard while nothing has focus, which the chat holding the keyboard reads
/// by: Up and Down move along its rows and on into its background jobs, Enter or Space opens the
/// row, Home and End go to the first row and the newest, Page Up and Page Down page, Escape lets
/// go of the row or the job, the stop chord stops the job the keyboard is on, and the chat's
/// chords act as from its composer.
pub(crate) fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused().is_some() {
        return false;
    }
    let Some((session, pane)) = held(state) else {
        return false;
    };
    if talk::chords(state, &session, ev, tx) {
        return true;
    }
    let on_job = (state.window.desk.chats.tiles.get(&session))
        .and_then(|tile| tile.job().map(str::to_owned));
    if let Some(job) = on_job
        && talk::chord(jobs::STOP_CHORD).matches(ev)
    {
        jobs::stop(state, &session, Some(&job), tx);
        return true;
    }
    let view = view_key(&pane);
    let writing = state
        .window
        .desk
        .chats
        .talks
        .get(&session)
        .is_some_and(|talk| talk.writing);
    let Some(read) = read_of(state, &view, writing, ev, tx) else {
        return false;
    };
    let chats = &mut state.window.desk.chats;
    chats.revision += 1;
    let Some(tile) = chats.tiles.get_mut(&session) else {
        return false;
    };
    let last = tile.items.len().checked_sub(1);
    let at = tile.row().and_then(|key| tile.at(key));
    let to = match read {
        Read::Pending => return true,
        Read::Leave => {
            if tile.on.take().is_some() {
                return true;
            }
            let working = state
                .facts
                .chats
                .get(&session)
                .is_some_and(|c| talk::working(c));
            if working {
                talk::stop(state, &session, tx);
            }
            return working;
        }
        Read::Write(typed) => {
            let talk = chats.talks.entry(session.clone()).or_default();
            talk.writing = true;
            talk.draft.insert(&typed);
            tx.focus(talk::composer_key(&pane), false);
            return true;
        }
        Read::Page(pages) => {
            tx.scroll_page(view, pages);
            return true;
        }
        Read::Open => {
            let Some(key) = tile.row().map(str::to_owned) else {
                return false;
            };
            toggle(state, &session, &key);
            return true;
        }
        Read::First => (last.is_some()).then_some(0),
        Read::Last => {
            tile.on = last
                .and_then(|i| tile.items.get(i))
                .map(|item| On::Row(item.key.clone()));
            tx.scroll_to_bottom_instant(view);
            return true;
        }
        Read::Step(by) => {
            let rows = tile.items.len();
            let at = (tile.job())
                .and_then(|on| tile.jobs.iter().position(|id| id == on))
                .map(|job| rows + job)
                .or(at);
            let to = match (at, (rows + tile.jobs.len()).checked_sub(1)) {
                (_, None) => None,
                (None, Some(last)) => Some(last),
                (Some(at), Some(last)) => Some(at.saturating_add_signed(by).min(last)),
            };
            if let Some(job) = to.and_then(|to| tile.jobs.get(to.checked_sub(rows)?)) {
                tx.scroll_into_view_in(jobs::list_key(&pane), jobs::line_key(&pane, job));
                tile.on = Some(On::Job(job.clone()));
                return true;
            }
            to
        }
    };
    if let Some(item) = to.and_then(|i| tile.items.get(i)) {
        tile.on = Some(On::Row(item.key.clone()));
        tx.scroll_row_into_view_in(view_key(&pane), item.key.clone());
    }
    true
}

/// Opens or closes the row `key` of the chat of `session`: a work row unfolds its calls, a call
/// shows its change and output.
pub(crate) fn toggle(state: &mut State, session: &str, key: &str) {
    let chats = &mut state.window.desk.chats;
    chats.revision += 1;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    let Some(item) = tile.at(key).and_then(|i| tile.items.get(i)).cloned() else {
        return;
    };
    tile.on = Some(On::Row(key.to_owned()));
    if !rows::opens(&item.row) {
        return;
    }
    if !tile.open.remove(key) {
        tile.open.insert(key.to_owned());
        if item.row.kind() == Some(RowKind::Work) {
            state.daemon.unfold_work(session, item.row.id());
        }
    }
    tile.read(session);
}
