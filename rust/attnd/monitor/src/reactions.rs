use std::sync::Arc;

use attn_harness::attention;
use attn_rt::bus::Event;
use attn_rt::{BoxFuture, pausepoint};
use attn_session_monitor::{Exit, FileReport, Settler, View, prompt_ready, runs_in};
use attn_store::{FILE_ACTIVITY_EDITED, FileActivity};

use crate::index::Taken;
use crate::prelude::*;
use crate::saver::same_exit_screen;
use attnd_base::daemon::facts::{
    SESSION_LIVE_CHANGED, SESSION_STATE_CHANGED, SESSION_TITLE_CHANGED,
};
use attnd_base::pausepoints;
use attnd_base::sessions::runtime_facts::session_runtime_fact;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const SESSION_BRANCH_CHANGED: &str = "session.branch.changed";

const SESSION_MODEL_REQUEST_STARTED: &str = "session.model_request.started";

const SESSION_ASSISTANT_WINDOW_CHANGED: &str = "session.assistant_window.changed";

pub(super) const SESSION_RENAMED: &str = "session.renamed";

/// A view that was applied, and what it was applied over.
pub(super) struct Reacting<'a> {
    pub session: &'a str,
    pub previous: &'a View,
    pub view: &'a View,
    pub committed: Taken,
    /// A pull request was recorded.
    pub linked: bool,
    pub usage_changed: bool,
}

#[methods]
impl Daemon {
    /// The facts that are saved with a view.
    pub(super) async fn monitor_runtime_facts(
        &self,
        session: &str,
        previous: &View,
        view: &View,
    ) -> Vec<Event> {
        let named = previous.harness_title != view.harness_title
            && self
                .store
                .session_labels(session)
                .await
                .user_label
                .is_empty();
        let facts = Changes::between(previous, view).runtime_facts(named);
        let core = view.core();
        let events = facts.into_iter();
        let events = events
            .map(|(name, settler)| session_runtime_fact(name, session, core.clone(), settler));
        events.collect()
    }

    /// What it answers runs once the session's gate is open.
    pub(super) async fn react_monitor_view(
        self: &Arc<Self>,
        from: Reacting<'_>,
    ) -> Option<BoxFuture<()>> {
        let (session, previous, view) = (from.session, from.previous, from.view);
        let (state, turn) = (&view.state, &view.turn);
        let point = format!("{}:{}", pausepoints::MONITOR_VIEW_REACTING, state.state);
        pausepoint::at(&point).await;
        let changes = Changes::between(previous, view);
        if changes.branch {
            let (branch, is_worktree) = (&view.branch.branch, view.branch.is_worktree);
            self.logf(&format!(
                "Branch changed: session={session} branch={branch} isWorktree={is_worktree}"
            ));
        }
        self.react_file_reports(session, previous, view).await;
        let after_attention = self.observe_attention(session, previous, view).await;
        if previous.first_report_at.is_none() && view.first_report_at.is_some() {
            self.note_launch_started(session);
        }
        let opens =
            changes.state && attention::opens_turn(&state.state) && turn.snoozed_until.is_none();
        if turn.opened_at > previous.turn.opened_at || opens {
            self.enqueue_session_activity(session).await;
        }
        if input_may_place(previous, view) {
            self.place_returned(session);
        }
        if may_close_compacting(previous, view) {
            self.kick_compacting_close(session);
        }
        let overtime_began = !previous.overtime.began() && view.overtime.began();
        if (changes.state && !state.quiet) || overtime_began {
            self.kick_session_inbox(session, &state.state);
        }
        if self.policy_of(session).bot && runs_in(&previous.state.state) && !runs_in(&state.state) {
            self.keep_skills_after_run(session);
        }
        let conversation = |view: &View| view.conversation.observation.native_id.clone();
        if ready_by_reason(previous, view)
            || harness_started(previous, view)
            || initial_prompt_taken(previous, view)
            || previous.run_record.id != view.run_record.id
            || conversation(previous) != conversation(view)
        {
            self.kick_session_inbox_addresses(session.into());
        }

        let committed = &from.committed.names;
        let mut told = self.monitor_runtime_facts(session, previous, view).await;
        told.retain(|fact| !committed.contains(&fact.name));
        if changes.terminal_title {
            told.push(Event::new(SESSION_TITLE_CHANGED, session));
        }
        if changes.assistant_window {
            told.push(Event::new(SESSION_ASSISTANT_WINDOW_CHANGED, session));
        }
        let saved = !committed.is_empty() || from.linked;
        let holds = from.committed.holds;
        let tell = async {
            let released = self.release_monitor_holds(holds);
            if saved || released {
                self.announce_committed().await;
            }
            if from.usage_changed {
                self.publish_session_cost_changed(session).await;
            }
            if !told.is_empty() {
                #[expect(
                    clippy::disallowed_methods,
                    reason = "these facts follow no write; what was saved committed its own"
                )]
                self.publish_facts(told).await;
            }
        };
        self.snapshots.coalesce(tell).await;

        let exit = view.exit.as_deref().filter(|exit| !exit.held);
        let exit = exit.filter(|exit| !same_applied_exit(exit, previous.exit.as_deref()));
        if after_attention.is_none() && exit.is_none() {
            return None;
        }
        let (d, session, exit) = (self.clone(), session.to_string(), exit.cloned());
        Some(Box::pin(async move {
            if let Some(after) = after_attention {
                after.await;
            }
            if let Some(exit) = exit {
                d.react_session_exit(&session, exit).await;
            }
        }))
    }

    async fn react_file_reports(self: &Arc<Self>, session: &str, previous: &View, view: &View) {
        let new = |known: Option<&FileReport>, report: &FileReport| {
            !known.is_some_and(|known| known.same(report))
        };
        let sent = view.sent_files.iter();
        let sent = sent.filter(|(path, report)| new(previous.sent_files.get(*path), report));
        let (away, bridged): (Vec<_>, Vec<_>) = sent.partition(|(_, report)| report.away_from_home);
        let edited = view.edited_files.iter();
        let edited = edited.filter(|(path, report)| new(previous.edited_files.get(*path), report));
        let edited: Vec<_> = edited.collect();
        if away.is_empty() && bridged.is_empty() && edited.is_empty() {
            return;
        }
        let host = self.session_host(session).await;
        let at = |report: &FileReport| report.at.unwrap_or_else(attn_rt::golang::zero_time);
        for (path, report) in away {
            self.record_shown_file(session, &host, path, at(report))
                .await;
            let activity = self
                .sent_file_activity(session, &host, path, at(report), "")
                .await;
            self.store
                .for_profile(&activity.profile_id)
                .catch_up_file_activity(activity)
                .await;
        }
        if !edited.is_empty() {
            let profile_id = self.session_profile_owner(session).await;
            let store = self.store.for_profile(&profile_id);
            let machine = self.machine_id_of(&host);
            for (path, report) in edited {
                let activity = FileActivity {
                    profile_id: profile_id.clone(),
                    host: machine.clone(),
                    path: path.clone(),
                    source: FILE_ACTIVITY_EDITED.into(),
                    session_id: session.into(),
                    at: at(report),
                };
                if report.away_from_home {
                    store.catch_up_file_activity(activity).await;
                } else {
                    store.record_file_activity(activity).await;
                    self.live_doc_edited(session, path).await;
                }
            }
        }
        for (path, report) in bridged {
            self.receive_sent_file(session, path, at(report), "").await;
        }
    }
}

/// What of a view is told as a fact, and whether it changed.
struct Changes {
    live: bool,
    branch: bool,
    model_request: bool,
    state: bool,
    shown: bool,
    settled_by: Option<Settler>,
    terminal_title: bool,
    assistant_window: bool,
}

impl Changes {
    /// Go's `fact:` tags say which fact each field of a view belongs to. This names every field instead, so that a new one
    /// does not compile until it is told here or is listed among those that are not.
    fn between(previous: &View, view: &View) -> Changes {
        let View {
            live,
            state,
            turn,
            auto_settle,
            user_run,
            run_record,
            branch,
            last_model_request_at,
            terminal_title,
            assistant_window,
            harness_title: _,
            conversation: _,
            cost_initialized: _,
            cost: _,
            pull_requests: _,
            exit: _,
            run: _,
            last_user_run_at: _,
            notification_run: _,
            notification_stop: _,
            user_stop: _,
            overtime: _,
            first_report_at: _,
            awaiting_harness: _,
            initial_prompt_owed: _,
            key: _,
            epoch: _,
            revision: _,
            succeeds: _,
            last_step_at: _,
            sent_files: _,
            edited_files: _,
            last_seen: _,
            pending_conversation: _,
            judged_through: _,
            background_tasks: _,
            background_reported: _,
        } = view;
        let moved = state.sequence != previous.state.sequence;
        let shown_with_state = *turn != previous.turn
            || *auto_settle != previous.auto_settle
            || state.reason != previous.state.reason
            || state.failure != previous.state.failure
            || state.pick_failure != previous.state.pick_failure;
        let shown = run_record.path != previous.run_record.path
            || (moved && !state.quiet && state.broadcast)
            || (!moved && shown_with_state)
            || (*user_run && !previous.user_run);
        Changes {
            live: *live != previous.live,
            branch: *branch != previous.branch,
            model_request: *last_model_request_at != previous.last_model_request_at,
            state: moved,
            shown,
            settled_by: settled_by(previous, view),
            terminal_title: *terminal_title != previous.terminal_title,
            assistant_window: *assistant_window != previous.assistant_window,
        }
    }

    fn runtime_facts(&self, renamed: bool) -> Vec<(&'static str, Option<Settler>)> {
        let facts = [
            (self.live, SESSION_LIVE_CHANGED, None),
            (renamed, SESSION_RENAMED, None),
            (self.branch, SESSION_BRANCH_CHANGED, None),
            (
                self.model_request && !self.state,
                SESSION_MODEL_REQUEST_STARTED,
                None,
            ),
            (
                self.shown || self.settled_by.is_some(),
                SESSION_STATE_CHANGED,
                self.settled_by,
            ),
        ];
        let told = facts.into_iter().filter(|(changed, ..)| *changed);
        told.map(|(_, name, settler)| (name, settler)).collect()
    }
}

fn settled_by(previous: &View, view: &View) -> Option<Settler> {
    let (before, now) = (&previous.turn, &view.turn);
    let owed = before.opened_at > before.settled_at;
    let settled = now.settled_at > before.settled_at;
    now.settled_by.filter(|_| owed && settled)
}

fn same_applied_exit(exit: &Exit, applied: Option<&Exit>) -> bool {
    let named = |exit: &Exit| !exit.terminal.is_empty() || !exit.lifecycle_id.is_empty();
    match applied {
        Some(applied) if named(applied) => exit == applied,
        applied => same_exit_screen(exit, applied),
    }
}

/// Input that was returned to the user may be placed again.
pub(super) fn input_may_place(previous: &View, view: &View) -> bool {
    view.state.sequence != previous.state.sequence
        || ready_by_reason(previous, view)
        || harness_started(previous, view)
        || initial_prompt_taken(previous, view)
}

/// A session that is compacted before its close may take the request now.
pub(super) fn may_close_compacting(previous: &View, view: &View) -> bool {
    let unknown = |view: &View| view.conversation.observation.native_id.is_empty();
    view.state.sequence != previous.state.sequence
        || ready_by_reason(previous, view)
        || (unknown(previous) && !unknown(view))
}

fn initial_prompt_taken(previous: &View, view: &View) -> bool {
    previous.initial_prompt_owed && !view.initial_prompt_owed
}

fn harness_started(previous: &View, view: &View) -> bool {
    previous.awaiting_harness && !view.awaiting_harness
}

fn ready_by_reason(previous: &View, view: &View) -> bool {
    let (before, now) = (&previous.state, &view.state);
    now.sequence == before.sequence
        && !prompt_ready(&before.state, &before.reason)
        && prompt_ready(&now.state, &now.reason)
}
