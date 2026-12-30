//! The agents that a stop of the machine ended come back by themselves.

use std::sync::Arc;

use attn_foundation::protocol::AGENT_SHELL;
use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_protocol::Session;
use attn_rt::{CancelCtx, pausepoint};
use attn_session_monitor::session_lifecycle::SessionPhase;

use crate::prelude::*;
use crate::session_lifetime::is_chat;
use attnd_base::pausepoints;
use attnd_base::sessions::spawn_pipeline::deref;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const REVIVED_COLS: i64 = 80;

const REVIVED_ROWS: i64 = 24;

pub fn register(f: &mut Features) {
    f.step(Step::ReviveRecoverableAgents, |d, home| async move {
        d.revive_recoverable_agents(&home, "").await;
        Ok(())
    });
}

#[methods]
impl Daemon {
    /// Starts the agents again whose terminals a stop of the machine ended.
    pub async fn revive_recoverable_agents(self: &Arc<Self>, home: &CancelCtx, host: &str) {
        if home.err().is_some() {
            return;
        }
        pausepoint::at(pausepoints::RECOVERABLE_AGENTS_REVIVING).await;
        for session in self
            .store
            .across_profiles("revive recoverable agents across profiles")
            .sessions("")
            .await
        {
            if home.err().is_some() || self.life.done().is_cancelled() {
                return;
            }
            if !self.comes_back(&session, host).await {
                continue;
            }
            let id = &*session.id;
            let revived = Box::pin(self.revive_session(id, REVIVED_COLS, REVIVED_ROWS)).await;
            if let Err(err) = revived {
                self.logf(&format!("recovery: reviving session {id} failed: {err}"));
            }
        }
    }

    async fn comes_back(&self, session: &Session, host: &str) -> bool {
        let id = &*session.id;
        let phase = self.session_lifecycle_phase(id).await;
        if matches!(phase, SessionPhase::Launching | SessionPhase::Closing) {
            return false;
        }
        let served_unseen = || async {
            self.server_owns(id).await
                && !self.hidden(id).await
                && self
                    .store
                    .across_profiles("check session exit during startup revival")
                    .session_exit(id)
                    .await
                    .is_none()
                && !self.session_live(id).await
        };
        if session.state != STATE_RECOVERABLE && !served_unseen().await {
            return false;
        }
        deref(&session.host) == host
            && !self.copied_session(id).await
            && session.agent != AGENT_SHELL
            && self.knows_harness(&session.agent)
            && !is_chat(session)
    }
}
