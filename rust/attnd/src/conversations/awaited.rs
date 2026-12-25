use std::collections::HashMap;
use std::future::ready;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_foundation::command::{CODE_BAD_UNTIL, HandlerError, refuse};
use attn_foundation::protocol::parse_duration;
use attn_harness::Error;
use attn_harness::harness::{
    AssistantWindow, Availability, Choice, ConversationRef, FileConversations, Resumable,
};
use attn_protocol::{
    AgentCloseResult, Command, ConversationReadinessResult, Session, SessionLedgerEntry,
    TranscriptActivityResult, VentTranscript,
};
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{civil_utc, parse_local_date_time, parse_rfc3339, quote, rfc3339_local};
use attn_rt::{BoxFuture, CancelCtx};
use attn_transcript::transcript::{EventPage, PageOptions};
use futures_util::future::BoxFuture as HarnessFuture;
use serde::Serialize;
use serde_json::Value;

use crate::garden::CloseSelf;

use crate::daemon::Daemon;
use crate::sessions::NotOneSession;

/// The instant that a person or an agent names for the end of a snooze.
pub fn session_snooze_instant(raw: &str, now: SystemTime) -> Result<SystemTime, HandlerError> {
    let raw = raw.trim();
    let refused = |why: &str| {
        let message = format!("{{until}} {}{why}", quote(raw));
        HandlerError::from(refuse(CODE_BAD_UNTIL, message))
    };
    if let Some(at) = parse_rfc3339(raw) {
        return match at > now {
            true => Ok(at),
            false => Err(refused(" is in the past; choose a future instant")),
        };
    }
    if let Ok(nanos) = parse_duration(raw) {
        return match u64::try_from(nanos) {
            Ok(nanos) if nanos > 0 => Ok(now + Duration::from_nanos(nanos)),
            _ => Err(refused(" must be a positive duration")),
        };
    }
    let shape = || {
        refused(
            " must be an RFC3339 instant, a duration like 1h, or tomorrow, saturday or monday (optionally HH:MM)",
        )
    };
    let words = to_lower(raw);
    let words: Vec<&str> = words.split_whitespace().collect();
    let (day, time) = match words[..] {
        [day] => (day, "09:00"),
        [day, time] => (day, time),
        _ => return Err(shape()),
    };
    let time = clock_time(time).ok_or_else(|| refused(": use HH:MM for the local time"))?;
    let today = rfc3339_local(now);
    let today = today.split_once('T').map_or("", |(today, _)| today);
    let today = parse_rfc3339(&format!("{today}T00:00:00Z")).ok_or_else(shape)?;
    let since_1970 = today
        .duration_since(UNIX_EPOCH)
        .map_err(HandlerError::from)?;
    let weekday = (since_1970.as_secs() / DAY.as_secs() + THURSDAY) % 7;
    let days = match day {
        "tomorrow" => 1,
        "saturday" => (SATURDAY + 7 - weekday) % 7,
        "monday" => (MONDAY + 7 - weekday) % 7,
        _ => return Err(shape()),
    };
    let on = |days: u64| {
        let day = civil_utc(today + DAY * days as u32);
        let written = format!("{:04}-{:02}-{:02} {time}:00", day.year, day.month, day.day);
        parse_local_date_time(&written).ok_or_else(shape)
    };
    let at = on(days)?;
    if at > now { Ok(at) } else { on(days + 7) }
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const MONDAY: u64 = 1;
/// The weekday of the first day of 1970, counted from Sunday.
const THURSDAY: u64 = 4;
const SATURDAY: u64 = 6;

/// Go's reading of 15:04, as HH:MM.
fn clock_time(text: &str) -> Option<String> {
    let (hour, minute) = text.split_once(':')?;
    let is_number = |text: &str| text.bytes().all(|digit| digit.is_ascii_digit());
    if !(1..=2).contains(&hour.len()) || minute.len() != 2 || !is_number(hour) || !is_number(minute)
    {
        return None;
    }
    let (hour, minute): (u32, u32) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then(|| format!("{hour:02}:{minute:02}"))
}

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

    /// Tells the home what happened here. Only at the home does it arrive yet.
    pub async fn enqueue_home_report<M>(self: &Arc<Self>, report: M)
    where
        M: Command + Serialize + Send + 'static,
    {
        let told = self
            .call::<M, Value>(&CancelCtx::background(), report)
            .await;
        if let Err(err) = told {
            self.logf(&format!("home report {}: {err}", M::CMD));
        }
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

    /// Whether the agent of a session can compact. No agent runs here yet.
    pub async fn can_compact(&self, _session: &str) -> bool {
        false
    }

    /// Closes the session that asks for it. The future ends its process, once the caller has its answer.
    pub async fn begin_agent_close(
        &self,
        _close: CloseSelf,
    ) -> std::result::Result<(AgentCloseResult, Option<BoxFuture<()>>), String> {
        Err("sessions cannot be closed yet".into())
    }

    /// Go's resumableInItsSession.
    pub async fn resumable_in_its_session(&self, _of: ConversationRef) -> Availability {
        Availability {
            reason: "conversations cannot be checked yet".into(),
            check_failed: true,
            ..Availability::default()
        }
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
