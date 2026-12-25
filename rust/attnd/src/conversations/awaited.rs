use std::collections::HashMap;
use std::future::ready;

use attn_harness::Error;
use attn_harness::harness::{
    AssistantWindow, Availability, Choice, ConversationRef, FileConversations, Resumable,
};
use attn_machine::jobs::Runner;
use attn_protocol::TranscriptActivityResult;
use attn_rt::CancelCtx;
use attn_transcript::transcript::{EventPage, PageOptions};
use futures_util::future::BoxFuture;

use crate::daemon::Daemon;

pub const CONVERSATION_KEEP_KIND: &str = "conversation_keep";

impl Daemon {
    /// Queues a look at the conversations that wait to be kept. None is kept yet, so nothing waits.
    pub async fn keep_conversations_at_start(&self, _: &Runner) {}
}

const NOT_READ: &str = "reading conversations is not converted";

/// The conversations that harnesses keep in transcript files. None is read yet.
struct UnreadFiles;

pub fn files() -> &'static dyn FileConversations {
    &UnreadFiles
}

fn not_read<'a, T: Send + 'a>() -> BoxFuture<'a, Result<T, Error>> {
    Box::pin(ready(Err(NOT_READ.into())))
}

impl FileConversations for UnreadFiles {
    fn page<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>> {
        not_read()
    }

    fn last_reply<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: usize,
    ) -> BoxFuture<'a, Result<String, Error>> {
        not_read()
    }

    fn window<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
    ) -> BoxFuture<'a, (AssistantWindow, bool)> {
        Box::pin(ready((AssistantWindow::default(), false)))
    }

    fn activity<'a>(
        &'a self,
        _: &'a CancelCtx,
        _: &'a ConversationRef,
        _: &'a str,
        _: &'a str,
    ) -> BoxFuture<'a, Result<TranscriptActivityResult, Error>> {
        not_read()
    }

    fn path<'a>(&'a self, _: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(ready(String::new()))
    }

    fn check<'a>(
        &'a self,
        _: &'a [ConversationRef],
        _: Resumable,
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>> {
        Box::pin(ready(HashMap::new()))
    }

    fn ready<'a>(&'a self, _: &'a ConversationRef, _: Resumable) -> BoxFuture<'a, bool> {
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
