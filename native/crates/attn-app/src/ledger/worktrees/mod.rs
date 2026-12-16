//! The Worktrees list: every worktree the daemon tracks, what its sweep decided, and the way to
//! keep, delete or visit one; and the worktrees already removed.

mod view;

use std::collections::HashMap;

use attn_client::{Reply, WorktreePush};
use attn_protocol::{
    DeleteWorktreeMessage, DeleteWorktreeResultMessage, SavedWorktree, Worktree,
    WorktreeDiscardMessage, WorktreeDiscardResultEvent, WorktreeKeepMessage,
    WorktreeKeepResultEvent, WorktreeListMessage, WorktreeListResultEvent, WorktreeRefreshMessage,
    WorktreeRemovalDecision, WorktreeRemovalPreview, WorktreeRemovalPreviewMessage,
    WorktreeRemovalPreviewProgress, WorktreeRemovalPreviewProgressEvent,
    WorktreeRemovalPreviewResultEvent, WorktreeRepository, WorktreeRestoreMessage,
    WorktreeRestoreResultEvent, WorktreeSavedLoss, WorktreeSweepEntry, WorktreeSweepLogMessage,
    WorktreeSweepLogResultEvent, WorktreeUnsavedPreview,
};
use rune::{TextEdit, Tx};

use super::Note;
use super::query::{base_name, matches_words};
use crate::State;
use crate::requests::Answer;

pub(crate) use view::{back_out, inspector, list, panel_key, row_menu, status, toolbar};

/// How many removals Removed reads when it opens.
const SWEEP_LOG_PAGE: i64 = 100;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Active,
    Removed,
}

impl Scope {
    pub const ALL: [Scope; 2] = [Scope::Active, Scope::Removed];

    pub fn label(self) -> &'static str {
        match self {
            Scope::Active => "Active",
            Scope::Removed => "Removed",
        }
    }
}

#[derive(Default)]
pub struct Worktrees {
    pub scope: Scope,
    pub query: TextEdit,
    registry: Option<Registry>,
    sweep_log: Vec<WorktreeSweepEntry>,
    error: Option<String>,
    /// Rise with every read, so an answer to an earlier one is dropped.
    pub(super) epoch: u64,
    pub(super) log_epoch: u64,
    /// The last of `Facts::worktrees` the list took in.
    seen: u64,
    pub selected: Option<String>,
    pub menu: Option<String>,
    /// The unfinished changes each refused delete would save, which a delete with its token saves.
    unsaved: HashMap<String, WorktreeUnsavedPreview>,
    /// What discarding each saved worktree would lose, which a discard with its token discards.
    losses: HashMap<String, WorktreeSavedLoss>,
    notes: HashMap<String, Note>,
    refresh: Option<Refresh>,
    preview: Option<Preview>,
}

struct Registry {
    worktrees: Vec<Worktree>,
    repositories: Vec<WorktreeRepository>,
    saved: Vec<SavedWorktree>,
}

/// The last cleanup preview asked of the daemon.
pub(crate) enum Preview {
    Reading {
        request_id: String,
        progress: Option<WorktreeRemovalPreviewProgress>,
    },
    Read(WorktreeRemovalPreview),
    Failed(String),
}

/// A row of Active: a worktree on disk, or one saved in its repository's Git.
#[derive(Clone, Copy)]
pub(crate) enum Row<'a> {
    Live(&'a Worktree),
    Saved(&'a SavedWorktree),
}

const SAVED: &str = "saved:";

pub(crate) fn saved_key(path: &str) -> String {
    format!("{SAVED}{path}")
}

impl Row<'_> {
    pub(crate) fn key(&self) -> String {
        match self {
            Row::Live(w) => w.path.clone(),
            Row::Saved(s) => saved_key(&s.path),
        }
    }

    pub(crate) fn main_repo(&self) -> &str {
        match self {
            Row::Live(w) => &w.main_repo,
            Row::Saved(s) => &s.main_repo,
        }
    }
}

/// The last background refresh asked of the daemon.
pub(crate) enum Refresh {
    Asked(i64),
    Refused(String),
}

/// A worktree's actions, first the one Enter runs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verb {
    Keep(bool),
    SessionsHere,
    GoTo { id: String, name: String },
    Delete,
    SaveAndDelete,
    Restore,
    FinishRemoval,
    Discard,
    DiscardNow,
    ShowCheckout { path: String },
}

impl Verb {
    pub fn label(&self) -> String {
        match self {
            Verb::Keep(true) => "Keep".into(),
            Verb::Keep(false) => "Unpin".into(),
            Verb::SessionsHere => "Sessions here".into(),
            Verb::GoTo { name, .. } => format!("Go to {name}"),
            Verb::Delete => "Delete".into(),
            Verb::SaveAndDelete => "Save changes and delete".into(),
            Verb::Restore => "Restore".into(),
            Verb::FinishRemoval => "Finish removal".into(),
            Verb::Discard => "Discard…".into(),
            Verb::DiscardNow => "Discard for good".into(),
            Verb::ShowCheckout { path } => format!("Show {}", base_name(path)),
        }
    }
}

impl Worktrees {
    pub(crate) fn note(&self, key: &str) -> Option<&Note> {
        self.notes.get(key)
    }

    pub(crate) fn unsaved(&self, path: &str) -> Option<&WorktreeUnsavedPreview> {
        self.unsaved.get(path)
    }

    pub(crate) fn loss(&self, path: &str) -> Option<&WorktreeSavedLoss> {
        self.losses.get(path)
    }

    pub(crate) fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }

    /// What the last preview decided for the worktree at `path`.
    pub(crate) fn decision(&self, path: &str) -> Option<&WorktreeRemovalDecision> {
        match &self.preview {
            Some(Preview::Read(read)) => read.decisions.iter().find(|d| d.path == path),
            _ => None,
        }
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn refresh(&self) -> Option<&Refresh> {
        self.refresh.as_ref()
    }

    pub(crate) fn loaded(&self) -> bool {
        self.registry.is_some()
    }

    pub(crate) fn all(&self) -> &[Worktree] {
        self.registry.as_ref().map_or(&[], |r| &r.worktrees)
    }

    pub(crate) fn saved(&self) -> &[SavedWorktree] {
        self.registry.as_ref().map_or(&[], |r| &r.saved)
    }

    pub(crate) fn sweep_log(&self) -> &[WorktreeSweepEntry] {
        &self.sweep_log
    }

    pub(crate) fn integration(&self, main_repo: &str) -> Option<&str> {
        self.registry
            .iter()
            .flat_map(|r| &r.repositories)
            .find(|r| r.main_repo == main_repo)
            .and_then(|r| r.integration_branch.as_deref())
    }
}

/// A live session working in a worktree.
pub(crate) struct LiveSession {
    pub id: String,
    pub name: String,
}

pub(crate) fn live_sessions(state: &State, path: &str) -> Vec<LiveSession> {
    let inside = format!("{path}/");
    state
        .facts
        .sessions
        .iter()
        .filter(|s| s.directory == path || s.directory.starts_with(&inside))
        .map(|s| LiveSession {
            id: s.id.clone(),
            name: crate::sidebar::model::display_name(s, &state.facts.harnesses),
        })
        .collect()
}

pub(crate) fn refreshing(state: &State, path: &str) -> bool {
    state.facts.git_running.values().any(|p| p == path)
}

/// A row's verbs: a worktree's, or what the profile may do with a saved one.
pub(crate) fn row_verbs(state: &State, row: Row) -> Vec<Verb> {
    match row {
        Row::Live(w) => verbs(state, w),
        Row::Saved(s) => saved_verbs(&state.window.ledger.worktrees, s),
    }
}

pub(crate) fn saved_verbs(ledger: &Worktrees, saved: &SavedWorktree) -> Vec<Verb> {
    let Some(recovery) = &saved.recovery else {
        return Vec::new();
    };
    let open = recovery
        .occupied_by
        .iter()
        .map(|path| Verb::ShowCheckout { path: path.clone() });
    let actions = recovery
        .actions
        .iter()
        .filter_map(|action| match action.as_str() {
            "restore" => Some(Verb::Restore),
            "finish_removal" => Some(Verb::FinishRemoval),
            "discard" if ledger.losses.contains_key(&saved.path) => Some(Verb::DiscardNow),
            "discard" => Some(Verb::Discard),
            _ => None,
        });
    actions.chain(open).collect()
}

pub(crate) fn verbs(state: &State, worktree: &Worktree) -> Vec<Verb> {
    let ledger = &state.window.ledger.worktrees;
    let flagged = |id: &str| {
        state
            .facts
            .sessions
            .iter()
            .any(|s| s.id == id && s.priority.unwrap_or_default())
    };
    let mut verbs = vec![
        Verb::Keep(!worktree.pinned.unwrap_or_default()),
        Verb::SessionsHere,
    ];
    verbs.extend(
        live_sessions(state, &worktree.path)
            .into_iter()
            .map(|s| Verb::GoTo {
                name: if flagged(&s.id) {
                    format!("{} · priority", s.name)
                } else {
                    s.name
                },
                id: s.id,
            }),
    );
    verbs.push(if ledger.unsaved.contains_key(&worktree.path) {
        Verb::SaveAndDelete
    } else {
        Verb::Delete
    });
    verbs
}

struct Parsed {
    repo: String,
    words: Vec<String>,
}

fn parse(text: &str) -> Parsed {
    let mut parsed = Parsed {
        repo: String::new(),
        words: Vec::new(),
    };
    for token in text.split_whitespace() {
        let lower = token.to_lowercase();
        match lower.strip_prefix("repo:") {
            Some(repo) => parsed.repo = repo.to_owned(),
            None => parsed.words.push(lower),
        }
    }
    parsed
}

impl Parsed {
    fn repo_matches(&self, main_repo: &str) -> bool {
        self.repo.is_empty()
            || base_name(main_repo).to_lowercase() == self.repo
            || main_repo.to_lowercase() == self.repo
    }
}

/// The worktrees the typed query leaves, by repository, then path, each repository's saved
/// worktrees after the rest.
pub(crate) fn active_rows(state: &State) -> Vec<Row<'_>> {
    let ledger = &state.window.ledger.worktrees;
    let parsed = parse(&ledger.query.text);
    let live = ledger
        .all()
        .iter()
        .filter(|w| parsed.repo_matches(&w.main_repo))
        .filter(|w| {
            let pinned = if w.pinned.unwrap_or_default() {
                "kept pinned"
            } else {
                ""
            };
            matches_words(
                &[
                    &w.path,
                    &w.branch,
                    w.sweep_status.as_deref().unwrap_or_default(),
                    w.merged_signal.as_deref().unwrap_or_default(),
                    pinned,
                ],
                &parsed.words,
            )
        })
        .map(Row::Live);
    let saved = ledger
        .saved()
        .iter()
        .filter(|s| parsed.repo_matches(&s.main_repo))
        .filter(|s| matches_words(&[&s.path, &s.branch, "saved", &s.phase], &parsed.words))
        .map(Row::Saved);
    let mut rows: Vec<Row> = live.chain(saved).collect();
    rows.sort_by(|a, b| {
        let order = |r: &Row| {
            (
                r.main_repo().to_owned(),
                matches!(r, Row::Saved(_)),
                r.key(),
            )
        };
        order(a).cmp(&order(b))
    });
    rows
}

/// The removals the typed query leaves, by repository, then newest first.
pub(crate) fn removed_rows(state: &State) -> Vec<&WorktreeSweepEntry> {
    let ledger = &state.window.ledger.worktrees;
    let parsed = parse(&ledger.query.text);
    let mut rows: Vec<&WorktreeSweepEntry> = ledger
        .sweep_log
        .iter()
        .filter(|e| parsed.repo_matches(&e.main_repo))
        .filter(|e| {
            matches_words(
                &[
                    &e.path,
                    e.branch.as_deref().unwrap_or_default(),
                    &e.action,
                    e.reason.as_deref().unwrap_or_default(),
                ],
                &parsed.words,
            )
        })
        .collect();
    rows.sort_by(|a, b| a.main_repo.cmp(&b.main_repo).then(b.at.cmp(&a.at)));
    rows
}

/// The keys of the shown rows, in list order: worktree paths, or removal ids.
fn row_keys(state: &State) -> Vec<String> {
    match state.window.ledger.worktrees.scope {
        Scope::Active => active_rows(state).iter().map(Row::key).collect(),
        Scope::Removed => removed_rows(state).iter().map(|e| e.id.clone()).collect(),
    }
}

/// The row the inspector reads and the keys act on: the one chosen, or the first.
pub(crate) fn selected_key(state: &State) -> Option<String> {
    let keys = row_keys(state);
    let chosen = state.window.ledger.worktrees.selected.as_ref();
    chosen
        .filter(|k| keys.contains(k))
        .cloned()
        .or_else(|| keys.into_iter().next())
}

/// Shows the list afresh, on `path` when a session asked to see its worktree.
pub(crate) fn enter(state: &mut State, path: Option<String>, tx: &mut Tx) {
    let ledger = &mut state.window.ledger.worktrees;
    *ledger = ledger.reset(path);
    read(state, tx);
}

impl Worktrees {
    /// The list as it shows afresh: the rows last read, a preview still reading and the rows
    /// still waiting on the daemon stay until they answer; the selection, query, scope and the
    /// other notes start over.
    pub(super) fn reset(&mut self, selected: Option<String>) -> Worktrees {
        let mut notes = std::mem::take(&mut self.notes);
        notes.retain(|_, note| matches!(note, Note::Busy(_)));
        Worktrees {
            registry: self.registry.take(),
            preview: self
                .preview
                .take()
                .filter(|p| matches!(p, Preview::Reading { .. })),
            notes,
            epoch: self.epoch,
            log_epoch: self.log_epoch,
            selected,
            ..Worktrees::default()
        }
    }
}

/// Reads the registry, and the removals while Removed shows.
pub(crate) fn read(state: &mut State, tx: &mut Tx) {
    let ledger = &mut state.window.ledger.worktrees;
    ledger.epoch += 1;
    ledger.seen = state.facts.worktrees.seq;
    let epoch = ledger.epoch;
    state.ask(
        |request_id| WorktreeListMessage {
            request_id: Some(request_id),
            ..WorktreeListMessage::new()
        },
        move |state, answer, _| {
            let ledger = &mut state.window.ledger.worktrees;
            if ledger.epoch != epoch || matches!(answer, Answer::NotSent | Answer::Dropped) {
                return;
            }
            let reply = answer.parse::<WorktreeListResultEvent>();
            match reply.filter(|r| r.success) {
                Some(reply) => {
                    let result = reply.worktree_list_result;
                    ledger.registry = Some(Registry {
                        worktrees: result.worktrees,
                        repositories: result.repositories,
                        saved: result.saved.unwrap_or_default(),
                    });
                    ledger.error = None;
                }
                None => {
                    ledger.error = Some(super::answer_error(&answer, "Reading worktrees failed"))
                }
            }
            keep_selection(state);
        },
        tx,
    );
    if state.window.ledger.worktrees.scope == Scope::Removed {
        read_sweep_log(state, tx);
    }
}

fn read_sweep_log(state: &mut State, tx: &mut Tx) {
    let ledger = &mut state.window.ledger.worktrees;
    ledger.log_epoch += 1;
    let epoch = ledger.log_epoch;
    state.ask(
        |request_id| WorktreeSweepLogMessage {
            request_id: Some(request_id),
            limit: Some(SWEEP_LOG_PAGE),
            ..WorktreeSweepLogMessage::new()
        },
        move |state, answer, _| {
            let ledger = &mut state.window.ledger.worktrees;
            if ledger.log_epoch != epoch || matches!(answer, Answer::NotSent | Answer::Dropped) {
                return;
            }
            match answer
                .parse::<WorktreeSweepLogResultEvent>()
                .filter(|r| r.success)
            {
                Some(reply) => ledger.sweep_log = reply.worktree_sweep_log_result.entries,
                None => {
                    ledger.error = Some(super::answer_error(
                        &answer,
                        "Reading removed worktrees failed",
                    ))
                }
            }
            keep_selection(state);
        },
        tx,
    );
}

/// Takes in the worktrees the daemon pushed since the list last looked, or reads the list again
/// when it missed some.
pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let pushes = state.facts.worktrees.clone();
    let ledger = &mut state.window.ledger.worktrees;
    if pushes.seq == ledger.seen {
        return;
    }
    let Some(news) = pushes.since(ledger.seen) else {
        read(state, tx);
        return;
    };
    ledger.seen = pushes.seq;
    let mut removed = false;
    for push in news {
        match push {
            WorktreePush::Observed(worktree) => {
                if let Some(registry) = &mut ledger.registry {
                    match registry
                        .worktrees
                        .iter_mut()
                        .find(|w| w.path == worktree.path)
                    {
                        Some(row) => *row = worktree.clone(),
                        None => registry.worktrees.push(worktree.clone()),
                    }
                }
            }
            WorktreePush::Swept(entry) => {
                if let Some(registry) = &mut ledger.registry {
                    registry.worktrees.retain(|w| w.path != entry.path);
                }
                ledger.sweep_log.retain(|e| e.id != entry.id);
                ledger.sweep_log.insert(0, entry.clone());
                ledger.sweep_log.truncate(attn_client::SWEEPS_KEPT);
                ledger.unsaved.remove(&entry.path);
                removed = true;
            }
        }
    }
    if removed {
        read(state, tx);
    }
    keep_selection(state);
}

fn keep_selection(state: &mut State) {
    let keys = row_keys(state);
    let ledger = &mut state.window.ledger.worktrees;
    if ledger.menu.as_ref().is_some_and(|k| !keys.contains(k)) {
        ledger.menu = None;
    }
}

pub(crate) fn set_scope(state: &mut State, scope: Scope, tx: &mut Tx) {
    let ledger = &mut state.window.ledger.worktrees;
    if ledger.scope == scope {
        return;
    }
    ledger.scope = scope;
    ledger.selected = None;
    ledger.menu = None;
    if scope == Scope::Removed {
        read_sweep_log(state, tx);
    }
}

pub(crate) fn query_edited(state: &mut State) {
    keep_selection(state);
}

pub(crate) fn select(state: &mut State, key: &str) {
    let ledger = &mut state.window.ledger.worktrees;
    if ledger.selected.as_deref() != Some(key) {
        ledger.menu = None;
    }
    ledger.selected = Some(key.to_owned());
}

/// Moves the selection `by` rows, stopping at either end.
pub(crate) fn step(state: &mut State, by: isize) {
    let keys = row_keys(state);
    if keys.is_empty() {
        return;
    }
    let current = selected_key(state)
        .and_then(|s| keys.iter().position(|k| *k == s))
        .unwrap_or(0);
    let next = current.saturating_add_signed(by).min(keys.len() - 1);
    select(state, &keys[next]);
}

fn worktree(state: &State, path: &str) -> Option<Worktree> {
    state
        .window
        .ledger
        .worktrees
        .all()
        .iter()
        .find(|w| w.path == path)
        .cloned()
}

/// Runs the row's verb at `index`, its first for Enter.
pub(crate) fn run_nth(state: &mut State, key: &str, index: usize, tx: &mut Tx) {
    let verb = active_rows(state)
        .into_iter()
        .find(|r| r.key() == key)
        .and_then(|r| row_verbs(state, r).get(index).cloned());
    if let Some(verb) = verb {
        run(state, key, verb, tx);
    }
}

pub(crate) fn run(state: &mut State, key: &str, verb: Verb, tx: &mut Tx) {
    let ledger = &mut state.window.ledger.worktrees;
    ledger.selected = Some(key.to_owned());
    ledger.menu = None;
    if matches!(ledger.notes.get(key), Some(Note::Busy(_))) {
        return;
    }
    let path = key.strip_prefix(SAVED).unwrap_or(key).to_owned();
    match verb {
        Verb::SessionsHere => super::show_sessions_in(state, &path, tx),
        Verb::GoTo { id, .. } => {
            super::close(state, tx);
            crate::sidebar::open_agent(state, &id, tx);
        }
        Verb::Keep(keep) => {
            if let Some(worktree) = worktree(state, &path) {
                keep_worktree(state, worktree, keep, tx);
            }
        }
        Verb::Delete | Verb::FinishRemoval => delete(state, key.to_owned(), path, None, tx),
        Verb::SaveAndDelete => {
            let token = ledger.unsaved.get(&path).map(|u| u.token.clone());
            delete(state, key.to_owned(), path, token, tx);
        }
        Verb::Restore => restore(state, key.to_owned(), path, tx),
        Verb::Discard => discard(state, key.to_owned(), path, None, tx),
        Verb::DiscardNow => {
            let token = ledger.losses.get(&path).map(|l| l.token.clone());
            discard(state, key.to_owned(), path, token, tx);
        }
        Verb::ShowCheckout { path } => select(state, &path),
    }
}

fn keep_worktree(state: &mut State, worktree: Worktree, keep: bool, tx: &mut Tx) {
    let path = worktree.path;
    let words = if keep { "keeping…" } else { "releasing…" };
    let notes = &mut state.window.ledger.worktrees.notes;
    notes.insert(path.clone(), Note::Busy(words.into()));
    let asked = path.clone();
    state.ask(
        |request_id| WorktreeKeepMessage {
            request_id: Some(request_id),
            path: asked,
            keep,
            ..WorktreeKeepMessage::new()
        },
        move |state, answer, _| {
            let updated = answer
                .parse::<WorktreeKeepResultEvent>()
                .filter(|r| r.success)
                .and_then(|r| r.worktrees)
                .and_then(|w| w.into_iter().next());
            let ledger = &mut state.window.ledger.worktrees;
            match updated {
                Some(updated) => {
                    ledger.notes.remove(&path);
                    ledger.error = None;
                    if let Some(row) = ledger
                        .registry
                        .as_mut()
                        .and_then(|r| r.worktrees.iter_mut().find(|w| w.path == updated.path))
                    {
                        *row = updated;
                    }
                }
                None => {
                    let why = super::answer_error(&answer, "Changing the keep failed");
                    ledger.notes.insert(path, Note::Refused(why));
                }
            }
        },
        tx,
    );
}

/// Deletes the worktree, saving the unfinished changes `save_changes` approved; the daemon's
/// sweep push drops the row once it is gone. A refusal over unfinished changes keeps what saving
/// them would write, for the person to read before they save.
fn delete(state: &mut State, key: String, path: String, save_changes: Option<String>, tx: &mut Tx) {
    let notes = &mut state.window.ledger.worktrees.notes;
    notes.insert(key.clone(), Note::Busy("deleting…".into()));
    let asked = path.clone();
    state.ask(
        |request_id| DeleteWorktreeMessage {
            request_id: Some(request_id),
            path: asked,
            save_changes,
            ..DeleteWorktreeMessage::new()
        },
        move |state, answer, _| {
            let result = answer.parse::<DeleteWorktreeResultMessage>();
            let ledger = &mut state.window.ledger.worktrees;
            match result {
                Some(result) if result.success => {
                    ledger.notes.remove(&key);
                    ledger.unsaved.remove(&path);
                }
                Some(result) => {
                    let why = result
                        .error
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "Deleting the worktree failed".into());
                    ledger.notes.insert(key, Note::Refused(why));
                    match result.unsaved {
                        Some(unsaved) => ledger.unsaved.insert(path, unsaved),
                        None => ledger.unsaved.remove(&path),
                    };
                }
                None => {
                    let why = super::answer_error(&answer, "Deleting the worktree failed");
                    ledger.notes.insert(key, Note::Refused(why));
                }
            }
        },
        tx,
    );
}

/// Puts a saved worktree back, then reads the list again: the restored worktree, or the saved
/// one's new failure.
fn restore(state: &mut State, key: String, path: String, tx: &mut Tx) {
    let notes = &mut state.window.ledger.worktrees.notes;
    notes.insert(key.clone(), Note::Busy("restoring…".into()));
    state.ask(
        |request_id| WorktreeRestoreMessage {
            request_id: Some(request_id),
            path,
            ..WorktreeRestoreMessage::new()
        },
        move |state, answer, tx| {
            let result = answer
                .parse::<WorktreeRestoreResultEvent>()
                .map(|r| r.worktree_restore_result);
            let ledger = &mut state.window.ledger.worktrees;
            match result {
                Some(result) if result.success => {
                    ledger.notes.remove(&key);
                }
                Some(result) => {
                    let why = result
                        .error
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "Restoring the worktree failed".into());
                    ledger.notes.insert(key, Note::Refused(why));
                }
                None => {
                    let why = super::answer_error(&answer, "Restoring the worktree failed");
                    ledger.notes.insert(key, Note::Refused(why));
                }
            }
            read(state, tx);
        },
        tx,
    );
}

/// Discards what attn saved of a worktree, only for the loss `confirm` approved. A refusal keeps
/// what discarding would lose, for the person to read before they discard for good.
fn discard(state: &mut State, key: String, path: String, confirm: Option<String>, tx: &mut Tx) {
    let notes = &mut state.window.ledger.worktrees.notes;
    notes.insert(key.clone(), Note::Busy("discarding…".into()));
    let asked = path.clone();
    state.ask(
        |request_id| WorktreeDiscardMessage {
            request_id: Some(request_id),
            path: asked,
            confirm,
            ..WorktreeDiscardMessage::new()
        },
        move |state, answer, tx| {
            let result = answer
                .parse::<WorktreeDiscardResultEvent>()
                .map(|r| r.worktree_discard_result);
            let ledger = &mut state.window.ledger.worktrees;
            match result {
                Some(result) if result.success => {
                    ledger.notes.remove(&key);
                    ledger.losses.remove(&path);
                    read(state, tx);
                }
                Some(result) => {
                    let why = result
                        .error
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "Discarding the save failed".into());
                    ledger.notes.insert(key, Note::Refused(why));
                    match result.loss {
                        Some(loss) => ledger.losses.insert(path, loss),
                        None => ledger.losses.remove(&path),
                    };
                }
                None => {
                    let why = super::answer_error(&answer, "Discarding the save failed");
                    ledger.notes.insert(key, Note::Refused(why));
                }
            }
        },
        tx,
    );
}

/// Asks the daemon which worktrees a cleanup would remove now, following its progress while it
/// reads their files.
pub(crate) fn preview(state: &mut State, tx: &mut Tx) {
    if matches!(
        state.window.ledger.worktrees.preview,
        Some(Preview::Reading { .. })
    ) {
        return;
    }
    let request_id = state.next_request_id();
    state.window.ledger.worktrees.preview = Some(Preview::Reading {
        request_id: request_id.clone(),
        progress: None,
    });
    let asked = request_id.clone();
    state.ask_as(
        request_id.clone(),
        &WorktreeRemovalPreviewMessage {
            request_id: Some(request_id),
            ..WorktreeRemovalPreviewMessage::new()
        },
        move |state, answer, _| {
            let ledger = &mut state.window.ledger.worktrees;
            if !matches!(&ledger.preview, Some(Preview::Reading { request_id, .. }) if *request_id == asked)
            {
                return;
            }
            let read = answer
                .parse::<WorktreeRemovalPreviewResultEvent>()
                .filter(|r| r.success)
                .and_then(|r| r.worktree_removal_preview);
            ledger.preview = Some(match read {
                Some(read) => Preview::Read(read),
                None => Preview::Failed(super::answer_error(&answer, "The preview failed")),
            });
        },
        tx,
    );
}

/// Takes in a running preview's progress. Returns whether `reply` was preview progress.
pub(crate) fn progressed(state: &mut State, reply: &Reply) -> bool {
    if reply.event != "worktree_removal_preview_progress" {
        return false;
    }
    let ledger = &mut state.window.ledger.worktrees;
    if let (
        Some(Preview::Reading {
            request_id,
            progress,
        }),
        Some(event),
    ) = (
        &mut ledger.preview,
        reply.parse::<WorktreeRemovalPreviewProgressEvent>(),
    ) && event.request_id.as_deref() == Some(request_id.as_str())
    {
        *progress = Some(event.progress);
    }
    true
}

/// Asks the daemon to refresh every worktree in the background.
pub(crate) fn refresh(state: &mut State, tx: &mut Tx) {
    state.ask(
        |request_id| WorktreeRefreshMessage {
            request_id: Some(request_id),
            ..WorktreeRefreshMessage::new()
        },
        |state, answer, _| {
            let refused = match answer {
                Answer::Reply(reply)
                    if reply.event == "worktree_refresh_result"
                        && reply.body["success"] != true =>
                {
                    Some("The daemon has no job queue running, so no refresh was queued".to_owned())
                }
                other => other.outcome().err(),
            };
            let now_ms = state.wall_ms();
            let ledger = &mut state.window.ledger.worktrees;
            ledger.refresh = Some(match refused {
                None => Refresh::Asked(now_ms),
                Some(why) => Refresh::Refused(why),
            });
        },
        tx,
    );
}
