//! The memory limit that the user gives one agent, until that agent closes.

use std::sync::Arc;

use attn_foundation::command::{CommandError, RefusalCode};
use attn_foundation::protocol::AGENT_SHELL;
use attn_foundation::setting::AGENT_MEMORY_LIMITS_ENABLED;
use attn_machine::agent_limits::{Limits, check_own};
use attn_protocol::{
    AgentMemoryLimits, AgentMemoryLimitsMessage, Session, SessionMemoryLimitResultMessage,
    SetSessionMemoryLimitMessage,
};
use attn_rt::receive::{From, Holds, Recovery, Rules, within_profile};
use attn_values::said;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::answer_set_session_memory_limit,
        Holds,
        within_profile(|d: &Daemon, profile, m: &SetSessionMemoryLimitMessage| {
            Box::pin(d.require_session_in_profile(profile, m.session_id.as_str()))
        }),
        Recovery::Served,
        Rules {
            refuses: Some(|d, client, m: &SetSessionMemoryLimitMessage, refusal| {
                let done = Err(refusal.reason().into());
                d.send_to_client(client, &result(&m.request_id, done));
            }),
            ..Rules::default()
        },
    );
}

fn result(request_id: &str, done: Result<String, String>) -> SessionMemoryLimitResultMessage {
    SessionMemoryLimitResultMessage {
        request_id: request_id.into(),
        success: done.is_ok(),
        error: done.err(),
        ..SessionMemoryLimitResultMessage::new()
    }
}

fn not_limited(why: &str) -> CommandError {
    CommandError::refuse(RefusalCode::MemoryNotLimited, why)
}

#[methods]
impl Daemon {
    async fn answer_set_session_memory_limit(
        self: Arc<Self>,
        from: From<Self>,
        m: SetSessionMemoryLimitMessage,
    ) {
        let limit = m.limit.as_deref().unwrap_or_default();
        let done = self.set_session_memory_limit(m.session_id.as_str(), limit);
        let done = done.await.map_err(|err| err.to_string());
        self.send_to_client(&from.client, &result(&m.request_id, done));
    }

    /// Gives the agent a limit of its own, or with an empty one the normal limit again. Returns what holds then.
    pub async fn set_session_memory_limit(
        self: &Arc<Self>,
        id: &str,
        limit: &str,
    ) -> Result<String, CommandError> {
        let gone = || {
            CommandError::refuse(
                RefusalCode::SessionNotFound,
                format!("no live session {id}"),
            )
        };
        let profile = self.store.session_profile_id(id).await;
        let store = self
            .store
            .for_profile(profile.map_err(|_| gone())?.as_str());
        let session = store.session(id).await.ok_or_else(gone)?;
        let limit = limit.trim();
        let holds = match limit {
            "" => "has the normal memory limit again".to_owned(),
            limit => self.admit_memory_limit(&session, limit).await?,
        };
        if !store.set_session_memory_limit(id, limit).await {
            return Err(gone());
        }
        self.machines.agent_limits.changed.notify_one();
        let Some(host) = self.unreachable_session_host(id).await else {
            return Ok(holds);
        };
        let machine = self.outpost_name(&host).await;
        Ok(match limit {
            "" => format!("returns to the normal memory limit once {machine} is reachable"),
            limit => format!("can use {limit} of memory once {machine} is reachable"),
        })
    }

    async fn admit_memory_limit(
        self: &Arc<Self>,
        session: &Session,
        limit: &str,
    ) -> Result<String, CommandError> {
        let bad = |why: String| CommandError::refuse(RefusalCode::BadMemoryLimit, why);
        check_own(limit).map_err(bad)?;
        if session.agent == AGENT_SHELL
            && !(self.store.terminals_of_agents().await).contains_key(&session.id)
        {
            return Err(not_limited(
                "attn does not limit this terminal: it limits only agents and agent-opened terminals",
            ));
        }
        if !self.on(&AGENT_MEMORY_LIMITS_ENABLED) {
            return Err(not_limited("memory limits for agents are off"));
        }
        let id = session.id.as_str();
        if self.unreachable_session_host(id).await.is_some() {
            return Ok(format!("can use {limit}"));
        }
        let asked = AgentMemoryLimitsMessage {
            host: session.host.clone().unwrap_or_default(),
            ..AgentMemoryLimitsMessage::new()
        };
        let there: AgentMemoryLimits =
            self.call_machine(self.life.ctx(), asked)
                .await
                .map_err(|source| CommandError::Internal {
                    op: "read the memory limits of the machine",
                    source,
                })?;
        let Some(there) = there.limits else {
            return Err(not_limited(
                "no agent on this agent's machine has a memory limit",
            ));
        };
        let there = Limits {
            agent: there.agent as u64,
            shared: there.shared as u64,
            memory: there.memory as u64,
        };
        let own = there.own(limit).map_err(bad)?;
        if own > there.shared {
            let (own, most) = (said(own), said(there.shared));
            let why = format!(
                "{own} is more than the {most} that all agents on that machine may use together"
            );
            return Err(CommandError::refuse(
                RefusalCode::AboveSharedMemoryLimit,
                why,
            ));
        }
        Ok(format!("can use {} of memory", said(own)))
    }
}
