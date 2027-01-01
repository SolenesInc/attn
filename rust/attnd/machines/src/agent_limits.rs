//! Keeps the agents of this machine within the memory that its settings allow them.

use std::collections::HashSet;

use attn_foundation::config;
use attn_foundation::protocol::AGENT_SHELL;
use attn_foundation::setting::{AGENT_MEMORY_LIMIT, AGENT_MEMORY_LIMITS_ENABLED, parse_bool};
use attn_machine::agent_limits::{Agent, Asked, Failure, Limiter, Limits, check};
use attn_rt::pausepoint;

use crate::prelude::*;
use attnd_base::pausepoints::AGENT_LIMITS_APPLIED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.setting_check(
        &AGENT_MEMORY_LIMIT,
        |_, _, value| async move { check(&value) },
    );
    f.setting_changed(
        [&AGENT_MEMORY_LIMITS_ENABLED, &AGENT_MEMORY_LIMIT],
        |d, _| async move { d.machines.agent_limits.changed.notify_one() },
    );
}

#[methods]
impl Daemon {
    pub async fn run_agent_limits_loop(&self) {
        let mut limiter = Limiter::new(&config::instance());
        let mut told = HashSet::new();
        // The daemon before this one may have left limits that are off by now.
        let mut was_on = true;
        loop {
            let on = parse_bool(&self.setting(&AGENT_MEMORY_LIMITS_ENABLED));
            if on || was_on {
                self.limit_agents(&mut limiter, &mut told, on).await;
                pausepoint::at(AGENT_LIMITS_APPLIED).await;
            }
            was_on = on;
            tokio::select! {
                biased;
                () = self.life.done().cancelled() => return,
                () = self.machines.agent_limits.changed.notified() => {}
            }
        }
    }

    async fn limit_agents(&self, limiter: &mut Limiter, told: &mut HashSet<String>, on: bool) {
        let limits = match on {
            true => match self.agent_limits().await {
                Ok(limits) => limits,
                Err(err) => return self.logf(&format!("agent limits: {err}")),
            },
            false => None,
        };
        let asked = Asked {
            ends_agents_first: on,
            agents: self
                .agents_to_limit(limits.map(|limits| limits.agent))
                .await,
            shared: limits.map(|limits| limits.shared),
        };
        for failure in limiter.apply(asked).await {
            let (whose, line) = match failure {
                Failure::Unavailable(why) => (
                    String::new(),
                    format!("this machine cannot limit agents: {why}"),
                ),
                Failure::Shared(why) => (
                    "shared".into(),
                    format!("all agents together run without a limit: {why}"),
                ),
                Failure::Agent { id, root, why } => (
                    format!("{id} {root}"),
                    format!("agent {id} (pid {root}) runs without its limit: {why}"),
                ),
            };
            if told.insert(whose) {
                self.logf(&format!("agent limits: {line}"));
            }
        }
    }

    async fn agent_limits(&self) -> Result<Option<Limits>, String> {
        let memory = self.machines.vitals.memory().await?;
        Limits::of(memory, &self.setting(&AGENT_MEMORY_LIMIT))
    }

    async fn agents_to_limit(&self, limit: Option<u64>) -> Vec<Agent> {
        let mut agents = Vec::new();
        for (terminal, root) in self.backend.shell_pids() {
            let info = self.backend.session_info(self.life.ctx(), &terminal).await;
            if info.is_ok_and(|info| info.agent != AGENT_SHELL) {
                let id = self.terminals.owner(&terminal).unwrap_or(terminal);
                agents.push(Agent { id, root, limit });
            }
        }
        let chats = self.chat_agent_pids().into_iter();
        agents.extend(chats.map(|(id, root)| Agent { id, root, limit }));
        agents
    }
}
