//! Moves a chat to another harness once the one it leaves has ended.

use std::sync::Arc;

use attn_foundation::crashpoint;
use attn_harness::Error;
use attn_harness::harness::{Choice, Kind, ModelGiven};
use attn_protocol::{SessionAgentSaveMessage, SessionAgentSaveResult, SessionID};
use attn_rt::bus::Event;
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use attn_store::ChatHarness;

use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_REREGISTERED;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.machine(false, Daemon::save_session_agent);
}

fn named(value: &str) -> Option<String> {
    Some(value.to_string()).filter(|value| !value.is_empty())
}

#[methods]
impl Daemon {
    /// The harness that a chat leaves has ended, and the chosen one takes over.
    pub async fn chat_left(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        to: &Choice,
    ) -> Result<(), Error> {
        crashpoint::at(pausepoints::CHAT_SWITCH_LEFT).await;
        pausepoint::at(pausepoints::CHAT_SWITCH_LEFT).await;
        let switched = self.switch_chat(ctx, session, to).await;
        let failed = switched.as_ref().err().map(ToString::to_string);
        pausepoint::done(pausepoints::CHAT_SWITCH_DONE, failed.as_deref()).await;
        switched
    }

    async fn chat_leaves_for(&self, session: &str, to: &Choice) -> Result<bool, Error> {
        let log = self.open_chat_log().await?;
        let head = log.chat(session).head().await?;
        Ok(head.leaving_for.as_ref() == Some(to))
    }

    pub async fn switch_chat(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        to: &Choice,
    ) -> Result<(), Error> {
        let _switching = ctx.wait(self.chats.switching.lock(session.into())).await?;
        if !self.chat_leaves_for(session, to).await? {
            return match self.agent_of(session).await == to.harness {
                true => Ok(()),
                false => Err(format!("chat {session} did not switch to {}", to.harness).into()),
            };
        }
        let save = SessionAgentSaveMessage {
            session_id: SessionID::new(session),
            agent: to.harness.clone(),
            model: named(&to.model),
            effort: named(&to.effort),
            ..SessionAgentSaveMessage::new()
        };
        let saved: SessionAgentSaveResult = self.call(ctx, save).await?;
        if let Some(copy) = saved.copy.filter(|copy| !copy.is_empty()) {
            self.apply_session_copy(ctx, copy).await?;
        }
        self.relearn_monitor_adapter_locked(session).await;
        pausepoint::at(pausepoints::CHAT_SWITCH_SAVED).await;
        let still = self.chat_leaves_for(session, to).await?;
        if !still || self.agent_of(session).await != to.harness {
            return Ok(());
        }
        let chat = self.chat_of(session).await?;
        let given = ModelGiven::Recorded;
        chat.model(ctx, session, "", &to.model, &to.effort, given)
            .await?;
        Ok(())
    }

    async fn save_session_agent(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: SessionAgentSaveMessage,
    ) -> Result<SessionAgentSaveResult, PartError> {
        let (session, agent) = (m.session_id.as_str(), &m.agent);
        let remote = self.require_origin_runs(&ctx, session).await?;
        self.harnesses().adapter(agent, Kind::Chat)?;
        let to = Choice {
            harness: agent.clone(),
            model: m.model.unwrap_or_default(),
            effort: m.effort.unwrap_or_default(),
        };
        if !remote && !self.chat_leaves_for(session, &to).await? {
            return Err(format!("chat {session} is not switching to {agent}").into());
        }
        let to = ChatHarness {
            agent_tools: self.carries_agent_tools(agent, Kind::Chat).await,
            agent: to.harness,
            model: to.model.into(),
            effort: to.effort,
        };
        let facts = vec![Event::new(SESSION_REREGISTERED, session)];
        self.store.set_session_agent(session, to, facts).await?;
        crashpoint::at(pausepoints::CHAT_SWITCH_SAVED).await;
        if !remote {
            self.relearn_monitor_adapter_locked(session).await;
        }
        self.announce_committed().await;
        let copy = match remote {
            true => Some(self.store.home().session_copy(session).await?),
            false => None,
        };
        Ok(SessionAgentSaveResult { copy })
    }

    pub async fn chat_switch_failed(&self, session: &str) {
        if let Err(err) = self.relearn_monitor_adapter(self.life.ctx(), session).await {
            self.logf(&format!(
                "chat {session}: sync monitor after a switch that failed: {err}"
            ));
            return;
        }
        let Ok(chat) = self.chat_of(session).await else {
            return;
        };
        if let Err(err) = chat.goes_on_with(session).await {
            self.logf(&format!(
                "chat {session}: go on after a switch that failed: {err}"
            ));
        }
    }

    pub async fn relearn_monitor_adapter(
        &self,
        ctx: &CancelCtx,
        session: &str,
    ) -> Result<(), Error> {
        let Some(monitor) = self.session_monitor(session) else {
            return Ok(());
        };
        let agent = self.agent_of(session).await;
        if agent.is_empty() || monitor.agent() == agent {
            return Ok(());
        }
        let _switching = ctx.wait(self.chats.switching.lock(session.into())).await?;
        self.relearn_monitor_adapter_locked(session).await;
        Ok(())
    }

    pub async fn relearn_monitor_adapter_locked(&self, session: &str) {
        let Some(monitor) = self.session_monitor(session) else {
            return;
        };
        let agent = self.agent_of(session).await;
        if agent.is_empty() || monitor.agent() == agent {
            return;
        }
        monitor.switched(&agent).await;
        self.push_monitor_policy(session).await;
    }
}
