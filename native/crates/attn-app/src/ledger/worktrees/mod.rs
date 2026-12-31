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

use super::query::{base_name, matches_words};
use crate::State;
use crate::notifications::is_leaving;
use crate::requests::{Answer, Scope as RequestScope, SlotKey};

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
pub struct ProfileState {
    pub scope: Scope,
    pub query: TextEdit,
    /// The outpost whose worktrees show, by its machine id. None is the home.
    pub(super) machine: Option<String>,
    registry: Option<Registry>,
    sweep_log: Vec<WorktreeSweepEntry>,
    error: Option<StatusError>,
    pub(super) epoch: u64,
    pub(super) log_epoch: u64,
    pub(super) seen: Option<u64>,
    pub selected: Option<String>,
    pub menu: Option<String>,
    rows: HashMap<String, RowState>,
    refresh_asked_at: Option<i64>,
    preview: Option<Preview>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ErrorKind {
    List,
    SweepLog,
    Refresh,
    Preview,
}

struct StatusError {
    kind: ErrorKind,
    message: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowVerb {
    Keep(bool),
    Delete,
    Restore,
    Discard,
}

impl RowVerb {
    pub(crate) fn label(self) -> &'static str {
        match self {
            RowVerb::Keep(true) => "keeping…",
            RowVerb::Keep(false) => "releasing…",
            RowVerb::Delete => "deleting…",
            RowVerb::Restore => "restoring…",
            RowVerb::Discard => "discarding…",
        }
    }

    pub(crate) fn matches(self, verb: &Verb) -> bool {
        matches!(
            (self, verb),
            (RowVerb::Keep(_), Verb::Keep(_))
                | (
                    RowVerb::Delete,
                    Verb::Delete | Verb::CloseAndDelete | Verb::SaveAndDelete | Verb::FinishRemoval
                )
                | (RowVerb::Restore, Verb::Restore)
                | (RowVerb::Discard, Verb::Discard | Verb::DiscardNow)
        )
    }
}

pub(crate) enum RowState {
    Busy(RowVerb),
    Refused(String),
    ConfirmClose(String),
    ConfirmSave {
        reason: String,
        preview: WorktreeUnsavedPreview,
        closing: bool,
    },
    ConfirmDiscard {
        reason: String,
        loss: WorktreeSavedLoss,
    },
}

impl RowState {
    pub(crate) fn is_busy(&self) -> bool {
        matches!(self, RowState::Busy(_))
    }

    pub(crate) fn is_confirming(&self) -> bool {
        matches!(
            self,
            RowState::ConfirmClose(_)
                | RowState::ConfirmSave { .. }
                | RowState::ConfirmDiscard { .. }
        )
    }

    pub(crate) fn busy_verb(&self) -> Option<RowVerb> {
        match self {
            RowState::Busy(verb) => Some(*verb),
            _ => None,
        }
    }

    pub(crate) fn reason(&self) -> Option<&str> {
        match self {
            RowState::Refused(why)
            | RowState::ConfirmClose(why)
            | RowState::ConfirmSave { reason: why, .. }
            | RowState::ConfirmDiscard { reason: why, .. } => Some(why.as_str()),
            RowState::Busy(_) => None,
        }
    }

    pub(crate) fn in_use(&self) -> bool {
        matches!(self, RowState::ConfirmClose(_))
    }

    pub(crate) fn closing(&self) -> bool {
        matches!(
            self,
            RowState::ConfirmClose(_) | RowState::ConfirmSave { closing: true, .. }
        )
    }

    pub(crate) fn unsaved(&self) -> Option<&WorktreeUnsavedPreview> {
        match self {
            RowState::ConfirmSave { preview, .. } => Some(preview),
            _ => None,
        }
    }

    pub(crate) fn loss(&self) -> Option<&WorktreeSavedLoss> {
        match self {
            RowState::ConfirmDiscard { loss, .. } => Some(loss),
            _ => None,
        }
    }
}

struct Registry {
    worktrees: Vec<Worktree>,
    repositories: Vec<WorktreeRepository>,
    saved: Vec<SavedWorktree>,
}

pub(crate) enum Preview {
    Reading {
        request_id: String,
        progress: Option<WorktreeRemovalPreviewProgress>,
    },
    Read(WorktreeRemovalPreview),
}

#[derive(Clone, Copy)]
pub(crate) enum Row<'a> {
    Live(&'a Worktree),
    Saved(&'a SavedWorktree),
}

const SAVED: &str = "saved:";

pub(crate) fn saved_key(saved: &SavedWorktree) -> String {
    let id = if saved.generation.is_empty() {
        &saved.path
    } else {
        &saved.generation
    };
    format!("{SAVED}{id}")
}

impl Row<'_> {
    pub(crate) fn key(&self) -> String {
        match self {
            Row::Live(w) => w.path.clone(),
            Row::Saved(s) => saved_key(s),
        }
    }

    pub(crate) fn path(&self) -> &str {
        match self {
            Row::Live(w) => &w.path,
            Row::Saved(s) => &s.path,
        }
    }

    pub(crate) fn main_repo(&self) -> &str {
        match self {
            Row::Live(w) => &w.main_repo,
            Row::Saved(s) => &s.main_repo,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verb {
    Keep(bool),
    SessionsHere,
    GoTo {
        id: attn_protocol::SessionID,
        name: String,
    },
    Delete,
    CloseAndDelete,
    SaveAndDelete,
    Restore,
    FinishRemoval,
    Discard,
    DiscardNow,
    ShowCheckout {
        path: String,
    },
}

impl Verb {
    pub fn label(&self) -> String {
        match self {
            Verb::Keep(true) => "Keep".into(),
            Verb::Keep(false) => "Unpin".into(),
            Verb::SessionsHere => "Sessions here".into(),
            Verb::GoTo { name, .. } => format!("Go to {name}"),
            Verb::Delete => "Delete".into(),
            Verb::CloseAndDelete => "Close sessions and delete".into(),
            Verb::SaveAndDelete => "Save changes and delete".into(),
            Verb::Restore => "Restore".into(),
            Verb::FinishRemoval => "Finish removal".into(),
            Verb::Discard => "Discard…".into(),
            Verb::DiscardNow => "Discard for good".into(),
            Verb::ShowCheckout { path } => format!("Show {}", base_name(path)),
        }
    }
}

impl ProfileState {
    fn shows_machine(&self, machine: Option<&str>) -> bool {
        self.machine.as_deref() == machine
    }

    pub(crate) fn row_state(&self, key: &str) -> Option<&RowState> {
        self.rows.get(key)
    }

    pub(crate) fn unsaved(&self, key: &str) -> Option<&WorktreeUnsavedPreview> {
        self.rows.get(key).and_then(RowState::unsaved)
    }

    pub(crate) fn in_use(&self, key: &str) -> bool {
        self.rows.get(key).is_some_and(RowState::in_use)
    }

    pub(crate) fn loss(&self, key: &str) -> Option<&WorktreeSavedLoss> {
        self.rows.get(key).and_then(RowState::loss)
    }

    pub(crate) fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }

    pub(crate) fn decision(&self, path: &str) -> Option<&WorktreeRemovalDecision> {
        match &self.preview {
            Some(Preview::Read(read)) => read.decisions.iter().find(|d| d.path == path),
            _ => None,
        }
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_ref().map(|e| e.message.as_str())
    }

    pub(crate) fn refresh_asked_at(&self) -> Option<i64> {
        self.refresh_asked_at
    }

    fn set_error(&mut self, kind: ErrorKind, message: String) {
        self.error = Some(StatusError { kind, message });
    }

    fn clear_error(&mut self, kind: ErrorKind) {
        if self.error.as_ref().is_some_and(|e| e.kind == kind) {
            self.error = None;
        }
    }

    fn invalidate_preview(&mut self) {
        if matches!(self.preview, Some(Preview::Read(_))) {
            self.preview = None;
        }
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

pub(crate) struct LiveSession {
    pub id: attn_protocol::SessionID,
    pub name: String,
}

pub(crate) fn is_profile_session_here(state: &State, s: &attn_protocol::Session) -> bool {
    s.host == state.window.profile.worktrees.machine
        && (state.facts.profiles.selected.is_empty()
            || s.profile_id.as_str() == state.facts.profiles.selected)
}

pub(crate) fn live_sessions(state: &State, path: &str) -> Vec<LiveSession> {
    let inside = format!("{path}/");
    state
        .facts
        .sessions
        .iter()
        .filter(|s| {
            is_profile_session_here(state, s)
                && (s.directory.as_unverified_str() == path
                    || s.directory.as_unverified_str().starts_with(&inside))
        })
        .map(|s| LiveSession {
            id: s.id.clone(),
            name: crate::sidebar::model::display_name(s, &state.facts.harnesses),
        })
        .collect()
}

pub(crate) fn refreshing(state: &State, path: &str) -> bool {
    state.facts.git_running.values().any(|p| p == path)
}

pub(crate) fn row_verbs(state: &State, row: Row) -> Vec<Verb> {
    match row {
        Row::Live(w) => verbs(state, w),
        Row::Saved(s) => saved_verbs(&state.window.profile.worktrees, s),
    }
}

pub(crate) fn saved_verbs(ledger: &ProfileState, saved: &SavedWorktree) -> Vec<Verb> {
    let Some(recovery) = &saved.recovery else {
        return Vec::new();
    };
    let key = saved_key(saved);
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
            "discard" if ledger.loss(&key).is_some() => Some(Verb::DiscardNow),
            "discard" => Some(Verb::Discard),
            _ => None,
        });
    actions.chain(open).collect()
}

pub(crate) fn verbs(state: &State, worktree: &Worktree) -> Vec<Verb> {
    let ledger = &state.window.profile.worktrees;
    if ledger.machine.is_some() {
        return vec![Verb::Keep(!worktree.pinned.unwrap_or_default())];
    }
    let flagged = |id: &attn_protocol::SessionID| {
        state.facts.sessions.iter().any(|s| {
            is_profile_session_here(state, s) && &s.id == id && s.priority.unwrap_or_default()
        })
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
    verbs.push(if ledger.unsaved(&worktree.path).is_some() {
        Verb::SaveAndDelete
    } else if ledger.in_use(&worktree.path) {
        Verb::CloseAndDelete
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

pub(crate) fn active_rows(state: &State) -> Vec<Row<'_>> {
    let ledger = &state.window.profile.worktrees;
    let parsed = parse(&ledger.query.text);
    let live = ledger
        .all()
        .iter()
        .filter(|w| parsed.repo_matches(&w.main_repo))
        .filter(|w| {
            let pinned = if w.pinned.unwrap_or_default() {
                "kept pinned"
            } else if is_leaving(w) {
                "deleting"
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
        .filter(|s| {
            matches_words(
                &[&s.path, &s.branch, "saved", s.phase.as_str()],
                &parsed.words,
            )
        })
        .map(Row::Saved);
    let mut rows: Vec<Row> = live.chain(saved).collect();
    rows.sort_by(|a, b| {
        let order = |r: &Row| {
            (
                r.main_repo().to_owned(),
                matches!(r, Row::Saved(_)),
                r.path().to_owned(),
                r.key(),
            )
        };
        order(a).cmp(&order(b))
    });
    rows
}

pub(crate) fn removed_rows(state: &State) -> Vec<&WorktreeSweepEntry> {
    let ledger = &state.window.profile.worktrees;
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

fn row_keys(state: &State) -> Vec<String> {
    match state.window.profile.worktrees.scope {
        Scope::Active => active_rows(state).iter().map(Row::key).collect(),
        Scope::Removed => removed_rows(state).iter().map(|e| e.id.clone()).collect(),
    }
}

pub(crate) fn selected_key(state: &State) -> Option<String> {
    let keys = row_keys(state);
    let chosen = state.window.profile.worktrees.selected.as_ref();
    chosen
        .filter(|k| keys.contains(k))
        .cloned()
        .or_else(|| keys.into_iter().next())
}

pub(crate) fn enter(state: &mut State, path: Option<String>, tx: &mut Tx) {
    state.window.profile.worktrees = reset(state, None, path);
    read(state, tx);
}

pub(super) fn reset(
    state: &mut State,
    machine: Option<String>,
    selected: Option<String>,
) -> ProfileState {
    let ledger = &mut state.window.profile.worktrees;
    ledger.reset(machine, selected)
}

impl ProfileState {
    fn reset(&mut self, machine: Option<String>, selected: Option<String>) -> ProfileState {
        if !self.shows_machine(machine.as_deref()) {
            return ProfileState {
                machine,
                epoch: self.epoch + 1,
                log_epoch: self.log_epoch + 1,
                selected,
                ..ProfileState::default()
            };
        }
        let mut rows = std::mem::take(&mut self.rows);
        rows.retain(|_, row_state| row_state.is_busy());
        ProfileState {
            machine,
            registry: self.registry.take(),
            preview: self
                .preview
                .take()
                .filter(|p| matches!(p, Preview::Reading { .. })),
            rows,
            epoch: self.epoch,
            log_epoch: self.log_epoch,
            selected,
            ..ProfileState::default()
        }
    }
}

pub(crate) fn read(state: &mut State, tx: &mut Tx) {
    let seq = state.facts.worktrees.seq;
    let ledger = &mut state.window.profile.worktrees;
    ledger.epoch += 1;
    ledger.seen = Some(seq);
    let (epoch, machine) = (ledger.epoch, ledger.machine.clone());
    let scope = RequestScope {
        profile: Some(state.current_profile_gen()),
        slot: Some(SlotKey::LedgerWorktrees),
    };
    state.ask_scoped(
        scope,
        |request_id| WorktreeListMessage {
            request_id: Some(request_id),
            machine,
            ..WorktreeListMessage::new()
        },
        move |state, answer, _| {
            let ledger = &mut state.window.profile.worktrees;
            if ledger.epoch != epoch || matches!(answer, Answer::NotSent | Answer::Dropped) {
                return;
            }
            let reply = answer.parse::<WorktreeListResultEvent>();
            match reply.filter(|r| r.success) {
                Some(reply) => {
                    let result = reply.worktree_list_result;
                    let of_the_home = result.saved.filter(|_| ledger.machine.is_none());
                    let saved = of_the_home.unwrap_or_default();
                    ledger.rows.retain(|key, row_state| {
                        row_state.is_busy()
                            || result.worktrees.iter().any(|w| w.path == *key)
                            || saved.iter().any(|s| saved_key(s) == *key)
                    });
                    ledger.registry = Some(Registry {
                        worktrees: result.worktrees,
                        repositories: result.repositories,
                        saved,
                    });
                    ledger.clear_error(ErrorKind::List);
                }
                None => ledger.set_error(
                    ErrorKind::List,
                    super::answer_error(&answer, "Reading worktrees failed"),
                ),
            }
            keep_selection(state);
        },
        tx,
    );
    if state.window.profile.worktrees.scope == Scope::Removed {
        read_sweep_log(state, tx);
    }
}

fn read_sweep_log(state: &mut State, tx: &mut Tx) {
    let ledger = &mut state.window.profile.worktrees;
    ledger.log_epoch += 1;
    let epoch = ledger.log_epoch;
    let scope = RequestScope {
        profile: Some(state.current_profile_gen()),
        slot: None,
    };
    state.ask_scoped(
        scope,
        |request_id| WorktreeSweepLogMessage {
            request_id: Some(request_id),
            limit: Some(SWEEP_LOG_PAGE),
            ..WorktreeSweepLogMessage::new()
        },
        move |state, answer, _| {
            let ledger = &mut state.window.profile.worktrees;
            if ledger.log_epoch != epoch || matches!(answer, Answer::NotSent | Answer::Dropped) {
                return;
            }
            match answer
                .parse::<WorktreeSweepLogResultEvent>()
                .filter(|r| r.success)
            {
                Some(reply) => {
                    ledger.sweep_log = reply.worktree_sweep_log_result.entries;
                    ledger.clear_error(ErrorKind::SweepLog);
                }
                None => ledger.set_error(
                    ErrorKind::SweepLog,
                    super::answer_error(&answer, "Reading removed worktrees failed"),
                ),
            }
            keep_selection(state);
        },
        tx,
    );
}

pub(crate) fn follow(state: &mut State, tx: &mut Tx) {
    let pushes = state.facts.worktrees.clone();
    let ledger = &mut state.window.profile.worktrees;
    let Some(seen) = ledger.seen else {
        read(state, tx);
        return;
    };
    if pushes.seq == seen {
        return;
    }
    if ledger.machine.is_some() {
        ledger.seen = Some(pushes.seq);
        return;
    }
    let Some(news) = pushes.since(seen) else {
        read(state, tx);
        return;
    };
    ledger.seen = Some(pushes.seq);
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
                if worktree.dirty == Some(false)
                    && matches!(
                        ledger.rows.get(&worktree.path),
                        Some(RowState::ConfirmSave { .. })
                    )
                {
                    ledger.rows.remove(&worktree.path);
                }
                ledger.invalidate_preview();
            }
            WorktreePush::Swept(entry) => {
                if let Some(registry) = &mut ledger.registry {
                    registry.worktrees.retain(|w| w.path != entry.path);
                }
                ledger.sweep_log.retain(|e| e.id != entry.id);
                ledger.sweep_log.insert(0, entry.clone());
                ledger.sweep_log.truncate(attn_client::SWEEPS_KEPT);
                ledger.rows.remove(&entry.path);
                ledger.invalidate_preview();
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
    let ledger = &mut state.window.profile.worktrees;
    if ledger.menu.as_ref().is_some_and(|k| !keys.contains(k)) {
        ledger.menu = None;
    }
}

pub(crate) fn set_scope(state: &mut State, scope: Scope, tx: &mut Tx) {
    let ledger = &mut state.window.profile.worktrees;
    if ledger.scope == scope {
        return;
    }
    ledger.scope = scope;
    ledger.selected = None;
    ledger.menu = None;
    ledger
        .rows
        .retain(|_, row_state| !row_state.is_confirming());
    match scope {
        Scope::Active => ledger.clear_error(ErrorKind::SweepLog),
        Scope::Removed => read_sweep_log(state, tx),
    }
}

pub(crate) fn query_edited(state: &mut State) {
    keep_selection(state);
}

pub(crate) fn select(state: &mut State, key: &str) {
    let ledger = &mut state.window.profile.worktrees;
    if ledger.selected.as_deref() != Some(key) {
        ledger.menu = None;
    }
    ledger
        .rows
        .retain(|row_key, row_state| row_key == key || !row_state.is_confirming());
    ledger.selected = Some(key.to_owned());
}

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
        .profile
        .worktrees
        .all()
        .iter()
        .find(|w| w.path == path)
        .cloned()
}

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
    let ledger = &mut state.window.profile.worktrees;
    ledger.selected = Some(key.to_owned());
    ledger.menu = None;
    ledger
        .rows
        .retain(|row_key, row_state| row_key == key || !row_state.is_confirming());
    if ledger.rows.get(key).is_some_and(RowState::is_busy) {
        return;
    }
    let saved = key.starts_with(SAVED).then(|| {
        ledger
            .saved()
            .iter()
            .find(|s| saved_key(s) == key)
            .map(|s| {
                (
                    s.path.clone(),
                    Some(s.generation.clone()).filter(|g| !g.is_empty()),
                )
            })
    });
    let (path, generation) = match saved {
        Some(Some(found)) => found,
        Some(None) => return,
        None => (key.to_owned(), None),
    };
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
        Verb::Delete | Verb::FinishRemoval => delete(state, key.to_owned(), path, None, false, tx),
        Verb::CloseAndDelete => delete(state, key.to_owned(), path, None, true, tx),
        Verb::SaveAndDelete => {
            let token = ledger.unsaved(key).map(|u| u.token.clone());
            let closing = ledger.row_state(key).is_some_and(RowState::closing);
            delete(state, key.to_owned(), path, token, closing, tx);
        }
        Verb::Restore => restore(state, key.to_owned(), path, generation, tx),
        Verb::Discard => discard(state, key.to_owned(), path, generation, None, tx),
        Verb::DiscardNow => {
            let token = ledger.loss(key).map(|l| l.token.clone());
            discard(state, key.to_owned(), path, generation, token, tx);
        }
        Verb::ShowCheckout { path } => select(state, &path),
    }
}

fn keep_worktree(state: &mut State, worktree: Worktree, keep: bool, tx: &mut Tx) {
    let path = worktree.path;
    let machine = state.window.profile.worktrees.machine.clone();
    state
        .window
        .profile
        .worktrees
        .rows
        .insert(path.clone(), RowState::Busy(RowVerb::Keep(keep)));
    let (asked, of_machine) = (path.clone(), machine.clone());
    let scope = RequestScope {
        profile: Some(state.current_profile_gen()),
        slot: None,
    };
    state.ask_scoped(
        scope,
        |request_id| WorktreeKeepMessage {
            request_id: Some(request_id),
            path: asked,
            keep,
            machine: of_machine,
            ..WorktreeKeepMessage::new()
        },
        move |state, answer, _| {
            let ledger = &mut state.window.profile.worktrees;
            if !ledger.shows_machine(machine.as_deref()) {
                return;
            }
            let updated = answer
                .parse::<WorktreeKeepResultEvent>()
                .filter(|r| r.success)
                .and_then(|r| r.worktrees)
                .and_then(|w| w.into_iter().next());
            match updated {
                Some(updated) => {
                    ledger.rows.remove(&path);
                    ledger.clear_error(ErrorKind::List);
                    ledger.invalidate_preview();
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
                    ledger.rows.insert(path, RowState::Refused(why));
                }
            }
        },
        tx,
    );
}

fn delete(
    state: &mut State,
    key: String,
    path: String,
    save_changes: Option<String>,
    close_sessions: bool,
    tx: &mut Tx,
) {
    state
        .window
        .profile
        .worktrees
        .rows
        .insert(key.clone(), RowState::Busy(RowVerb::Delete));
    let scope = RequestScope {
        profile: Some(state.current_profile_gen()),
        slot: None,
    };
    state.ask_scoped(
        scope,
        |request_id| DeleteWorktreeMessage {
            request_id: Some(request_id),
            path,
            save_changes,
            close_sessions: close_sessions.then_some(true),
            ..DeleteWorktreeMessage::new()
        },
        move |state, answer, tx| {
            let ledger = &mut state.window.profile.worktrees;
            if !ledger.shows_machine(None) {
                return;
            }
            let result = answer.parse::<DeleteWorktreeResultMessage>();
            match result {
                Some(result) if result.success => {
                    ledger.rows.remove(&key);
                    ledger.invalidate_preview();
                    read(state, tx);
                }
                Some(result) => {
                    let why = result
                        .error
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "Deleting the worktree failed".into());
                    let next = match result.unsaved {
                        Some(preview) => RowState::ConfirmSave {
                            reason: why,
                            preview,
                            closing: close_sessions,
                        },
                        None if result.reason_kind.as_deref() == Some("in_use") => {
                            RowState::ConfirmClose(why)
                        }
                        None => RowState::Refused(why),
                    };
                    ledger.rows.insert(key, next);
                }
                None => {
                    let why = super::answer_error(&answer, "Deleting the worktree failed");
                    ledger.rows.insert(key, RowState::Refused(why));
                }
            }
        },
        tx,
    );
}

fn restore(state: &mut State, key: String, path: String, generation: Option<String>, tx: &mut Tx) {
    state
        .window
        .profile
        .worktrees
        .rows
        .insert(key.clone(), RowState::Busy(RowVerb::Restore));
    let scope = RequestScope {
        profile: Some(state.current_profile_gen()),
        slot: None,
    };
    state.ask_scoped(
        scope,
        |request_id| WorktreeRestoreMessage {
            request_id: Some(request_id),
            path,
            generation,
            ..WorktreeRestoreMessage::new()
        },
        move |state, answer, tx| {
            let ledger = &mut state.window.profile.worktrees;
            if !ledger.shows_machine(None) {
                return;
            }
            let result = answer
                .parse::<WorktreeRestoreResultEvent>()
                .map(|r| r.worktree_restore_result);
            match result {
                Some(result) if result.success => {
                    ledger.rows.remove(&key);
                    ledger.invalidate_preview();
                }
                Some(result) => {
                    let why = result
                        .error
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "Restoring the worktree failed".into());
                    ledger.rows.insert(key, RowState::Refused(why));
                }
                None => {
                    let why = super::answer_error(&answer, "Restoring the worktree failed");
                    ledger.rows.insert(key, RowState::Refused(why));
                }
            }
            read(state, tx);
        },
        tx,
    );
}

fn discard(
    state: &mut State,
    key: String,
    path: String,
    generation: Option<String>,
    confirm: Option<String>,
    tx: &mut Tx,
) {
    state
        .window
        .profile
        .worktrees
        .rows
        .insert(key.clone(), RowState::Busy(RowVerb::Discard));
    let scope = RequestScope {
        profile: Some(state.current_profile_gen()),
        slot: None,
    };
    state.ask_scoped(
        scope,
        |request_id| WorktreeDiscardMessage {
            request_id: Some(request_id),
            path,
            generation,
            confirm,
            ..WorktreeDiscardMessage::new()
        },
        move |state, answer, tx| {
            let ledger = &mut state.window.profile.worktrees;
            if !ledger.shows_machine(None) {
                return;
            }
            let result = answer
                .parse::<WorktreeDiscardResultEvent>()
                .map(|r| r.worktree_discard_result);
            match result {
                Some(result) if result.success => {
                    ledger.rows.remove(&key);
                    ledger.invalidate_preview();
                    read(state, tx);
                }
                Some(result) => {
                    let why = result
                        .error
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| "Discarding the save failed".into());
                    let next = match result.loss {
                        Some(loss) => RowState::ConfirmDiscard { reason: why, loss },
                        None => RowState::Refused(why),
                    };
                    ledger.rows.insert(key, next);
                }
                None => {
                    let why = super::answer_error(&answer, "Discarding the save failed");
                    ledger.rows.insert(key, RowState::Refused(why));
                }
            }
        },
        tx,
    );
}

pub(crate) fn preview(state: &mut State, tx: &mut Tx) {
    if matches!(
        state.window.profile.worktrees.preview,
        Some(Preview::Reading { .. })
    ) {
        return;
    }
    let request_id = state.next_request_id();
    let ledger = &mut state.window.profile.worktrees;
    ledger.clear_error(ErrorKind::Preview);
    ledger.preview = Some(Preview::Reading {
        request_id: request_id.clone(),
        progress: None,
    });
    let asked = request_id.clone();
    let scope = RequestScope {
        profile: Some(state.current_profile_gen()),
        slot: None,
    };
    state.ask_scoped_as(
        request_id.clone(),
        scope,
        &WorktreeRemovalPreviewMessage {
            request_id: Some(request_id),
            ..WorktreeRemovalPreviewMessage::new()
        },
        move |state, answer, _| {
            let ledger = &mut state.window.profile.worktrees;
            if !matches!(&ledger.preview, Some(Preview::Reading { request_id, .. }) if *request_id == asked)
            {
                return;
            }
            let read = answer
                .parse::<WorktreeRemovalPreviewResultEvent>()
                .filter(|r| r.success)
                .and_then(|r| r.worktree_removal_preview);
            match read {
                Some(read) => {
                    ledger.preview = Some(Preview::Read(read));
                    ledger.clear_error(ErrorKind::Preview);
                }
                None => {
                    ledger.preview = None;
                    ledger.set_error(
                        ErrorKind::Preview,
                        super::answer_error(&answer, "The preview failed"),
                    );
                }
            }
        },
        tx,
    );
}

pub(crate) fn progressed(state: &mut State, reply: &Reply) -> bool {
    if reply.event != "worktree_removal_preview_progress" {
        return false;
    }
    let ledger = &mut state.window.profile.worktrees;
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

pub(crate) fn refresh(state: &mut State, tx: &mut Tx) {
    let scope = RequestScope {
        profile: Some(state.current_profile_gen()),
        slot: None,
    };
    state.ask_scoped(
        scope,
        |request_id| WorktreeRefreshMessage {
            request_id: Some(request_id),
            ..WorktreeRefreshMessage::new()
        },
        move |state, answer, _| {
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
            let ledger = &mut state.window.profile.worktrees;
            if !ledger.shows_machine(None) {
                return;
            }
            match refused {
                None => {
                    ledger.refresh_asked_at = Some(now_ms);
                    ledger.clear_error(ErrorKind::Refresh);
                }
                Some(why) => {
                    ledger.refresh_asked_at = None;
                    ledger.set_error(ErrorKind::Refresh, why);
                }
            }
        },
        tx,
    );
}
