use attn_protocol::Session;
use attn_rt::bus::Event;
use attn_rt::golang::parse_rfc3339;
use attn_store::{Result, SessionExitWrite, SessionRuntimeBundle, SessionRuntimeState};

use crate::daemon::Daemon;
use crate::daemon::projections::{SESSION_LIVE_CHANGED, SESSION_STATE_CHANGED};

impl Daemon {
    /// Go's storedMonitorView. What this daemon does not watch is saved again as it is stored.
    async fn stored_runtime(&self, session: &Session) -> SessionRuntimeState {
        let id = &session.id;
        let records = self.store.session_runtime_records(id).await;
        let updated = parse_rfc3339(&session.state_updated_at);
        let last_request = session.last_model_request_at.as_deref();
        let mut runtime = SessionRuntimeState {
            live: records.live,
            state: session.state.clone(),
            since: parse_rfc3339(&session.state_since),
            updated,
            turn: self.store.turn_stamps(id).await,
            last_model_request_at: last_request.and_then(parse_rfc3339).or(updated),
            driver: self.store.agent_driver_run(id).await,
            driver_metadata: self.store.agent_metadata(id).await,
            driver_transcript: self.store.agent_driver_transcript_path(id).await,
            harness_title: self.store.session_labels(id).await.harness_title,
            last_seen: parse_rfc3339(&session.last_seen),
            pull_requests: records.pull_requests,
            conversation_native_id: records.conversation_native_id,
            conversation_transcript_path: records.conversation_transcript_path,
            server_completion: records.server_completion,
            background: records.background,
            notification_stop: records.notification_stop,
            judged_through: records.judged_through,
            ..SessionRuntimeState::default()
        };
        let text = |field: &Option<String>| field.clone().unwrap_or_default();
        let branch = &mut runtime.branch;
        branch.branch = text(&session.branch);
        branch.is_worktree = session.is_worktree.unwrap_or_default();
        branch.main_repo = text(&session.main_repo);
        branch.repository = text(&session.repository);
        branch.origin = text(&session.repository_origin);
        runtime
    }

    /// Go's SaveRuntime, with the facts of its monitorRuntimeFacts. The caller holds the session's lock in `monitors`.
    /// False when the session is not open.
    pub async fn save_session_runtime(
        &self,
        id: &str,
        state: &str,
        live: bool,
        exit: Option<SessionExitWrite>,
    ) -> Result<bool> {
        let Some(session) = self.store.session(id).await else {
            return Ok(false);
        };
        let now = self.clock.wall();
        let mut runtime = self.stored_runtime(&session).await;
        let mut facts = Vec::new();
        if runtime.live != live {
            runtime.live = live;
            facts.push(Event::new(SESSION_LIVE_CHANGED, id));
        }
        if runtime.state != state {
            runtime.state = state.into();
            (runtime.since, runtime.updated) = (Some(now), Some(now));
            facts.push(Event::new(SESSION_STATE_CHANGED, id));
        }
        let bundle = SessionRuntimeBundle {
            runtime: Some(runtime),
            exit_screen: exit,
            ..SessionRuntimeBundle::default()
        };
        let saved = self
            .store
            .save_session_runtime_bundle(id, bundle, facts, now, |_| {});
        Ok(saved.await?.0)
    }
}
