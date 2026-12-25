use std::collections::HashMap;
use std::future::ready;

use attn_harness::Error;
use attn_harness::harness::{
    AssistantWindow, Availability, Choice, ConversationRef, FileConversations, Resumable,
};
use attn_protocol::{Session, TranscriptActivityResult, VentTranscript};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_transcript::transcript::{EventPage, PageOptions};
use futures_util::future::BoxFuture as HarnessFuture;

use crate::daemon::Daemon;
use crate::sessions::NotOneSession;

impl Daemon {
    /// The open session that the words name for a caller of the profile. A member who is in no session is not found, where
    /// Go tells a caller that asks to peek that the member sleeps.
    pub async fn agent_peek_target(
        &self,
        profile: &str,
        named: &str,
    ) -> Result<Session, NotOneSession> {
        let named = named.trim();
        if named.is_empty() {
            return Err(NotOneSession::NotFound);
        }
        if let Some(session) = self.store.session(named).await {
            return Ok(session);
        }
        let member = self.crew_member_in(profile, named).await.map_err(|err| {
            self.logf(&format!(
                "agent peek crew resolution: target={} err={err}",
                quote(named)
            ));
            NotOneSession::NotFound
        })?;
        if let Some(member) = member {
            let session = self.store.session(&member.binding_session).await;
            return session.ok_or(NotOneSession::NotFound);
        }
        let found = match self.resolve_live_session(named, "").await {
            Err(NotOneSession::NotFound) => self.live_session_named(named, profile).await,
            found => found,
        };
        let session = self.store.session(&found?.id).await;
        session.ok_or(NotOneSession::NotFound)
    }

    /// Why the agent of a session cannot compact. No agent runs here yet.
    pub async fn compact_refusal(&self, _session: &str) -> Result<(), String> {
        Err("no agent of this daemon can compact yet".into())
    }

    /// The transcript that a session's agent writes on this machine. No agent runs yet, so none is written.
    pub async fn inspectable_transcript(&self, _: &Session) -> Option<VentTranscript> {
        None
    }

    /// Goes on with a close that waits for the session's compaction. None is begun yet.
    pub async fn kick_compacting_close(&self, _session: &str) {}

    /// Whether the plugin's compaction is the one that a close waits for. None is begun yet.
    pub fn compaction_matches(
        &self,
        _session: &str,
        _input: &str,
        _plugin: &str,
        _run: &str,
        _conversation: &str,
    ) -> bool {
        false
    }

    pub async fn can_compact(&self, session: &str) -> bool {
        self.compact_refusal(session).await.is_ok()
    }
}

const NOT_READ: &str = "reading conversations is not converted";

/// The conversations that harnesses keep in transcript files. None is read yet.
struct UnreadFiles;

pub fn files() -> &'static dyn FileConversations {
    &UnreadFiles
}

fn not_read<'a, T: Send + 'a>() -> HarnessFuture<'a, Result<T, Error>> {
    Box::pin(ready(Err(NOT_READ.into())))
}

fn unread() -> Availability {
    Availability {
        check_failed: true,
        reason: "this daemon does not read conversation files yet".into(),
        ..Availability::default()
    }
}

impl FileConversations for UnreadFiles {
    fn page<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: PageOptions<'a>,
    ) -> HarnessFuture<'a, Result<EventPage, Error>> {
        not_read()
    }

    fn last_reply<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: usize,
    ) -> HarnessFuture<'a, Result<String, Error>> {
        not_read()
    }

    fn window<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
    ) -> HarnessFuture<'a, (AssistantWindow, bool)> {
        Box::pin(ready((AssistantWindow::default(), false)))
    }

    fn activity<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: &'a str,
        _: &'a str,
    ) -> HarnessFuture<'a, Result<TranscriptActivityResult, Error>> {
        not_read()
    }

    fn path<'a>(&'a self, _: &'a ConversationRef) -> HarnessFuture<'a, String> {
        Box::pin(ready(String::new()))
    }

    fn check<'a>(
        &'a self,
        asked: &'a [ConversationRef],
        _: Resumable,
    ) -> HarnessFuture<'a, HashMap<ConversationRef, Availability>> {
        let unread = asked.iter().map(|asked| (asked.clone(), unread()));
        Box::pin(ready(unread.collect()))
    }

    fn ready<'a>(&'a self, _: &'a ConversationRef, _: Resumable) -> HarnessFuture<'a, bool> {
        Box::pin(ready(false))
    }
}

impl Daemon {
    /// Starts the agent that a chat switched to. No chat runs yet.
    pub async fn chat_left(&self, _session: &str, _to: Choice) {}

    /// The chats whose log holds the conversation. No chat is open yet.
    pub async fn chats_holding(&self, _conversation: &str) -> Vec<String> {
        Vec::new()
    }
}

#[expect(dead_code, reason = "no compaction is kept yet")]
pub struct PluginCompactTarget {
    pub plugin: String,
    pub run: String,
    pub conversation: String,
}

/// Agents that compact and close, and reports to the home. None does yet.
impl Daemon {
    pub async fn forget_compaction(&self, _: &str) {}

    pub fn bind_compaction(&self, _: &str, _: &str, _: &PluginCompactTarget) -> bool {
        false
    }

    pub fn unbind_compaction(&self, _: &str, _: &str, _: &PluginCompactTarget) {}
}
