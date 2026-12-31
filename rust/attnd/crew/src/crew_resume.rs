use std::sync::Arc;

use attn_protocol::SessionState;
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Brings back the last session of the member when a restart of the machine cut it off. False when there is none, or it
    /// does not come back, and the member then starts a new one.
    pub async fn revive_members_interrupted_session(self: &Arc<Self>, key: &str) -> bool {
        let latest = match self.store.member_latest_session(key).await {
            Ok(latest) => latest,
            Err(err) => {
                self.logf(&format!("crew: reading {key}'s latest session: {err}"));
                return false;
            }
        };
        let Some(session) = self
            .store
            .across_profiles("look up member's interrupted session by id")
            .session(latest.as_str())
            .await
        else {
            return false;
        };
        if session.state != SessionState::Recoverable {
            return false;
        }
        self.await_harness(&CancelCtx::background(), &session.agent)
            .await;
        if !self.knows_harness(&session.agent) {
            return false;
        }
        if let Err(err) = self.revive_session(latest.as_str(), 80, 24).await {
            self.logf(&format!(
                "crew: reviving {key}'s interrupted session {latest} failed: {err}"
            ));
            return false;
        }
        true
    }
}
