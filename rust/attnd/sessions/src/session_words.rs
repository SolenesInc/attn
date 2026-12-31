//! What a session is called, and which harness it runs.

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::sessionref;
use attn_harness::Error;
use attn_harness::harness::{Adapter, Kind};
use attn_protocol::Session;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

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
    display_name(session.id.as_str(), &session.label, title)
}

#[methods]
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
        let session = self
            .store
            .across_profiles("read harness name of session")
            .session(session)
            .await;
        session.map(|session| session.agent).unwrap_or_default()
    }

    /// The effort that the harness has for one of the names of attn_foundation::modeltiers, empty for its own.
    pub fn tier_effort(&self, agent: &str, tier: &str) -> String {
        let facts = self.facts_or_none(agent, Kind::Terminal);
        let effort = facts.tier_efforts.get(tier).copied();
        effort.unwrap_or_default().into()
    }

    /// Whether the harness of a session shows its model the pictures of a tool's answer.
    pub async fn session_shows_tool_images(&self, session: &str) -> bool {
        self.session_adapter(session).await.facts().tool_images
    }

    pub fn snoozing(&self, until: Option<SystemTime>) -> bool {
        until.is_some_and(|until| until > self.clock.now())
    }

    /// The terminal that shows the conversation of a caller in a harness's server.
    pub async fn view_of_caller(&self, caller: &str) -> Option<String> {
        let resolved = self.resolve_caller(caller).await?;
        (!resolved.view.is_empty()).then(|| resolved.view.into_inner())
    }
}
