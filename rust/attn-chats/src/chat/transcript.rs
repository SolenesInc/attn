use std::collections::VecDeque;

use attn_foundation::statemarker;
use attn_harness::chatlog::{
    Call, CallStatus, Chat as Log, Data, End, Entry, Kind, NoticeEvent, Outcome,
    without_silent_runs,
};
use attn_harness::harness::{AssistantWindow, ConversationRef, SaidPages, TranscriptUnavailable};
use attn_harness::timeline::compaction_line;
use attn_harness::{Error, cause};
use attn_protocol::{MonitorReadErrorKind, SessionMessageWindowStatus, TranscriptActivityResult};
use attn_rt::golang::text::to_lower;
use attn_rt::golang::{json, quote, rfc3339_nano};
use attn_transcript::activity::{MAX_EVENTS, MAX_PAGES, ReadError, Report, Window, read_pages};
use attn_transcript::transcript::{
    self, Event, EventKind, EventPage, PageOptions, matches_query, render_json, shown,
};
use futures_util::future::BoxFuture;
use serde::Serialize;

use super::catchup::told_note;
use super::{Harness, PAGE_SIZE, at_millis, passed_to, written};

/// Takes the newest entries of the chat.
async fn without_folded_texts(log: &Log, entries: Vec<Entry>) -> Result<Vec<Entry>, Error> {
    let mut texts = log.open_texts().await?;
    let mut kept = Vec::with_capacity(entries.len());
    for entry in entries.into_iter().rev() {
        if entry.data.kind() == Kind::End {
            texts = log.texts_until(&entry).await?;
        }
        if entry.data.kind() != Kind::Assistant || texts.message(&entry) {
            kept.push(entry);
        }
    }
    kept.reverse();
    Ok(kept)
}

/// A place in a chat's transcript: after that many events of the entry.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cursor {
    seq: i64,
    events: usize,
}

const CURSOR_VERSION: &str = "c1";

impl std::fmt::Display for Cursor {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(to, "{CURSOR_VERSION}:{}:{}", self.seq, self.events)
    }
}

/// The start of the transcript for an empty text.
fn parse_cursor(text: &str) -> Result<Cursor, transcript::Error> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Cursor::default());
    }
    let read = || {
        let mut parts = text.split(':');
        let version = parts.next()?;
        let cursor = Cursor {
            seq: parts.next()?.parse().ok()?,
            events: parts.next()?.parse().ok()?,
        };
        let whole = version == CURSOR_VERSION && parts.next().is_none() && cursor.seq >= 0;
        whole.then_some(cursor)
    };
    read().ok_or(transcript::Error::InvalidCursor)
}

pub(super) async fn page(log: &Log, opts: PageOptions<'_>) -> Result<EventPage, Error> {
    let limit = match opts.limit {
        0 => PAGE_SIZE as usize,
        limit => limit,
    };
    match opts.forward {
        true => page_forward(log, opts, limit, false).await,
        false => page_backward(log, opts, limit).await,
    }
}

/// The log of a chat that ended, whose newest entry gets no more words.
pub(super) struct EndedLog<'a>(pub &'a Log);

impl SaidPages for EndedLog<'_> {
    fn page<'a>(&'a self, cursor: &'a str) -> BoxFuture<'a, Result<EventPage, Error>> {
        let opts = PageOptions {
            forward: true,
            cursor,
            said: true,
            ..PageOptions::default()
        };
        Box::pin(page_forward(self.0, opts, PAGE_SIZE as usize, true))
    }
}

async fn page_forward(
    log: &Log,
    opts: PageOptions<'_>,
    limit: usize,
    ended: bool,
) -> Result<EventPage, Error> {
    let PageOptions {
        cursor: at,
        query,
        said,
        ..
    } = opts;
    let from = parse_cursor(at)?;
    let mut out = EventPage {
        next_cursor: at.trim().into(),
        at_end: true,
        ..EventPage::default()
    };
    let newest = newest_seq(log).await?;
    if newest == 0 {
        return Ok(out);
    }
    let needle = to_lower(query);
    let mut end_cursor = out.next_cursor.clone();
    let mut seq = from.seq;
    loop {
        let read = log.from(seq, PAGE_SIZE).await?;
        for entry in &read.entries {
            let is_open = entry.seq == newest && !ended;
            let (events, open) = match said {
                true => said_events(log, entry, is_open),
                false => read_events(log, entry, is_open).await?,
            };
            let count = events.len();
            let skip = if entry.seq == from.seq {
                from.events
            } else {
                0
            };
            if skip > count && !said {
                return Err(transcript::Error::InvalidCursor.into());
            }
            for (index, event) in events.into_iter().enumerate().skip(skip) {
                if said && !event.kind.is_said() || !matches_query(&event, &needle) {
                    continue;
                }
                if out.events.len() >= limit {
                    let at = Cursor {
                        seq: entry.seq,
                        events: index,
                    };
                    (out.next_cursor, out.at_end) = (at.to_string(), false);
                    return Ok(out);
                }
                out.next_cursor = event.cursor.clone();
                out.events.push(event);
            }
            let end = Cursor {
                seq: entry.seq,
                events: count,
            };
            end_cursor = end.to_string();
            if open {
                out.next_cursor = end_cursor;
                return Ok(out);
            }
        }
        match read.entries.last() {
            Some(last) if read.entries.len() as i64 == PAGE_SIZE => seq = last.seq + 1,
            _ => {
                out.next_cursor = end_cursor;
                return Ok(out);
            }
        }
    }
}

async fn page_backward(log: &Log, opts: PageOptions<'_>, limit: usize) -> Result<EventPage, Error> {
    let PageOptions {
        cursor: before,
        query,
        said,
        ..
    } = opts;
    let bound = match before.trim().is_empty() {
        true => None,
        false => Some(parse_cursor(before)?),
    };
    let newest = newest_seq(log).await?;
    let mut out = EventPage {
        at_end: bound.is_none(),
        ..EventPage::default()
    };
    let at_start = |out: EventPage| {
        Ok(EventPage {
            at_start: true,
            before_cursor: String::new(),
            ..out
        })
    };
    if bound.is_some_and(|bound| newest == 0 || bound.seq > newest) {
        return Err(transcript::Error::CursorPastEnd.into());
    }
    if newest == 0 {
        return at_start(out);
    }
    let mut page_before = match bound {
        None => 0,
        Some(bound) if bound.events > 0 => bound.seq + 1,
        Some(bound) if bound.seq <= 1 => return at_start(out),
        Some(bound) => bound.seq,
    };
    let needle = to_lower(query);
    let mut head_set = false;
    loop {
        let read = log.page(page_before, PAGE_SIZE).await?;
        for entry in read.entries.iter().rev() {
            let (mut events, open) = read_events(log, entry, entry.seq == newest).await?;
            if bound.is_none() && (!head_set || open) {
                let head = Cursor {
                    seq: entry.seq,
                    events: events.len(),
                };
                out.next_cursor = head.to_string();
                head_set = true;
            }
            if let Some(bound) = bound.filter(|bound| bound.seq == entry.seq) {
                if bound.events > events.len() {
                    return Err(transcript::Error::InvalidCursor.into());
                }
                events.truncate(bound.events);
            }
            for (index, event) in events.into_iter().enumerate().rev() {
                if said && !event.kind.is_said() || !matches_query(&event, &needle) {
                    continue;
                }
                if out.events.len() >= limit {
                    return Ok(out);
                }
                let at = Cursor {
                    seq: entry.seq,
                    events: index,
                };
                out.before_cursor = at.to_string();
                out.events.push(event);
            }
        }
        match read.entries.first() {
            Some(first) if read.entries.len() as i64 == PAGE_SIZE && first.seq > 1 => {
                page_before = first.seq;
            }
            _ => return at_start(out),
        }
    }
}

async fn newest_seq(log: &Log) -> Result<i64, Error> {
    let read = log.page(0, 1).await?;
    Ok(read.entries.first().map_or(0, |entry| entry.seq))
}

/// The events of an entry that holds a message, and whether more of it may come. No other entry is rendered or waited for.
fn said_events(log: &Log, entry: &Entry, newest: bool) -> (Vec<Event>, bool) {
    match &*entry.data {
        Data::User(_) | Data::Assistant(_) => entry_events(log, entry, newest, false),
        _ => (Vec::new(), false),
    }
}

/// The events of an entry, and whether more of it may come.
async fn read_events(log: &Log, entry: &Entry, newest: bool) -> Result<(Vec<Event>, bool), Error> {
    let over = match &*entry.data {
        Data::Call(call) if call.status == CallStatus::RUNNING => log.ends_after(entry.seq).await?,
        _ => false,
    };
    Ok(entry_events(log, entry, newest, over))
}

fn entry_events(log: &Log, entry: &Entry, newest: bool, over: bool) -> (Vec<Event>, bool) {
    let event = |kind, at, text| Event {
        timestamp: stamp(at),
        kind,
        text,
        ..Event::default()
    };
    let of_role = |role: &str, event: Event| Event {
        role: role.into(),
        ..event
    };
    let mut events = Vec::new();
    let mut open = false;
    match &*entry.data {
        Data::User(user) => {
            let note = user.branch.as_ref().map(|start| &start.note);
            if let Some(note) = note.filter(|note| !note.is_empty()) {
                let text = told_note(note);
                events.push(of_role("attn", event(EventKind::Attn, user.at, text)));
            }
            if !entry.data.is_taken_back() {
                let text = written(log, &user.text, &user.pictures);
                events.push(of_role("user", event(EventKind::User, user.at, text)));
            }
        }
        Data::Attn(attn) => {
            let text = attn.text.clone();
            events.push(of_role("attn", event(EventKind::Attn, attn.at, text)));
        }
        Data::Assistant(said) => {
            open = newest;
            if !open && !entry.data.is_taken_back() {
                let said = event(EventKind::Assistant, said.at, said.text.clone());
                events.push(of_role("assistant", said));
            }
        }
        Data::Reasoning(thought) => {
            open = newest;
            if !open && !entry.data.is_taken_back() {
                let thought = event(EventKind::Thinking, thought.at, thought.text.clone());
                events.push(of_role("assistant", thought));
            }
        }
        Data::Call(call) => {
            open = call.status == CallStatus::RUNNING && !over;
            let of_call = |event: Event| Event {
                tool_name: call.name.clone(),
                tool_call_id: entry.id.clone(),
                ..event
            };
            if !call.input.is_empty() || !open {
                let asked = event(EventKind::ToolCall, call.started, call_input(call));
                events.push(of_call(asked));
            }
            if !open {
                let text = call.output.text.clone();
                events.push(Event {
                    is_error: call.status != CallStatus::DONE,
                    ..of_call(event(EventKind::ToolResult, call.ended, text))
                });
            }
        }
        Data::Notice(notice) => {
            if let Some(compaction) = &notice.compaction {
                open = notice.compacting();
                if !open {
                    let line = compaction_line(&notice.event, compaction);
                    events.push(event(EventKind::Compaction, notice.at, line));
                }
            } else if notice.event == NoticeEvent::COMPACTED && !notice.text.is_empty() {
                let text = notice.text.clone();
                events.push(event(EventKind::Compaction, notice.at, text));
            }
        }
        Data::Card(card) => events.push(event(EventKind::Card, card.at, card.text.clone())),
        Data::End(end) => {
            if end.outcome == Outcome::FAILED || end.outcome == Outcome::CUT_SHORT {
                events.push(event(EventKind::Error, end.at, end_text(end)));
            }
        }
    }
    let mut events = shown(events);
    for (index, event) in events.iter_mut().enumerate() {
        let after = Cursor {
            seq: entry.seq,
            events: index + 1,
        };
        event.cursor = after.to_string();
    }
    (events, open)
}

fn call_input(call: &Call) -> String {
    let texts = [render_json(passed_to(call)), call.subject.clone()];
    let mut texts = texts.into_iter();
    texts
        .find(|text| !text.is_empty())
        .unwrap_or_else(|| call.title.clone())
}

fn end_text(end: &End) -> String {
    match end.why() {
        why if why.is_empty() => format!("the run ended {}", end.outcome),
        why => why,
    }
}

fn stamp(ms: i64) -> String {
    match ms {
        ..=0 => String::new(),
        ms => rfc3339_nano(at_millis(ms)),
    }
}

fn changed_at(data: &Data) -> i64 {
    match data {
        Data::User(data) => data.at,
        Data::Attn(data) => data.at,
        Data::Assistant(data) => data.at,
        Data::Reasoning(data) => data.at,
        Data::Call(call) => call.started.max(call.ended),
        Data::Notice(data) => data.at,
        Data::End(data) => data.at,
        Data::Card(data) => data.at,
    }
}

/// The window as Go writes a struct whose fields have no names of their own.
#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct WireWindow {
    events: Option<Vec<Event>>,
    next_cursor: String,
    report: WireReport,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct WireReport {
    dropped_old: usize,
    total_events: usize,
    hit_event_cap: bool,
    hit_char_cap: bool,
}

impl From<Window> for WireWindow {
    fn from(window: Window) -> WireWindow {
        let Report {
            dropped_old,
            total_events,
            hit_event_cap,
            hit_char_cap,
        } = window.report;
        WireWindow {
            events: Some(window.events).filter(|events| !events.is_empty()),
            next_cursor: window.next_cursor,
            report: WireReport {
                dropped_old,
                total_events,
                hit_event_cap,
                hit_char_cap,
            },
        }
    }
}

/// The newest events after the cursor. What reads the pages of a file takes them from here one after the other.
async fn read_window(log: &Log, cursor: &str) -> Result<Window, ReadError<Error>> {
    let mut pages = VecDeque::new();
    let mut at = cursor.to_string();
    while pages.len() < MAX_PAGES {
        let opts = PageOptions {
            cursor: &at,
            ..PageOptions::default()
        };
        let page = page_forward(log, opts, MAX_EVENTS + 1, false).await;
        let more = page.as_ref().ok().filter(|page| !page.at_end);
        let next = more.map(|page| page.next_cursor.clone());
        pages.push_back(page);
        match next {
            Some(next) => at = next,
            None => break,
        }
    }
    read_pages(cursor, |_, _| {
        pages.pop_front().expect("a page for each that is read")
    })
}

fn read_error_kind(err: &ReadError<Error>) -> MonitorReadErrorKind {
    match err {
        ReadError::DeltaTooLarge => MonitorReadErrorKind::DeltaTooLarge,
        ReadError::Page(err) => match cause::<transcript::Error>(&**err) {
            Some(err) => MonitorReadErrorKind::from_wire(err.kind()),
            None => MonitorReadErrorKind::TranscriptUnavailable,
        },
    }
}

impl Harness {
    async fn readable(&self, conversation: &ConversationRef) -> Result<Log, Error> {
        let session = &conversation.session;
        if !self.enabled().await
            || session.is_empty()
            || self.host().sessions().get(session.as_str()).await.is_none()
        {
            return Err(TranscriptUnavailable.into());
        }
        Ok(self.chat(session.as_str()).await?.log.clone())
    }

    pub(super) async fn read_page(
        &self,
        conversation: &ConversationRef,
        opts: PageOptions<'_>,
    ) -> Result<EventPage, Error> {
        page(&self.readable(conversation).await?, opts).await
    }

    pub(super) async fn read_last_reply(
        &self,
        conversation: &ConversationRef,
        max: usize,
    ) -> Result<String, Error> {
        let Ok(log) = self.readable(conversation).await else {
            return Ok(String::new());
        };
        let last = log.last_said(|_| false).await?;
        let Some(Data::Assistant(said)) = last.as_ref().map(|entry| &*entry.data) else {
            return Ok(String::new());
        };
        let reply = statemarker::strip(&said.text);
        let over = reply.chars().count().saturating_sub(max);
        Ok(reply.chars().skip(over).collect())
    }

    pub(super) async fn read_assistant_window(
        &self,
        conversation: &ConversationRef,
    ) -> Option<AssistantWindow> {
        let log = self.readable(conversation).await.ok()?;
        let mut entries = log.page(0, PAGE_SIZE + 1).await.ok()?.entries;
        let mut window = transcript::AssistantWindow::annotatable();
        if entries.len() as i64 > PAGE_SIZE {
            window.mark_prefix_omitted();
            entries.remove(0);
        }
        let newest = entries.last().map_or(0, |entry| entry.seq);
        let (entries, _) = without_silent_runs(&entries);
        let entries = without_folded_texts(&log, entries).await.ok()?;
        for entry in &entries {
            let (events, _) = entry_events(&log, entry, entry.seq == newest, false);
            window.apply(&events);
        }
        let (messages, report) = window.snapshot();
        Some(AssistantWindow {
            status: SessionMessageWindowStatus::Ready,
            messages,
            report,
            ..AssistantWindow::default()
        })
    }

    pub(super) async fn read_activity(
        &self,
        conversation: &ConversationRef,
        kind: &str,
        cursor: &str,
    ) -> Result<TranscriptActivityResult, Error> {
        let mut result = TranscriptActivityResult::default();
        let Ok(log) = self.readable(conversation).await else {
            return Ok(result);
        };
        match kind {
            "head" => {
                let read = log.page(0, PAGE_SIZE).await.unwrap_or_default();
                result.available = !read.entries.is_empty();
                let newest = read.entries.last().map(|entry| entry.seq);
                for entry in &read.entries {
                    let is_newest = Some(entry.seq) == newest;
                    let (events, open) = read_events(&log, entry, is_newest).await?;
                    let head = Cursor {
                        seq: entry.seq,
                        events: events.len(),
                    };
                    result.head = Some(head.to_string());
                    if open {
                        break;
                    }
                }
            }
            "modified" => {
                let read = log.page(0, 1).await.unwrap_or_default();
                if let Some(newest) = read.entries.first() {
                    result.available = true;
                    let at = at_millis(changed_at(&newest.data));
                    result.modified_at = Some(rfc3339_nano(at));
                }
            }
            "events" => {
                result.available = true;
                match read_window(&log, cursor).await {
                    Ok(window) => result.window = Some(json(&WireWindow::from(window))?),
                    Err(err) => {
                        result.error_kind = Some(read_error_kind(&err));
                        result.error = Some(err.to_string());
                    }
                }
            }
            _ => {
                return Err(format!("unknown transcript activity read {}", quote(kind)).into());
            }
        }
        Ok(result)
    }
}
