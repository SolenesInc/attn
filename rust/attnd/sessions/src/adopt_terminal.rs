//! A terminal outlived the daemon, and the session that it shows is not stored.

use std::sync::Arc;

use attn_foundation::protocol::AGENT_SHELL;
use attn_harness::Error;
use attn_protocol::Session;
use attn_protocol::go_values::STATE_LAUNCHING;
use attn_rt::golang::rfc3339_nano;
use attn_session_monitor::Evidence;

use crate::prelude::*;
use crate::recovered_evidence::recovered_state;
use attnd_base::sessions::adopt_terminal::Adoption;
use attnd_base::sessions::recovered_evidence::LiveTerminal;
use attnd_base::sessions::session_profile::LaunchPlacement;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// The caller holds the session's lifecycle, and keeps the cleanup of worktrees away.
    pub async fn adopt_live_terminal(self: &Arc<Self>, id: &str, live: LiveTerminal) -> Adoption {
        let Some(info) = live.info else {
            return Adoption::Unknown;
        };
        let (agent, directory) = (info.agent.trim().to_lowercase(), info.cwd.trim());
        if agent == AGENT_SHELL {
            return Adoption::Passed;
        }
        if agent.is_empty() || directory.is_empty() {
            return Adoption::Unknown;
        }
        let signals = self.signals_of(&agent, attn_harness::harness::Kind::Terminal);
        let state = recovered_state(&info, &signals).unwrap_or(STATE_LAUNCHING);
        let profile = match self.store.most_recently_used_profile().await {
            Ok(profile) => profile,
            Err(err) => {
                self.logf(&format!("worker reconciliation left runtime {id} without a session row: no profile to adopt it into: {err}"));
                return Adoption::Unknown;
            }
        };
        let now = rfc3339_nano(self.clock.wall());
        let session = Session {
            id: id.into(),
            agent,
            directory: directory.into(),
            profile_id: profile.id,
            state: state.into(),
            state_since: now.clone(),
            state_updated_at: now.clone(),
            last_seen: now,
            ..Session::default()
        };
        if let Err(err) = self.store_adopted(&session).await {
            self.logf(&format!(
                "worker reconciliation could not adopt runtime {id}: {err}"
            ));
            return Adoption::Unknown;
        }
        self.mark_session_live(id);
        self.start_session_monitor_seeded(&session, Evidence::default())
            .await;
        Adoption::Adopted
    }

    async fn store_adopted(self: &Arc<Self>, session: &Session) -> Result<(), Error> {
        self.store.add_checked(session.clone(), "").await?;
        let placement = LaunchPlacement {
            reopen: true,
            ..LaunchPlacement::default()
        };
        self.place_announcing(session, Some(&placement), None, None)
            .await?;
        Ok(())
    }
}
