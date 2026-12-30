use std::sync::Arc;

use attn_harness::attention;
use attn_rt::bus::Event;
use attn_rt::{BoxFuture, pausepoint};
use attn_session_monitor::{
    Exit, FileReport, RuntimeCore, RuntimeRecord, Settler, View, prompt_ready, runs_in,
};
use attn_store::{FILE_ACTIVITY_EDITED, FileActivity};

use crate::index::Taken;
use crate::prelude::*;
use crate::saver::same_exit_screen;
use attnd_base::daemon::ephemeral_fact::{EphemeralFact, MonitorRuntimeFactKind};
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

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
        self.monitor_ephemeral_facts(session, previous, view)
            .await
            .into_iter()
            .map(EphemeralFact::into_event)
            .collect()
    }

    async fn monitor_ephemeral_facts(
        &self,
        session: &str,
        previous: &View,
        view: &View,
    ) -> Vec<EphemeralFact> {
        let named = previous.record.core.harness_title != view.record.core.harness_title
            && self
                .store
                .session_labels(session)
                .await
                .user_label
                .is_empty();
        let facts = Changes::between(previous, view).runtime_facts(named);
        let core = &view.record.core;
        facts
            .into_iter()
            .map(
                |(kind, settled_by)| EphemeralFact::MonitorRuntimeObservation {
                    kind,
                    session: session.into(),
                    core: Box::new(core.clone()),
                    settled_by,
                },
            )
            .collect()
    }

    /// What it answers runs once the session's gate is open.
    pub(super) async fn react_monitor_view(
        self: &Arc<Self>,
        from: Reacting<'_>,
    ) -> Option<BoxFuture<()>> {
        let (session, previous, view) = (from.session, from.previous, from.view);
        let (prev_core, core) = (&previous.record.core, &view.record.core);
        let turn = &core.turn;
        let point = format!("{}:{}", pausepoints::MONITOR_VIEW_REACTING, core.state);
        pausepoint::at(&point).await;
        let changes = Changes::between(previous, view);
        if changes.branch {
            let (branch, is_worktree) = (&core.branch.branch, core.branch.is_worktree);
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
            changes.state && attention::opens_turn(&core.state) && turn.snoozed_until.is_none();
        if turn.opened_at > prev_core.turn.opened_at || opens {
            self.enqueue_session_activity(session).await;
        }
        if input_may_place(previous, view) {
            self.place_returned(session);
        }
        if may_close_compacting(previous, view) {
            self.kick_compacting_close(session);
        }
        let overtime_began = !previous.overtime.began() && view.overtime.began();
        if (changes.state && !core.quiet) || overtime_began {
            self.kick_session_inbox(session, &core.state);
        }
        if self.policy_of(session).bot && runs_in(&prev_core.state) && !runs_in(&core.state) {
            self.keep_skills_after_run(session);
        }
        let conversation = |view: &View| view.record.conversation.native_id.clone();
        if ready_by_reason(previous, view)
            || harness_started(previous, view)
            || initial_prompt_taken(previous, view)
            || prev_core.driver_run_id != core.driver_run_id
            || conversation(previous) != conversation(view)
        {
            self.kick_session_inbox_addresses(session.into());
        }

        let committed = &from.committed.names;
        let mut told = self.monitor_ephemeral_facts(session, previous, view).await;
        told.retain(|fact| {
            let name = match fact {
                EphemeralFact::MonitorRuntimeObservation { kind, .. } => kind.fact_name(),
                _ => return true,
            };
            !committed.iter().any(|saved| saved == name)
        });
        if changes.terminal_title {
            told.push(EphemeralFact::SessionTitleChanged {
                session: session.into(),
            });
        }
        if changes.assistant_window {
            told.push(EphemeralFact::SessionAssistantWindowChanged {
                session: session.into(),
            });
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
                self.publish_ephemerals(told).await;
            }
        };
        self.snapshots.coalesce(tell).await;

        let exit = view.record.exit.as_deref().filter(|exit| !exit.held);
        let exit = exit.filter(|exit| !same_applied_exit(exit, previous.record.exit.as_deref()));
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
        let sent = view.record.sent_files.iter();
        let sent = sent.filter(|(path, report)| new(previous.record.sent_files.get(*path), report));
        let (away, bridged): (Vec<_>, Vec<_>) = sent.partition(|(_, report)| report.away_from_home);
        let edited = view.record.edited_files.iter();
        let edited =
            edited.filter(|(path, report)| new(previous.record.edited_files.get(*path), report));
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
            record:
                RuntimeRecord {
                    core:
                        RuntimeCore {
                            live,
                            state_sequence,
                            state_reason,
                            quiet,
                            failure,
                            pick_failure,
                            turn,
                            auto_settle,
                            user_run,
                            driver_path,
                            branch,
                            last_model_request_at,
                            epoch: _,
                            revision: _,
                            state: _,
                            state_since: _,
                            state_updated: _,
                            silent: _,
                            last_user_run_at: _,
                            user_stop: _,
                            notification_stop: _,
                            harness_title: _,
                            last_seen: _,
                            driver_run_id: _,
                        },
                    standing_verdict: _,
                    judged_through: _,
                    conversation: _,
                    run_record_extra: _,
                    exit: _,
                    pull_requests: _,
                    sent_files: _,
                    edited_files: _,
                    background: _,
                },
            state_broadcast,
            terminal_title,
            assistant_window,
            state_origin: _,
            state_cause: _,
            state_touch: _,
            state_resolve: _,
            cost_initialized: _,
            cost: _,
            run: _,
            notification_run: _,
            overtime: _,
            first_report_at: _,
            awaiting_harness: _,
            initial_prompt_owed: _,
            key: _,
            succeeds: _,
            last_step_at: _,
            pending_conversation: _,
        } = view;
        let prev = &previous.record.core;
        let moved = *state_sequence != prev.state_sequence;
        let shown_with_state = *turn != prev.turn
            || *auto_settle != prev.auto_settle
            || *state_reason != prev.state_reason
            || *failure != prev.failure
            || *pick_failure != prev.pick_failure;
        let shown = *driver_path != prev.driver_path
            || (moved && !*quiet && *state_broadcast)
            || (!moved && shown_with_state)
            || (*user_run && !prev.user_run);
        Changes {
            live: *live != prev.live,
            branch: *branch != prev.branch,
            model_request: *last_model_request_at != prev.last_model_request_at,
            state: moved,
            shown,
            settled_by: settled_by(previous, view),
            terminal_title: *terminal_title != previous.terminal_title,
            assistant_window: *assistant_window != previous.assistant_window,
        }
    }

    fn runtime_facts(&self, renamed: bool) -> Vec<(MonitorRuntimeFactKind, Option<Settler>)> {
        let facts = [
            (self.live, MonitorRuntimeFactKind::LiveChanged, None),
            (renamed, MonitorRuntimeFactKind::Renamed, None),
            (self.branch, MonitorRuntimeFactKind::BranchChanged, None),
            (
                self.model_request && !self.state,
                MonitorRuntimeFactKind::ModelRequestStarted,
                None,
            ),
            (
                self.shown || self.settled_by.is_some(),
                MonitorRuntimeFactKind::StateChanged,
                self.settled_by,
            ),
        ];
        let told = facts.into_iter().filter(|(changed, ..)| *changed);
        told.map(|(_, kind, settler)| (kind, settler)).collect()
    }
}

fn settled_by(previous: &View, view: &View) -> Option<Settler> {
    let (before, now) = (&previous.record.core.turn, &view.record.core.turn);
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
    view.record.core.state_sequence != previous.record.core.state_sequence
        || ready_by_reason(previous, view)
        || harness_started(previous, view)
        || initial_prompt_taken(previous, view)
}

/// A session that is compacted before its close may take the request now.
pub(super) fn may_close_compacting(previous: &View, view: &View) -> bool {
    let unknown = |view: &View| view.record.conversation.native_id.is_empty();
    view.record.core.state_sequence != previous.record.core.state_sequence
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
    let (before, now) = (&previous.record.core, &view.record.core);
    now.state_sequence == before.state_sequence
        && !prompt_ready(&before.state, &before.state_reason)
        && prompt_ready(&now.state, &now.state_reason)
}
