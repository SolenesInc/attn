use std::fs::OpenOptions;
use std::sync::Arc;

use attn_foundation::command::{
    CODE_NO_SESSION, CODE_SESSION_NOT_FOUND, Caller, HandlerError, Refusal, SessionTranscriptArgs,
    Then, refuse, usage,
};
use attn_git::checkout::LocalPath;
use attn_harness::Error;
use attn_harness::harness::ConversationRef;
use attn_protocol::{
    MonitorReadErrorKind, MonitorTranscriptPageMessage, MonitorTranscriptPageResult, Session,
    SessionID, SessionTranscriptEvent, SessionTranscriptResult, TranscriptActivityResult,
    VentTranscript,
};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{quote, rfc3339_nano_local};
use attn_rt::{CancelCtx, files, golang};
use attn_transcript::activity::ReadError;
use attn_transcript::transcript;
use attn_transcript::transcript::{Event, EventPage};

use crate::prelude::*;
use attnd_base::conversations::session_transcript::OpenTranscript;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const UNAVAILABLE: &str = "transcript_unavailable";

pub fn register(f: &mut Features) {
    f.catalog_legacy("session transcript", Daemon::run_session_transcript);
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

#[methods]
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
            return Err(refusal(kind.as_str()).into());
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
        let bound = self
            .store
            .across_profiles("look up session conversation for transcript")
            .session_conversation(session)
            .await;
        let (mut conversation, mut path) = (bound.native_id, bound.transcript_path);
        if let Some(loaded) = self.store.load_runtime_record(session).await
            && !loaded.home_id.is_empty()
            && conversation.is_empty()
        {
            conversation = loaded.record.conversation.native_id;
            path = loaded.record.conversation.transcript_path;
        }
        let watched = self.session_monitor(session);
        let watched = watched.map(|monitor| monitor.live_transcript_path(agent));
        let reported = self.store.agent_driver_transcript_path(session).await;
        let path =
            LocalPath::saved_here(&path, "session_place confirmed this machine").into_string();
        let known = vec![path, reported, watched.unwrap_or_default()];
        if let Some(opened) = open_first(known).await {
            return Some(opened);
        }
        if self.keeper_of(agent).is_some() && !self.conversation_ready(agent, &conversation).await {
            return None;
        }
        let conversation = ConversationRef {
            harness: agent.into(),
            session: SessionID::new(session),
            id: conversation,
            ..ConversationRef::default()
        };
        let conversations = self.conversations_of(&conversation).await;
        open_first(vec![conversations.locate(&conversation).await]).await
    }

    pub async fn inspectable_transcript(&self, session: &Session) -> Option<VentTranscript> {
        let opened = self.open_inspectable_transcript(session.id.as_str(), &session.agent);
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
                    result.error_kind = Some(read_error_kind(&err));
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

fn read_error_kind(err: &Error) -> MonitorReadErrorKind {
    match err.downcast_ref::<ReadError<transcript::Error>>() {
        Some(ReadError::DeltaTooLarge) => MonitorReadErrorKind::DeltaTooLarge,
        Some(ReadError::Page(err)) => MonitorReadErrorKind::from_wire(err.kind()),
        None => err
            .downcast_ref::<transcript::Error>()
            .map_or(MonitorReadErrorKind::TranscriptUnavailable, |err| {
                MonitorReadErrorKind::from_wire(err.kind())
            }),
    }
}
