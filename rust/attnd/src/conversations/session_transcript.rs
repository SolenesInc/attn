use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::sync::Arc;

use attn_foundation::command::{
    CODE_NO_SESSION, CODE_SESSION_NOT_FOUND, Caller, HandlerError, Refusal, SessionTranscriptArgs,
    Then, refuse, usage,
};
use attn_harness::Error;
use attn_harness::harness::{
    AssistantWindow, Availability, ConversationRef, FileConversations, Resumable,
    TranscriptUnavailable,
};
use attn_protocol::{
    MonitorTranscriptPageMessage, MonitorTranscriptPageResult, Session, SessionTranscriptEvent,
    SessionTranscriptResult, TranscriptActivityResult, VentTranscript,
};
use attn_rt::files;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{self, quote, rfc3339_nano_local};
use attn_rt::{CancelCtx, pausepoint};
use attn_transcript::activity::ReadError;
use attn_transcript::transcript::{
    self, Event, EventPage, PageOptions, extract_last_assistant_message_from, read_page_from,
};
use futures_util::future::BoxFuture;

use crate::daemon::{Daemon, Features};
use crate::pausepoints::TRANSCRIPT_PAGE_RESOLVED;
use crate::sessions::AdapterHost;

const UNAVAILABLE: &str = "transcript_unavailable";

pub fn register(f: &mut Features) {
    f.catalog("session transcript", Daemon::run_session_transcript);
}

fn refusal(code: &str) -> Refusal {
    refuse(code, session_transcript_error_message(code))
}

pub fn session_transcript_error_message(code: &str) -> &'static str {
    match code.trim() {
        "session_not_found" => "The target session was not found",
        "transcript_unavailable" => "The target transcript is unavailable",
        "invalid_cursor" => "The transcript cursor is invalid",
        "cursor_mismatch" => "The transcript cursor belongs to a different transcript",
        "cursor_past_end" => "The transcript cursor is past the end of the transcript",
        _ => "Session transcript failed",
    }
}

fn given(text: String) -> Option<String> {
    Some(text).filter(|text| !text.is_empty())
}

fn shown_event(event: Event) -> Result<SessionTranscriptEvent, serde_json::Error> {
    Ok(SessionTranscriptEvent {
        kind: serde_json::from_value(serde_json::to_value(event.kind)?)?,
        cursor: event.cursor,
        timestamp: given(event.timestamp),
        role: given(event.role),
        text: given(event.text),
        tool_name: given(event.tool_name),
        tool_call_id: given(event.tool_call_id),
        is_error: event.is_error.then_some(true),
    })
}

impl Daemon {
    async fn run_session_transcript(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: SessionTranscriptArgs,
    ) -> Result<Then, HandlerError> {
        let (after, before) = (args.after.trim(), args.before.trim());
        if !before.is_empty() && !after.is_empty() {
            return Err(usage("pass {before} or {after}, not both").into());
        }
        let target = match (args.id.trim(), caller.session.as_str()) {
            ("", "") => {
                let none = "no session: pass {id} or run inside an attn session";
                return Err(refuse(CODE_NO_SESSION, none).into());
            }
            ("", own) => own,
            (named, _) => named,
        };
        let found = self.resolve_target_session(target, &caller.profile).await;
        let session = self
            .ledger_entry_in_scope(&caller, target, found, refusal(CODE_SESSION_NOT_FOUND))
            .await?
            .id;
        let cursor = match (after, before) {
            ("" | "start", "") => None,
            ("", before) => Some(before.to_string()),
            (after, _) => Some(after.to_string()),
        };
        let request = MonitorTranscriptPageMessage {
            session_id: session.clone(),
            forward: (!after.is_empty()).then_some(true),
            cursor,
            query: given(args.query),
            ..MonitorTranscriptPageMessage::new()
        };
        let answer = self.call::<_, MonitorTranscriptPageResult>(&ctx, request);
        let answer = answer.await.map_err(|err| {
            self.logf(&format!("session transcript {session}: {err}"));
            refusal(UNAVAILABLE)
        })?;
        if let Some(kind) = answer.error_kind {
            return Err(refusal(&kind).into());
        }
        let page: EventPage = serde_json::from_str(&answer.page.unwrap_or_default())
            .map_err(|_| refusal(UNAVAILABLE))?;
        let events: Result<Vec<_>, _> = page.events.into_iter().map(shown_event).collect();
        let from_end = after.is_empty();
        Then::answer(&SessionTranscriptResult {
            session_id: session,
            events: events?,
            next_cursor: page.next_cursor,
            at_end: page.at_end,
            at_start: from_end.then_some(page.at_start),
            before_cursor: given(page.before_cursor).filter(|_| from_end),
        })
    }
}

/// The transcript of a session, open.
struct OpenTranscript {
    path: String,
    file: File,
}

async fn open_first(paths: Vec<String>) -> Option<OpenTranscript> {
    files::outside(move |fs| {
        let paths = paths.into_iter().filter(|path| !path.is_empty());
        paths.into_iter().find_map(|path| {
            let file = fs.open(OpenOptions::new().read(true), &path).ok()?;
            Some(OpenTranscript { path, file })
        })
    })
    .await
}

impl Daemon {
    /// The transcript that a session's agent writes on this machine.
    async fn open_inspectable_transcript(
        &self,
        session: &str,
        agent: &str,
    ) -> Option<OpenTranscript> {
        let elsewhere = !self.session_place(session).await.is_here();
        if elsewhere && !self.copied_session(session).await {
            return None;
        }
        let bound = self.store.session_conversation(session).await;
        let (mut conversation, mut path) = (bound.native_id, bound.transcript_path);
        let records = self.store.session_runtime_records(session).await;
        if !records.home_id.is_empty() && conversation.is_empty() {
            conversation = records.conversation_native_id;
            path = records.conversation_transcript_path;
        }
        let watched = self.session_monitor(session);
        let watched = watched.map(|monitor| monitor.live_transcript_path(agent));
        let reported = self.store.agent_driver_transcript_path(session).await;
        let known = vec![path, reported, watched.unwrap_or_default()];
        if let Some(opened) = open_first(known).await {
            return Some(opened);
        }
        if self.keeper_of(agent).is_some() && !self.conversation_ready(agent, &conversation).await {
            return None;
        }
        let conversation = ConversationRef {
            harness: agent.into(),
            session: session.into(),
            id: conversation,
            ..ConversationRef::default()
        };
        let conversations = self.conversations_of(&conversation).await;
        open_first(vec![conversations.locate(&conversation).await]).await
    }

    pub async fn inspectable_transcript(&self, session: &Session) -> Option<VentTranscript> {
        let opened = self.open_inspectable_transcript(&session.id, &session.agent);
        let OpenTranscript { path, file } = opened.await?;
        let read = files::outside(move |_| file.metadata().map(|about| about.len()));
        Some(VentTranscript {
            path,
            bytes: read.await.ok()? as i64,
        })
    }

    async fn read_activity(
        &self,
        session: &str,
        kind: &str,
        cursor: &str,
    ) -> Result<TranscriptActivityResult, Error> {
        let mut result = TranscriptActivityResult::default();
        let Some(monitor) = self.session_monitor(session) else {
            return Ok(result);
        };
        let path = monitor.activity_transcript().await;
        if path.is_empty() {
            return Ok(result);
        }
        result.available = true;
        match kind {
            "modified" => {
                let modified = files::outside(move |fs| {
                    let about = fs.metadata(&path);
                    about
                        .and_then(|about| about.modified())
                        .map_err(|err| PathError::new("stat", &path, err))
                });
                result.modified_at = Some(rfc3339_nano_local(modified.await?));
            }
            "head" => result.head = Some(monitor.transcript_head().await?),
            "events" => match monitor.transcript_events(cursor).await {
                Ok(window) => result.window = Some(golang::json(&window)?),
                Err(err) => {
                    result.error_kind = Some(read_error_kind(&err).into());
                    result.error = Some(err.to_string());
                }
            },
            _ => {
                let unknown = quote(kind);
                return Err(format!("unknown transcript activity read {unknown}").into());
            }
        }
        Ok(result)
    }
}

fn read_error_kind(err: &Error) -> &'static str {
    match err.downcast_ref::<ReadError<transcript::Error>>() {
        Some(ReadError::DeltaTooLarge) => "delta_too_large",
        Some(ReadError::Page(err)) => err.kind(),
        None => err
            .downcast_ref::<transcript::Error>()
            .map_or(UNAVAILABLE, transcript::Error::kind),
    }
}

async fn resumable_here(resumable: Resumable, id: String) -> bool {
    files::outside(move |fs| resumable(fs, &id)).await
}

impl FileConversations for AdapterHost {
    fn page<'a>(
        &'a self,
        _: &'a CancelCtx,
        conversation: &'a ConversationRef,
        options: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>> {
        Box::pin(async move {
            let d = self.d();
            let (session, agent) = (&conversation.session, &conversation.harness);
            let opened = d.open_inspectable_transcript(session, agent).await;
            let file = opened.ok_or(TranscriptUnavailable)?.file;
            pausepoint::at(TRANSCRIPT_PAGE_RESOLVED).await;
            let kind = d.kind_of(session).await;
            let adapter = d.harnesses().adapter_of(agent, kind);
            let part = adapter.transcript();
            let format = part.map(|part| part.format()).unwrap_or_default();
            let (forward, limit) = (options.forward, options.limit);
            let (cursor, query) = (options.cursor.to_string(), options.query.to_string());
            let page = files::outside(move |_| {
                let options = PageOptions {
                    forward,
                    cursor: &cursor,
                    query: &query,
                    limit,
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
            let (session, agent) = (&conversation.session, &conversation.harness);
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
            let monitor = self.d().session_monitor(&conversation.session);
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
            d.read_activity(&conversation.session, kind, cursor).await
        })
    }

    fn path<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, String> {
        Box::pin(async move {
            let d = self.d();
            let (session, agent) = (&conversation.session, &conversation.harness);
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
