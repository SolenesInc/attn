//! The harnesses that this daemon runs, built in or registered by a plugin, and what attn asks of each.

use std::sync::{Arc, Weak};

use attn_adapters::plugin;
use attn_chats::builtin;
use attn_chats::chat::{Deps, ProcessTracker};
use attn_harness::harness::{
    Adapter, AdapterFacts, CallerResolver, Conversation, ConversationRef, ConversationStore,
    Executable, Health, Host, Installation, KINDS, Kind, PluginHost, Reach, RecoverPoint, Request,
    ResolvedCaller, RunEnd, SessionFacts, Signals, StateAuthority, TerminalEvent,
};
use attn_harness::{Error, sessionstate};
use attn_protocol::{ClaudeModReachMessage, ClaudeModReachResult};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::agents::chat_agents::RunningChatAgent;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::sessions::harnesses::Harnesses;

const AGENT_SHELL: &str = "shell";

pub fn register(f: &mut Features) {
    f.commands.machine(true, Daemon::read_claude_mod_reach);
    f.step(Step::StartHarnesses, |d, _| async move {
        d.start_harnesses(d.life.ctx()).await;
        Ok(())
    });
    f.step(Step::RecoverHarnessMonitors, |d, _| async move {
        let ctx = CancelCtx::background();
        d.recover_harnesses(&ctx, RecoverPoint::Monitors).await;
        Ok(())
    });
    f.step(Step::RecoverChatHarnesses, |d, home| async move {
        d.recover_chat_harnesses(&home).await;
        Ok(())
    });
}

struct DaemonChatProcesses(Weak<Daemon>);

impl ProcessTracker for DaemonChatProcesses {
    fn started(&self, journal: &str, session: &str, pid: i32, host_pid: i32) {
        if let Some(d) = self.0.upgrade() {
            d.chats.running_agents.lock().insert(
                journal.into(),
                RunningChatAgent {
                    session: attn_protocol::SessionID::new(session),
                    pid,
                    host_pid,
                },
            );
            d.machines.agent_limits.changed.notify_one();
        }
    }

    fn ended(&self, journal: &str) {
        if let Some(d) = self.0.upgrade() {
            d.chats.running_agents.lock().remove(journal);
        }
    }
}

/// What the chats of a harness open once one of them needs it.
pub fn chats(d: &Weak<Daemon>) -> Deps {
    let (hosts, log) = (d.clone(), d.clone());
    let running = |d: &Weak<Daemon>| d.upgrade().expect("a chat runs while its daemon does");
    Deps::new(
        Arc::new(move || {
            let d = running(&hosts);
            Box::pin(async move { Ok(d.chat_hosts()) })
        }),
        Arc::new(move || {
            let d = running(&log);
            Box::pin(async move { d.open_chat_log().await })
        }),
    )
    .with_tracker(Arc::new(DaemonChatProcesses(d.clone())))
}

#[methods]
impl Harnesses {
    /// `host` makes the host of an adapter whose own terminals go by that name.
    pub fn new(
        host: &dyn Fn(&str) -> Arc<dyn Host>,
        chats: &Deps,
        plugins: Arc<dyn PluginHost>,
    ) -> Harnesses {
        Harnesses {
            builtin: builtin::all(host, chats),
            plugins: plugin::Source::new(host(""), plugins),
        }
    }
}

#[methods]
impl Daemon {
    pub fn harnesses(&self) -> &Harnesses {
        self.sessions.harnesses()
    }

    pub fn knows_harness(&self, id: &str) -> bool {
        self.harnesses().find(id).is_ok()
    }

    pub fn facts_or_none(&self, id: &str, kind: Kind) -> AdapterFacts {
        let adapter = self.harnesses().adapter(id, kind);
        adapter.map(|adapter| adapter.facts()).unwrap_or_default()
    }

    /// Whether the harness takes a model and an effort when they are given.
    pub fn validate_harness_model_effort(
        &self,
        agent: &str,
        kind: Kind,
        model: &str,
        effort: &str,
    ) -> Result<(), Error> {
        if model.is_empty() && effort.is_empty() {
            return Ok(());
        }
        let harness = self.harnesses().find(agent)?;
        let asked = Request {
            model: !model.is_empty(),
            effort: !effort.is_empty(),
            ..Request::default()
        };
        harness.accept(&self.facts_or_none(&harness.id, kind), &asked)
    }

    pub async fn offered(&self, id: &str, kind: Kind) -> bool {
        match self.harnesses().adapter(id, kind) {
            Ok(adapter) => adapter.health(self.life.ctx()).await.offered,
            Err(_) => false,
        }
    }

    pub async fn harness_choices(&self) -> String {
        let mut offered = Vec::new();
        for harness in self.harnesses().all() {
            for kind in KINDS {
                if self.offered(&harness.id, kind).await {
                    offered.push(harness.id);
                    break;
                }
            }
        }
        format!("one of {}", offered.join(", "))
    }

    pub fn signals_of(&self, agent: &str, kind: Kind) -> Signals {
        if agent == AGENT_SHELL {
            return sessionstate::shell();
        }
        match self.harnesses().adapter(agent, kind) {
            Ok(adapter) => adapter.facts().signals,
            Err(_) => sessionstate::unregistered(),
        }
    }

    pub async fn conversations_of(&self, of: &ConversationRef) -> Arc<dyn ConversationStore> {
        let kind = self.kind_of(of.session.as_str()).await;
        self.harnesses()
            .adapter_of(&of.harness, kind)
            .conversations()
    }

    pub async fn session_adapter(&self, session: &str) -> Arc<dyn Adapter> {
        let (agent, kind, _) = self.store.session_lifetime(session).await;
        let kind = Kind::from_wire(&kind).unwrap_or(Kind::Terminal);
        self.harnesses().adapter_of(&agent, kind)
    }

    pub async fn conversation(&self, session: &str) -> Box<dyn Conversation> {
        self.conversation_for(&self.session_facts(session).await)
    }

    pub fn conversation_for(&self, facts: &SessionFacts) -> Box<dyn Conversation> {
        let adapter = self.harnesses().adapter_of(&facts.harness, facts.kind);
        adapter.conversation(facts)
    }

    pub async fn session_facts(&self, session: &str) -> SessionFacts {
        let mut facts =
            SessionFacts::new(attn_protocol::SessionID::new(session), "", Kind::Terminal);
        facts.lifetime = Some(self.lifetime(session).await);
        facts.terminal = self.primary_terminal(session).await;
        let store = self
            .store
            .across_profiles("build harness session facts by session id");
        if let Some(row) = store.session(session).await {
            facts.harness = row.agent;
            facts.kind = Kind::from_wire(&row.kind).unwrap_or(Kind::Terminal);
            facts.profile = row.profile_id.into_inner();
        }
        let conversation = store.session_conversation(session).await;
        facts.conversation = conversation.native_id;
        facts.path = conversation.transcript_path.into_unverified_string();
        let run = self.store.agent_driver_run(session).await;
        (facts.run, facts.run_owner, facts.route) = (run.run_id, run.plugin_name, run.route);
        facts
    }

    /// Whether attn can reach the agent of a session, on whichever machine runs it.
    pub async fn channel_reach(self: &Arc<Self>, session: &str) -> Reach {
        let asked = ClaudeModReachMessage {
            session_id: attn_protocol::SessionID::new(session),
            ..ClaudeModReachMessage::default()
        };
        let reach: Result<ClaudeModReachResult, _> = self.call(self.life.ctx(), asked).await;
        match reach {
            Ok(reach) => Reach {
                up: reach.reachable,
                reason: reach.reason.unwrap_or_default(),
            },
            Err(err) => Reach {
                up: false,
                reason: err.to_string(),
            },
        }
    }

    async fn read_claude_mod_reach(
        self: Arc<Self>,
        ctx: CancelCtx,
        asked: ClaudeModReachMessage,
    ) -> Result<ClaudeModReachResult, PartError> {
        let reach = self
            .local_channel_reach(&ctx, asked.session_id.as_str())
            .await;
        Ok(ClaudeModReachResult {
            reachable: reach.up,
            reason: Some(reach.reason).filter(|reason| !reason.is_empty()),
        })
    }

    /// Whether attn reaches an agent of the harness by a channel instead of typing.
    pub fn harness_has_channel(&self, agent: &str, kind: &attn_protocol::SessionKind) -> bool {
        let kind = Kind::from_wire(kind).unwrap_or(Kind::Terminal);
        self.adapter_of(agent, kind).channel().is_some()
    }

    pub async fn local_channel_reach(&self, ctx: &CancelCtx, session: &str) -> Reach {
        let facts = self.session_facts(session).await;
        let adapter = self.harnesses().adapter_of(&facts.harness, facts.kind);
        match adapter.channel() {
            Some(channel) => channel.reach(ctx, &facts).await,
            None => Reach::default(),
        }
    }

    pub async fn start_harnesses(&self, ctx: &CancelCtx) {
        for (harness, _, adapter) in self.harnesses().adapters() {
            if let Err(err) = adapter.start(ctx).await {
                self.logf(&format!("{}: {err}", harness.id));
            }
        }
    }

    pub async fn recover_harnesses(&self, ctx: &CancelCtx, point: RecoverPoint) {
        for (_, kind, adapter) in self.harnesses().adapters() {
            let waits_for_home = kind == Kind::Chat && point == RecoverPoint::Processes;
            if waits_for_home && self.role.idle_reason().is_some() {
                continue;
            }
            adapter.recover(ctx, point).await;
        }
    }

    pub async fn recover_chat_harnesses(&self, ctx: &CancelCtx) {
        for harness in self.harnesses().all() {
            if let Some(chat) = harness.adapter(Kind::Chat) {
                chat.recover(ctx, RecoverPoint::Processes).await;
            }
        }
    }

    pub async fn terminal_event(&self, terminal: &str, event: TerminalEvent) {
        for (_, _, adapter) in self.harnesses().adapters() {
            adapter.terminal(terminal, event.clone()).await;
        }
    }

    /// None for a caller that no harness knows.
    pub async fn resolve_caller(&self, caller: &str) -> Option<ResolvedCaller> {
        for (_, _, adapter) in self.harnesses().adapters() {
            if let Some(resolver) = adapter.caller_resolver()
                && let Some(resolved) = resolver.resolve_caller(caller).await
            {
                return Some(resolved);
            }
        }
        None
    }

    /// The adapter whose caller resolver gave out the credential, with the kind of the sessions it runs.
    pub fn credential_owner(&self, subject: &str) -> Option<(Kind, Arc<dyn Adapter>)> {
        let owns = |resolver: &dyn CallerResolver| resolver.owns_credential(subject);
        let adapters = self.harnesses().adapters().into_iter();
        let mut adapters = adapters.map(|(_, kind, adapter)| (kind, adapter));
        adapters.find(|(_, adapter)| adapter.caller_resolver().is_some_and(owns))
    }

    pub async fn run_ended(&self, adapter: &dyn Adapter, end: RunEnd) {
        if let Some(runs) = adapter.runs() {
            runs.run_ended(end).await;
        }
    }

    pub fn run_route(&self, facts: &SessionFacts) -> Option<String> {
        let adapter = self.harnesses().adapter_of(&facts.harness, facts.kind);
        adapter.runs()?.route(facts)
    }

    pub async fn harness_owns_state(&self, session: &str) -> bool {
        if self.store.agent_driver_run(session).await.run_id.is_empty() {
            return false;
        }
        let Some(row) = self
            .store
            .across_profiles("check harness state authority for session")
            .session(session)
            .await
        else {
            return false;
        };
        let kind = Kind::from_wire(&row.kind).unwrap_or(Kind::Terminal);
        self.signals_of(&row.agent, kind).state_authority == StateAuthority::ByHarness
    }

    pub async fn executable_health(
        &self,
        id: &str,
        kind: Kind,
        executable: &Executable,
        offered: bool,
    ) -> Health {
        let health = |installation, executable: &str, reason| Health {
            installation,
            offered,
            executable: executable.into(),
            reason,
        };
        let checking = || {
            let name = self.harnesses().harness_of(id).display_name;
            let reason = format!("checking the login environment for {name}");
            health(Installation::Unknown, &executable.default, reason)
        };
        if self.capturing_login_env() {
            return checking();
        }
        match self.machine_executable_of(id, kind, executable, "").await {
            Ok(path) => health(Installation::Installed, &path, String::new()),
            Err(_) if self.login_env_failed() => checking(),
            Err(missing) => health(Installation::Missing, &missing.name, missing.reason),
        }
    }
}
