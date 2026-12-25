//! What a session is called, and which harness it runs.

use attn_foundation::sessionref;
use attn_harness::Error;
use attn_harness::harness::{Kind, ModelChoice};
use attn_protocol::Session;

use std::sync::Arc;
use std::time::SystemTime;

use attn_harness::harness::Adapter;

use crate::daemon::Daemon;

/// The name that a person reads: the user's, else the title, else the short id.
pub fn display_name(id: &str, label: &str, title: &str) -> String {
    let label = label.trim();
    match (label, title) {
        ("", "") => sessionref::short(id).into_owned(),
        ("", title) => title.into(),
        (label, _) => label.into(),
    }
}

pub fn session_display_name(session: &Session) -> String {
    let title = session.title.as_deref().unwrap_or_default();
    display_name(&session.id, &session.label, title)
}

impl Daemon {
    pub fn session_display_name(&self, session: &Session) -> String {
        session_display_name(session)
    }

    pub fn adapter(&self, agent: &str, kind: Kind) -> Result<Arc<dyn Adapter>, Error> {
        Ok(self.harnesses().adapter(agent, kind)?)
    }

    pub fn adapter_of(&self, agent: &str, kind: Kind) -> Arc<dyn Adapter> {
        self.harnesses().adapter_of(agent, kind)
    }

    pub async fn agent_of(&self, session: &str) -> String {
        let session = self.store.session(session).await;
        session.map(|session| session.agent).unwrap_or_default()
    }

    /// The model and the effort that the harness has for one of the names of attn_foundation::modeltiers.
    pub fn tier_of(&self, agent: &str, tier: &str) -> ModelChoice {
        let facts = self.facts_or_none(agent, Kind::Terminal);
        facts.tiers.get(tier).cloned().unwrap_or_default()
    }

    pub fn snoozing(&self, until: Option<SystemTime>) -> bool {
        until.is_some_and(|until| until > self.clock.wall())
    }

    /// The terminal that shows the conversation of a caller in a harness's server.
    pub async fn view_of_caller(&self, caller: &str) -> Option<String> {
        let resolved = self.resolve_caller(caller).await?;
        (!resolved.view.is_empty()).then_some(resolved.view)
    }

    pub fn agent_tools_served(&self) -> bool {
        false
    }

    /// Whether an agent of the harness is given attn's tools, so that texts to it name commands as calls.
    pub fn carries_agent_tools(&self, agent: &str, kind: Kind) -> bool {
        self.agent_tools_served() && self.facts_or_none(agent, kind).agent_tools
    }
}
