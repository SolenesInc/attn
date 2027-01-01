mod found;
mod mark;
pub(crate) mod query;
pub(crate) mod reopen;
mod supervisor_closes;
mod view;

use std::collections::HashMap;

use attn_protocol::session_id::short;
use attn_protocol::{
    KeptConversationKeepMessage, SessionID, SessionLedgerEntry, SessionLedgerFacets,
    SessionListResultMessage, SetSettingMessage,
};
use rune::{TextEdit, Tx};

use crate::State;
use crate::action::Action;
use crate::harness::catalog::TERMINAL;
use crate::requests::Answer;
use crate::said::Conversation;
use crate::shell::Layer;
use query::{Filters, ProfileChoice, Scope, Verdict, Window};
use reopen::Reopened;

pub(crate) use found::wanted_for;
pub(crate) use supervisor_closes::follow as follow_supervisor_closes;
pub(crate) use view::{refused, row_menu, said_row, view};

mod conversations;

pub(crate) use conversations::{amount, date};
pub(crate) mod worktrees;

/// Rows per page.
pub const PAGE: i64 = 50;

pub(crate) const LIST: &str = "ledger.list";
pub(crate) const QUERY: &str = "ledger.query.field";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Sessions,
    Worktrees,
    Conversations,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Sessions, Tab::Worktrees, Tab::Conversations];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Sessions => "Sessions",
            Tab::Worktrees => "Worktrees",
            Tab::Conversations => "Conversations",
        }
    }
}

/// A row of the Sessions tab. One session can have two: one for its name, and one for what was said in it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Chosen {
    Named(SessionID),
    Said(SessionID),
}

const SAID_ROW: &str = "said.";

impl Chosen {
    fn key(&self) -> String {
        match self {
            Chosen::Named(id) => id.to_string(),
            Chosen::Said(id) => format!("{SAID_ROW}{id}"),
        }
    }

    fn of_key(key: &str) -> Chosen {
        match key.strip_prefix(SAID_ROW) {
            Some(id) => Chosen::Said(SessionID::new(id)),
            None => Chosen::Named(SessionID::new(key)),
        }
    }

    fn session(&self) -> &SessionID {
        match self {
            Chosen::Named(id) | Chosen::Said(id) => id,
        }
    }
}

#[derive(Default)]
pub struct Ledger {
    pub tab: Tab,
    pub conversations: conversations::Kept,
    pub filters: Filters,
    pub query: TextEdit,
    named_with: Vec<(String, String)>,
    chosen_profile: Option<ProfileChoice>,
    read: Read,
    sought: Option<SessionLedgerEntry>,
    window: Option<Window>,
    omitted: i64,
    next_before: Option<String>,
    loading: bool,
    loading_more: bool,
    epoch: u64,
    seen_closes: u64,
    priced_with: String,
    pub selected: Option<Chosen>,
    pub menu: Option<Chosen>,
    found: found::Shown,
    /// What a Forget did, until the next key.
    told: Option<String>,
    attempts: HashMap<SessionID, Attempt>,
    keep_notes: HashMap<SessionID, Note>,
    seen_kept: u64,
    pub legend: bool,
    pub copied: Option<String>,
}

#[derive(Default)]
struct Read {
    filters: Option<Filters>,
    entries: Vec<SessionLedgerEntry>,
    facets: Option<SessionLedgerFacets>,
    error: Option<String>,
}

struct Attempt {
    closed_at: String,
    note: Option<Note>,
    verdict: Option<Verdict>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Note {
    Busy(String),
    Refused(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Verb {
    Focus,
    Reopen(attn_protocol::SessionReopenAction),
    Seed { id: String, title: String },
    ShowWorktree,
    Keep(bool),
    CloseSession,
    Forget,
}

impl Verb {
    pub fn label(&self) -> String {
        match self {
            Verb::Focus => "Focus".into(),
            Verb::Reopen(action) => query::action_label(action).into(),
            Verb::Seed { title, .. } => format!("Seed · {title}"),
            Verb::ShowWorktree => "Show worktree".into(),
            Verb::Keep(true) => "Keep conversation".into(),
            Verb::Keep(false) => "Unkeep".into(),
            Verb::CloseSession => "Close session".into(),
            Verb::Forget => "Forget…".into(),
        }
    }
}

pub(crate) fn is_open(state: &State) -> bool {
    state.window.layer() == Some(Layer::Ledger)
}

fn shows_sessions(state: &State) -> bool {
    is_open(state) && state.window.ledger.tab == Tab::Sessions
}

pub(crate) fn next_change(state: &State, now_ms: i64) -> Option<i64> {
    shows_sessions(state)
        .then(|| state.window.ledger.filters.next_move(now_ms))
        .flatten()
}

pub(crate) fn follow_clock(state: &mut State, tx: &mut Tx) {
    let ledger = &state.window.ledger;
    if shows_sessions(state) && ledger.filters.window(state.wall_ms()).ok() != ledger.window {
        read(state, tx);
    }
}

pub(crate) fn toggle(state: &mut State, tx: &mut Tx) {
    if is_open(state) {
        close(state, tx);
    } else {
        open(state, Tab::Sessions, tx);
    }
}

pub(crate) fn open_last(state: &mut State, tx: &mut Tx) {
    open(state, state.window.ledger.tab, tx);
}

pub(crate) fn open(state: &mut State, tab: Tab, tx: &mut Tx) {
    let filters = Filters::remembered(
        state
            .facts
            .settings
            .get(query::FILTERS_SETTING)
            .map(String::as_str),
    );
    state.window.profile.worktrees = worktrees::reset(state, None, None);
    open_on(state, tab, filters, Start::Filters, tx);
}

/// The Sessions tab with a search for what was said, on one of the conversations it finds.
pub(crate) fn open_search(
    state: &mut State,
    query: &str,
    conversation: Option<SessionID>,
    tx: &mut Tx,
) {
    state.window.profile.worktrees = worktrees::reset(state, None, None);
    let start = Start::Search {
        query: query.to_owned(),
        conversation,
    };
    open_on(state, Tab::Sessions, Filters::default(), start, tx);
    query_edited(state, tx);
}

pub(crate) fn poll(state: &mut State, now: f64, tx: &mut Tx) -> bool {
    shows_sessions(state) && found::poll(state, now, tx)
}

/// The Worktrees tab for one machine, the home when none is named, on the sought worktree.
pub(crate) fn open_worktrees(
    state: &mut State,
    machine: Option<String>,
    sought: Option<String>,
    query: &str,
    tx: &mut Tx,
) {
    let mut worktrees = worktrees::reset(state, machine, sought);
    worktrees.query = TextEdit::new(query);
    state.window.profile.worktrees = worktrees;
    open_on(
        state,
        Tab::Worktrees,
        Filters::default(),
        Start::Filters,
        tx,
    );
}

pub(crate) fn open_session(state: &mut State, entry: SessionLedgerEntry, tx: &mut Tx) {
    if state.window.tile.is_some() {
        let update = move |state: &mut State, tx: &mut Tx| open_session(state, entry, tx);
        crate::desktop::to_main(state, Box::new(update));
        crate::frame::raise_main();
        return;
    }
    state.window.profile.worktrees = worktrees::reset(state, None, None);
    let start = Start::Session(Box::new(entry));
    open_on(state, Tab::Sessions, Filters::default(), start, tx);
}

/// What the ledger opens on.
enum Start {
    Filters,
    Session(Box<SessionLedgerEntry>),
    Search {
        query: String,
        conversation: Option<SessionID>,
    },
}

fn open_on(state: &mut State, tab: Tab, filters: Filters, start: Start, tx: &mut Tx) {
    let named_with = profile_names(state);
    let chosen_profile = (!filters.profile_id.is_empty()).then(|| ProfileChoice {
        profile_id: filters.profile_id.clone(),
        name: named_with
            .iter()
            .find(|(id, _)| *id == filters.profile_id)
            .map(|(_, n)| n.clone())
            .unwrap_or_default(),
        deleted: false,
    });
    let epoch = state.window.ledger.epoch;
    let mut conversations = conversations::Kept::default();
    conversations.epoch = state.window.ledger.conversations.epoch;
    let (query, selected, sought) = match start {
        Start::Filters => (query::format(&filters, &named_with), None, None),
        Start::Session(entry) => (
            short(entry.id.as_str()).into_owned(),
            Some(Chosen::Named(entry.id.clone())),
            Some(*entry),
        ),
        Start::Search {
            query,
            conversation,
        } => (query, conversation.map(Chosen::Said), None),
    };
    state.window.ledger = Ledger {
        tab,
        conversations,
        seen_kept: state.facts.kept_conversations,
        query: TextEdit::new(query),
        selected,
        sought,
        filters,
        named_with,
        chosen_profile,
        epoch,
        seen_closes: state.facts.closes.seq,
        priced_with: pricing(state),
        ..Ledger::default()
    };
    state.window.open_layer(Layer::Ledger);
    tx.focus_and_reveal(LIST, false);
    read_tab(state, tx);
}

pub(crate) fn show_tab(state: &mut State, tab: Tab, tx: &mut Tx) {
    leave_for(state, tab, tx);
    match tab {
        Tab::Worktrees => worktrees::enter(state, None, tx),
        _ => read_tab(state, tx),
    }
}

fn leave_for(state: &mut State, tab: Tab, tx: &mut Tx) {
    let ledger = &mut state.window.ledger;
    ledger.tab = tab;
    ledger.menu = None;
    ledger.legend = false;
    ledger.conversations.leave();
    tx.focus_and_reveal(LIST, false);
    found::follow(state, tx);
}

fn show_worktree(state: &mut State, path: String, tx: &mut Tx) {
    leave_for(state, Tab::Worktrees, tx);
    worktrees::enter(state, Some(path), tx);
}

fn show_sessions_in(state: &mut State, path: &str, tx: &mut Tx) {
    show_tab(state, Tab::Sessions, tx);
    let ledger = &mut state.window.ledger;
    ledger.query = TextEdit::new(format!("dir:{path}"));
    ledger.selected = None;
    query_edited(state, tx);
}

pub(crate) fn step_tab(state: &mut State, by: isize, tx: &mut Tx) {
    let at = Tab::ALL
        .iter()
        .position(|t| *t == state.window.ledger.tab)
        .unwrap_or(0);
    let next = (at as isize + by).rem_euclid(Tab::ALL.len() as isize) as usize;
    show_tab(state, Tab::ALL[next], tx);
}

fn read_tab(state: &mut State, tx: &mut Tx) {
    match state.window.ledger.tab {
        Tab::Sessions => read(state, tx),
        Tab::Worktrees => worktrees::read(state, tx),
        Tab::Conversations => conversations::read(state, tx),
    }
}

pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    if !is_open(state) {
        return;
    }
    forget_reads(state);
    crate::focus::close_layer(state, Layer::Ledger, tx);
    found::follow(state, tx);
}

pub(crate) fn follow(state: &mut State, was_connected: bool, tx: &mut Tx) {
    if !is_open(state) {
        return;
    }
    let selected = state.facts.profiles.selected.clone();
    let connected = state.facts.connection == attn_client::Connection::Connected;
    let names = profile_names(state);
    let pricing = pricing(state);
    if !connected {
        forget_reads(state);
        let ledger = &mut state.window.ledger;
        ledger.loading = false;
        ledger.loading_more = false;
        ledger.seen_closes = state.facts.closes.seq;
        return;
    }
    let worktrees_unloaded =
        state.window.ledger.tab == Tab::Worktrees && state.window.profile.worktrees.seen.is_none();
    let ledger = &mut state.window.ledger;
    let mut reread = !was_connected
        || ledger.priced_with != pricing
        || ledger.seen_kept != state.facts.kept_conversations
        || worktrees_unloaded;
    ledger.seen_kept = state.facts.kept_conversations;
    ledger.priced_with = pricing;
    if ledger.named_with != names {
        let text = query::rename_profile_tokens(&ledger.query.text, &ledger.named_with, &names);
        if text != ledger.query.text {
            ledger.query = TextEdit::new(text);
        }
        ledger.named_with = names;
        reread = true;
    }
    let mut reread_said = reread;
    let closes = &state.facts.closes;
    match closes.since(ledger.seen_closes) {
        Some(new) => {
            if new
                .iter()
                .any(|entry| state.window.profile.said.holds(&entry.id))
            {
                reread_said = true;
            }
            for entry in new {
                take_close(ledger, entry.clone(), &selected);
            }
        }
        None => reread = true,
    }
    ledger.seen_closes = closes.seq;
    if reread {
        read_tab(state, tx);
    } else if state.window.ledger.tab == Tab::Worktrees {
        worktrees::follow(state, tx);
    }
    if reread_said {
        crate::said::again(state, tx);
    }
    found::follow(state, tx);
}

fn forget_reads(state: &mut State) {
    state.window.ledger.epoch += 1;
    state.window.ledger.conversations.epoch += 1;
    state.window.profile.worktrees.epoch += 1;
    state.window.profile.worktrees.log_epoch += 1;
    state
        .requests
        .cancel_slot(&crate::requests::SlotKey::LedgerWorktrees);
}

fn take_close(ledger: &mut Ledger, entry: SessionLedgerEntry, selected_profile: &str) {
    let holds = |window: &Window| ledger.filters.holds_close(&entry, window, selected_profile);
    let held = ledger.window.as_ref().is_some_and(holds);
    let leaves = ledger.filters.scope == Scope::Live || entry.agent == TERMINAL;
    let entries = &mut ledger.read.entries;
    match entries.iter().position(|row| row.id == entry.id) {
        Some(at) if leaves => {
            entries.remove(at);
        }
        Some(at) => entries[at] = entry,
        None if held && !leaves => entries.insert(0, entry),
        None => {}
    }
}

fn profile_names(state: &State) -> Vec<(String, String)> {
    state
        .facts
        .profiles
        .all
        .iter()
        .map(|p| (p.id.as_str().to_owned(), p.name.clone()))
        .collect()
}

fn pricing(state: &State) -> String {
    state
        .facts
        .settings
        .iter()
        .filter(|(k, _)| k.starts_with("session_cost."))
        .map(|(k, v)| format!("{k}={v}\n"))
        .collect()
}

fn read(state: &mut State, tx: &mut Tx) {
    let now_ms = state.wall_ms();
    let ledger = &mut state.window.ledger;
    ledger.epoch += 1;
    ledger.loading_more = false;
    ledger.next_before = None;
    ledger.omitted = 0;
    let filters = ledger.filters.clone();
    ledger.window = filters.window(now_ms).ok();
    found::follow(state, tx);
    state.tick(tx);
    let ledger = &mut state.window.ledger;
    let Some(request) = ledger.window.as_ref().map(|w| filters.request(w)) else {
        ledger.loading = false;
        return;
    };
    if ledger.read.filters.as_ref() == Some(&filters) {
        ledger.read.error = None;
    }
    if state.facts.connection != attn_client::Connection::Connected {
        ledger.loading = false;
        return;
    }
    ledger.loading = true;
    let epoch = ledger.epoch;
    state.ask(
        |request_id| attn_protocol::SessionListMessage {
            request_id: Some(request_id),
            limit: Some(PAGE),
            ..request
        },
        move |state, answer, tx: &mut Tx| {
            let ledger = &mut state.window.ledger;
            if ledger.epoch != epoch {
                return;
            }
            ledger.loading = false;
            let page = match answer {
                Answer::NotSent | Answer::Dropped => return,
                Answer::Reply(_) => answer.parse::<SessionListResultMessage>(),
            };
            match page.filter(|p| p.success).and_then(|p| p.result) {
                Some(result) => {
                    ledger.read = Read {
                        filters: Some(filters),
                        entries: result.entries,
                        facets: result.facets,
                        error: None,
                    };
                    ledger.omitted = result.omitted;
                    ledger.next_before = result.next_before;
                    ledger.hold_sought(&state.facts.profiles.selected);
                    query_edited(state, tx);
                }
                None => {
                    let why = answer_error(&answer, "Reading the session ledger failed");
                    if ledger.read.filters.as_ref() == Some(&filters) {
                        ledger.read.error = Some(why);
                    } else {
                        ledger.read = Read {
                            filters: Some(filters),
                            error: Some(why),
                            ..Read::default()
                        };
                    }
                }
            }
        },
        tx,
    );
}

fn answer_error(answer: &Answer, fallback: &str) -> String {
    match answer {
        Answer::Reply(reply) => reply.body["error"]
            .as_str()
            .filter(|e| !e.is_empty())
            .unwrap_or(fallback)
            .to_owned(),
        Answer::NotSent | Answer::Dropped => fallback.to_owned(),
    }
}

pub(crate) fn load_more(state: &mut State, tx: &mut Tx) {
    let ledger = &mut state.window.ledger;
    let Some(before) = ledger.next_before.clone() else {
        return;
    };
    if ledger.loading || ledger.loading_more {
        return;
    }
    let Some(window) = &ledger.window else {
        return;
    };
    let request = ledger.filters.request(window);
    ledger.loading_more = true;
    let epoch = ledger.epoch;
    state.ask(
        |request_id| attn_protocol::SessionListMessage {
            request_id: Some(request_id),
            limit: Some(PAGE),
            before: Some(before),
            ..request
        },
        move |state, answer, _: &mut Tx| {
            let ledger = &mut state.window.ledger;
            if ledger.epoch != epoch {
                return;
            }
            ledger.loading_more = false;
            match answer
                .parse::<SessionListResultMessage>()
                .filter(|p| p.success)
                .and_then(|p| p.result)
            {
                Some(result) => {
                    for entry in result.entries {
                        if !ledger.read.entries.iter().any(|e| e.id == entry.id) {
                            ledger.read.entries.push(entry);
                        }
                    }
                    ledger.omitted = result.omitted;
                    ledger.next_before = result.next_before;
                }
                None => {
                    ledger.read.error =
                        Some(answer_error(&answer, "Reading the session ledger failed"))
                }
            }
        },
        tx,
    );
}

pub(crate) fn query_edited(state: &mut State, tx: &mut Tx) {
    let ledger = &state.window.ledger;
    let facets = ledger.read_facets();
    let profiles =
        query::profile_choices(&ledger.named_with, facets, ledger.chosen_profile.as_ref());
    let parsed = query::parse(
        &ledger.query.text,
        facets,
        &profiles,
        &ledger.filters.repository,
        crate::said::is_on(state),
    );
    let next = query::applied(&ledger.filters, &parsed, facets.is_some());
    let chosen = profiles
        .iter()
        .find(|c| c.profile_id == next.profile_id)
        .cloned();
    set_filters(state, next, tx);
    if chosen.is_some() {
        state.window.ledger.chosen_profile = chosen;
    }
    found::follow(state, tx);
}

pub(crate) fn set_scope(state: &mut State, scope: Scope, tx: &mut Tx) {
    let filters = Filters {
        scope,
        ..state.window.ledger.filters.clone()
    };
    set_filters(state, filters, tx);
}

fn set_filters(state: &mut State, filters: Filters, tx: &mut Tx) {
    if state.window.ledger.filters == filters {
        return;
    }
    state.window.ledger.filters = filters;
    let _ = state.daemon.send(&SetSettingMessage {
        key: query::FILTERS_SETTING.into(),
        value: state.window.ledger.filters.setting(),
        ..SetSettingMessage::new()
    });
    read(state, tx);
}

impl Ledger {
    pub(crate) fn entries(&self) -> &[SessionLedgerEntry] {
        match &self.read.filters {
            Some(f) if *f == self.filters => &self.read.entries,
            _ => &[],
        }
    }

    fn hold_sought(&mut self, selected_profile: &str) {
        let (Some(entry), Some(window)) = (&self.sought, &self.window) else {
            return;
        };
        let held = self.read.entries.iter().any(|e| e.id == entry.id);
        if !held && self.filters.holds_close(entry, window, selected_profile) {
            self.read.entries.push(entry.clone());
        }
    }

    fn read_facets(&self) -> Option<&SessionLedgerFacets> {
        match &self.read.filters {
            Some(f) if *f == self.filters => self.read.facets.as_ref(),
            _ => None,
        }
    }

    pub(crate) fn note(&self, entry: &SessionLedgerEntry) -> Option<&Note> {
        self.keep_notes
            .get(&entry.id)
            .or_else(|| self.attempt(entry).and_then(|a| a.note.as_ref()))
    }

    pub(crate) fn verdict(&self, entry: &SessionLedgerEntry) -> Option<&Verdict> {
        self.attempt(entry).and_then(|a| a.verdict.as_ref())
    }

    fn attempt(&self, entry: &SessionLedgerEntry) -> Option<&Attempt> {
        self.attempts
            .get(&entry.id)
            .filter(|a| a.closed_at == entry.closed_at.clone().unwrap_or_default())
    }

    fn record(&mut self, entry: &SessionLedgerEntry, note: Option<Note>, verdict: Option<Verdict>) {
        let closed_at = entry.closed_at.clone().unwrap_or_default();
        let kept = self
            .attempts
            .remove(&entry.id)
            .filter(|a| a.closed_at == closed_at);
        let verdict = verdict.or_else(|| kept.and_then(|a| a.verdict));
        self.attempts.insert(
            entry.id.clone(),
            Attempt {
                closed_at,
                note,
                verdict,
            },
        );
    }

    pub(crate) fn empty_message(&self, now_ms: i64) -> String {
        if let Err(why) = self.filters.window(now_ms) {
            return why;
        }
        let read = (self.read.filters.as_ref() == Some(&self.filters)).then_some(&self.read);
        if let Some(error) = read.and_then(|r| r.error.clone()) {
            return error;
        }
        if self.loading && self.entries().is_empty() {
            return "Reading the ledger…".into();
        }
        if !self.entries().is_empty() {
            return "Nothing on this page matches the query.".into();
        }
        match self.filters.scope {
            Scope::Closed => "No closed sessions yet. Closing one records it here.".into(),
            Scope::Live => "No live sessions right now.".into(),
            Scope::All => "The ledger is empty.".into(),
        }
    }

    pub(crate) fn failed(&self, now_ms: i64) -> bool {
        self.filters.window(now_ms).is_err()
            || self.read.filters.as_ref() == Some(&self.filters) && self.read.error.is_some()
    }

    pub(crate) fn omitted(&self) -> i64 {
        if self.next_before.is_some() {
            self.omitted
        } else {
            0
        }
    }

    pub(crate) fn loading_more(&self) -> bool {
        self.loading_more
    }
}

pub(crate) struct Row<'a> {
    pub entry: &'a SessionLedgerEntry,
    pub title: String,
    pub live: bool,
    pub verbs: Vec<Verb>,
    pub said: Option<&'a Conversation>,
}

impl Row<'_> {
    pub fn chosen(&self) -> Chosen {
        match self.said {
            Some(_) => Chosen::Said(self.entry.id.clone()),
            None => Chosen::Named(self.entry.id.clone()),
        }
    }
}

pub(crate) fn rows(state: &State) -> Vec<Row<'_>> {
    let ledger = &state.window.ledger;
    let parsed = query::parse(&ledger.query.text, None, &[], "", crate::said::is_on(state));
    ledger
        .entries()
        .iter()
        .filter(|e| e.directory.is_within(&parsed.dir))
        .filter(|e| {
            let short = attn_protocol::session_id::short(e.id.as_str());
            query::matches_words(
                &[
                    &e.label,
                    e.id.as_str(),
                    &short,
                    &e.agent,
                    e.branch.as_deref().unwrap_or_default(),
                    e.directory.as_unverified_str(),
                    &e.profile_name,
                ],
                &parsed.words,
            )
        })
        .map(|entry| row(state, entry))
        .collect()
}

fn row<'a>(state: &State, entry: &'a SessionLedgerEntry) -> Row<'a> {
    let closed = query::is_closed(entry);
    let live = !closed && state.facts.sessions.iter().any(|s| s.id == entry.id);
    let ledger = &state.window.ledger;
    let mut verbs = Vec::new();
    if live {
        verbs.push(Verb::Focus);
    }
    if closed && !entry.profile_deleted.unwrap_or_default() {
        match ledger.verdict(entry) {
            Some(verdict) => verbs.extend(verdict.actions.iter().cloned().map(Verb::Reopen)),
            None => verbs.push(Verb::Reopen(attn_protocol::SessionReopenAction::Reopen)),
        }
    }
    if let Some(seed) = crate::garden::seeds(state).iter().find(|s| {
        s.tender
            .as_ref()
            .is_some_and(|t| t.session_id.as_ref() == Some(&entry.id))
    }) {
        verbs.push(Verb::Seed {
            id: seed.id.clone(),
            title: seed.title.clone(),
        });
    }
    let directory_missing = ledger
        .verdict(entry)
        .is_some_and(|v| v.directory_state == "missing");
    if entry.host.is_none() && entry.is_worktree.unwrap_or_default() && !directory_missing {
        verbs.push(Verb::ShowWorktree);
    }
    if keeps_conversation(&state.facts.harnesses, entry) {
        verbs.push(Verb::Keep(entry.conversation_pinned_at.is_none()));
    }
    let facts = &state.facts;
    let session = facts.sessions.iter().find(|s| s.id == entry.id);
    if live && session.is_some_and(|s| crate::sidebar::bots::is_worker(facts, s)) {
        verbs.push(Verb::CloseSession);
    }
    Row {
        entry,
        title: title(&state.facts, entry),
        live,
        verbs,
        said: None,
    }
}

pub(crate) fn title(facts: &attn_client::Facts, entry: &SessionLedgerEntry) -> String {
    let shell_name = facts
        .sessions
        .iter()
        .find(|s| s.id == entry.id && entry.agent == "shell")
        .map(|s| s.label.clone());
    let member = entry.member_key.as_ref().map(|key| {
        facts
            .crew
            .iter()
            .find(|m| &m.id == key)
            .map(|m| m.name.clone())
            .or_else(|| entry.member_name.clone())
            .unwrap_or_default()
    });
    let title = member
        .filter(|n| !n.is_empty())
        .or(shell_name)
        .unwrap_or_else(|| entry.label.clone());
    if title.is_empty() {
        "untitled session".into()
    } else {
        title
    }
}

pub(crate) fn keeps_conversation(
    harnesses: &[attn_protocol::Harness],
    entry: &SessionLedgerEntry,
) -> bool {
    entry.host.is_none()
        && crate::harness::catalog::options(harnesses, &entry.agent)
            .is_some_and(|o| o.keeps_conversations)
}

/// The rows that the keys walk: the sessions found by name, and then the conversations.
pub(crate) fn shown(state: &State) -> Vec<Row<'_>> {
    let mut rows = found::names(state, rows(state));
    rows.extend(found::conversations(state));
    rows
}

pub(crate) fn selected<'a>(state: &State, rows: &'a [Row<'a>]) -> Option<&'a Row<'a>> {
    let chosen = state.window.ledger.selected.as_ref();
    rows.iter()
        .find(|r| Some(&r.chosen()) == chosen)
        .or_else(|| rows.first())
}

fn keep_selection(state: &mut State) {
    let held: Vec<Chosen> = shown(state).iter().map(Row::chosen).collect();
    let searching = !state.window.profile.said.is_settled();
    let ledger = &mut state.window.ledger;
    let gone = |of: &Option<Chosen>| match of {
        Some(Chosen::Said(_)) if searching => false,
        Some(chosen) => !held.contains(chosen),
        None => false,
    };
    if gone(&ledger.selected) {
        ledger.selected = None;
    }
    if gone(&ledger.menu) {
        ledger.menu = None;
    }
}

pub(crate) fn select(state: &mut State, chosen: Chosen, tx: &mut Tx) {
    let ledger = &mut state.window.ledger;
    if ledger.selected.as_ref() != Some(&chosen) {
        ledger.menu = None;
    }
    ledger.selected = Some(chosen);
    found::follow_reader(state, tx);
}

pub(crate) fn step(state: &mut State, by: isize, tx: &mut Tx) {
    let rows: Vec<Chosen> = shown(state).iter().map(Row::chosen).collect();
    if rows.is_empty() {
        return;
    }
    let chosen = state.window.ledger.selected.as_ref();
    let current = chosen
        .and_then(|chosen| rows.iter().position(|row| row == chosen))
        .unwrap_or(0);
    let next = current.saturating_add_signed(by).min(rows.len() - 1);
    state.window.ledger.menu = None;
    select(state, rows[next].clone(), tx);
}

pub(crate) fn run(state: &mut State, row: &str, verb: Verb, tx: &mut Tx) {
    let chosen = Chosen::of_key(row);
    let named = state.window.ledger.entries().iter();
    let entry = named
        .chain(found::entries(state))
        .find(|e| &e.id == chosen.session())
        .cloned();
    let Some(entry) = entry else {
        return;
    };
    let ledger = &mut state.window.ledger;
    ledger.menu = None;
    let busy = match verb {
        Verb::Keep(_) => ledger.keep_notes.get(&entry.id),
        _ => ledger.attempt(&entry).and_then(|a| a.note.as_ref()),
    };
    let busy = matches!(busy, Some(Note::Busy(_)));
    select(state, chosen, tx);
    if busy {
        return;
    }
    match verb {
        Verb::Focus => {
            close(state, tx);
            crate::sidebar::open_agent(state, &entry.id, tx);
        }
        Verb::Seed { id, .. } => open_seed(state, id, tx),
        Verb::ShowWorktree => show_worktree(state, entry.directory.into_unverified_string(), tx),
        Verb::Keep(keep) => keep_conversation(state, entry.id, keep, tx),
        Verb::CloseSession => crate::sidebar::session_menu::close_session(state, &entry.id, tx),
        Verb::Forget => found::ask_to_forget(state, entry.id, tx),
        Verb::Reopen(action) => {
            state.window.ledger.keep_notes.remove(&entry.id);
            reopen(state, entry, action, tx)
        }
    }
}

pub(crate) fn open_seed(state: &mut State, id: String, tx: &mut Tx) {
    close(state, tx);
    crate::garden::open_tile(state, &id, tx);
}

fn keep_conversation(state: &mut State, id: SessionID, keep: bool, tx: &mut Tx) {
    state
        .window
        .ledger
        .keep_notes
        .insert(id.clone(), Note::Busy("changing conversation pin…".into()));
    let session_id = format!("session:{id}");
    state.ask(
        |request_id| KeptConversationKeepMessage {
            request_id: Some(request_id),
            session_id,
            keep,
            ..KeptConversationKeepMessage::new()
        },
        move |state, answer, _| {
            let notes = &mut state.window.ledger.keep_notes;
            match answer.outcome() {
                Ok(_) => notes.remove(&id),
                Err(why) => notes.insert(id, Note::Refused(why)),
            };
        },
        tx,
    );
}

pub(crate) fn run_nth(state: &mut State, chosen: &Chosen, index: usize, tx: &mut Tx) {
    let verb = shown(state)
        .iter()
        .find(|r| &r.chosen() == chosen)
        .and_then(|r| r.verbs.get(index).cloned());
    if let Some(verb) = verb {
        run(state, &chosen.key(), verb, tx);
    }
}

pub(crate) fn resuming(state: &State, entry: &SessionLedgerEntry) -> bool {
    matches!(state.window.ledger.note(entry), Some(Note::Busy(_)))
}

pub(crate) fn resume(
    state: &mut State,
    entry: SessionLedgerEntry,
    action: attn_protocol::SessionReopenAction,
    tx: &mut Tx,
) {
    if !resuming(state, &entry) {
        reopen(state, entry, action, tx);
    }
}

pub(crate) fn resume_session(state: &mut State, session: &SessionID, tx: &mut Tx) {
    let entry = state
        .facts
        .closes
        .recent
        .iter()
        .rev()
        .find(|e| &e.id == session)
        .cloned();
    let Some(entry) = entry else {
        reopen::ask(
            state,
            session.clone(),
            attn_protocol::SessionReopenAction::Reopen,
            |state, answer, tx| match answer {
                Reopened::Shown(session) => {
                    crate::dispatch(state, Action::OpenAgent { session }, tx);
                }
                Reopened::Refused { why, .. } => state.window.notify(why, tx),
            },
            tx,
        );
        return;
    };
    resume(state, entry, attn_protocol::SessionReopenAction::Reopen, tx);
}

fn reopen(
    state: &mut State,
    entry: SessionLedgerEntry,
    action: attn_protocol::SessionReopenAction,
    tx: &mut Tx,
) {
    state
        .window
        .ledger
        .record(&entry, Some(Note::Busy("reopening…".into())), None);
    let session = entry.id.clone();
    reopen::ask(
        state,
        session,
        action,
        move |state, answer, tx| match answer {
            Reopened::Shown(session) => {
                state.window.ledger.record(&entry, None, None);
                if is_open(state) {
                    close(state, tx);
                }
                if crate::desktop::header_pop::is_on(state, session.as_str()) {
                    crate::shell::uncover_tiles(state, tx);
                }
                crate::desktop::header_pop::close_of(state, session.as_str());
                crate::dispatch(state, Action::OpenAgent { session }, tx);
            }
            Reopened::Refused { why, verdict } => {
                let note = Note::Refused(why.clone());
                state.window.ledger.record(&entry, Some(note), verdict);
                if is_open(state) {
                    read(state, tx);
                } else if !crate::desktop::header_pop::is_on(state, entry.id.as_str()) {
                    state.window.notify(why, tx);
                }
            }
        },
        tx,
    );
}

pub(crate) fn copy(state: &mut State, text: String, tx: &mut Tx) {
    tx.copy(text.clone());
    state.window.ledger.copied = Some(text);
}
