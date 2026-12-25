use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_harness::Error;
use attn_harness::harness::{
    Adapter, AdapterFacts, ConversationRef, ConversationStore, Kind, Lifetime, ModelChoice,
    Reporter, SessionFacts, Signals, TerminalEvent, TurnEvent, chat_anchor,
};
use attn_protocol::Session;
use attn_rt::KeyedGuard;
use attn_session_monitor::{
    Conversation, ConversationObservation, Exit, Monitor, Run, Settler, View,
};
use attn_store::SessionClose;

use crate::daemon::Daemon;

pub struct Harness {
    pub id: String,
    pub terminal: Arc<dyn Adapter>,
}

pub struct SessionCloseInFlight;

/// How a session takes the conversation that its harness is in.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ConversationTransition {
    Move,
    /// Takes it from a session that has it.
    Claim,
    /// Leaves the transcript's path as it is.
    ResumeID,
}

#[expect(
    dead_code,
    reason = "a monitor that resumes does not look at its terminal yet"
)]
pub struct LiveTerminal {
    pub terminal: String,
    pub info: Option<attn_terminals::ptybackend::SessionInfo>,
}

/// The adapter of a harness that is not there.
pub fn unconnected() -> Arc<dyn Adapter> {
    Arc::new(crate::monitor::NoHarness)
}

pub fn session_runtime_fact(
    name: &'static str,
    session: &str,
    _: &View,
    _: Option<Settler>,
) -> attn_rt::bus::Event {
    attn_rt::bus::Event::new(name, session)
}

/// What the sessions do for others, until they are converted. Each answers as Go does when no agent runs.
impl Daemon {
    pub fn harnesses(&self) -> Vec<Harness> {
        Vec::new()
    }

    pub fn adapter(&self, harness: &str, _: Kind) -> Result<Arc<dyn Adapter>, Error> {
        Err(format!("unknown harness {harness}").into())
    }

    pub fn knows_harness(&self, harness: &str) -> bool {
        self.harnesses().iter().any(|known| known.id == harness)
    }

    pub fn adapter_facts(&self, harness: &str, kind: &str) -> AdapterFacts {
        let kind = Kind::read(kind).unwrap_or(Kind::Terminal);
        let adapter = self.adapter(harness, kind);
        adapter
            .map(|adapter| adapter.facts().clone())
            .unwrap_or_default()
    }

    pub fn tier_of(&self, harness: &str, tier: &str) -> ModelChoice {
        let facts = self.adapter_facts(harness, "");
        facts.tiers.get(tier).cloned().unwrap_or_default()
    }

    pub fn signals_of(&self, harness: &str, kind: &str) -> Signals {
        self.adapter_facts(harness, kind).signals
    }

    pub async fn machine_agent_executable(&self, harness: &str) -> Result<String, Error> {
        Err(crate::daemon::not_converted(&format!("finding {harness}")))
    }

    pub fn snoozing(&self, until: Option<SystemTime>) -> bool {
        until.is_some_and(|until| until > self.clock.now())
    }

    pub async fn begin_session_close_as_user(
        &self,
        _: &str,
        _: SessionClose,
    ) -> Result<SessionCloseInFlight, Error> {
        Err(crate::daemon::not_converted("closing a session"))
    }

    pub async fn finish_session_close(&self, _: &str, _: SessionCloseInFlight) {}

    pub async fn broadcast_session_state_changed(self: &Arc<Self>, session: &str) {
        let event = self.session_state_changed_event(session).await;
        self.publish_facts(vec![event]).await;
    }

    pub async fn session_state_changed_event(&self, session: &str) -> attn_rt::bus::Event {
        attn_rt::bus::Event::new(crate::daemon::facts::SESSION_STATE_CHANGED, session)
    }

    pub fn session_display_name(&self, session: &Session) -> String {
        session.label.clone()
    }

    pub async fn mirror_label(&self, _: &str) {}

    pub fn adapter_of(&self, harness: &str, kind: Kind) -> Arc<dyn Adapter> {
        self.adapter(harness, kind)
            .unwrap_or_else(|_| unconnected())
    }

    pub fn run_route(&self, facts: &SessionFacts) -> Option<String> {
        let adapter = self.adapter_of(&facts.harness, facts.kind);
        adapter.runs()?.route(facts)
    }

    pub async fn kind_of(&self, session: &str) -> String {
        if let Some(session) = self.store.session(session).await {
            return session.kind;
        }
        let entry = self.store.session_ledger_entry(session).await;
        entry.map_or_else(|| Kind::Terminal.to_string(), |entry| entry.kind)
    }

    pub async fn agent_of(&self, session: &str) -> String {
        let session = self.store.session(session).await;
        session.map(|session| session.agent).unwrap_or_default()
    }

    pub async fn conversations_of(
        &self,
        conversation: &ConversationRef,
    ) -> Arc<dyn ConversationStore> {
        let kind = self.kind_of(&conversation.session).await;
        let kind = Kind::read(&kind).unwrap_or(Kind::Terminal);
        self.adapter_of(&conversation.harness, kind).conversations()
    }

    pub async fn lifetime(&self, session: &str) -> Lifetime {
        let (agent, kind, lifetime) = self.store.session_lifetime(session).await;
        let served = self.adapter_facts(&agent, &kind).server_terminal.is_some();
        if lifetime == Lifetime::InServer && !served && kind != Kind::Chat.as_str() {
            return Lifetime::InTerminal;
        }
        lifetime
    }

    /// The terminal that a server's session is watched by, and whether the server owns the session.
    pub async fn monitor_anchor(&self, id: &str) -> (String, bool) {
        let (agent, kind, lifetime) = self.store.session_lifetime(id).await;
        if lifetime != Lifetime::InServer {
            return (String::new(), false);
        }
        let Some(anchor) = self.adapter_facts(&agent, &kind).server_terminal else {
            return match kind == Kind::Chat.as_str() {
                true => (chat_anchor(id), true),
                false => (String::new(), false),
            };
        };
        let session = self.store.session(id).await;
        let anchor = session.map(|session| anchor(&session.profile_id));
        (anchor.unwrap_or_default(), true)
    }

    pub async fn server_owns(&self, session: &str) -> bool {
        self.lifetime(session).await == Lifetime::InServer
    }

    pub async fn terminal_event(&self, terminal: &str, event: TerminalEvent) {
        for harness in self.harnesses() {
            harness.terminal.terminal(terminal, event.clone()).await;
        }
    }

    pub fn note_terminal_key(&self, _: &str, _: Duration) {}

    pub fn last_terminal_key(&self, _: &str) -> Option<Duration> {
        None
    }

    /// The terminal of the client whose tool call a server made.
    pub async fn view_of_caller(&self, _: &str) -> Option<String> {
        None
    }

    pub async fn lock_session_lifecycles<const N: usize>(
        &self,
        ids: [&str; N],
    ) -> Vec<KeyedGuard<String>> {
        let ids: BTreeSet<&str> = ids.into_iter().filter(|id| !id.is_empty()).collect();
        let mut held = Vec::with_capacity(ids.len());
        for id in ids {
            held.push(self.sessions.lifecycles().lock(id).await);
        }
        held
    }

    pub async fn resume_monitor(self: &Arc<Self>, session: &Session, _: LiveTerminal) {
        self.start_session_monitor(&session.id).await;
        self.touch_session(&session.id).await;
    }

    pub async fn apply_agent_conversation(
        self: &Arc<Self>,
        _: &str,
        _: &ConversationObservation,
        _: ConversationTransition,
    ) -> bool {
        false
    }

    pub async fn accept_monitor_conversation(
        self: &Arc<Self>,
        _: Option<&Arc<Monitor>>,
        _: &Conversation,
    ) -> bool {
        false
    }

    pub async fn sync_session_monitor_liveness(&self, _: &str, _: bool) {}

    pub async fn react_session_exit(self: &Arc<Self>, _: &str, _: Exit) {}

    pub async fn record_run_ended(&self, _: &Arc<Monitor>, _: Run) {}

    pub async fn publish_session_cost_changed(&self, _: &str) {}

    pub async fn note_launch_started(&self, _: &str) {}

    pub async fn report_turn(&self, _: &Reporter, _: SystemTime, _: TurnEvent) {}

    pub async fn report_compacting(&self, _: &Reporter, _: bool, _: &str) {}
}
