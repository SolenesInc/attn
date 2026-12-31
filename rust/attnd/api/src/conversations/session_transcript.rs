use std::collections::HashMap;

use attn_harness::Error;
use attn_harness::harness::{
    AssistantWindow, Availability, ConversationRef, FileConversations, Resumable,
    TranscriptUnavailable,
};
use attn_protocol::TranscriptActivityResult;
use attn_rt::{CancelCtx, files, pausepoint};
use attn_transcript::transcript::{
    EventPage, PageOptions, extract_last_assistant_message_from, read_page_from,
};
use futures_util::future::BoxFuture;

use crate::prelude::*;
use crate::sessions::app_server_host::AdapterHost;
use attnd_base::conversations::session_transcript::resumable_here;
use attnd_base::pausepoints::TRANSCRIPT_PAGE_RESOLVED;

impl FileConversations for AdapterHost {
    fn page<'a>(
        &'a self,
        _: &'a CancelCtx,
        conversation: &'a ConversationRef,
        options: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>> {
        Box::pin(async move {
            let d = self.d();
            let (session, agent) = (conversation.session.as_str(), &conversation.harness);
            let opened = d.open_inspectable_transcript(session, agent).await;
            let file = opened.ok_or(TranscriptUnavailable)?.file;
            pausepoint::at(TRANSCRIPT_PAGE_RESOLVED).await;
            let kind = d.kind_of(session).await;
            let adapter = d.harnesses().adapter_of(agent, kind);
            let part = adapter.transcript();
            let format = part.map(|part| part.format()).unwrap_or_default();
            let (forward, limit, said) = (options.forward, options.limit, options.said);
            let (cursor, query) = (options.cursor.to_string(), options.query.to_string());
            let page = files::outside(move |_| {
                let options = PageOptions {
                    forward,
                    cursor: &cursor,
                    query: &query,
                    limit,
                    said,
                };
                read_page_from(&file, format, options)
            });
            Ok(page.await?)
        })
    }

    fn last_reply<'a>(
        &'a self,
        _: &'a CancelCtx,
        conversation: &'a ConversationRef,
        max: usize,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(async move {
            let d = self.d();
            let (session, agent) = (conversation.session.as_str(), &conversation.harness);
            let Some(opened) = d.open_inspectable_transcript(session, agent).await else {
                return Ok(String::new());
            };
            let file = opened.file;
            let reply = files::outside(move |_| extract_last_assistant_message_from(&file, max));
            Ok(reply.await?)
        })
    }

    fn window<'a>(
        &'a self,
        _: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, (AssistantWindow, bool)> {
        Box::pin(async move {
            let monitor = self.d().session_monitor(conversation.session.as_str());
            let window =
                monitor.and_then(|monitor| monitor.assistant_window(&conversation.harness));
            let available = window.is_some();
            (window.unwrap_or_default(), available)
        })
    }

    fn activity<'a>(
        &'a self,
        _: &'a CancelCtx,
        conversation: &'a ConversationRef,
        kind: &'a str,
        cursor: &'a str,
    ) -> BoxFuture<'a, Result<TranscriptActivityResult, Error>> {
        Box::pin(async move {
            let d = self.d();
            d.read_activity(conversation.session.as_str(), kind, cursor)
                .await
        })
    }

    fn path<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(async move {
            let d = self.d();
            let (session, agent) = (conversation.session.as_str(), &conversation.harness);
            let Some(opened) = d.open_inspectable_transcript(session, agent).await else {
                return String::new();
            };
            files::drop_outside(opened.file);
            opened.path
        })
    }

    fn check<'a>(
        &'a self,
        asked: &'a [ConversationRef],
        resumable: Resumable,
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>> {
        Box::pin(async move {
            let d = self.d();
            let mut found = HashMap::with_capacity(asked.len());
            for conversation in asked {
                let (agent, id) = (&conversation.harness, &conversation.id);
                let here = resumable_here(resumable.clone(), id.clone());
                let stored = d.stored_conversation(agent, here, id).await;
                found.insert(conversation.clone(), stored);
            }
            found
        })
    }

    fn ready<'a>(
        &'a self,
        conversation: &'a ConversationRef,
        resumable: Resumable,
    ) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let (agent, id) = (&conversation.harness, &conversation.id);
            let here = resumable_here(resumable, id.clone());
            self.d().conversation_ready_in(agent, here, id).await
        })
    }
}
