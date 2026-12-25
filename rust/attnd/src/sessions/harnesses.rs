//! The harnesses that this daemon runs, built in or registered by a plugin, and what attn asks of each.

use std::sync::Arc;

use attn_adapters::claude::{CLAUDE_ID, ClaudeHarness};
use attn_adapters::codex::{self, CODEX_ID};
use attn_adapters::plugin::Source;
use attn_adapters::{chatdef, opencode};
use attn_harness::Error;
use attn_harness::harness::{
    Adapter, AdapterFacts, CallerResolver, ChatAdapter, Conversation, ConversationRef,
    ConversationStore, Executable, Harness, Health, Host, Installation, KINDS, Kind, PluginHost,
    Reach, RecoverPoint, Request, ResolvedCaller, RunEnd, SessionFacts, Signals, StateAuthority,
    TerminalEvent,
};
use attn_harness::sessionstate;
use attn_protocol::{ClaudeModReachMessage, ClaudeModReachResult};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::golang::text::to_lower;
use attn_rt::receive::PartError;

use crate::daemon::{Daemon, Features, Step};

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

pub struct Harnesses {
    builtin: Vec<Harness>,
    plugins: Arc<Source>,
}

impl Harnesses {
    /// `host` makes the host of an adapter whose own terminals go by that name. `chats` gives the adapter that runs a
    /// harness as a chat.
    pub fn new(
        host: &dyn Fn(&str) -> Arc<dyn Host>,
        chats: &dyn Fn(&chatdef::Definition) -> Option<Arc<dyn ChatAdapter>>,
        plugins: Arc<dyn PluginHost>,
    ) -> Harnesses {
        let terminal = |id: &str| -> Option<Arc<dyn Adapter>> {
            match id {
                CLAUDE_ID => Some(Arc::new(ClaudeHarness::new(host("")))),
                CODEX_ID => Some(codex::new(host)),
                chatdef::OPEN_CODE_ID => Some(opencode::new(host)),
                _ => None,
            }
        };
        let builtin = chatdef::definitions().iter().map(|def| Harness {
            terminal: terminal(def.id()),
            chat: chats(def),
            ..def.harness.clone()
        });
        Harnesses {
            builtin: builtin.collect(),
            plugins: Source::new(host(""), plugins),
        }
    }

    pub fn all(&self) -> Vec<Harness> {
        let mut all = self.builtin.clone();
        all.extend(self.plugins.harnesses());
        all
    }

    pub fn adapters(&self) -> Vec<(Harness, Kind, Arc<dyn Adapter>)> {
        let of = |harness: Harness| {
            let adapters: Vec<_> = harness.adapters().collect();
            adapters
                .into_iter()
                .map(move |(kind, adapter)| (harness.clone(), kind, adapter))
        };
        self.all().into_iter().flat_map(of).collect()
    }

    pub fn find(&self, id: &str) -> Result<Harness, String> {
        let id = to_lower(id);
        let id = id.trim();
        let mut all = self.all().into_iter();
        all.find(|harness| harness.id == id)
            .ok_or_else(|| format!("agent {} is not available", quote(id)))
    }

    pub fn adapter(&self, id: &str, kind: Kind) -> Result<Arc<dyn Adapter>, String> {
        let harness = self.find(id)?;
        harness.adapter(kind).ok_or_else(|| {
            let id = quote(&harness.id);
            format!("agent {id} does not run in a {kind} session")
        })
    }

    /// As `find`, and for a harness that attn does not know one whose plugin is not connected.
    pub fn harness_of(&self, id: &str) -> Harness {
        self.find(id)
            .unwrap_or_else(|_| self.plugins.unconnected(id))
    }

    pub fn adapter_of(&self, id: &str, kind: Kind) -> Arc<dyn Adapter> {
        self.adapter(id, kind).unwrap_or_else(|_| {
            let unconnected = self.plugins.unconnected(id).terminal;
            unconnected.expect("a plugin's harness runs in a terminal")
        })
    }
}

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

    pub async fn kind_of(&self, session: &str) -> Kind {
        let kind = match self.store.session(session).await {
            Some(session) => Some(session.kind),
            None => {
                let entry = self.store.session_ledger_entry(session).await;
                entry.map(|entry| entry.kind)
            }
        };
        kind.and_then(|kind| Kind::read(&kind))
            .unwrap_or(Kind::Terminal)
    }

    pub async fn conversations_of(&self, of: &ConversationRef) -> Arc<dyn ConversationStore> {
        let kind = self.kind_of(&of.session).await;
        self.harnesses()
            .adapter_of(&of.harness, kind)
            .conversations()
    }

    pub async fn session_adapter(&self, session: &str) -> Arc<dyn Adapter> {
        let (agent, kind, _) = self.store.session_lifetime(session).await;
        let kind = Kind::read(&kind).unwrap_or(Kind::Terminal);
        self.harnesses().adapter_of(&agent, kind)
    }

    #[expect(dead_code, reason = "no command steers or compacts an agent yet")]
    pub async fn conversation(&self, session: &str) -> Box<dyn Conversation> {
        self.conversation_for(&self.session_facts(session).await)
    }

    #[expect(dead_code, reason = "no command steers or compacts an agent yet")]
    pub fn conversation_for(&self, facts: &SessionFacts) -> Box<dyn Conversation> {
        let adapter = self.harnesses().adapter_of(&facts.harness, facts.kind);
        adapter.conversation(facts)
    }

    pub async fn session_facts(&self, session: &str) -> SessionFacts {
        let mut facts = SessionFacts::new(session, "", Kind::Terminal);
        facts.lifetime = Some(self.lifetime(session).await);
        facts.terminal = self.primary_terminal(session).await;
        if let Some(row) = self.store.session(session).await {
            facts.harness = row.agent;
            facts.kind = Kind::read(&row.kind).unwrap_or(Kind::Terminal);
            facts.profile = row.profile_id;
        }
        let conversation = self.store.session_conversation(session).await;
        facts.conversation = conversation.native_id;
        facts.path = conversation.transcript_path;
        let run = self.store.agent_driver_run(session).await;
        (facts.run, facts.run_owner, facts.route) = (run.run_id, run.plugin_name, run.route);
        facts
    }

    /// Whether attn can reach the agent of a session, on whichever machine runs it.
    pub async fn channel_reach(self: &Arc<Self>, session: &str) -> Reach {
        let asked = ClaudeModReachMessage {
            session_id: session.into(),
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
        let reach = self.local_channel_reach(&ctx, &asked.session_id).await;
        Ok(ClaudeModReachResult {
            reachable: reach.up,
            reason: Some(reach.reason).filter(|reason| !reason.is_empty()),
        })
    }

    /// Whether attn reaches an agent of the harness by a channel instead of typing.
    pub fn harness_has_channel(&self, agent: &str, kind: &str) -> bool {
        let kind = Kind::read(kind).unwrap_or(Kind::Terminal);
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

    /// The adapter whose caller resolver gave out the credential.
    pub fn credential_owner(&self, subject: &str) -> Option<Arc<dyn Adapter>> {
        let owns = |resolver: &dyn CallerResolver| resolver.owns_credential(subject);
        let adapters = self.harnesses().adapters().into_iter();
        let mut adapters = adapters.map(|(_, _, adapter)| adapter);
        adapters.find(|adapter| adapter.caller_resolver().is_some_and(owns))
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
        let Some(row) = self.store.session(session).await else {
            return false;
        };
        let kind = Kind::read(&row.kind).unwrap_or(Kind::Terminal);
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
