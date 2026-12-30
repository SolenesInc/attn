//! What a fact about a session's state carries, so that a client is told what was true when it happened.

use attn_git::git::BranchInfo;
use attn_rt::bus::Event;
use attn_session_monitor::{AutoSettleView, RunRecord, Settler, StateView, TurnStamps, View};

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_STATE_CHANGED;
use attnd_base::sessions::runtime_facts::{
    RuntimeFactPayload, RuntimeSnapshot, session_runtime_fact,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl RuntimeSnapshot {
    pub fn into_view(self) -> View {
        let turn = self.turn;
        let auto_settle = self.auto_settle.unwrap_or_default();
        let branch = self.branch.unwrap_or_default();
        View {
            epoch: self.epoch,
            revision: self.revision,
            live: self.live,
            state: StateView {
                state: self.state,
                since: self.state_since,
                updated: self.state_updated,
                sequence: self.state_sequence,
                reason: self.state_reason,
                quiet: self.quiet,
                silent: self.silent,
                failure: self.failure,
                pick_failure: self.pick_failure,
                ..StateView::default()
            },
            user_run: self.user_run,
            last_user_run_at: self.last_user_run_at,
            user_stop: self.user_stop,
            notification_stop: self.notification_stop,
            turn: TurnStamps {
                opened_at: turn.opened_at,
                settled_at: turn.settled_at,
                settled_by: Settler::read(&turn.settled_by),
                snoozed_until: turn.snoozed_until,
                agent_at: turn.agent_at,
                requested_at: turn.requested_at,
                capture_at: turn.capture_at,
            },
            harness_title: self.harness_title,
            last_model_request_at: self.last_model_request_at,
            run_record: RunRecord {
                id: self.driver_run_id,
                path: self.driver_path,
                ..RunRecord::default()
            },
            auto_settle: AutoSettleView {
                fires_at: auto_settle.fires_at,
                held: auto_settle.held,
                dismiss_armed: auto_settle.dismiss_armed,
            },
            branch: BranchInfo {
                branch: branch.branch,
                is_worktree: branch.is_worktree,
                main_repo: branch.main_repo,
                repository: branch.repository,
                origin: branch.origin,
            },
            ..View::default()
        }
    }
}

#[methods]
impl Daemon {
    pub async fn session_state_changed_event(&self, session: &str) -> Event {
        match self.session_runtime_view(session).await {
            Some(view) => session_runtime_fact(SESSION_STATE_CHANGED, session, &view, None),
            None => Event::new(SESSION_STATE_CHANGED, session),
        }
    }

    pub async fn broadcast_session_state_changed(&self, session: &str) {
        let changed = self.session_state_changed_event(session).await;
        #[expect(
            clippy::disallowed_methods,
            reason = "the payload is read from the session after the write"
        )]
        self.publish_facts(vec![changed]).await;
    }

    /// The view that a fact of a session carries.
    pub fn carried_view(&self, event: &Event) -> Option<View> {
        let carried: Result<RuntimeFactPayload, _> = event.decode();
        let snapshot = carried.ok().and_then(|carried| carried.snapshot)?;
        Some(snapshot.into_view())
    }
}
