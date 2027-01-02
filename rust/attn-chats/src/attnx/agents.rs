//! Keeps the chats of attn and the conversations of a profile's server alike, as attnx starts and restores agents by itself.

use attn_harness::Error;
use attn_harness::chatlog::Head;
use attn_harness::harness::{StartedConversation, chat_anchor};
use attn_protocol::{SessionID, SessionKind};
use attn_rt::{CancelCtx, pausepoint, random};
use serde_json::{Map, Value};

use super::registry::Registry;
use super::server::{ProfileServers, Restored, Running};
use super::state::{Config, IN_SERVER, Saved, is_in_server};
use super::wire_v2::{Phase, ServerCommand, Subject, Work};
use crate::chat::Seed;
use crate::points;

/// Who has the session that a conversation belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holder {
    Attnx,
    AnotherHarness,
    Nobody,
}

/// Whether the chat goes on in that conversation of the server.
fn goes_on_in(head: &Head, conversation: i64) -> bool {
    let session = match &head.open_from {
        Some(from) => &from.session,
        None => &head.agent_session,
    };
    is_in_server(session) && Config::at(head).stream.conversation == conversation
}

fn archive(conversation: i64) -> String {
    let operation = Map::from_iter([("op".to_string(), Value::from("archive"))]);
    let archive = ServerCommand::Work {
        subject: Subject::Conversation(conversation),
        request: &format!("attn/archive/{}", random::hex(8)),
        operation: &operation,
    };
    archive.encode()
}

impl ProfileServers {
    /// Settles what is due, one conversation after the other. Before the chats have recovered, nobody knows which
    /// conversations they go on in.
    pub(super) fn settle_soon(&self, server: &Running) {
        if !self.have_chats_recovered() || !server.state.begin_settling() {
            return;
        }
        let (servers, server) = (self.this(), server.clone());
        let held = self.host().clock().hold();
        self.host().life().go("attnxAgents", async move {
            let ctx = servers.host().life().ctx().clone();
            while let Some((conversation, restored)) = server.state.next_due() {
                let settled = servers.settle(&ctx, &server, conversation, restored);
                match settled.await {
                    Ok(()) => server.state.settled(conversation),
                    Err(err) => {
                        servers.settle_later(&server, conversation, restored, err.to_string());
                    }
                }
            }
            drop(held);
        });
    }

    async fn settle(
        &self,
        ctx: &CancelCtx,
        server: &Running,
        id: i64,
        restored: Restored,
    ) -> Result<(), Error> {
        let work = |registry: &Registry| registry.conversation(id).cloned();
        let Some(work) = server.state.registry(work).flatten() else {
            return Ok(());
        };
        match work.phase {
            Phase::Binding => return self.bind(ctx, server, id, &work).await,
            Phase::Refused => return Ok(()),
            _ => {}
        }
        let Some(session) = &work.session else {
            return Ok(());
        };
        let chats = self.chats();
        let head = chats.kept_head(session).await?;
        let holder = self.holder_of(&server.profile, session).await;
        let agent = server.state.agent_for(session, id);
        let goes_on = head.as_ref().is_some_and(|head| goes_on_in(head, id));
        let has_log = head.is_some();
        let after = head.map_or(0, |head| Config::at(&head).stream.after);
        let has_news = work.phase.is_active() || work.last_entry > Some(after);
        let is_agent = work.owner != id;
        if holder == Holder::Attnx && (agent.is_some() || goes_on) {
            let has_ended = work.archived && is_agent && !server.state.is_put_away(id);
            let is_at_rest = match agent {
                None if has_news => {
                    let _looking = server.state.looks_at(session);
                    return chats.wake(ctx, session).await;
                }
                None => true,
                Some(agent) => agent.is_at_rest(),
            };
            if has_ended && is_at_rest && !chats.has_words_waiting(session).await? {
                self.host().events().ended(session).await?;
            }
            return Ok(());
        }
        let is_restored = match restored {
            Restored::No => false,
            Restored::Perhaps => is_agent && goes_on && has_news,
            Restored::Yes => has_log,
        };
        if !work.archived
            && is_restored
            && holder == Holder::Nobody
            && self.has_open_chat_above(server, &work).await
        {
            return self.reopen(ctx, server, id, &work).await;
        }
        server.state.put_away(id);
        if work.phase.is_active() {
            self.this().halt(ctx, server, id).await?;
        }
        match work.archived {
            false => {
                server.state.send(archive(id));
                Ok(())
            }
            true if holder == Holder::Nobody && !has_log => {
                let conversations = &[id];
                server
                    .state
                    .send(ServerCommand::Prune { conversations }.encode());
                Ok(())
            }
            true => Ok(()),
        }
    }

    async fn holder_of(&self, profile: &str, session: &str) -> Holder {
        match self.host().sessions().get(session).await {
            Some(open) if open.profile_id.as_str() != profile => Holder::Nobody,
            Some(open) => {
                let is_attnx = open.agent == *self.attnx.def.id() && open.kind == SessionKind::Chat;
                match is_attnx {
                    true => Holder::Attnx,
                    false => Holder::AnotherHarness,
                }
            }
            None => Holder::Nobody,
        }
    }

    /// Gives an agent that attnx started a session of its own, and lets it begin.
    async fn bind(
        &self,
        ctx: &CancelCtx,
        server: &Running,
        id: i64,
        work: &Work,
    ) -> Result<(), Error> {
        let Some(request) = &work.bind_request else {
            return Ok(());
        };
        let bind = |session: Option<&str>, refusal: Option<&str>| {
            let anchor = session.map(|session| chat_anchor(session).to_string());
            let bind = ServerCommand::Bind {
                conversation: id,
                request,
                session,
                anchor: anchor.as_deref(),
                refusal,
            };
            server.state.send(bind.encode());
        };
        let parent = self.session_above(server, work)?;
        let started = self.start_session(ctx, server, id, work, false).await;
        let session = match started {
            Ok(session) if session.is_empty() => {
                bind(
                    None,
                    Some("This agent's session was closed before it started."),
                );
                return Ok(());
            }
            Ok(session) => session,
            Err(err) if self.has_open_chat_above(server, work).await => return Err(err),
            Err(err) => {
                let why = format!("attn could not open a session for this agent: {err}");
                self.logf(&format!("conversation {id}: {why}"));
                bind(None, Some(&why));
                return Ok(());
            }
        };
        pausepoint::at(points::ATTNX_AGENT_NAMED).await;
        let saved = Saved {
            session: server.state.name_of(id),
            ..Saved::default()
        };
        let seed = Seed {
            state: saved.encode()?,
            agent_session: saved.session,
            agent_config: Config::in_conversation(id),
            model: work.model.clone().unwrap_or_default(),
            effort: work.effort.clone().unwrap_or_default(),
            parent,
        };
        let chats = self.chats();
        chats.seed(session.as_str(), seed).await?;
        bind(Some(session.as_str()), None);
        Ok(())
    }

    /// Without one, no session can be opened for the agent. With one, such as while an outpost's home is away, it can later.
    async fn has_open_chat_above(&self, server: &Running, work: &Work) -> bool {
        let above = |registry: &Registry| registry.sessions_above(work);
        for session in server.state.registry(above).unwrap_or_default() {
            if self.host().sessions().get(&session).await.is_some() {
                return true;
            }
        }
        false
    }

    async fn reopen(
        &self,
        ctx: &CancelCtx,
        server: &Running,
        id: i64,
        work: &Work,
    ) -> Result<(), Error> {
        let session = self.start_session(ctx, server, id, work, true).await?;
        if session.is_empty() {
            return Err("its session is still closing".into());
        }
        self.chats().wake(ctx, session.as_str()).await
    }

    /// The session that attn opened for the conversation, or none when it is closed.
    async fn start_session(
        &self,
        ctx: &CancelCtx,
        server: &Running,
        id: i64,
        work: &Work,
        reopen: bool,
    ) -> Result<SessionID, Error> {
        let conversation = server.state.name_of(id);
        let started = StartedConversation {
            parent: SessionID::new(self.session_above(server, work)?),
            conversation: conversation.clone(),
            title: work.title.clone(),
            reopen,
        };
        if let Some(receipt) = self.host().events().started(started).await {
            receipt(ctx.clone()).await?;
        }
        let sessions = self.host().sessions();
        Ok(sessions.holder(&server.profile, &conversation).await)
    }

    fn session_above(&self, server: &Running, work: &Work) -> Result<String, Error> {
        let above = |registry: &Registry| registry.conversation(work.owner)?.session.clone();
        let above = server.state.registry(above).flatten();
        above.ok_or_else(|| "the agent that started it has no session".into())
    }

    /// Has the server look at the conversations of a chat that closed.
    pub(super) async fn chat_closed(&self, profile: &str, session: &str) {
        let server = self.server(profile);
        server.state.session_is_due(session);
        self.settle_soon(&server);
    }
}

impl Config {
    /// What a chat knows that begins in a conversation which the server already has.
    fn in_conversation(conversation: i64) -> String {
        let mut config = Config::default();
        config.stream.conversation = conversation;
        attn_rt::golang::json(&config).expect("a config holds nothing that JSON has no form for")
    }
}

/// How attn names a conversation of a server's database, so that no other database has one of that name.
pub(super) fn conversation_name(database: &str, conversation: i64) -> String {
    format!("{IN_SERVER}{database}/{conversation}")
}
