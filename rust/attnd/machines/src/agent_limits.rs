//! Keeps the agents of this machine within the memory that its settings, and the user for single agents, allow them.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::config;
use attn_foundation::protocol::AGENT_SHELL;
use attn_foundation::setting::{AGENT_MEMORY_LIMIT, AGENT_MEMORY_LIMITS_ENABLED, parse_bool};
use attn_harness::harness::Kind;
use attn_machine::agent_limits::{Agent, Applied, Asked, Failure, Limiter, Limits, check};
use attn_protocol::{
    AgentMemoryLimits, AgentMemoryLimitsMessage, AgentMemoryLimitsSet, SessionID, TerminalID,
};
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};

use crate::prelude::*;
use attnd_base::pausepoints::AGENT_LIMITS_APPLIED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::machines::agent_limits::Limited;

const BURST_TIMER: &str = "agent-memory-burst";

// A build that meets its limit loses several programs one after the other, and the agent hears of them once. Receipt: s-a94475.
const QUIET: Duration = Duration::from_secs(10);
// A program that is ended and started again without end never goes quiet.
const LONGEST_BURST: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct WhoseHit {
    pub agents: Vec<String>,
    pub on_server: bool,
    /// The terminal where the programs ran, when the agent opened one for them.
    pub terminal: Option<SessionID>,
}

pub fn register(f: &mut Features) {
    f.setting_check(
        &AGENT_MEMORY_LIMIT,
        |_, _, value| async move { check(&value) },
    );
    f.setting_changed(
        [&AGENT_MEMORY_LIMITS_ENABLED, &AGENT_MEMORY_LIMIT],
        |d, _| async move { d.machines.agent_limits.changed.notify_one() },
    );
    f.commands.machine(true, Daemon::agent_limits_here);
}

#[methods]
impl Daemon {
    pub async fn run_agent_limits_loop(self: &Arc<Self>) {
        let mut limiter = Limiter::new(&config::instance());
        let mut told = HashSet::new();
        // The daemon before this one may have left limits that are off by now.
        let mut was_on = true;
        let mut burst = None;
        let mut burst_until = self.clock.now();
        let mut hit: HashMap<i32, WhoseHit> = HashMap::new();
        loop {
            let on = parse_bool(&self.setting(&AGENT_MEMORY_LIMITS_ENABLED));
            if on || was_on {
                self.limit_agents(&mut limiter, &mut told, on).await;
                pausepoint::at(AGENT_LIMITS_APPLIED).await;
            }
            was_on = on;
            loop {
                let burst_ends = async {
                    match &mut burst {
                        Some(timer) => attn_rt::Timer::fired(timer).await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    biased;
                    () = self.life.done().cancelled() => return,
                    () = self.machines.agent_limits.changed.notified() => break,
                    _ = burst_ends => {
                        burst = None;
                        for hit_by in limiter.take_hits().await {
                            let whose = hit.remove(&hit_by.root).unwrap_or_default();
                            self.report_memory_hit(hit_by, whose).await;
                        }
                        hit.clear();
                    }
                    root = limiter.next_hit() => {
                        let now = self.clock.now();
                        if burst.is_none() {
                            burst_until = now + LONGEST_BURST;
                        }
                        let left = burst_until.duration_since(now).unwrap_or_default();
                        burst = Some(self.clock.new_timer(BURST_TIMER, QUIET.min(left)));
                        if let Entry::Vacant(whose) = hit.entry(root) {
                            whose.insert(self.whose_hit(root).await);
                        }
                    }
                }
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
        let (agents, own) = self.agents_to_limit(limits).await;
        let limit_of: HashMap<i32, Option<u64>> = agents
            .iter()
            .map(|agent| (agent.root, agent.limit))
            .collect();
        let asked = Asked {
            ends_agents_first: on,
            agents,
            shared: limits.map(|limits| limits.shared),
        };
        let Applied { limited, failures } = limiter.apply(asked).await;
        let holds = limited.into_iter().filter_map(|root| {
            let limit = (*limit_of.get(&root)?)?;
            let is_own = own.contains(&root);
            Some((root, Limited { limit, is_own }))
        });
        *self.machines.agent_limits.limited.lock() = holds.collect();
        for failure in failures {
            let (whose, line) = match failure {
                Failure::Unavailable(why) => (
                    String::new(),
                    format!("this machine cannot limit agents: {why}"),
                ),
                Failure::Shared(why) => (
                    "shared".into(),
                    format!("all agents together run without a limit: {why}"),
                ),
                Failure::Unnoticed(why) => (
                    "unnoticed".into(),
                    format!("agents are not told when a limit ends a program of theirs: {why}"),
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

    pub(super) async fn limits_now(&self) -> Result<Option<Limits>, String> {
        match parse_bool(&self.setting(&AGENT_MEMORY_LIMITS_ENABLED)) {
            true => self.agent_limits().await,
            false => Ok(None),
        }
    }

    async fn agent_limits_here(
        self: Arc<Self>,
        _: CancelCtx,
        _: AgentMemoryLimitsMessage,
    ) -> Result<AgentMemoryLimits, PartError> {
        Ok(AgentMemoryLimits {
            limits: self.limits_that_hold().await?,
        })
    }

    pub(super) async fn limits_that_hold(&self) -> Result<Option<AgentMemoryLimitsSet>, String> {
        let limits = self.limits_now().await?;
        let limits_any = !self.machines.agent_limits.limited.lock().is_empty();
        Ok(limits
            .filter(|_| limits_any)
            .map(|limits| AgentMemoryLimitsSet {
                agent: limits.agent as i64,
                shared: limits.shared as i64,
                memory: limits.memory as i64,
            }))
    }

    /// The agents, the terminals that agents opened and the servers that run here, and the root processes of those with a limit that the user gave.
    async fn agents_to_limit(&self, limits: Option<Limits>) -> (Vec<Agent>, HashSet<i32>) {
        let given = match limits {
            Some(limits) => self.given_limits(limits).await,
            None => HashMap::new(),
        };
        let of_agents = self.store.terminals_of_agents().await;
        let mut agents = Vec::new();
        for (terminal, root) in self.backend.shell_pids() {
            let info = self.backend.session_info(self.life.ctx(), &terminal).await;
            let id = self.terminals.owner(&terminal).unwrap_or(terminal);
            let limits = |agent: &str| agent != AGENT_SHELL || of_agents.contains_key(id.as_str());
            if info.is_ok_and(|info| limits(&info.agent)) {
                agents.push((id, root));
            }
        }
        agents.extend(self.chat_agent_pids());
        let own = agents
            .iter()
            .filter(|(id, _)| given.contains_key(id))
            .map(|(_, root)| *root)
            .collect();
        let agents = agents.into_iter().map(|(id, root)| Agent {
            limit: limits.map(|limits| given.get(&id).copied().unwrap_or(limits.agent)),
            id,
            root,
        });
        (agents.collect(), own)
    }

    /// The limit of each agent here that the user gave one, and of each server that runs such agents: the highest of them.
    async fn given_limits(&self, limits: Limits) -> HashMap<String, u64> {
        let mut given: HashMap<String, u64> = HashMap::new();
        for (session, text) in self.store.session_memory_limits().await {
            if !self.session_host(session.as_str()).await.is_empty() {
                continue;
            }
            let limit = match limits.own(&text) {
                Ok(limit) => limit.min(limits.shared),
                Err(err) => {
                    self.logf(&format!("agent limits: the limit of {session}: {err}"));
                    continue;
                }
            };
            if let Some(server) = self.server_of(session.as_str()).await {
                let of_server = given.entry(server.into_inner()).or_insert(limits.agent);
                *of_server = limit.max(*of_server);
            }
            given.insert(session.into_inner(), limit);
        }
        given
    }

    /// The terminal of the server that the agent runs on with others.
    async fn server_of(&self, session: &str) -> Option<TerminalID> {
        let (agent, kind, _) = self.store.session_lifetime(session).await;
        let kind = Kind::from_wire(&kind).unwrap_or(Kind::Terminal);
        let facts = self.harnesses().adapter_of(&agent, kind).facts();
        let Some(terminal) = facts.shared_chat_server else {
            return self.monitor_anchor(session).await;
        };
        let chats = self.chat_agent_pids();
        if chats.iter().any(|(chat, _)| chat == session) {
            return None;
        }
        let session = self
            .store
            .across_profiles("read the profile whose server runs a chat")
            .session(session)
            .await?;
        Some(terminal(session.profile_id.as_str()))
    }

    /// For a server, the agents that work on it now.
    async fn whose_hit(&self, root: i32) -> WhoseHit {
        let chats = self.chat_agent_pids();
        if let Some((chat, _)) = chats.into_iter().find(|(_, pid)| *pid == root) {
            return WhoseHit {
                agents: vec![chat],
                ..WhoseHit::default()
            };
        }
        let terminals = self.backend.shell_pids();
        let Some((terminal, _)) = terminals.into_iter().find(|(_, pid)| *pid == root) else {
            return WhoseHit::default();
        };
        let Some(session) = self.terminals.owner(&terminal) else {
            return WhoseHit {
                agents: self.agents_at_work_on(&terminal).await,
                on_server: true,
                terminal: None,
            };
        };
        let of_agents = self.store.terminals_of_agents().await;
        match of_agents.get_key_value(session.as_str()) {
            Some((terminal, agent)) => WhoseHit {
                agents: vec![agent.as_str().to_owned()],
                terminal: Some(terminal.clone()),
                on_server: false,
            },
            None => WhoseHit {
                agents: vec![session],
                ..WhoseHit::default()
            },
        }
    }

    async fn agents_at_work_on(&self, server: &str) -> Vec<String> {
        let sessions = self
            .store
            .across_profiles("find the agents that work on a server whose program the kernel ended")
            .sessions(attn_protocol::SessionState::Working.as_str())
            .await;
        let mut working = Vec::new();
        for session in sessions {
            let on = self.server_of(session.id.as_str()).await;
            if on.is_some_and(|on| on.as_str() == server)
                && self.session_host(session.id.as_str()).await.is_empty()
            {
                working.push(session.id.into_inner());
            }
        }
        working
    }
}
