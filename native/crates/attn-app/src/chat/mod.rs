use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_client::{Chat, Live, Row, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::{RowGap, UserRun, chat_scroll_to_end};
use attn_ui::system::{Type, words};
use rune::{
    El, GrowthSpec, Key, KeyEvent, ScrollPos, ScrollSource, ScrollSpec, TextEdit, Tx, col, row,
};
use rune_kit::ScrollBar;
use serde_json::Value;

use crate::State;
use crate::settings::route::{ChipSaid, ChipWords};

mod approval;
mod cards;
mod composer_md;
mod minimap;
mod permission;
mod pictures;
mod rows;
pub(crate) mod rules;
mod state_line;
mod talk;

pub(crate) use cards::{
    in_view as cards_in_view, screen_at as card_screen_at, shown as cards_shown, subjects_shown,
};
pub(crate) use state_line::{model_id, next_change};
pub(crate) use talk::{composer_key, model_target, session_of_target};

const REMEMBERED_CAP: usize = 64;
const TYPICAL_LINE: f32 = 15.0;
const ANCHOR_TOP_INSET: f32 = 24.0;
const ANCHOR_MIN_VIEWPORT_H: f32 = 240.0;

#[derive(Clone, Default)]
struct Remembered {
    open: HashSet<String>,
    selected: Option<String>,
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
    history_popover: Option<talk::HistoryPopover>,
    permission_menu: Option<permission::PermissionMenu>,
    rules: rules::Rules,
    covered: bool,
    revision: u64,
}

impl Tiles {
    pub(crate) fn has_tiles(&self) -> bool {
        !self.tiles.is_empty()
    }

    pub(crate) fn clear_overlays(&mut self) {
        if self.stash_menu.take().is_some()
            || self.history_popover.take().is_some()
            || self.permission_menu.take().is_some()
        {
            self.revision += 1;
        }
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
        state.readings.revision,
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
    live: LiveCalls,
    generation: u64,
    open: HashSet<String>,
    on: Option<String>,
    user_tall: HashSet<String>,
    user_expanded: HashSet<String>,
    viewport: Option<(u32, u32)>,
    viewport_h: f32,
    viewport_top_y: f32,
    scroll_watch: Arc<ScrollWatch>,
    away_from_bottom: bool,
    pending_anchor: Option<Option<String>>,
    anchor: Option<TurnAnchor>,
    minimap_hover: Option<usize>,
    estimate: f32,
    revisions: u64,
    waiting: Vec<String>,
    selected: Option<String>,
    reason: Option<(String, TextEdit)>,
    picks: HashMap<String, usize>,
    holds_answers_that_made_rules: bool,
    read_rules: bool,
    seen: std::ops::Range<usize>,
}

/// The calls a working chat made since its last message. They stay out of the list while the live
/// line is closed.
#[derive(Default)]
struct LiveCalls {
    open: bool,
    /// The index of the first row after that message.
    from: usize,
    count: usize,
    failed: usize,
    current: Option<Arc<Row>>,
}

impl LiveCalls {
    fn of(chat: &Chat, open: bool) -> LiveCalls {
        let mut live = LiveCalls {
            open,
            from: live_from(chat),
            ..LiveCalls::default()
        };
        for row in chat.rows().skip(live.from) {
            if row.kind() != Some(RowKind::Call) {
                continue;
            }
            let status = |row: &Row| field_str(row.value(), "status").map(str::to_owned);
            let runs = |row: &Row| status(row).as_deref() == Some("running");
            live.count += 1;
            live.failed += usize::from(status(row).as_deref() == Some("failed"));
            if runs(row) || !live.current.as_deref().is_some_and(runs) {
                live.current = Some(row.clone());
            }
        }
        live
    }
}

/// Where the rows since a working chat's last message start.
fn live_from(chat: &Chat) -> usize {
    if !talk::working(chat) {
        return chat.rows().count();
    }
    chat.rows()
        .enumerate()
        .filter(|(_, row)| {
            !matches!(
                row.kind(),
                Some(RowKind::Call | RowKind::Reasoning | RowKind::Notice | RowKind::Card)
            )
        })
        .last()
        .map_or(0, |(i, _)| i + 1)
}

fn folds_into_live_line(row: &Row) -> bool {
    row.kind() == Some(RowKind::Call)
        && !row.waits()
        && !row.holds_rows()
        && !approval::made_rules(row.value())
        && approval::held_back(row.value()).is_none()
}

fn live_key(session: &str) -> String {
    format!("chat.{session}.live")
}

fn background_key(session: &str) -> String {
    format!("chat.{session}.background")
}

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
    let next_turn = prev == Some(RowKind::Assistant) && next == Some(RowKind::Work);
    if pb != nb || nb == GapBlock::User || next_turn {
        return RowGap::Large;
    }
    if gap_kind(prev) == gap_kind(next) {
        RowGap::Small
    } else {
        RowGap::Medium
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
    if av.get("diff").is_some() || bv.get("diff").is_some() {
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
            on: kept.selected,
            user_expanded: kept.user_expanded,
            ..Tile::default()
        }
    }

    fn snapshot(&self) -> Remembered {
        Remembered {
            open: self.open.clone(),
            selected: self.row().map(str::to_owned),
            user_expanded: self.user_expanded.clone(),
        }
    }

    pub(super) fn is_open(&self, key: &str, row: &Row) -> bool {
        row.holds_waiting() || self.open.contains(key)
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
        self.live.count > 0
            || self.items[idx + 1..]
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
        self.on.as_deref()
    }

    fn work_rows_needing_unfold(&self, session: &str) -> Vec<String> {
        let Some(chat) = &self.chat else {
            return Vec::new();
        };
        chat.rows()
            .filter(|row| row.holds_rows())
            .filter_map(|row| {
                let id = row.id();
                let key = format!("chat.{session}.{id}");
                (self.is_open(&key, row) && (chat.unfolded(id).is_none() || chat.outdated(row)))
                    .then(|| id.to_owned())
            })
            .collect()
    }

    fn read(&mut self, session: &str) {
        let Some(chat) = &self.chat else {
            self.generation += 1;
            self.items.clear();
            self.live = LiveCalls::default();
            self.waiting.clear();
            return;
        };
        let live = LiveCalls::of(chat, self.open.contains(&live_key(session)));
        let held: HashMap<&str, &Item> = self
            .items
            .iter()
            .map(|item| (item.key.as_str(), item))
            .collect();
        let mut revisions = self.revisions;
        let mut raw: Vec<Item> = Vec::with_capacity(self.items.len().max(64));
        for (i, row) in chat.rows().enumerate() {
            if row.kind().is_none() || i >= live.from && !live.open && folds_into_live_line(row) {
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
            let unfolded = (row.holds_rows() && self.is_open(&key, row))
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
        self.waiting = (raw.iter())
            .filter(|item| item.row.waits())
            .map(|item| item.key.clone())
            .collect();
        self.holds_answers_that_made_rules =
            (raw.iter()).any(|item| approval::made_rules(item.row.value()));
        self.items = raw;
        self.live = live;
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
        Some(RowKind::Attn | RowKind::Call | RowKind::Work | RowKind::Reasoning) => 24.0,
        _ => TYPICAL_LINE,
    }
}

fn covered_by_home(state: &State) -> bool {
    state.window.tile.is_none()
        && (state.window.view == crate::shell::View::Home
            || (state.window.desk.chats.covered && crate::desktop::goes_to_another(state)))
}

pub(crate) fn follow_cover(state: &mut State, tx: &mut Tx) -> bool {
    let changed = state.window.desk.chats.covered != covered_by_home(state);
    if changed {
        follow(state, tx);
    }
    changed
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let covered = covered_by_home(state);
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
    chats.covered = covered;
    let gone: Vec<String> = chats
        .tiles
        .keys()
        .filter(|s| !shown.contains(*s))
        .cloned()
        .collect();
    let mut cleared_stash = false;
    let mut cleared_history = false;
    let mut cleared_permission = false;
    for session in gone {
        if let Some(tile) = chats.tiles.remove(&session) {
            chats.remember(&session, tile.snapshot());
        }
        if chats
            .stash_menu
            .as_ref()
            .is_some_and(|m| m.session == session)
        {
            chats.stash_menu = None;
            cleared_stash = true;
        }
        if chats
            .history_popover
            .as_ref()
            .is_some_and(|p| p.session == session)
        {
            chats.history_popover = None;
            cleared_history = true;
        }
        if chats
            .permission_menu
            .as_ref()
            .is_some_and(|m| m.session == session)
        {
            chats.permission_menu = None;
            cleared_permission = true;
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
        if covered && !existed {
            continue;
        }
        if covered {
            if !closed {
                state.daemon.close_chat(&session);
            }
        } else if !existed || closed {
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
    if cleared_stash {
        state.window.leave_overlay(crate::focus::Overlay::ChatStash);
    }
    if cleared_history {
        state
            .window
            .leave_overlay(crate::focus::Overlay::ChatHistory);
    }
    if cleared_permission {
        state
            .window
            .leave_overlay(crate::focus::Overlay::ChatPermission);
    }
    talk::follow(state, tx);
    let shown: Vec<String> = state.window.desk.chats.tiles.keys().cloned().collect();
    talk::discover(state, &shown, tx);
    crate::accounts::follow(state, &shown, tx);
    approval::follow(state, tx);
    set_up_new(state, tx);
    if state.window.tile.is_some() {
        state.tick_tile_window(tx);
    } else {
        state.tick(tx);
    }
}

pub(crate) fn set_up_new(state: &mut State, tx: &mut Tx) {
    if let Some((session, _)) = held(state) {
        talk::set_up_new_chat(state, &session, tx);
    }
}

pub(crate) fn follow_clock(state: &mut State) -> bool {
    let now_ms = state.wall_ms();
    state.window.now_ms = now_ms;
    talk::follow_clock(state, now_ms)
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

fn set_at_bottom(state: &mut State, session: &str, at: bool) -> bool {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return false;
    };
    let away = !at;
    if tile.away_from_bottom == away {
        return false;
    }
    tile.away_from_bottom = away;
    chats.revision += 1;
    true
}

fn scroll_to_end(state: &mut State, pane: &str, session: &str, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    if let Some(tile) = chats.tiles.get_mut(session) {
        tile.clear_anchor();
    }
    chats.revision += 1;
    tx.scroll_to_bottom(view_key(pane));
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
    pictures: &crate::markdown::images::Pictures,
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
    let doc_ctx = Rc::new(rows::DocContext::for_session(facts, session));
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
                move |s: &State, i| rows::build(s, &owned_pane, &owned_session, i, &doc_ctx, &t)
            },
        )
        .virtual_rows_version(tile.generation)
        .on_visible_rows({
            let session = session.to_owned();
            move |s: &mut State, range| cards::seen(s, &session, range)
        });
    let live_card = state_line::live_card((pane, session), chat, tile, now_ms, t);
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
    let bottom_session = session.to_owned();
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
        .on_at_bottom_if(move |state: &mut State, at: bool| {
            set_at_bottom(state, &bottom_session, at)
        })
        .on_wheel(move |state: &mut State, ev, tx: &mut Tx| {
            release_anchor_on_wheel(state, &wheel_session, ev.dy, tx)
        })
        .child(list)
        .children(anchor_spacer);
    let rows = match tile.row() {
        Some(item) => rows.active_descendant(item.to_owned()),
        None => rows,
    }
    .scroll_bar_styled(attn_ui::document_scroll_bar(t));
    let measure_session = session.to_owned();
    let minimap_layer = minimap::build(pane, session, tile, t);
    let bot = facts
        .sessions
        .iter()
        .find(|s| s.id == session)
        .and_then(|s| crate::sidebar::bots::bot_for_session(facts, s));
    let empty_bot = (tile.items.is_empty() && live_card.is_none())
        .then_some(bot)
        .flatten()
        .map(|bot| {
            let bot_id = bot.id.clone();
            let no_instructions = bot.instructions.trim().is_empty();
            attn_ui::blocks::Stack::apart()
                .key(format!("tile.{pane}.bot.empty"))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .center()
                .child(crate::sidebar::bots::mark(
                    &bot.name,
                    crate::sidebar::bots::MarkSize::Large,
                    t,
                ))
                .child(words(bot.name.clone(), Type::PageTitle, t.text_primary).single_line())
                .children(no_instructions.then(|| {
                    words("No instructions yet.", Type::Body, t.text_secondary).single_line()
                }))
                .children(no_instructions.then(|| {
                    El::from(
                        attn_ui::system::Button::new("Write instructions")
                            .look(attn_ui::system::Look::Primary)
                            .size(attn_ui::system::Size::Regular)
                            .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                                if let Err(why) =
                                    crate::sidebar::bots::open_page(state, &bot_id, tx)
                                {
                                    state.window.notify(why, tx);
                                }
                            })
                            .build(t)
                            .key(format!("tile.{pane}.bot.write_instructions")),
                    )
                }))
        });
    let scroll_pill = (tile.away_from_bottom && tile.anchor.is_none()).then(|| {
        let (pane_s, session_s) = (pane.to_owned(), session.to_owned());
        let pill = chat_scroll_to_end(format!("tile.{pane}.chat.scroll_to_end"), t).on_press_tx(
            move |state: &mut State, tx: &mut Tx| scroll_to_end(state, &pane_s, &session_s, tx),
        );
        row()
            .pin(Some(0.0), None, Some(0.0), Some(12.0))
            .justify_center()
            .child(pill)
    });
    let stage = col()
        .key(format!("tile.{pane}.chat.stage"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout_tx(move |state: &mut State, [_, y, w, h], tx: &mut Tx| {
            record_viewport(state, &measure_session, y, w, h, tx)
        })
        .child(empty_bot.unwrap_or(rows))
        .children(minimap_layer)
        .children(scroll_pill);
    let offline = state_line::offline_banner(pane, chat, facts, t);
    let meter = state_line::context_meter(pane, chat, t);
    col()
        .key(format!("tile.{pane}.chat.body"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .fill(t.bg_tile)
        .child(stage)
        .child(talk::dock(
            (pane, session),
            chat,
            talk,
            (tiles, pictures),
            (chip, offline, live_card, meter),
            bot.map(|b| b.name.as_str()),
            t,
        ))
}

pub(crate) type Chip = (String, ChipWords);

pub(crate) fn chips(state: &State) -> Vec<Chip> {
    (state.window.desk.chats.tiles.keys())
        .filter_map(|session| {
            let said = crate::settings::route::chip_words_of(state, &talk::model_target(session))?;
            Some((session.clone(), said))
        })
        .collect()
}

pub(crate) fn chip_mounted(state: &State, session: &str) -> bool {
    crate::visibility::SurfaceVisibility::layout(state)
        .visible_panes(&state.facts)
        .iter()
        .any(|pane| pane.session_id == session)
        && state
            .facts
            .chats
            .get(session)
            .is_some_and(|chat| chat.held())
        && state.window.desk.chats.tiles.contains_key(session)
        && state.window.desk.chats.talks.contains_key(session)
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

pub(crate) fn compact(state: &mut State, session: &str, tx: &mut Tx) {
    talk::compact(state, session, tx);
}

pub(crate) fn overlays(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let chats = &state.window.desk.chats;
    if let Some(pop) = &chats.history_popover {
        layers.push(talk::history_popover_overlay(state, pop, t));
    }
    if let Some(menu) = &chats.permission_menu {
        permission::overlay(state, menu, t, layers);
    }
}

pub(crate) fn paste(state: &mut State, text: &str, tx: &mut Tx) -> bool {
    if text.is_empty() || crate::held_shell::focused(tx.focused()) {
        return false;
    }
    let Some((session, pane)) = held(state) else {
        return false;
    };
    leave_stash_menu(state, &session, &pane);
    let talk = state.window.desk.chats.talks.entry(session).or_default();
    talk.writing = false;
    talk.history_nav = None;
    talk.draft.insert(text);
    state.window.desk.chats.revision += 1;
    tx.focus(talk::composer_key(&pane), false);
    state.tick(tx);
    true
}

pub(crate) fn paste_picture(
    state: &mut State,
    content: &rune::ClipboardContent,
    tx: &mut Tx,
) -> bool {
    if !content.text().is_empty() || crate::held_shell::focused(tx.focused()) {
        return false;
    }
    let (Some(image), Some((session, pane))) = (content.image(), held(state)) else {
        return false;
    };
    leave_stash_menu(state, &session, &pane);
    pictures::add(state, &session, image, tx);
    tx.focus(talk::composer_key(&pane), false);
    state.tick(tx);
    true
}

pub(crate) fn shown(state: &State) -> std::collections::BTreeSet<String> {
    state.window.desk.chats.tiles.keys().cloned().collect()
}

pub(crate) fn uploading(state: &State) -> std::collections::HashSet<String> {
    talk::all_uploading(state)
}

fn leave_stash_menu(state: &mut State, session: &str, pane: &str) {
    let chats = &mut state.window.desk.chats;
    if (chats.stash_menu.as_ref()).is_some_and(|m| m.pane == pane && m.session == session) {
        chats.stash_menu = None;
        chats.revision += 1;
        state.window.leave_overlay(crate::focus::Overlay::ChatStash);
    }
}

pub(crate) fn is_held(state: &State) -> bool {
    held(state).is_some()
}

pub(crate) fn composer_focused(state: &State, tx: &Tx) -> bool {
    let Some((_, pane)) = held(state) else {
        return false;
    };
    tx.focused() == Some(talk::composer_key(&pane).as_str())
}

pub(crate) fn run_scoped(
    state: &mut State,
    command: crate::keymap::ScopedCommand,
    tx: &mut Tx,
) -> bool {
    let Some((session, pane)) = held(state) else {
        return false;
    };
    talk::run_scoped(state, &pane, &session, command, tx)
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
    match crate::vim::step(&mut state.window.ephemeral.vim_prefix, view, ev, tx) {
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

pub(crate) fn on_key(state: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if tx.focused().is_some() {
        return false;
    }
    let Some((session, pane)) = held(state) else {
        return false;
    };
    if approval::key(state, (&pane, &session), ev, tx) {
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
            talk.history_nav = None;
            talk.draft.insert(&typed);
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
                .map(|item| item.key.clone());
            tx.scroll_to_bottom_instant(view);
            return true;
        }
        Read::Step(by) => {
            tile.clear_anchor();
            match (at, last) {
                (_, None) => None,
                (None, Some(last)) => Some(last),
                (Some(at), Some(last)) => Some(at.saturating_add_signed(by).min(last)),
            }
        }
    };
    if let Some(item) = to.and_then(|i| tile.items.get(i)) {
        tile.on = Some(item.key.clone());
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
    tile.on = Some(row_key.to_owned());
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
    tile.on = Some(key.to_owned());
    if !rows::opens(&item.row) || item.row.holds_waiting() {
        return;
    }
    let was_open = tile.is_open(key, &item.row);
    if was_open {
        tile.open.remove(key);
    } else {
        tile.open.insert(key.to_owned());
        if item.row.holds_rows() {
            state.daemon.unfold_work(session, item.row.id());
        }
    }
    tile.read(session);
}

pub(super) fn toggle_live_calls(state: &mut State, session: &str) {
    let chats = &mut state.window.desk.chats;
    chats.revision += 1;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    let key = live_key(session);
    if !tile.open.remove(&key) {
        tile.open.insert(key);
    }
    tile.read(session);
    if tile.row().is_some_and(|on| tile.at(on).is_none()) {
        tile.on = None;
    }
}

pub(super) fn toggle_background(state: &mut State, session: &str) {
    let chats = &mut state.window.desk.chats;
    chats.revision += 1;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    let key = background_key(session);
    if !tile.open.remove(&key) {
        tile.open.insert(key);
    }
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
    if tile.at(work_key).is_none() {
        return;
    }
    tile.open.remove(work_key);
    tile.on = Some(work_key.to_owned());
    tile.read(session);
    tx.scroll_row_into_view_in(view_key(pane), work_key.to_owned());
}
