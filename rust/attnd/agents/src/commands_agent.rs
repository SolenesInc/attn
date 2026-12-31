use std::collections::HashMap;
use std::sync::Arc;

use attn_foundation::command::{AgentListArgs, Caller, HandlerError, Then};
use attn_protocol::{AgentListResult, AgentListRow};
use attn_rt::CancelCtx;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.catalog_legacy("agent list", Daemon::run_agent_list);
}

#[methods]
impl Daemon {
    async fn run_agent_list(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: AgentListArgs,
    ) -> Result<Then, HandlerError> {
        let profiles = self.live_protocol_profiles().await?;
        let names: HashMap<String, String> = profiles
            .into_iter()
            .map(|profile| (profile.id.into_inner(), profile.name))
            .collect();
        let sessions = self.sessions_for_caller(&caller).await;
        let shown = self.sessions_for_broadcast(sessions).await;
        let mut tended = self.tended_seeds(&caller.profile).await?;
        let mut agents: Vec<AgentListRow> = shown
            .into_iter()
            .filter(|session| caller.sees(session.profile_id.as_str()))
            .map(|session| AgentListRow {
                tended_seeds: tended.remove(&session.id).unwrap_or_default(),
                id: session.id.into_inner(),
                label: session.label,
                agent: session.agent,
                profile: names
                    .get(session.profile_id.as_str())
                    .cloned()
                    .unwrap_or_default(),
                directory: session.directory.into_unverified_string(),
                state: session.state.as_str().to_owned(),
                turn_owed: session.turn_owed.unwrap_or_default(),
                member: session.crew_member_name.unwrap_or_default(),
                member_key: session.crew_member.filter(|key| !key.is_empty()),
            })
            .collect();
        agents.sort_by(|a, b| (&a.profile, &a.label).cmp(&(&b.profile, &b.label)));
        Then::answer(&AgentListResult { agents })
    }
}
