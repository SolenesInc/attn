//! The chat tile: the rows of a chat as the app holds them, read by keyboard. A chat pane on a
//! shown desktop keeps its chat's courier open; the tile lists the chat's rows, and the rows a
//! work row stands for while it is open, in one list it reads by index. Its background jobs stand
//! over its composer, and the keyboard walks on from the newest row into them.
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_client::{Chat, Live, Row, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Popover, RowGap, UserRun};
use attn_ui::system::{ListRow, Type, words};
use rune::{El, GrowthSpec, Key, KeyEvent, ScrollPos, ScrollSource, ScrollSpec, Tx, col};
use rune_kit::{Placement, ScrollBar};
use serde_json::Value;

use crate::State;
use crate::settings::route::{ChipSaid, ChipWords};

mod jobs;
mod minimap;
mod rows;
mod state_line;
mod talk;

pub(crate) use state_line::next_change;
pub(crate) use talk::session_of_target;

const REMEMBERED_CAP: usize = 64;
const TYPICAL_LINE: f32 = 15.0;
const ANCHOR_TOP_INSET: f32 = 24.0;
const ANCHOR_MIN_VIEWPORT_H: f32 = 240.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DetailPreset {
    #[default]
    Compact,
    Detailed,
    Quiet,
    TextOnly,
}

impl DetailPreset {
    pub(crate) const ALL: [DetailPreset; 4] = [
        DetailPreset::Compact,
        DetailPreset::Detailed,
        DetailPreset::Quiet,
        DetailPreset::TextOnly,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            DetailPreset::Compact => "Compact",
            DetailPreset::Detailed => "Detailed",
            DetailPreset::Quiet => "Quiet",
            DetailPreset::TextOnly => "Text only",
        }
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            DetailPreset::Compact => "compact",
            DetailPreset::Detailed => "detailed",
            DetailPreset::Quiet => "quiet",
            DetailPreset::TextOnly => "text_only",
        }
    }

    pub(crate) fn next(self) -> DetailPreset {
        match self {
            DetailPreset::Compact => DetailPreset::Detailed,
            DetailPreset::Detailed => DetailPreset::Quiet,
            DetailPreset::Quiet => DetailPreset::TextOnly,
            DetailPreset::TextOnly => DetailPreset::Compact,
        }
    }
}

#[derive(Clone, Default)]
struct Remembered {
    open: HashSet<String>,
    closed: HashSet<String>,
    selected: Option<String>,
    detail: DetailPreset,
    user_expanded: HashSet<String>,
}

#[derive(Default)]
pub(crate) struct Tiles {
    tiles: HashMap<String, Tile>,
    remembered: VecDeque<(String, Remembered)>,
    talks: HashMap<String, talk::Talk>,
    stash: Vec<talk::StashEntry>,
    next_stash_id: u64,
    stash_menu: Option<talk::StashMenu>,
    detail_menu: Option<(String, String)>,
    history_popover: Option<talk::HistoryPopover>,
    revision: u64,
}

impl Tiles {
    pub(crate) fn has_overlay(&self) -> bool {
        self.detail_menu.is_some() || self.history_popover.is_some()
    }

    fn remember(&mut self, session: &str, kept: Remembered) {
        if let Some(pos) = self.remembered.iter().position(|(id, _)| id == session) {
            self.remembered.remove(pos);
        }
        self.remembered.push_back((session.to_owned(), kept));
        while self.remembered.len() > REMEMBERED_CAP {
            self.remembered.pop_front();
        }
    }

    fn take_remembered(&mut self, session: &str) -> Option<Remembered> {
        let pos = self.remembered.iter().position(|(id, _)| id == session)?;
        self.remembered.remove(pos).map(|(_, kept)| kept)
    }
}

pub(crate) type Reads<'a> = (
    u64,
    Option<i64>,
    bool,
    (u64, u64, Vec<ChipSaid>),
    Option<&'a str>,
);

pub(crate) fn reads(state: &State) -> Reads<'_> {
    let chats = &state.window.desk.chats;
    let ticking = state_line::working_tick(state, state.window.now_ms);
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
struct ScrollWatch {
    anchor_active: AtomicBool,
    manual_scrolled: AtomicBool,
}

impl ScrollWatch {
    fn record(&self, at: ScrollPos) {
        if self.anchor_active.load(Ordering::Relaxed)
            && matches!(at.source, ScrollSource::Direct | ScrollSource::Momentum)
        {
            self.manual_scrolled.store(true, Ordering::Relaxed);
        }
    }

    fn set_anchor_active(&self, active: bool) {
        self.anchor_active.store(active, Ordering::Relaxed);
        if !active {
            self.manual_scrolled.store(false, Ordering::Relaxed);
        }
    }

    fn take_manual_scroll(&self) -> bool {
        self.manual_scrolled.swap(false, Ordering::Relaxed)
    }
}

struct TurnAnchor {
    row_key: String,
    top_y: Option<f32>,
    tail_y: Option<f32>,
    row_h: f32,
    turn_h: f32,
}

#[derive(Default)]
struct Tile {
    chat: Option<Arc<Chat>>,
    items: Vec<Item>,
    generation: u64,
    open: HashSet<String>,
    closed: HashSet<String>,
    on: Option<On>,
    /// The chat's background jobs as last read, by id.
    jobs: Vec<String>,
    detail: DetailPreset,
    user_tall: HashSet<String>,
    user_expanded: HashSet<String>,
    viewport: Option<(u32, u32)>,
    viewport_h: f32,
    viewport_top_y: f32,
    scroll_watch: Arc<ScrollWatch>,
    pending_anchor: Option<Option<String>>,
    anchor: Option<TurnAnchor>,
    minimap_hover: Option<usize>,
    estimate: f32,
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
    revision: u64,
    within: Option<String>,
    repeat: usize,
    combined_ms: Option<f64>,
    gap: RowGap,
    user_run: UserRun,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GapBlock {
    User,
    Agent,
    Event,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GapKind {
    Prose,
    Line,
}

fn gap_block(kind: Option<RowKind>) -> GapBlock {
    match kind {
        Some(RowKind::User) => GapBlock::User,
        Some(RowKind::Assistant | RowKind::Call | RowKind::Work | RowKind::Reasoning) => {
            GapBlock::Agent
        }
        _ => GapBlock::Event,
    }
}

fn gap_kind(kind: Option<RowKind>) -> GapKind {
    match kind {
        Some(RowKind::User | RowKind::Assistant) => GapKind::Prose,
        _ => GapKind::Line,
    }
}

fn gap_between(prev: Option<RowKind>, next: Option<RowKind>) -> RowGap {
    if prev == Some(RowKind::User) && next == Some(RowKind::User) {
        return RowGap::Joined;
    }
    let pb = gap_block(prev);
    let nb = gap_block(next);
    if pb != nb || nb == GapBlock::User {
        return RowGap::Large;
    }
    if gap_kind(prev) == gap_kind(next) {
        RowGap::Small
    } else {
        RowGap::Medium
    }
}

fn is_error_call(row: &Row) -> bool {
    row.kind() == Some(RowKind::Call)
        && matches!(
            row.value().get("status").and_then(Value::as_str),
            Some("failed" | "denied")
        )
}

fn is_live_call(row: &Row) -> bool {
    row.kind() == Some(RowKind::Call)
        && (matches!(
            row.value().get("status").and_then(Value::as_str),
            Some("running" | "waiting")
        ) || row.value().get("background").and_then(Value::as_str) == Some("working"))
}

fn is_waiting_call(row: &Row) -> bool {
    row.kind() == Some(RowKind::Call)
        && row.value().get("status").and_then(Value::as_str) == Some("waiting")
}

fn is_edit_work(row: &Row) -> bool {
    let v = row.value();
    let edits = v
        .get("calls")
        .and_then(|c| c.get("edit"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let files = v.get("files").and_then(Value::as_i64).unwrap_or(0);
    edits > 0 || files > 0
}

fn row_visible(row: &Row, detail: DetailPreset) -> bool {
    match row.kind() {
        Some(RowKind::User | RowKind::Assistant | RowKind::Inbound | RowKind::End) => true,
        Some(RowKind::Work) => match detail {
            DetailPreset::Compact | DetailPreset::Detailed => true,
            DetailPreset::Quiet => is_edit_work(row),
            DetailPreset::TextOnly => false,
        },
        Some(RowKind::Call) => match detail {
            DetailPreset::Compact | DetailPreset::Detailed => true,
            DetailPreset::Quiet => {
                is_error_call(row)
                    || is_live_call(row)
                    || row.value().get("kind").and_then(Value::as_str) == Some("edit")
            }
            DetailPreset::TextOnly => is_error_call(row) || is_waiting_call(row),
        },
        Some(RowKind::Reasoning) => {
            matches!(detail, DetailPreset::Compact | DetailPreset::Detailed)
        }
        Some(RowKind::Notice) => match detail {
            DetailPreset::Compact | DetailPreset::Detailed => true,
            DetailPreset::Quiet | DetailPreset::TextOnly => {
                row.value().get("event").and_then(Value::as_str) == Some("error")
            }
        },
        None => false,
    }
}

fn field_str<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

fn same_repeatable_call(a: &Row, b: &Row) -> bool {
    if a.kind() != Some(RowKind::Call) || b.kind() != Some(RowKind::Call) {
        return false;
    }
    let (av, bv) = (a.value(), b.value());
    if field_str(av, "status") != Some("done") || field_str(bv, "status") != Some("done") {
        return false;
    }
    if av.get("diff").is_some()
        || bv.get("diff").is_some()
        || av.get("background").is_some()
        || bv.get("background").is_some()
    {
        return false;
    }
    if field_str(av, "kind") != field_str(bv, "kind")
        || field_str(av, "name") != field_str(bv, "name")
        || field_str(av, "subject") != field_str(bv, "subject")
        || field_str(av, "summary") != field_str(bv, "summary")
    {
        return false;
    }
    match (av.get("output"), bv.get("output")) {
        (None, None) => true,
        (Some(ao), Some(bo)) => field_str(av, "kind") != Some("edit") && ao == bo,
        _ => false,
    }
}

impl Tile {
    fn from_remembered(kept: Remembered) -> Tile {
        Tile {
            open: kept.open,
            closed: kept.closed,
            on: kept.selected.map(On::Row),
            detail: kept.detail,
            user_expanded: kept.user_expanded,
            ..Tile::default()
        }
    }

    fn snapshot(&self) -> Remembered {
        Remembered {
            open: self.open.clone(),
            closed: self.closed.clone(),
            selected: self.row().map(str::to_owned),
            detail: self.detail,
            user_expanded: self.user_expanded.clone(),
        }
    }

    fn default_open(&self, row: &Row) -> bool {
        if self.detail != DetailPreset::Detailed {
            return false;
        }
        matches!(
            row.kind(),
            Some(RowKind::Work | RowKind::Call | RowKind::Reasoning)
        ) && rows::opens(row)
    }

    pub(super) fn is_open(&self, key: &str, row: &Row) -> bool {
        if self.default_open(row) {
            !self.closed.contains(key)
        } else {
            self.open.contains(key)
        }
    }

    pub(super) fn is_anchor(&self, key: &str) -> bool {
        self.anchor
            .as_ref()
            .is_some_and(|anchor| anchor.row_key == key)
    }

    fn viewport_height(&self) -> f32 {
        self.viewport_h
    }

    fn anchor_spacer_height(&self) -> f32 {
        let Some(anchor) = &self.anchor else {
            return 0.0;
        };
        let viewport_h = self.viewport_height();
        if viewport_h < ANCHOR_MIN_VIEWPORT_H {
            return 0.0;
        }
        (viewport_h - ANCHOR_TOP_INSET - anchor.turn_h).max(0.0)
    }

    fn last_user_item(&self) -> Option<(usize, &Item)> {
        self.items
            .iter()
            .enumerate()
            .rev()
            .find(|(_, item)| item.row.kind() == Some(RowKind::User))
    }

    fn has_tool_after(&self, idx: usize) -> bool {
        self.items[idx + 1..]
            .iter()
            .any(|item| matches!(item.row.kind(), Some(RowKind::Call | RowKind::Work)))
    }

    fn set_anchor(&mut self, row_key: String) {
        self.anchor = Some(TurnAnchor {
            row_key,
            top_y: None,
            tail_y: None,
            row_h: 0.0,
            turn_h: 0.0,
        });
        self.scroll_watch.set_anchor_active(true);
    }

    fn clear_anchor(&mut self) -> bool {
        self.pending_anchor = None;
        let had = self.anchor.take().is_some();
        self.scroll_watch.set_anchor_active(false);
        had
    }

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

    pub(super) fn row(&self) -> Option<&str> {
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

    fn work_rows_needing_unfold(&self, session: &str) -> Vec<String> {
        let Some(chat) = &self.chat else {
            return Vec::new();
        };
        chat.rows()
            .filter(|row| row.kind() == Some(RowKind::Work) && row_visible(row, self.detail))
            .filter_map(|row| {
                let id = row.id();
                let key = format!("chat.{session}.{id}");
                (self.is_open(&key, row) && chat.unfolded(id).is_none()).then(|| id.to_owned())
            })
            .collect()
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
        let mut raw: Vec<Item> = Vec::with_capacity(self.items.len().max(64));
        for row in chat.rows() {
            if !row_visible(row, self.detail) {
                continue;
            }
            let id = row.id();
            let key = format!("chat.{session}.{id}");
            raw.push(Item {
                key: key.clone(),
                row: row.clone(),
                revision: 0,
                within: None,
                repeat: 1,
                combined_ms: row.value().get("ms").and_then(Value::as_f64),
                gap: RowGap::None,
                user_run: UserRun::default(),
            });
            let unfolded = (row.kind() == Some(RowKind::Work) && self.is_open(&key, row))
                .then(|| chat.unfolded(id))
                .flatten();
            for inner in unfolded.into_iter().flat_map(|unfolded| unfolded.rows()) {
                if let Some(prev) = raw.last_mut()
                    && prev.within.as_deref() == Some(key.as_str())
                    && same_repeatable_call(&prev.row, inner)
                {
                    prev.repeat += 1;
                    if let Some(ms) = inner.value().get("ms").and_then(Value::as_f64) {
                        prev.combined_ms = Some(prev.combined_ms.unwrap_or(0.0) + ms);
                    }
                    continue;
                }
                raw.push(Item {
                    key: format!("{key}/{}", inner.id()),
                    row: inner.clone(),
                    revision: 0,
                    within: Some(key.clone()),
                    repeat: 1,
                    combined_ms: inner.value().get("ms").and_then(Value::as_f64),
                    gap: RowGap::None,
                    user_run: UserRun::default(),
                });
            }
        }
        let len = raw.len();
        for i in 0..len {
            let kind = raw[i].row.kind();
            if kind == Some(RowKind::User) {
                let above = i > 0 && raw[i - 1].row.kind() == Some(RowKind::User);
                let below = i + 1 < len && raw[i + 1].row.kind() == Some(RowKind::User);
                raw[i].user_run = UserRun { above, below };
            }
            raw[i].gap = if i + 1 < len {
                gap_between(kind, raw[i + 1].row.kind())
            } else {
                RowGap::None
            };
        }
        for item in &mut raw {
            item.revision = match held.get(item.key.as_str()) {
                Some(old)
                    if Arc::ptr_eq(&old.row, &item.row)
                        && old.repeat == item.repeat
                        && old.combined_ms.map(f64::to_bits)
                            == item.combined_ms.map(f64::to_bits)
                        && old.gap == item.gap
                        && old.user_run == item.user_run
                        && old.within == item.within =>
                {
                    old.revision
                }
                _ => {
                    revisions += 1;
                    revisions
                }
            };
        }
        drop(held);
        self.revisions = revisions;
        let same_keys = raw.len() == self.items.len()
            && raw
                .iter()
                .zip(&self.items)
                .all(|(new, old)| new.key == old.key);
        if !same_keys {
            self.generation += 1;
        }
        self.estimate = estimate(&raw);
        self.items = raw;
    }

    fn at(&self, key: &str) -> Option<usize> {
        self.items.iter().position(|item| item.key == key)
    }
}

fn estimate(items: &[Item]) -> f32 {
    if items.is_empty() {
        return TYPICAL_LINE;
    }
    let total: f32 = items.iter().map(|item| typical(&item.row)).sum();
    total / items.len() as f32
}

fn typical(row: &Row) -> f32 {
    match row.kind() {
        Some(RowKind::User) => 36.0,
        Some(RowKind::Assistant) => 45.0,
        Some(RowKind::Call | RowKind::Work | RowKind::Reasoning) => 24.0,
        _ => TYPICAL_LINE,
    }
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let shown_panes: Vec<(String, String)> =
        crate::desktop::terminal_panes(&state.facts, &state.window)
            .into_iter()
            .filter(|pane| {
                pane.is_chat()
                    && crate::launch_tile::launch_of(&state.facts, &pane.session_id).is_none()
            })
            .map(|pane| (pane.pane_id.clone(), pane.session_id.clone()))
            .collect();
    let shown: HashSet<String> = shown_panes.iter().map(|(_, s)| s.clone()).collect();
    let chats = &mut state.window.desk.chats;
    let gone: Vec<String> = chats
        .tiles
        .keys()
        .filter(|s| !shown.contains(*s))
        .cloned()
        .collect();
    for session in gone {
        if let Some(tile) = chats.tiles.remove(&session) {
            chats.remember(&session, tile.snapshot());
        }
        if chats
            .detail_menu
            .as_ref()
            .is_some_and(|(_, s)| s == &session)
        {
            chats.detail_menu = None;
        }
        if chats
            .stash_menu
            .as_ref()
            .is_some_and(|m| m.session == session)
        {
            chats.stash_menu = None;
        }
        if chats
            .history_popover
            .as_ref()
            .is_some_and(|p| p.session == session)
        {
            chats.history_popover = None;
        }
        chats.revision += 1;
        state.daemon.close_chat(&session);
    }
    if state.facts.connection == attn_client::Connection::Connected {
        let sessions = &state.facts.sessions;
        chats
            .talks
            .retain(|talking, _| sessions.iter().any(|s| s.id == *talking));
    }
    let mut to_unfold: Vec<(String, String)> = Vec::new();
    for (pane, session) in shown_panes {
        let closed = state
            .facts
            .chats
            .get(&session)
            .is_some_and(|chat| *chat.live() == Live::Closed);
        let existed = chats.tiles.contains_key(&session);
        if !existed || closed {
            state.daemon.open_chat(&session);
            chats.revision += 1;
        }
        chats.talks.entry(session.clone()).or_default();
        if !existed {
            let tile = chats
                .take_remembered(&session)
                .map(Tile::from_remembered)
                .unwrap_or_default();
            chats.tiles.insert(session.clone(), tile);
        }
        let tile = chats.tiles.get_mut(&session).expect("inserted above");
        if tile.follow(&session, state.facts.chats.get(&session)) {
            chats.revision += 1;
        }
        if sync_anchor(&pane, tile, tx) {
            chats.revision += 1;
        }
        for work_id in tile.work_rows_needing_unfold(&session) {
            to_unfold.push((session.clone(), work_id));
        }
    }
    for (session, work_id) in to_unfold {
        state.daemon.unfold_work(&session, &work_id);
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
    state.tick(tx);
}

/// Opens the model picker on the provider's setup when the chat that holds the keyboard is new
/// and its provider is not ready, as its rows or its provider's listing arrive.
pub(crate) fn set_up_new(state: &mut State, tx: &mut Tx) {
    if let Some((session, _)) = held(state) {
        talk::set_up_new_chat(state, &session, tx);
    }
}

pub(crate) fn follow_clock(state: &mut State, tx: &mut Tx) -> bool {
    let now_ms = state.wall_ms();
    state.window.now_ms = now_ms;
    let changed = talk::follow_clock(state, now_ms, tx);
    if changed {
        let held = held(state);
        talk::follow(
            state,
            held.as_ref().map(|(s, p)| (s.as_str(), p.as_str())),
            tx,
        );
    }
    changed
}

pub(crate) fn follow_scroll(state: &mut State) -> bool {
    let chats = &mut state.window.desk.chats;
    let mut changed = false;
    for tile in chats.tiles.values_mut() {
        if tile.scroll_watch.take_manual_scroll() && tile.clear_anchor() {
            changed = true;
        }
    }
    if changed {
        chats.revision += 1;
    }
    changed
}

pub(super) fn arm_new_turn_anchor(state: &mut State, session: &str) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    let cleared = tile.clear_anchor();
    let prev_user = tile
        .last_user_item()
        .map(|(_, item)| item.row.id().to_owned());
    tile.pending_anchor = Some(prev_user);
    if cleared {
        chats.revision += 1;
    }
}

pub(super) fn cancel_pending_anchor(state: &mut State, session: &str) {
    if let Some(tile) = state.window.desk.chats.tiles.get_mut(session) {
        tile.pending_anchor = None;
    }
}

fn sync_anchor(pane: &str, tile: &mut Tile, tx: &mut Tx) -> bool {
    if let Some(prev_user) = tile.pending_anchor.clone()
        && let Some((idx, item)) = tile.last_user_item()
        && prev_user.as_deref() != Some(item.row.id())
    {
        let key = item.key.clone();
        tile.pending_anchor = None;
        if !tile.has_tool_after(idx) && tile.viewport_height() >= ANCHOR_MIN_VIEWPORT_H {
            tile.set_anchor(key.clone());
            tx.scroll_key_to(key, ANCHOR_TOP_INSET);
            return true;
        }
        return false;
    }
    let Some(anchor_key) = tile.anchor.as_ref().map(|a| a.row_key.clone()) else {
        return false;
    };
    let Some(idx) = tile.at(&anchor_key) else {
        return tile.clear_anchor();
    };
    if tile.has_tool_after(idx) {
        tile.clear_anchor();
        tx.scroll_to_bottom(view_key(pane));
        return true;
    }
    let viewport_h = tile.viewport_height();
    if viewport_h > 0.0 && viewport_h < ANCHOR_MIN_VIEWPORT_H {
        return tile.clear_anchor();
    }
    false
}

pub(super) fn record_anchor_top(
    state: &mut State,
    session: &str,
    top_y: f32,
    row_h: f32,
    tx: &mut Tx,
) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        tx.live_only();
        return;
    };
    let expected_top = tile.viewport_top_y + ANCHOR_TOP_INSET;
    let Some(anchor) = tile.anchor.as_mut() else {
        tx.live_only();
        return;
    };
    anchor.top_y = Some(top_y);
    anchor.row_h = row_h;
    if top_y - expected_top > 1.0
        && let Some(tail_y) = anchor.tail_y
    {
        let turn_h = (tail_y - top_y).max(row_h);
        if turn_h + 0.5 < anchor.turn_h {
            let row_key = anchor.row_key.clone();
            anchor.turn_h = turn_h;
            chats.revision += 1;
            tx.scroll_key_to(row_key, ANCHOR_TOP_INSET);
            return;
        }
    }
    tx.live_only();
}

fn record_anchor_tail(state: &mut State, pane: &str, session: &str, tail_y: f32, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        tx.live_only();
        return;
    };
    let viewport_h = tile.viewport_height();
    let Some(anchor) = tile.anchor.as_mut() else {
        tx.live_only();
        return;
    };
    anchor.tail_y = Some(tail_y);
    let Some(top_y) = anchor.top_y else {
        tx.live_only();
        return;
    };
    let turn_h = (tail_y - top_y).max(anchor.row_h);
    let max_turn_h = (viewport_h - ANCHOR_TOP_INSET).max(0.0);
    if viewport_h < ANCHOR_MIN_VIEWPORT_H || turn_h >= max_turn_h {
        tile.clear_anchor();
        chats.revision += 1;
        tx.scroll_to_bottom(view_key(pane));
        return;
    }
    if (turn_h - anchor.turn_h).abs() < 1.0 {
        tx.live_only();
        return;
    }
    let shrank = turn_h < anchor.turn_h;
    let row_key = anchor.row_key.clone();
    anchor.turn_h = turn_h;
    chats.revision += 1;
    if shrank {
        tx.scroll_key_to(row_key, ANCHOR_TOP_INSET);
    }
}

fn release_anchor_on_wheel(state: &mut State, session: &str, dy: f32, tx: &mut Tx) -> bool {
    if dy == 0.0 {
        tx.live_only();
        return false;
    }
    let chats = &mut state.window.desk.chats;
    if chats.tiles.get_mut(session).is_some_and(Tile::clear_anchor) {
        chats.revision += 1;
    } else {
        tx.live_only();
    }
    false
}

fn view_key(pane: &str) -> String {
    format!("tile.{pane}.chat")
}

fn list_key(pane: &str) -> String {
    format!("tile.{pane}.chat.rows")
}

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
            .child(words(said, Type::Body, t.text_tertiary));
    };
    let owned_session = session.to_owned();
    let owned_pane = pane.to_owned();
    let keyed = owned_session.clone();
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
                move |s: &State, i| rows::build(s, &owned_pane, &owned_session, i, &t)
            },
        )
        .virtual_rows_version(tile.generation);
    let lane = state_line::status_lane_label(chat).map(|label| {
        attn_ui::blocks::status_lane(format!("tile.{pane}.chat.status_lane"), label, t)
    });
    let anchor_spacer = tile.anchor.as_ref().map(|_| {
        let spacer_h = tile.anchor_spacer_height();
        let (pane_s, session_s) = (pane.to_owned(), session.to_owned());
        rune::el()
            .key(format!("tile.{pane}.chat.anchor_spacer"))
            .w_full()
            .h(spacer_h)
            .on_layout_tx(move |state: &mut State, [_, y, _, _], tx: &mut Tx| {
                record_anchor_tail(state, &pane_s, &session_s, y, tx)
            })
    });
    let watch = tile.scroll_watch.clone();
    let wheel_session = session.to_owned();
    let rows = col()
        .key(view_key(pane))
        .role("log")
        .label("Chat")
        .holds_keys(held)
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .items_center()
        .scroll(ScrollSpec {
            stick_bottom: tile.anchor.is_none(),
        })
        .on_scroll_offset(move |at: ScrollPos| watch.record(at))
        .on_wheel(move |state: &mut State, ev, tx: &mut Tx| {
            release_anchor_on_wheel(state, &wheel_session, ev.dy, tx)
        })
        .child(list)
        .children(lane)
        .children(anchor_spacer);
    let on_job = tile.job().map(|job| jobs::line_key(pane, job));
    let harness = (facts.sessions.iter())
        .find(|held| held.id == session)
        .map(|held| held.agent.as_str());
    let rows = match on_job.as_deref().or(tile.row()) {
        Some(item) => rows.active_descendant(item.to_owned()),
        None => rows,
    }
    .scroll_bar_styled(attn_ui::document_scroll_bar(t));
    let measure_session = session.to_owned();
    let minimap_layer = minimap::build(pane, session, tile, t);
    let stage = col()
        .key(format!("tile.{pane}.chat.stage"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout_tx(move |state: &mut State, [_, y, w, h], tx: &mut Tx| {
            record_viewport(state, &measure_session, y, w, h, tx)
        })
        .child(rows)
        .children(minimap_layer);
    col()
        .key(format!("tile.{pane}.chat.body"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(t.bg_tile)
        .child(stage)
        .child(state_line::build(
            (pane, session),
            (chat, tile, tiles, facts, chip),
            now_ms,
            t,
        ))
        .child(talk::dock(
            (pane, session),
            chat,
            talk,
            tiles,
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

fn record_viewport(state: &mut State, session: &str, y: f32, w: f32, h: f32, tx: &mut Tx) {
    let next = (w.round().max(0.0) as u32, h.round().max(0.0) as u32);
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        tx.live_only();
        return;
    };
    tile.viewport_top_y = y;
    tile.viewport_h = h;
    let cleared = h > 0.0 && h < ANCHOR_MIN_VIEWPORT_H && tile.clear_anchor();
    if tile.viewport == Some(next) && !cleared {
        tx.live_only();
        return;
    }
    tile.viewport = Some(next);
    chats.revision += 1;
}

pub(super) fn record_user_height(
    state: &mut State,
    session: &str,
    key: &str,
    height: f32,
    tx: &mut Tx,
) {
    let tall = height >= attn_ui::blocks::USER_FOLD_HEIGHT * 2.0;
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        tx.live_only();
        return;
    };
    let changed = if tall {
        tile.user_tall.insert(key.to_owned())
    } else {
        tile.user_tall.remove(key)
    };
    if !changed {
        tx.live_only();
        return;
    }
    chats.revision += 1;
}

pub(super) fn toggle_user_fold(state: &mut State, session: &str, key: &str) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    if !tile.user_expanded.remove(key) {
        tile.user_expanded.insert(key.to_owned());
    }
    chats.revision += 1;
}

/// The chat whose tile holds the keyboard, on screen with nothing over it: its session and
/// pane.
pub(crate) fn held(state: &State) -> Option<(String, String)> {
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

pub(crate) fn active_chat_session(state: &State) -> Option<String> {
    if state.window.view != crate::shell::View::Desktop && state.window.acting_for().is_none() {
        return None;
    }
    let (desktop, leaf) = state.window.acting(&state.facts)?;
    let pane = desktop.panes.iter().find(|p| p.pane_id == leaf)?;
    pane.is_chat().then(|| pane.session_id.clone())
}

pub(crate) fn apply_detail_preset(state: &mut State, session: &str, preset: DetailPreset) {
    let to_unfold = {
        let chats = &mut state.window.desk.chats;
        chats.detail_menu = None;
        if let Some(tile) = chats.tiles.get_mut(session) {
            if tile.detail == preset {
                chats.revision += 1;
                Vec::new()
            } else {
                tile.detail = preset;
                tile.read(session);
                let unfold = tile.work_rows_needing_unfold(session);
                chats.revision += 1;
                unfold
            }
        } else {
            Vec::new()
        }
    };
    for work_id in to_unfold {
        state.daemon.unfold_work(session, &work_id);
    }
    let popped: Vec<(String, String)> = state
        .facts
        .desktops
        .iter()
        .flat_map(|desktop| {
            desktop
                .panes
                .iter()
                .filter(move |pane| pane.is_chat() && pane.session_id == session)
                .map(|pane| (desktop.id.clone(), pane.pane_id.clone()))
        })
        .collect();
    for (desktop, leaf) in popped {
        let session_owned = session.to_owned();
        state.window.desk.windows.to_window(
            &desktop,
            &leaf,
            Box::new(move |s: &mut State, _: &mut Tx| {
                apply_detail_preset(s, &session_owned, preset);
            }),
        );
    }
}

pub(super) fn cycle_detail_preset(state: &mut State, session: &str) {
    let next = state
        .window
        .desk
        .chats
        .tiles
        .get(session)
        .map_or(DetailPreset::Detailed, |tile| tile.detail.next());
    apply_detail_preset(state, session, next);
}

pub(super) fn toggle_detail_menu(state: &mut State, pane: &str, session: &str) {
    let chats = &mut state.window.desk.chats;
    chats.history_popover = None;
    let same = chats
        .detail_menu
        .as_ref()
        .is_some_and(|(p, s)| p == pane && s == session);
    chats.detail_menu = if same {
        None
    } else {
        Some((pane.to_owned(), session.to_owned()))
    };
    chats.revision += 1;
}

pub(crate) fn overlays(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let chats = &state.window.desk.chats;
    if let Some((pane, session)) = &chats.detail_menu
        && let Some(tile) = chats.tiles.get(session)
    {
        layers.push(detail_menu_overlay(pane, session, tile.detail, t));
    }
    if let Some(pop) = &chats.history_popover {
        layers.push(talk::history_popover_overlay(state, pop, t));
    }
}

fn detail_menu_overlay(pane: &str, session: &str, current: DetailPreset, t: &Tokens) -> El {
    let anchor = format!("tile.{pane}.chat.detail");
    let key = format!("tile.{pane}.chat.detail.popover");
    let mut pop = Popover::new(key.clone(), "Detail");
    for preset in DetailPreset::ALL {
        let session = session.to_owned();
        let row = ListRow::new(format!("{key}.{}", preset.id()), preset.label())
            .role("option")
            .title(preset.label())
            .chosen(preset == current)
            .on_press_tx(move |state: &mut State, _: &mut Tx| {
                apply_detail_preset(state, &session, preset);
            })
            .build(t)
            .focus_selected(preset == current);
        pop = pop.push(Block::custom(format!("{key}.item.{}", preset.id()), row));
    }
    let surface = pop
        .build(t)
        .modal_tx(true, |state: &mut State, _: &mut Tx| {
            state.window.desk.chats.detail_menu = None;
            state.window.desk.chats.revision += 1;
        })
        .modal_press_through(true)
        .focus_return(anchor.clone());
    rune_kit::popover::anchored(attn_ui::kit(t), surface, &anchor, Placement::TopEnd, 4.0)
}

pub(crate) fn paste(state: &mut State, text: &str, tx: &mut Tx) -> bool {
    if text.is_empty() || crate::held_shell::focused(tx.focused()) {
        return false;
    }
    let Some((session, pane)) = held(state) else {
        return false;
    };
    let now = state.wall_ms();
    state.window.now_ms = now;
    let chats = &mut state.window.desk.chats;
    if chats
        .stash_menu
        .as_ref()
        .is_some_and(|m| m.pane == pane && m.session == session)
    {
        chats.stash_menu = None;
    }
    let talk = chats.talks.entry(session).or_default();
    talk.writing = false;
    talk.history_nav = None;
    talk.draft.insert(text);
    talk.guard.on_type(now);
    chats.revision += 1;
    tx.focus(talk::composer_key(&pane), false);
    state.tick(tx);
    true
}

pub(crate) fn on_field_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some((session, pane)) = held(state) else {
        return false;
    };
    let focused = tx.focused();
    if focused != Some(talk::composer_key(&pane).as_str()) {
        return false;
    }
    talk::chords(state, &pane, &session, ev, tx)
}

enum Read {
    Step(isize),
    Turn(isize),
    First,
    Last,
    Page(i32),
    Open,
    Leave,
    Write(String),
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
            Key::Text(typed) if typed == "[" => Some(Read::Turn(-1)),
            Key::Text(typed) if typed == "]" => Some(Read::Turn(1)),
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
    if talk::chords(state, &pane, &session, ev, tx) {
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
    let now = state.wall_ms();
    state.window.now_ms = now;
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
            talk.history_nav = None;
            talk.draft.insert(&typed);
            talk.guard.on_type(now);
            tx.focus(talk::composer_key(&pane), false);
            state.tick(tx);
            return true;
        }
        Read::Page(pages) => {
            tile.clear_anchor();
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
        Read::Turn(dir) => {
            tile.clear_anchor();
            turn_target(tile, at, dir)
        }
        Read::First => {
            tile.clear_anchor();
            (last.is_some()).then_some(0)
        }
        Read::Last => {
            tile.clear_anchor();
            tile.on = last
                .and_then(|i| tile.items.get(i))
                .map(|item| On::Row(item.key.clone()));
            tx.scroll_to_bottom_instant(view);
            return true;
        }
        Read::Step(by) => {
            tile.clear_anchor();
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

fn turn_target(tile: &Tile, at: Option<usize>, dir: isize) -> Option<usize> {
    let turns: Vec<usize> = tile
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.row.kind() == Some(RowKind::User))
        .map(|(i, _)| i)
        .collect();
    if turns.is_empty() {
        return None;
    }
    if dir < 0 {
        match at {
            None => turns.last().copied(),
            Some(idx) => turns
                .iter()
                .rev()
                .copied()
                .find(|&t| t < idx)
                .or_else(|| turns.first().copied()),
        }
    } else {
        match at {
            None => turns.last().copied(),
            Some(idx) => turns
                .iter()
                .copied()
                .find(|&t| t > idx)
                .or_else(|| turns.last().copied()),
        }
    }
}

pub(super) fn jump_to_turn_key(
    state: &mut State,
    pane: &str,
    session: &str,
    row_key: &str,
    tx: &mut Tx,
) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    tile.clear_anchor();
    tile.on = Some(On::Row(row_key.to_owned()));
    tile.minimap_hover = None;
    chats.revision += 1;
    tx.scroll_row_into_view_in(view_key(pane), row_key.to_owned());
}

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
    let was_open = tile.is_open(key, &item.row);
    let default_open = tile.default_open(&item.row);
    if was_open {
        tile.open.remove(key);
        if default_open {
            tile.closed.insert(key.to_owned());
        }
    } else {
        tile.closed.remove(key);
        if !default_open {
            tile.open.insert(key.to_owned());
        }
        if item.row.kind() == Some(RowKind::Work) {
            state.daemon.unfold_work(session, item.row.id());
        }
    }
    tile.read(session);
}

pub(super) fn collapse_work(
    state: &mut State,
    pane: &str,
    session: &str,
    work_key: &str,
    tx: &mut Tx,
) {
    let chats = &mut state.window.desk.chats;
    chats.revision += 1;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    let Some(item) = tile.at(work_key).and_then(|i| tile.items.get(i)).cloned() else {
        return;
    };
    tile.open.remove(work_key);
    if tile.default_open(&item.row) {
        tile.closed.insert(work_key.to_owned());
    }
    tile.on = Some(On::Row(work_key.to_owned()));
    tile.read(session);
    tx.scroll_row_into_view_in(view_key(pane), work_key.to_owned());
}
