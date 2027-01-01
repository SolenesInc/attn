use std::sync::Arc;

use attn_foundation::command::{HandlerError, Refusal};
use attn_harness::Error;
use attn_harness::harness::{ConversationRef, Kind, Lifetime, Recovery, Released, chat_anchor};
use attn_protocol::{Session, SessionID};
use attn_store::session_label_is_placeholder;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

fn session_of_kind(session: &Session) -> String {
    let Session { id, agent, .. } = session;
    match session.kind {
        attn_protocol::SessionKind::Chat => format!("chat {id} on {agent}"),
        _ => format!("terminal session {id} of {agent}"),
    }
}

pub fn is_chat(session: &Session) -> bool {
    session.kind == attn_protocol::SessionKind::Chat
}

#[methods]
impl Daemon {
    pub async fn lifetime(&self, id: &str) -> Lifetime {
        let (agent, kind, lifetime) = self.store.session_lifetime(id).await;
        self.effective_lifetime(&agent, kind.as_str(), lifetime)
    }

    pub fn effective_lifetime(&self, agent: &str, kind: &str, lifetime: Lifetime) -> Lifetime {
        if lifetime != Lifetime::InServer || kind == Kind::Chat.as_str() {
            return lifetime;
        }
        let kind = Kind::read(kind).unwrap_or(Kind::Terminal);
        let facts = self.harnesses().adapter_of(agent, kind).facts();
        match facts.server_terminal {
            Some(_) => lifetime,
            None => Lifetime::InTerminal,
        }
    }

    pub async fn server_owns(&self, id: &str) -> bool {
        let (agent, kind, lifetime) = self.store.session_lifetime(id).await;
        self.owned_by_server(&agent, &kind, lifetime)
    }

    pub fn owned_by_server(
        &self,
        agent: &str,
        kind: &attn_protocol::SessionKind,
        lifetime: Lifetime,
    ) -> bool {
        if lifetime != Lifetime::InServer {
            return false;
        }
        let kind = Kind::from_wire(kind).unwrap_or(Kind::Terminal);
        self.harnesses().adapter_of(agent, kind).facts().recovery == Recovery::ByServer
    }

    pub async fn terminal_carries_launch(&self, id: &str) -> bool {
        self.lifetime(id).await != Lifetime::InServer
    }

    pub async fn conversation_shows_in_many_terminals(&self, id: &str) -> bool {
        self.lifetime(id).await == Lifetime::InServer
    }

    /// What stands for the terminal of a session that its harness's server runs. None for one that runs in a terminal, and
    /// empty for one that is gone.
    pub async fn monitor_anchor(&self, id: &str) -> Option<attn_protocol::TerminalID> {
        let (agent, kind, lifetime) = self.store.session_lifetime(id).await;
        if lifetime != Lifetime::InServer {
            return None;
        }
        let read = Kind::from_wire(&kind).unwrap_or(Kind::Terminal);
        let facts = self.harnesses().adapter_of(&agent, read).facts();
        let Some(anchor) = facts.server_terminal else {
            return (kind == attn_protocol::SessionKind::Chat).then(|| chat_anchor(id));
        };
        let session = self
            .store
            .across_profiles("read session profile for server terminal anchor")
            .session(id)
            .await;
        Some(
            session
                .map(|row| anchor(row.profile_id.as_str()))
                .unwrap_or_default(),
        )
    }

    /// Refuses a conversation that the session may not take over.
    pub async fn admit_conversation(
        &self,
        session: &Session,
        conversation: &str,
    ) -> Result<(), Error> {
        let kind = &session.kind;
        self.held_in_other_kind(session.id.as_str(), kind.as_str(), conversation)
            .await?;
        if !self.server_owns(session.id.as_str()).await {
            return Ok(());
        }
        let read = Kind::from_wire(kind).unwrap_or(Kind::Terminal);
        let adapter = self.harnesses().adapter_of(&session.agent, read);
        let taken = ConversationRef {
            harness: session.agent.clone(),
            session: session.id.clone(),
            profile: session.profile_id.to_string(),
            host: session.host.clone().unwrap_or_default(),
            id: conversation.into(),
            lifetime: Some(Lifetime::InServer),
            ..ConversationRef::default()
        };
        adapter.conversations().admit(&taken).await
    }

    pub async fn held_in_other_kind(
        &self,
        session: &str,
        kind: &str,
        conversation: &str,
    ) -> Result<(), HandlerError> {
        if conversation.is_empty() {
            return Ok(());
        }
        let mut holders = self.store.open_sessions_holding(conversation).await;
        holders.extend(
            self.chats_holding(conversation)
                .await
                .into_iter()
                .map(attn_protocol::SessionID::new),
        );
        let store = self
            .store
            .across_profiles("check kind of session holding same conversation");
        for holder in holders.iter().filter(|holder| holder.as_str() != session) {
            let row = store.session(holder.as_str()).await;
            let Some(row) = row.filter(|row| row.kind.as_str() != kind) else {
                continue;
            };
            let refusal = Refusal {
                code: "conflict".into(),
                message: format!(
                    "conversation {conversation} is open in {}; close it there before opening it in a {kind} session",
                    session_of_kind(&row)
                ),
                ..Refusal::default()
            };
            return Err(refusal.into());
        }
        Ok(())
    }

    /// Tells the harness's adapters that nothing of the profile runs with them any more.
    pub async fn harness_released(&self, agent: &str, profile: &str) {
        for (_, adapter) in self.harnesses().harness_of(agent).adapters() {
            adapter.released(profile, Released::SessionEnded).await;
        }
    }

    /// Has each harness drop what it keeps for the deleted profiles. A slow one keeps nobody waiting.
    pub fn harnesses_forget_profiles(&self, profiles: &[String]) {
        for (_, _, adapter) in self.harnesses().adapters() {
            let (profiles, held) = (profiles.to_vec(), self.clock.hold());
            self.life.go("harnessForgetProfiles", async move {
                for profile in &profiles {
                    adapter.released(profile, Released::ProfileDeleted).await;
                }
                drop(held);
            });
        }
    }

    pub async fn server_conversation(&self, id: &str) -> String {
        if self.lifetime(id).await != Lifetime::InServer {
            return String::new();
        }
        self.store
            .across_profiles("read server-owned conversation id of session")
            .session_conversation(id)
            .await
            .native_id
    }

    /// Whether the session runs on in its harness's server and shows nowhere.
    pub async fn hidden(&self, id: &str) -> bool {
        if !self.terminals.of(id).is_empty() {
            return false;
        }
        let store = self
            .store
            .across_profiles("check whether server-owned session is hidden");
        if let Ok(Some(_)) = store.session_placement(id).await {
            return false;
        }
        store.session(id).await.is_some() && !self.server_conversation(id).await.is_empty()
    }

    /// Whether the session has no tile to go to: it hides, or it is a bot's worker that runs without one.
    pub async fn shows_nowhere(&self, id: &str) -> bool {
        self.hidden(id).await || self.works_without_tile(id).await
    }

    /// The agent that started the session over its harness, while it is open and hears of the session's results.
    pub async fn starter_open(&self, id: &str) -> Option<SessionID> {
        let starter = self.store.session_started_by(id).await;
        let store = self
            .store
            .across_profiles("check whether the agent that started a session is open");
        let open = !starter.is_empty() && store.session(starter.as_str()).await.is_some();
        open.then_some(starter)
    }

    pub async fn runs_without_tile(&self, id: &str) -> bool {
        if self.bot_of_worker(id).await.is_some() {
            return true;
        }
        let session = self
            .store
            .across_profiles("check whether started session is a chat before keeping it tileless")
            .session(id)
            .await;
        session.as_ref().is_some_and(is_chat) && !self.store.session_started_by(id).await.is_empty()
    }

    /// Whether the session is open, has no tile, and is allowed to run without one.
    pub async fn works_without_tile(&self, id: &str) -> bool {
        let store = self
            .store
            .across_profiles("check whether session runs without a tile");
        matches!(store.session_placement(id).await, Ok(None))
            && store.session(id).await.is_some()
            && self.runs_without_tile(id).await
    }

    /// Gives the harness the session's name, unless attn made it up.
    pub async fn mirror_label(self: &Arc<Self>, id: &str) {
        let Some(row) = self
            .store
            .across_profiles("read session label to mirror to harness")
            .session(id)
            .await
        else {
            return;
        };
        if !session_label_is_placeholder(
            &row.label,
            row.directory.as_unverified_str(),
            row.id.as_str(),
        ) {
            self.link_renamed(row.id.as_str(), &row.label).await;
        }
    }
}
