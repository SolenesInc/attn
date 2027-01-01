use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use attn_client::{Chat, Live, Row, RowKind};
use attn_ui::Tokens;
use attn_ui::blocks::{
    CHAT_TREE_WIDTH, CHAT_WEEK_WHOLE, RowGap, UserRun, chat_scroll_to_end, chat_unread,
};
use attn_ui::system::{Said, Type, words};
use rune::{El, GrowthSpec, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, row};
use rune_kit::ScrollBar;
use serde_json::Value;

use crate::State;
use crate::settings::route::{ChipSaid, ChipWords};
use crate::shell::Holder;

mod approval;
mod cards;
mod composer_md;
mod drafts;
mod failed_run;
pub(crate) mod failure;
mod files;
mod minimap;
pub(crate) mod permission;
mod pictures;
mod place;
pub(crate) mod question;
mod restore;
mod rows;
pub(crate) mod rules;
mod sheet;
mod state_line;
mod summary;
mod talk;
mod tree;

pub(crate) use cards::{
    asks_named, draw_cards, in_view as cards_in_view, screen_at as card_screen_at,
    shown as cards_shown, subjects_shown,
};
pub(crate) use drafts::poll as keep_drafts;
pub(crate) use state_line::{model_id, next_change};
pub(crate) use talk::{Talk, composer_key, follow_refusal, model_target, session_of_target};
pub(crate) use tree::{button as tree_button, button_width as tree_button_width};

const REMEMBERED_CAP: usize = 64;
const TYPICAL_LINE: f32 = 15.0;

#[derive(Clone, Default)]
struct Remembered {
    open: HashSet<String>,
    selected: Option<String>,
    shown_whole: HashSet<String>,
}

#[derive(Default)]
pub(crate) struct Tiles {
    tiles: HashMap<String, Tile>,
    remembered: VecDeque<(String, Remembered)>,
    pub(crate) talks: HashMap<String, talk::Talk>,
    stashes: HashMap<String, Vec<talk::StashEntry>>,
    next_stash_id: u64,
    stash_menu: Option<talk::StashMenu>,
    history_popover: Option<talk::HistoryPopover>,
    permission_menu: Option<permission::PermissionMenu>,
    sheet: Option<sheet::Open>,
    dragged_over: Option<String>,
    cards_drawn: RefCell<BTreeMap<attn_client::TileKey, Option<El>>>,
    rules: rules::Rules,
    covered: bool,
    reading: Option<String>,
    pressing: Option<String>,
    sought: Option<question::Sought>,
    revision: u64,
}

impl Tiles {
    fn stash_of(&self, profile: &str) -> &[talk::StashEntry] {
        self.stashes.get(profile).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn clear_overlays(&mut self) {
        if self.stash_menu.take().is_some()
            || self.history_popover.take().is_some()
            || self.permission_menu.take().is_some()
            || self.sheet.take().is_some()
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

type ChipRead = (
    Option<ChipSaid>,
    Option<failure::Failure>,
    Option<failure::Failure>,
);

pub(crate) type Reads<'a> = (
    u64,
    u64,
    (Option<i64>, Option<i64>),
    bool,
    (u64, u64, Vec<ChipRead>),
    Option<(&'a str, Vec<rune::edit::Caret>)>,
);

pub(crate) fn reads(state: &State) -> Reads<'_> {
    let chats = &state.window.desk.chats;
    let ticking = state_line::working_tick(state, state.window.now_ms);
    let connected = state.facts.connection == attn_client::Connection::Connected;
    (
        chats.revision,
        state.readings.revision,
        (
            ticking,
            state_line::week_changes(state, state.window.now_ms),
        ),
        connected,
        (
            state.window.accounts.revision,
            state.logos.revision(),
            chips(state)
                .into_iter()
                .map(|chip| {
                    (
                        chip.words.map(|words| words.said().clone()),
                        chip.failure,
                        chip.warning,
                    )
                })
                .collect(),
        ),
        chats
            .talks
            .iter()
            .find(|(_, talk)| talk.draft.focused)
            .map(|(session, talk)| (session.as_str(), talk.draft.carets())),
    )
}

#[derive(Default)]
struct Tile {
    chat: Option<Arc<Chat>>,
    items: Vec<Item>,
    answers_shown: HashSet<String>,
    cards_draw: BTreeMap<String, bool>,
    /// attn could not save the chat, so what its log says of a working run may be over.
    failed: bool,
    live: LiveCalls,
    generation: u64,
    open: HashSet<String>,
    on: Option<String>,
    tall: HashSet<String>,
    shown_whole: HashSet<String>,
    viewport: Option<(u32, u32)>,
    viewport_h: f32,
    viewport_top_y: f32,
    away_from_bottom: bool,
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
    /// How wide the chat is with its tree beside it.
    width: Option<f32>,
    tree: tree::Reading,
    /// The place whose messages the screen shows, unless they are those of the chat's latest.
    landed: Option<i64>,
    lit: Option<question::Lit>,
}

/// The calls and heading-only thoughts a working chat made since its last message or run start.
/// They stay out of the list while the live line is closed.
#[derive(Default)]
struct LiveCalls {
    open: bool,
    from: usize,
    thoughts_from: usize,
    count: usize,
    failed: usize,
    thoughts: usize,
    latest_thought: Option<Said>,
    current: Option<Arc<Row>>,
}

impl LiveCalls {
    fn of(chat: &Chat, works: bool, open: bool) -> LiveCalls {
        if !works {
            return LiveCalls {
                open,
                from: usize::MAX,
                thoughts_from: usize::MAX,
                ..LiveCalls::default()
            };
        }
        let calls_from = live_from(chat);
        let thoughts_from = live_thoughts_from(chat, calls_from);
        let mut live = LiveCalls {
            open,
            from: calls_from,
            thoughts_from,
            ..LiveCalls::default()
        };
        let start = live.from.min(live.thoughts_from);
        if start == usize::MAX {
            return live;
        }
        let mut prev_stub: Option<&Arc<Row>> = None;
        let mut last_stub: Option<&Arc<Row>> = None;
        for (i, row) in chat.shown().enumerate().skip(start) {
            match row.kind() {
                Some(RowKind::Call) if i >= live.from && !in_background(chat, row) => {
                    let status = field_str(row.value(), "status");
                    let runs = |row: &Row| field_str(row.value(), "status") == Some("running");
                    live.count += 1;
                    live.failed += usize::from(status == Some("failed"));
                    if status == Some("running") || !live.current.as_deref().is_some_and(runs) {
                        live.current = Some(row.clone());
                    }
                }
                Some(RowKind::Reasoning) if i >= live.thoughts_from => {
                    if folds_into_live_line(chat, row) {
                        live.thoughts += 1;
                        prev_stub = last_stub;
                        last_stub = Some(row);
                    } else if !field_str(row.value(), "text")
                        .unwrap_or_default()
                        .trim()
                        .is_empty()
                    {
                        prev_stub = None;
                        last_stub = None;
                    }
                }
                _ => {}
            }
        }
        live.latest_thought = last_stub
            .and_then(|row| rows::live_thought(row, is_streaming_thought(chat, row)))
            .or_else(|| {
                prev_stub.and_then(|row| rows::live_thought(row, is_streaming_thought(chat, row)))
            });
        live
    }

    fn folds_at(&self, i: usize, chat: &Chat, row: &Row) -> bool {
        match row.kind() {
            Some(RowKind::Call) => i >= self.from && folds_into_live_line(chat, row),
            Some(RowKind::Reasoning) => i >= self.thoughts_from && folds_into_live_line(chat, row),
            _ => false,
        }
    }
}

fn is_bots_own(chat: &Chat) -> bool {
    (chat.state()).is_some_and(|state| state.get("bot").and_then(Value::as_bool) == Some(true))
}

/// Where the rows since a working chat's last message start.
fn live_from(chat: &Chat) -> usize {
    if chat.looked().is_some() {
        return chat.shown().count();
    }
    chat.shown()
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

fn in_background(chat: &Chat, row: &Row) -> bool {
    state_line::background_tasks(chat)
        .iter()
        .any(|task| field_str(task, "call") == Some(row.id()))
}

fn live_thoughts_from(chat: &Chat, calls_from: usize) -> usize {
    if chat.looked().is_some() {
        return chat.shown().count();
    }
    let Some(run_entry) = chat
        .state()
        .and_then(|state| state.pointer("/stopTarget/entry")?.as_i64())
        .filter(|&entry| entry > 0)
    else {
        return calls_from;
    };
    chat.shown()
        .position(|row| {
            row.value()
                .get("entry")
                .or_else(|| row.value().get("from"))
                .and_then(Value::as_i64)
                .is_some_and(|entry| entry >= run_entry)
        })
        .unwrap_or_else(|| chat.shown().count())
}

pub(super) fn is_streaming_thought(chat: &Chat, row: &Row) -> bool {
    if row.kind() != Some(RowKind::Reasoning) {
        return false;
    }
    match row.value().get("streaming").and_then(Value::as_bool) {
        Some(streaming) => streaming,
        None => {
            chat.looked().is_none()
                && talk::working(chat)
                && chat.rows().last().is_some_and(|last| last.id() == row.id())
        }
    }
}

fn folds_into_live_line(chat: &Chat, row: &Row) -> bool {
    match row.kind() {
        Some(RowKind::Call) => {
            !in_background(chat, row)
                && !row.waits()
                && !row.holds_rows()
                && !approval::made_rules(row.value())
                && approval::held_back(row.value()).is_none()
        }
        Some(RowKind::Reasoning) => rows::is_heading_only_thought(
            field_str(row.value(), "text").unwrap_or_default(),
            is_streaming_thought(chat, row),
        ),
        _ => false,
    }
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
    /// The emoji that the bot put on the answer that the card shows.
    reaction: Option<String>,
}

impl Item {
    fn of(key: String, row: &Arc<Row>) -> Item {
        Item {
            key,
            row: row.clone(),
            revision: 0,
            within: None,
            repeat: 1,
            combined_ms: row.value().get("ms").and_then(Value::as_f64),
            gap: RowGap::None,
            user_run: UserRun::default(),
            reaction: None,
        }
    }

    /// Whether the row is a message that the person sent.
    fn starts_turn(&self) -> bool {
        self.row.kind() == Some(RowKind::User)
    }

    fn opens(&self) -> bool {
        failure::ends_on_card(&self.row) || rows::opens(&self.row)
    }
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
    if prev == Some(RowKind::Assistant) && next == Some(RowKind::Card) {
        return RowGap::ToItsCard;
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
            shown_whole: kept.shown_whole,
            ..Tile::default()
        }
    }

    fn snapshot(&self) -> Remembered {
        Remembered {
            open: self.open.clone(),
            selected: self.row().map(str::to_owned),
            shown_whole: self.shown_whole.clone(),
        }
    }

    pub(super) fn is_open(&self, key: &str, row: &Row) -> bool {
        row.holds_waiting() || self.open.contains(key)
    }

    fn follow(
        &mut self,
        session: &str,
        chat: Option<&Arc<Chat>>,
        answers_shown: HashSet<String>,
        failed: bool,
    ) -> bool {
        let same = match (&self.chat, chat) {
            (Some(held), Some(chat)) => Arc::ptr_eq(held, chat),
            (None, None) => true,
            _ => false,
        } && self.answers_shown == answers_shown
            && self.failed == failed;
        if !same {
            self.failed = failed;
            self.answers_shown = answers_shown;
            self.chat = chat.cloned();
            self.read(session);
        }
        !same
    }

    /// Whether the tile shows that the chat works.
    pub(super) fn works(&self, chat: &Chat) -> bool {
        !self.failed && talk::working(chat)
    }

    pub(super) fn row(&self) -> Option<&str> {
        self.on.as_deref()
    }

    fn work_rows_needing_unfold(&self) -> Vec<String> {
        let Some(chat) = &self.chat else {
            return Vec::new();
        };
        (self.items.iter())
            .filter(|item| item.row.holds_rows() && self.is_open(&item.key, &item.row))
            .map(|item| &item.row)
            .filter(|row| chat.unfolded(row.id()).is_none() || chat.outdated(row))
            .map(|row| row.id().to_owned())
            .collect()
    }

    fn read(&mut self, session: &str) {
        let Some(chat) = self.chat.clone() else {
            self.generation += 1;
            self.items.clear();
            self.live = LiveCalls::default();
            self.waiting.clear();
            return;
        };
        let chat = &*chat;
        let live = LiveCalls::of(
            chat,
            self.works(chat) && !is_bots_own(chat),
            self.open.contains(&live_key(session)),
        );
        let held: HashMap<&str, &Item> = self
            .items
            .iter()
            .map(|item| (item.key.as_str(), item))
            .collect();
        let mut revisions = self.revisions;
        let mut raw: Vec<Item> = Vec::with_capacity(self.items.len().max(64));
        let mut reactions: HashMap<&str, &str> = HashMap::new();
        let works = self.works(chat);
        let is_stop_notice = |row: &Row| {
            row.kind() == Some(RowKind::Notice)
                && field_str(row.value(), "event") == Some("interrupted")
                && row.id().starts_with("stop/")
        };
        let hidden_stops: HashSet<&str> = if chat.shown().any(|row| is_stop_notice(row)) {
            let mut hidden = HashSet::new();
            let mut next_outcome: Option<&str> = None;
            let mut seen_stop_in_run = false;
            for row in chat.shown_raw().rev() {
                if row.kind() == Some(RowKind::End) {
                    next_outcome = field_str(row.value(), "outcome");
                    seen_stop_in_run = false;
                } else if field_str(row.value(), "_tag") == Some("turn") {
                    next_outcome = Some("answered");
                    seen_stop_in_run = false;
                } else if is_stop_notice(row) {
                    let suppress = match next_outcome {
                        None => works || seen_stop_in_run,
                        Some("failed" | "cut_short") => true,
                        Some(_) => seen_stop_in_run,
                    };
                    if suppress {
                        hidden.insert(row.id());
                    } else {
                        seen_stop_in_run = true;
                    }
                }
            }
            hidden
        } else {
            HashSet::new()
        };
        for (i, row) in chat.shown().enumerate() {
            if row.kind().is_none() || !live.open && live.folds_at(i, chat, row) {
                continue;
            }
            if row.kind() == Some(RowKind::Notice)
                && (row.id().starts_with("stay/") || hidden_stops.contains(row.id()))
            {
                continue;
            }
            let answers = field_str(row.value(), "ask");
            if let Some(ask) = answers.filter(|ask| self.answers_shown.contains(*ask)) {
                reactions.extend(field_str(row.value(), "reaction").map(|emoji| (ask, emoji)));
                continue;
            }
            let id = row.id();
            let mut key = String::with_capacity(6 + session.len() + id.len());
            key.push_str("chat.");
            key.push_str(session);
            key.push('.');
            key.push_str(id);
            let item = Item::of(key, row);
            self.lay_out(chat, item, &mut raw);
        }
        let len = raw.len();
        for i in 0..len {
            let kind = raw[i].row.kind();
            if kind == Some(RowKind::User) {
                let above = i > 0 && raw[i - 1].starts_turn();
                let below = raw.get(i + 1).is_some_and(Item::starts_turn);
                raw[i].user_run = UserRun { above, below };
            }
            raw[i].gap = match raw.get(i + 1) {
                Some(next) => gap_between(kind, next.row.kind()),
                None => RowGap::None,
            };
        }
        for item in &mut raw {
            let reaction = cards::ask_of(&item.row).and_then(|ask| reactions.get(ask));
            item.reaction = reaction.map(|emoji| (*emoji).to_owned());
            item.revision = match held.get(item.key.as_str()) {
                Some(old)
                    if Arc::ptr_eq(&old.row, &item.row)
                        && old.repeat == item.repeat
                        && old.combined_ms.map(f64::to_bits)
                            == item.combined_ms.map(f64::to_bits)
                        && old.gap == item.gap
                        && old.user_run == item.user_run
                        && old.reaction == item.reaction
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

    /// Adds `item` to the rows and, while it is open, what it holds.
    fn lay_out(&self, chat: &Chat, item: Item, rows: &mut Vec<Item>) {
        let (key, row) = (item.key.clone(), item.row.clone());
        rows.push(item);
        let unfolded = (row.holds_rows() && self.is_open(&key, &row))
            .then(|| chat.unfolded(row.id()))
            .flatten();
        for inner in unfolded.into_iter().flat_map(|unfolded| unfolded.rows()) {
            let laid = Item::of(format!("{key}/{}", inner.id()), inner);
            if let Some(prev) = rows.last_mut()
                && prev.within.as_deref() == Some(key.as_str())
                && same_repeatable_call(&prev.row, inner)
            {
                prev.repeat += 1;
                if let Some(ms) = laid.combined_ms {
                    prev.combined_ms = Some(prev.combined_ms.unwrap_or(0.0) + ms);
                }
                continue;
            }
            rows.push(Item {
                within: Some(key.clone()),
                ..laid
            });
        }
    }

    fn at(&self, key: &str) -> Option<usize> {
        self.items.iter().position(|item| item.key == key)
    }
}

fn estimate(items: &[Item]) -> f32 {
    if items.is_empty() {
        return TYPICAL_LINE;
    }
    let total: f32 = items.iter().map(typical).sum();
    total / items.len() as f32
}

fn typical(item: &Item) -> f32 {
    match item.row.kind() {
        Some(RowKind::User) => 36.0,
        Some(RowKind::Assistant) => 45.0,
        Some(RowKind::End) if failure::ends_on_card(&item.row) => 24.0,
        Some(RowKind::Attn | RowKind::Call | RowKind::Work | RowKind::Reasoning) => 24.0,
        _ => TYPICAL_LINE,
    }
}

/// Whether the chat works on a message of the person, also when it has said something about it.
/// It does not in a run that attn started, until the person writes in it.
fn reply_to_come(chat: &Chat, tile: &Tile) -> bool {
    let persons = |said: &Value| {
        said.get("from").is_none()
            && said.pointer("/author/id").and_then(Value::as_str) != Some("attn")
    };
    let state = chat.state();
    let queued = || {
        let inbox = state.and_then(|state| state.get("inbox")?.as_array());
        inbox.into_iter().flatten().any(persons)
    };
    let in_open_run = || {
        let began = state.and_then(|state| state.pointer("/stopTarget/entry")?.as_i64());
        let newest = (chat.rows().rev())
            .find(|row| row.kind() == Some(RowKind::User) && persons(row.value()))
            .and_then(|row| row.value().get("entry")?.as_i64());
        began.zip(newest).is_some_and(|(began, said)| said >= began)
    };
    talk::working(chat) && !approval::waits(tile) && (in_open_run() || queued())
}

fn bot_of<'a>(facts: &'a attn_client::Facts, session: &str) -> Option<&'a attn_protocol::Bot> {
    let session = facts.sessions.iter().find(|s| s.id.as_str() == session)?;
    crate::sidebar::bots::bot_for_session(facts, session)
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
    let shown: Vec<String> = crate::desktop::terminal_panes(&state.facts, &state.window)
        .into_iter()
        .filter(|pane| {
            pane.is_chat()
                && crate::launch_tile::launch_of(&state.facts, &pane.session_id).is_none()
        })
        .map(|pane| pane.session_id.clone())
        .collect();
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
        let selected = &state.facts.profiles.selected;
        let copies = state.shared.draft_copies();
        chats.talks.retain(|talking, talk| {
            let open = sessions.iter().any(|s| {
                s.id.as_str() == talking.as_str()
                    && (s.profile_id.is_empty() || s.profile_id.as_str() == *selected)
            });
            if open {
                return true;
            }
            if talk.has_pending_sends() {
                if !talk.kept_in().is_empty() && talk.kept_in() != *selected {
                    talk.left_profile();
                }
                return true;
            }
            if talk.kept_in() == *selected {
                talk.chat_closed(copies, talking);
            }
            false
        });
    }
    let mut to_unfold: Vec<(String, String)> = Vec::new();
    let mut arrived: Vec<String> = Vec::new();
    for session in shown {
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
        let talk = chats.talks.entry(session.clone()).or_default();
        if talk.keeping.profile.is_empty()
            && let Some(profile) = state
                .facts
                .sessions
                .iter()
                .find(|s| s.id.as_str() == session.as_str())
                .map(|s| s.profile_id.as_str())
                .filter(|p| !p.is_empty())
        {
            talk.keeping.profile = profile.to_owned();
        }
        if let Some(chat) = state.facts.chats.get(&session) {
            talk.follow_place(chat);
            let showing = talk.showing();
            if chat.looked().map(attn_client::Looked::place) != showing {
                state.daemon.look_at(&session, showing);
            }
        }
        if !existed {
            let tile = chats
                .take_remembered(&session)
                .map(Tile::from_remembered)
                .unwrap_or_default();
            chats.tiles.insert(session.clone(), tile);
        }
        let tile = chats.tiles.get_mut(&session).expect("inserted above");
        let chat = state.facts.chats.get(&session);
        let answers_shown = chat.map_or_else(HashSet::new, |chat| {
            cards::answers_shown(
                &state.facts,
                &state.scripts,
                &session,
                chat,
                &mut tile.cards_draw,
            )
        });
        let failed = failure::kind_of(&state.facts, &session).is_some();
        if tile.follow(&session, chat, answers_shown, failed) {
            chats.revision += 1;
        }
        let landed = chat.and_then(|chat| match chat.looked() {
            Some(looked) if looked.arrived() => Some(looked.place()),
            Some(_) => tile.landed,
            None => None,
        });
        if std::mem::replace(&mut tile.landed, landed) != landed {
            arrived.push(session.clone());
        }
        for work_id in tile.work_rows_needing_unfold() {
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
    for session in arrived {
        if let Some(pane) = talk::pane_of(state, &session) {
            tx.scroll_to_bottom_instant(view_key(&pane));
            set_at_bottom(state, &session, true);
        }
    }
    if sheet::is_stale(state) {
        sheet::close(state, tx);
    }
    talk::follow(state, tx);
    let shown: Vec<String> = state.window.desk.chats.tiles.keys().cloned().collect();
    for session in &shown {
        tree::follow(state, session, tx);
        restore::ask(state, session, tx);
    }
    question::follow(state, tx);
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

/// Leaves the composer of the chat in `pane` for its rows, whose words the person selects and whose
/// keys they use, until the keyboard is given to a tile again or the composer takes it.
fn read(state: &mut State, pane: &str) {
    state.window.desk.chats.reading = Some(pane.to_owned());
}

pub(crate) fn stop_reading(state: &mut State) {
    state.window.desk.chats.reading = None;
}

pub(super) fn set_pressing(state: &mut State, pane: &str, pressing: bool, tx: &mut Tx) {
    if pressing {
        state.window.desk.chats.pressing = Some(pane.to_owned());
    } else {
        if state.window.desk.chats.pressing.as_deref() == Some(pane) {
            state.window.desk.chats.pressing = None;
        }
        if tx.text_selection().is_some() || tx.virtual_document_selection().is_some() {
            read(state, pane);
        }
    }
}

/// Puts a keyboard that nothing on screen has into the composer of the chat tile holding it, unless
/// the person reads the chat or has a call to answer.
pub(crate) fn write_when_held(state: &mut State, tx: &mut Tx) -> bool {
    let left = {
        let holder = state.window.keyboard.as_ref();
        let reading = state.window.desk.chats.reading.as_deref();
        reading.is_some_and(|pane| holder.is_none_or(|holder| holder.pane != pane))
    };
    if left {
        stop_reading(state);
    }
    if tx.focused().is_some()
        || !matches!(
            crate::focus::active(state, tx),
            crate::focus::ActiveFocus::Tile(_)
        )
        || crate::visibility::covered(state, tx).tiles
    {
        return false;
    }
    let Some((session, pane)) = held(state) else {
        return false;
    };
    let chats = &state.window.desk.chats;
    if chats.reading.is_some()
        || chats.pressing.as_deref() == Some(pane.as_str())
        || chats.tiles.get(&session).is_none_or(approval::waits)
        || !composer_mounted(state, &session)
    {
        return false;
    }
    tx.focus_and_reveal(talk::composer_key(&pane), false);
    true
}

pub(crate) fn follow_clock(state: &mut State) -> bool {
    let now_ms = state.wall_ms();
    state.window.now_ms = now_ms;
    talk::follow_clock(state, now_ms)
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

pub(super) fn scroll_to_end(pane: &str, tx: &mut Tx) {
    tx.scroll_to_bottom(view_key(pane));
}

fn view_key(pane: &str) -> String {
    format!("tile.{pane}.chat")
}

/// The row after the last one, where a bot's reply will come.
const REPLY_DOTS: &str = "reply_dots";

fn list_key(pane: &str) -> String {
    format!("tile.{pane}.chat.rows")
}

pub(crate) fn body(
    tiles: &Tiles,
    (holder, session, held): (&Holder, &str, bool),
    (facts, chip): (&attn_client::Facts, Option<&Chip>),
    pictures: &crate::markdown::images::Pictures,
    (now_ms, still): (i64, bool),
    t: &Tokens,
) -> El {
    let pane = holder.pane.as_str();
    let chat = facts.chats.get(session);
    let (Some(chat), Some(tile), Some(talk)) = (
        chat.filter(|chat| chat.held()),
        tiles.tiles.get(session),
        tiles.talks.get(session),
    ) else {
        let (said, ink) = match chat.map(|chat| chat.live()) {
            Some(Live::Ended(why)) => (format!("This chat can't be shown: {why}"), t.error),
            _ => ("Opening the chat…".to_owned(), t.text_tertiary),
        };
        return col()
            .w_full()
            .h_full()
            .center()
            .child(words(said, Type::Body, ink));
    };
    let owned_session = session.to_owned();
    let owned_pane = pane.to_owned();
    let keyed = owned_session.clone();
    let doc_ctx = Rc::new(rows::DocContext::for_session(facts, session));
    let bot = bot_of(facts, session);
    let dots = bot.is_some() && chat.looked().is_none() && reply_to_come(chat, tile);
    let list = attn_ui::blocks::chat_rows(list_key(pane))
        .growth(GrowthSpec::default())
        .virtual_rows(
            tile.items.len() + usize::from(dots),
            tile.estimate,
            move |s: &State, i| {
                let item = s
                    .window
                    .desk
                    .chats
                    .tiles
                    .get(&keyed)
                    .and_then(|tile| tile.items.get(i));
                Cow::Borrowed(item.map_or(REPLY_DOTS, |item| item.key.as_str()))
            },
            {
                let t = *t;
                move |s: &State, i| rows::build(s, &owned_pane, &owned_session, i, &doc_ctx, &t)
            },
        )
        .virtual_rows_version(2 * tile.generation + u64::from(dots))
        .on_visible_rows({
            let session = session.to_owned();
            move |s: &mut State, range| cards::seen(s, &session, range)
        });
    let live_card = (chat.looked().is_none())
        .then(|| {
            let of = (pane, session, bot.is_some());
            state_line::live_card(of, chat, tile, (now_ms, still), t)
        })
        .flatten();
    let failure = chip.and_then(|chip| chip.failure.as_ref());
    let nothing_said = (tile.items.iter()).all(|item| {
        failed_run::continued(&item.row)
            || failure.is_none() && failed_run::did_not_start(&item.row)
    });
    let at_rest = live_card.is_none() && !talk::working(chat) && chat.looked().is_none();
    let empty_bot = (nothing_said && at_rest)
        .then_some(bot)
        .flatten()
        .map(|bot| {
            let bot_id = bot.id.clone();
            let bot_session = session.to_owned();
            let no_instructions = bot.instructions.trim().is_empty();
            attn_ui::blocks::Stack::apart()
                .key(format!("tile.{pane}.bot.empty"))
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .center()
                .child(attn_ui::blocks::monogram(
                    &bot.name,
                    attn_ui::blocks::MonogramSize::Large,
                    t,
                ))
                .child(words(bot.name.clone(), Type::PageTitle, t.text_primary).single_line())
                .children(no_instructions.then(|| {
                    words(
                        format!("Tell {} what it is for.", bot.name),
                        Type::Body,
                        t.text_secondary,
                    )
                    .wrap()
                }))
                .children(no_instructions.then(|| {
                    El::from(
                        attn_ui::system::Button::new("Or write instructions")
                            .look(attn_ui::system::Look::Quiet)
                            .size(attn_ui::system::Size::Regular)
                            .on_press(move |state: &mut State, tx: &mut Tx| {
                                talk::clear_refused(state, &bot_session);
                                if let Err(why) =
                                    crate::sidebar::bots::open_page(state, &bot_id, None, tx)
                                {
                                    talk::refuse(state, &bot_session, why, "");
                                    state.tick(tx);
                                }
                            })
                            .build(t)
                            .key(format!("tile.{pane}.bot.write_instructions")),
                    )
                }))
        });
    let failed_start = failure.and_then(|failure| failure.alone(chat, (pane, session), tiles, t));
    let unread = (chat.looked().filter(|looked| looked.failed())).map(|looked| {
        let (session, place) = (session.to_owned(), looked.place());
        let again = place::act(
            format!("tile.{pane}.chat.unread.again"),
            "Try again",
            attn_ui::system::Look::Plain,
            t,
            move |state, tx| {
                state.daemon.look_at(&session, Some(place));
                state.tick(tx);
            },
        );
        chat_unread("This branch could not be read.".to_owned(), again, t)
    });
    let failed_start = unread.or(failed_start);
    let card_shown = failed_start.is_some() || failure.is_some_and(|failure| failure.in_view(tile));
    let (in_place_of_rows, below_rows) = match tile.items.is_empty() {
        true => (failed_start.or(empty_bot), None),
        false => (failed_start, empty_bot),
    };
    let bottom_session = session.to_owned();
    let read_holder = holder.clone();
    let press_pane = holder.pane.clone();
    let rows =
        attn_ui::system::holds_keys(col().key(view_key(pane)).role("log").label("Chat"), held)
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .items_center()
            .scroll(ScrollSpec { stick_bottom: true })
            .on_at_bottom_if(move |state: &mut State, at: bool| {
                set_at_bottom(state, &bottom_session, at)
            })
            .on_press_within(move |state: &mut State, tx: &mut Tx| {
                if tx.focused().is_none() && state.window.keyboard.as_ref() == Some(&read_holder) {
                    read(state, &read_holder.pane);
                }
            })
            .on_background_press(|_: &mut State, tx: &mut Tx| tx.live_only())
            .on_pressing_change(move |state: &mut State, pressing: bool, tx: &mut Tx| {
                set_pressing(state, &press_pane, pressing, tx);
            })
            .child(list)
            .children(below_rows);
    let rows = match tile.row() {
        Some(item) => rows.active_descendant(item.to_owned()),
        None => rows,
    }
    .scroll_bar_styled(attn_ui::document_scroll_bar(t));
    let measure_session = session.to_owned();
    let minimap_layer = minimap::build(pane, session, tile, t);
    let scroll_pill = tile.away_from_bottom.then(|| {
        let pane_s = pane.to_owned();
        let pill = chat_scroll_to_end(format!("tile.{pane}.chat.scroll_to_end"), t)
            .on_press(move |_: &mut State, tx: &mut Tx| scroll_to_end(&pane_s, tx));
        row()
            .pin(Some(0.0), None, Some(0.0), Some(12.0))
            .justify_center()
            .child(pill)
    });
    let stage = col()
        .key(format!("tile.{pane}.chat.stage"))
        .w_full()
        .grow(1.0)
        .flex_basis_frac(1.0 / 3.0)
        .shrink()
        .min_h(0.0)
        .on_layout_tx(move |state: &mut State, [_, y, w, h], tx: &mut Tx| {
            record_viewport(state, &measure_session, y, w, h, tx)
        })
        .child(in_place_of_rows.unwrap_or(rows))
        .children(minimap_layer)
        .children(scroll_pill);
    let bar = state_line::offline_bar(pane, chat, facts, t).or_else(|| {
        let failure = chip
            .and_then(|chip| chip.warning.as_ref())
            .or_else(|| failure.filter(|_| !card_shown))?;
        Some(failure.bar((pane, session), failure.is_open(tile, session), t))
    });
    let pick_bar = chip
        .and_then(|chip| chip.pick_failure.as_ref())
        .map(|failure| failure.pick_bar((pane, session), failure.is_open(tile, session), t));
    let tree = tree::view(tiles, chat, (pane, session), t);
    let beside = if tree.is_some() { CHAT_TREE_WIDTH } else { 0.0 };
    let whole = (tile.width).is_none_or(|width| width - beside >= CHAT_WEEK_WHOLE);
    let meters = [
        state_line::context_meter(pane, chat, t),
        state_line::week_meter(pane, chat, (now_ms, whole), t),
    ]
    .map(|meter| meter.filter(|_| bot.is_none()));
    let bot_name = bot.map(|b| b.name.as_str());
    let chat_column = col()
        .key(format!("tile.{pane}.chat.body"))
        .h_full()
        .grow(1.0)
        .w(0.0)
        .min_w(0.0)
        .fill(t.bg_tile)
        .child(stage)
        .child(talk::dock(
            (pane, session),
            chat,
            talk,
            (tiles, tiles.stash_of(&facts.profiles.selected), pictures),
            (chip, bar, live_card, meters),
            (
                place::panel(facts, tiles, (pane, session), chat, talk, t),
                pick_bar,
                bot_name,
                still,
            ),
            t,
        ));
    let measured = session.to_owned();
    let body = row()
        .key(format!("tile.{pane}.chat.beside"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .on_layout_tx(move |state: &mut State, [_, _, w, _], tx: &mut Tx| {
            record_width(state, &measured, w, tx)
        });
    let body = match tile.covered_by_its_tree() {
        true => body.child(chat_column).children(tree),
        false => body.children(tree).child(chat_column),
    };
    files::drop_zone(
        body,
        (holder.clone(), session),
        tiles.dragged_over.as_deref() == Some(session),
        t,
    )
}

pub(crate) fn opening(state: &State, session: &str) -> bool {
    (state.facts.chats.get(session))
        .is_none_or(|chat| !chat.held() && !matches!(chat.live(), Live::Ended(_)))
}

/// What a chat's composer shows that is worked out from more than the chat: the words of its
/// model, and the failure the chat stands on.
pub(crate) struct Chip {
    pub(crate) session: String,
    words: Option<ChipWords>,
    failure: Option<failure::Failure>,
    pick_failure: Option<failure::Failure>,
    warning: Option<failure::Failure>,
}

pub(crate) fn shows_its_model(state: &State, session: &str) -> bool {
    bot_of(&state.facts, session).is_none()
}

pub(crate) fn chips(state: &State) -> Vec<Chip> {
    (state.window.desk.chats.tiles.keys())
        .map(|session| Chip {
            session: session.clone(),
            words: shows_its_model(state, session)
                .then(|| crate::settings::route::chip_words_of(state, &talk::model_target(session)))
                .flatten(),
            failure: failure::standing(state, session),
            pick_failure: failure::pick(state, session),
            warning: failure::warning(state, session),
        })
        .collect()
}

pub(crate) fn composer_mounted(state: &State, session: &str) -> bool {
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
    if tile.viewport == Some(next) {
        tx.live_only();
        return;
    }
    tile.viewport = Some(next);
    chats.revision += 1;
}

fn record_width(state: &mut State, session: &str, width: f32, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    let tile = chats.tiles.get_mut(session);
    match tile.filter(|tile| tile.width != Some(width)) {
        Some(tile) => {
            tile.width = Some(width);
            chats.revision += 1;
        }
        None => tx.live_only(),
    }
}

/// Notes whether what `key` names is too `tall` to show whole at first.
pub(super) fn record_tall(state: &mut State, session: &str, key: &str, tall: bool, tx: &mut Tx) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        tx.live_only();
        return;
    };
    let changed = if tall {
        tile.tall.insert(key.to_owned())
    } else {
        tile.tall.remove(key)
    };
    if !changed {
        tx.live_only();
        return;
    }
    chats.revision += 1;
}

pub(super) fn toggle_fold(state: &mut State, session: &str, key: &str) {
    let chats = &mut state.window.desk.chats;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    if !tile.shown_whole.remove(key) {
        tile.shown_whole.insert(key.to_owned());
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
    (pane.is_chat() && !state.window.asks.stands_over(&pane.session_id))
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

pub(crate) fn clear_refused_all(state: &mut State) {
    talk::clear_all_refused(state);
}

pub(crate) fn compact(state: &mut State, session: &attn_protocol::SessionID, tx: &mut Tx) {
    talk::compact(state, session.as_str(), tx);
}

pub(crate) fn overlays(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let chats = &state.window.desk.chats;
    if let Some(pop) = &chats.history_popover {
        layers.push(talk::history_popover_overlay(state, pop, t));
    }
    if let Some(menu) = &chats.permission_menu {
        permission::overlay(state, menu, t, layers);
    }
    if let Some(open) = &chats.sheet {
        sheet::overlay(state, open, t, layers);
    }
    talk::slash_overlays(state, t, layers);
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
    talk.type_from_outside_the_composer(text);
    state.window.desk.chats.revision += 1;
    tx.focus_and_reveal(talk::composer_key(&pane), false);
    state.tick(tx);
    true
}

pub(crate) fn paste_attached(
    state: &mut State,
    (session, pane): (&str, &str),
    content: &rune::ClipboardContent,
    tx: &mut Tx,
) -> bool {
    attach_files(state, (session, pane), content, tx)
        || attach_picture(state, (session, pane), content, tx)
}

pub(crate) fn paste_files(
    state: &mut State,
    content: &rune::ClipboardContent,
    tx: &mut Tx,
) -> bool {
    !crate::held_shell::focused(tx.focused())
        && held(state)
            .is_some_and(|(session, pane)| attach_files(state, (&session, &pane), content, tx))
}

pub(crate) fn paste_picture(
    state: &mut State,
    content: &rune::ClipboardContent,
    tx: &mut Tx,
) -> bool {
    !crate::held_shell::focused(tx.focused())
        && held(state)
            .is_some_and(|(session, pane)| attach_picture(state, (&session, &pane), content, tx))
}

fn attach_files(
    state: &mut State,
    (session, pane): (&str, &str),
    content: &rune::ClipboardContent,
    tx: &mut Tx,
) -> bool {
    if content.files().is_empty() {
        return false;
    }
    leave_stash_menu(state, session, pane);
    files::add(state, session, content.files());
    tx.focus_and_reveal(talk::composer_key(pane), false);
    state.tick(tx);
    true
}

fn attach_picture(
    state: &mut State,
    (session, pane): (&str, &str),
    content: &rune::ClipboardContent,
    tx: &mut Tx,
) -> bool {
    if !content.text().is_empty() {
        return false;
    }
    let Some(image) = content.image() else {
        return false;
    };
    leave_stash_menu(state, session, pane);
    pictures::add(state, session, image, tx);
    tx.focus_and_reveal(talk::composer_key(pane), false);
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
        read(state, &pane);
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
    let Some(step) = read_of(state, &view, writing, ev, tx) else {
        return false;
    };
    let again = place::escaped_before(state, &session);
    if !matches!(step, Read::Write(_)) {
        read(state, &pane);
    }
    if matches!(step, Read::Leave) {
        let chat = state.facts.chats.get(&session);
        let tile = state.window.desk.chats.tiles.get(&session);
        let working = chat.zip(tile).is_some_and(|(chat, tile)| tile.works(chat));
        let stopping = chat.is_some_and(|chat| talk::stopping(chat));
        if (!working || stopping)
            && (talk::close_refused(state, &session, tx)
                || failure::close_pick(state, &session, tx))
        {
            state.tick(tx);
            return true;
        }
        if place::back_to_latest(state, (&pane, &session), tx) {
            return true;
        }
    }
    let chats = &mut state.window.desk.chats;
    chats.revision += 1;
    let Some(tile) = chats.tiles.get_mut(&session) else {
        return false;
    };
    let last = tile.items.len().checked_sub(1);
    let at = tile.row().and_then(|key| tile.at(key));
    let to = match step {
        Read::Pending => return true,
        Read::Leave => {
            if tile.on.take().is_some() {
                place::escaped(state, (&pane, &session), false, tx);
                return true;
            }
            let chat = state.facts.chats.get(&session);
            let working = chat.is_some_and(|chat| tile.works(chat));
            let stopping = chat.is_some_and(|chat| talk::stopping(chat));
            if working && !stopping {
                talk::stop(state, &session, tx);
                return true;
            }
            if talk::close_refused(state, &session, tx)
                || failure::close_pick(state, &session, tx)
                || failure::close_failure(state, &session, tx)
            {
                state.tick(tx);
                return true;
            }
            return tree::close(state, (&pane, &session), tx)
                || place::escaped(state, (&pane, &session), again, tx);
        }
        Read::Write(typed) => {
            let talk = chats.talks.entry(session.clone()).or_default();
            talk.writing = true;
            talk.history_nav = None;
            talk.type_from_outside_the_composer(&typed);
            tx.focus_and_reveal(talk::composer_key(&pane), false);
            state.tick(tx);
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
        Read::Turn(dir) => turn_target(tile, at, dir),
        Read::First => (last.is_some()).then_some(0),
        Read::Last => {
            tile.on = last
                .and_then(|i| tile.items.get(i))
                .map(|item| item.key.clone());
            tx.scroll_to_bottom_instant(view);
            return true;
        }
        Read::Step(by) => match (at, last) {
            (_, None) => None,
            (None, Some(last)) => Some(last),
            (Some(at), Some(last)) => Some(at.saturating_add_signed(by).min(last)),
        },
    };
    if let Some(item) = to.and_then(|i| tile.items.get(i)) {
        tile.on = Some(item.key.clone());
        crate::scroll::row_into_view(view_key(&pane), item.key.clone(), tx);
    }
    true
}

fn turn_target(tile: &Tile, at: Option<usize>, dir: isize) -> Option<usize> {
    let turns: Vec<usize> = tile
        .items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.starts_turn())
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
    tile.on = Some(row_key.to_owned());
    tile.minimap_hover = None;
    chats.revision += 1;
    crate::scroll::row_into_view(view_key(pane), row_key.to_owned(), tx);
}

pub(crate) fn toggle(state: &mut State, session: &str, key: &str) {
    let tile = state.window.desk.chats.tiles.get_mut(session);
    if let Some(tile) = tile.filter(|tile| tile.at(key).is_some()) {
        tile.on = Some(key.to_owned());
    }
    fold_or_unfold(state, session, key);
}

pub(super) fn fold_or_unfold(state: &mut State, session: &str, key: &str) {
    let chats = &mut state.window.desk.chats;
    chats.revision += 1;
    let Some(tile) = chats.tiles.get_mut(session) else {
        return;
    };
    let Some(item) = tile.at(key).and_then(|i| tile.items.get(i)).cloned() else {
        return;
    };
    if !item.opens() || item.row.holds_waiting() {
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
    if tile.row().is_some_and(|on| tile.at(on).is_none()) {
        tile.on = None;
    }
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
    crate::scroll::row_into_view(view_key(pane), work_key.to_owned(), tx);
}
