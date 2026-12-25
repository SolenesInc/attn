use std::sync::Arc;

use attn_foundation::command::{
    CODE_NO_SESSION, CODE_SESSION_NOT_FOUND, Caller, HandlerError, Refusal, SessionTranscriptArgs,
    Then, refuse, usage,
};
use attn_protocol::{
    MonitorTranscriptPageMessage, MonitorTranscriptPageResult, SessionTranscriptEvent,
    SessionTranscriptResult,
};
use attn_rt::CancelCtx;
use attn_transcript::transcript::{Event, EventPage};

use crate::daemon::{Daemon, Features};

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
