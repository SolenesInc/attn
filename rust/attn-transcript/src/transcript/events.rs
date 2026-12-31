use std::fmt;
use std::fs::File;
use std::io::{BufReader, Seek, SeekFrom};

use attn_foundation::statemarker;
use attn_rt::files::Fs;
use attn_rt::golang::text::{PathError, equal_fold, to_lower};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::Format;
use super::lines::{
    first_line, line_start, next_line, open, previous_complete_line, read_range, trim,
};
use super::parser::CLAUDE_INTERRUPT_MARKERS;
use super::slice::LineOrigin;
use crate::gojson::{self, Raw, from_json};

mod redact;

pub use redact::{redact_text, render_json};

const DEFAULT_EVENT_PAGE_SIZE: usize = 200;
const CURSOR_VERSION: &str = "v1";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    User,
    #[default]
    Assistant,
    Thinking,
    ToolCall,
    ToolResult,
    Error,
    Compaction,
    Card,
    Attn,
}

impl EventKind {
    pub fn is_said(self) -> bool {
        matches!(self, EventKind::User | EventKind::Assistant)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            EventKind::User => "user",
            EventKind::Assistant => "assistant",
            EventKind::Thinking => "thinking",
            EventKind::ToolCall => "tool_call",
            EventKind::ToolResult => "tool_result",
            EventKind::Error => "error",
            EventKind::Compaction => "compaction",
            EventKind::Card => "card",
            EventKind::Attn => "attn",
        }
    }
}

#[derive(Debug)]
pub enum Error {
    InvalidCursor,
    CursorMismatch,
    CursorPastEnd,
    File(PathError),
}

impl Error {
    pub fn kind(&self) -> &'static str {
        match self {
            Error::InvalidCursor => "invalid_cursor",
            Error::CursorMismatch => "cursor_mismatch",
            Error::CursorPastEnd => "cursor_past_end",
            Error::File(_) => "transcript_unavailable",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(match self {
            Error::InvalidCursor => "invalid transcript cursor",
            Error::CursorMismatch => "transcript cursor does not match this transcript",
            Error::CursorPastEnd => "transcript cursor is past the end of the transcript",
            Error::File(err) => return err.fmt(to),
        })
    }
}

impl std::error::Error for Error {}

impl From<PathError> for Error {
    fn from(err: PathError) -> Error {
        Error::File(err)
    }
}

impl From<std::io::Error> for Error {
    fn from(err: std::io::Error) -> Error {
        Error::File(err.into())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    pub cursor: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub timestamp: String,
    pub kind: EventKind,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub role: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub text: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub tool_name: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub tool_call_id: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub is_error: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct EventPage {
    #[serde(deserialize_with = "attn_rt::golang::zero_if_null")]
    pub events: Vec<Event>,
    pub next_cursor: String,
    pub at_end: bool,
    pub before_cursor: String,
    pub at_start: bool,
}

/// A limit of zero stands for the default.
#[derive(Clone, Copy, Debug, Default)]
pub struct PageOptions<'a> {
    pub forward: bool,
    pub cursor: &'a str,
    pub query: &'a str,
    pub limit: usize,
    /// Only what the user and the agent said to each other. Everything else is left out before it is rendered or redacted.
    pub said: bool,
}

impl PageOptions<'_> {
    fn limit(&self) -> usize {
        match self.limit {
            0 => DEFAULT_EVENT_PAGE_SIZE,
            limit => limit,
        }
    }
}

/// The needle is in lower case.
pub fn matches_query(event: &Event, needle: &str) -> bool {
    needle.is_empty() || to_lower(&event.text).contains(needle)
}

/// A place in one transcript: before the event with this index in the line at this offset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Position {
    pub(super) offset: u64,
    pub(super) event: usize,
}

/// The first complete line of a transcript, which every cursor into it names.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Fingerprint(String);

impl Fingerprint {
    pub(super) fn of(file: &File) -> std::io::Result<Option<Fingerprint>> {
        let line = first_line(file)?;
        if !line.ends_with(b"\n") {
            return Ok(None);
        }
        let sum = Sha256::digest(trim(&line));
        let hex = sum[..16].iter().map(|byte| format!("{byte:02x}"));
        Ok(Some(Fingerprint(hex.collect())))
    }

    pub(super) fn cursor(&self, offset: u64, event: usize) -> String {
        format!("{CURSOR_VERSION}:{}:{offset}:{event}", self.0)
    }
}

pub(super) fn decode_event_cursor(cursor: &str) -> Option<(Fingerprint, Position)> {
    let parts: Vec<&str> = cursor.trim().split(':').collect();
    let [CURSOR_VERSION, fingerprint, offset, event] = parts[..] else {
        return None;
    };
    let hex = fingerprint.len() == 32 && fingerprint.bytes().all(|b| b.is_ascii_hexdigit());
    let number = |text: &str| u64::try_from(text.parse::<i64>().ok()?).ok();
    let position = Position {
        offset: number(offset)?,
        event: number(event)? as usize,
    };
    hex.then(|| (Fingerprint(fingerprint.into()), position))
}

fn validate_cursor(
    file: &File,
    fingerprint: Option<&Fingerprint>,
    cursor: &str,
) -> Result<Position, Error> {
    let (named, position) = decode_event_cursor(cursor).ok_or(Error::InvalidCursor)?;
    if fingerprint != Some(&named) {
        return Err(Error::CursorMismatch);
    }
    if position.offset > file.metadata()?.len() {
        return Err(Error::CursorPastEnd);
    }
    if !starts_a_line(file, position.offset) {
        return Err(Error::InvalidCursor);
    }
    Ok(position)
}

pub(super) fn starts_a_line(file: &File, offset: u64) -> bool {
    offset == 0 || read_range(file, offset - 1, offset).is_ok_and(|byte| byte == b"\n")
}

/// The cursor past everything written so far, or nothing before the first line is complete.
pub fn head_cursor(fs: &Fs, path: &str) -> Result<String, Error> {
    let file = open(fs, path)?;
    let Some(fingerprint) = Fingerprint::of(&file)? else {
        return Ok(String::new());
    };
    let end = line_start(&file, file.metadata()?.len())?;
    Ok(match end {
        0 => String::new(),
        end => fingerprint.cursor(end, 0),
    })
}

pub fn read_event_page(
    fs: &Fs,
    path: &str,
    format: Format,
    cursor: &str,
    max_events: usize,
) -> Result<EventPage, Error> {
    let forward = PageOptions {
        forward: true,
        cursor,
        limit: max_events,
        ..PageOptions::default()
    };
    read_page(fs, path, format, forward)
}

pub fn read_page(
    fs: &Fs,
    path: &str,
    format: Format,
    opts: PageOptions,
) -> Result<EventPage, Error> {
    read_page_from(&open(fs, path)?, format, opts)
}

/// For a file that the caller has open. It reads the disk.
pub fn read_page_from(file: &File, format: Format, opts: PageOptions) -> Result<EventPage, Error> {
    if opts.forward {
        read_event_page_forward(file, format, opts)
    } else {
        read_event_page_backward(file, format, opts)
    }
}

fn read_event_page_forward(
    mut file: &File,
    format: Format,
    opts: PageOptions,
) -> Result<EventPage, Error> {
    let fingerprint = Fingerprint::of(file)?;
    let Position {
        mut offset,
        event: mut skip,
    } = match opts.cursor.trim() {
        "" => Position {
            offset: 0,
            event: 0,
        },
        cursor => validate_cursor(file, fingerprint.as_ref(), cursor)?,
    };
    let mut page = EventPage {
        next_cursor: opts.cursor.trim().into(),
        ..EventPage::default()
    };
    let Some(fingerprint) = fingerprint else {
        page.at_end = true;
        return Ok(page);
    };
    let mut previous = previous_normalized_event(file, format, offset, opts.said)?;
    file.seek(SeekFrom::Start(offset))?;

    let needle = to_lower(opts.query);
    let mut reader = BufReader::new(file);
    loop {
        let record = next_line(&mut reader)?;
        if !record.ends_with(b"\n") {
            page.next_cursor = fingerprint.cursor(offset, 0);
            page.at_end = true;
            return Ok(page);
        }
        let events = decode_record(format, trim(&record), &mut previous, opts.said);
        if skip > events.len() {
            return Err(Error::InvalidCursor);
        }
        for (at, mut event) in events.into_iter().enumerate().skip(skip) {
            if opts.said && !event.kind.is_said() {
                continue;
            }
            event.cursor = fingerprint.cursor(offset, at + 1);
            redact_event(&mut event);
            if !matches_query(&event, &needle) {
                continue;
            }
            if page.events.len() >= opts.limit() {
                page.next_cursor = fingerprint.cursor(offset, at);
                return Ok(page);
            }
            page.next_cursor = event.cursor.clone();
            page.events.push(event);
        }
        offset += record.len() as u64;
        skip = 0;
        if page.events.len() < opts.limit() {
            page.next_cursor = fingerprint.cursor(offset, 0);
        }
    }
}

fn decode_line_backward(
    file: &File,
    format: Format,
    line: &[u8],
    offset: u64,
    said: bool,
) -> Result<Vec<Event>, Error> {
    let parsed = parse_event_line(format, trim(line), said);
    if parsed.may_echo() {
        let previous = previous_normalized_event(file, format, offset, said)?;
        if parsed.echoes(previous.as_ref()) {
            return Ok(Vec::new());
        }
    }
    Ok(parsed.events)
}

fn read_event_page_backward(
    mut file: &File,
    format: Format,
    opts: PageOptions,
) -> Result<EventPage, Error> {
    let fingerprint = Fingerprint::of(file)?;
    let end = line_start(file, file.metadata()?.len())?;
    let from_the_end = opts.cursor.trim().is_empty();
    let fingerprint = match fingerprint {
        Some(fingerprint) if end > 0 => fingerprint,
        _ if from_the_end => {
            return Ok(EventPage {
                at_end: true,
                at_start: true,
                ..EventPage::default()
            });
        }
        _ => {
            return Err(match decode_event_cursor(opts.cursor) {
                Some(_) => Error::CursorMismatch,
                None => Error::InvalidCursor,
            });
        }
    };

    let mut page = Backward {
        fingerprint: &fingerprint,
        needle: to_lower(opts.query),
        limit: opts.limit(),
        said: opts.said,
        page: EventPage::default(),
    };
    let mut before = end;
    if from_the_end {
        page.page.next_cursor = fingerprint.cursor(end, 0);
        page.page.at_end = true;
    } else {
        let cursor = validate_cursor(file, Some(&fingerprint), opts.cursor)?;
        before = cursor.offset;
        if cursor.event > 0 {
            file.seek(SeekFrom::Start(cursor.offset))?;
            let record = next_line(&mut BufReader::new(file))?;
            if !record.ends_with(b"\n") {
                return Err(Error::InvalidCursor);
            }
            let mut events = decode_line_backward(file, format, &record, cursor.offset, opts.said)?;
            if cursor.event > events.len() {
                return Err(Error::InvalidCursor);
            }
            events.truncate(cursor.event);
            if page.fills(events, cursor.offset) {
                return Ok(page.page);
            }
        }
    }

    while before > 0 {
        let Some((line, start)) = previous_complete_line(file, before)? else {
            break;
        };
        let events = decode_line_backward(file, format, &line, start, opts.said)?;
        if page.fills(events, start) {
            return Ok(page.page);
        }
        before = start;
    }
    let mut page = page.page;
    page.at_start = true;
    page.before_cursor = String::new();
    Ok(page)
}

struct Backward<'a> {
    fingerprint: &'a Fingerprint,
    needle: String,
    limit: usize,
    said: bool,
    page: EventPage,
}

impl Backward<'_> {
    /// Adds the events of the line at this offset, the last one first. True once one that belongs has no room.
    fn fills(&mut self, events: Vec<Event>, offset: u64) -> bool {
        for (at, mut event) in events.into_iter().enumerate().rev() {
            if self.said && !event.kind.is_said() {
                continue;
            }
            event.cursor = self.fingerprint.cursor(offset, at + 1);
            redact_event(&mut event);
            if !matches_query(&event, &self.needle) {
                continue;
            }
            if self.page.events.len() >= self.limit {
                return true;
            }
            self.page.events.push(event);
            self.page.before_cursor = self.fingerprint.cursor(offset, at);
        }
        false
    }
}

pub(super) fn previous_normalized_event(
    file: &File,
    format: Format,
    mut before: u64,
    said: bool,
) -> std::io::Result<Option<Event>> {
    while before > 0 {
        let Some((line, start)) = previous_complete_line(file, before)? else {
            break;
        };
        if let Some(last) = parse_event_line(format, trim(&line), said).events.pop() {
            return Ok(Some(last));
        }
        before = start;
    }
    Ok(None)
}

from_json! {
    struct EventEnvelope {
        #[serde(rename = "type")]
        kind: String,
        timestamp: String,
        subtype: String,
        error: String,
        result: String,
        is_error: bool,
        #[serde(rename = "isCompactSummary")]
        is_compact_summary: bool,
        #[serde(rename = "isMeta")]
        is_meta: bool,
        #[serde(rename = "isSidechain")]
        is_sidechain: bool,
        origin: Option<LineOrigin>,
        |
        message,
        payload,
        attachment,
    }

    struct QueuedCommand {
        #[serde(rename = "type")]
        kind: String,
        #[serde(rename = "commandMode")]
        mode: String,
        origin: Option<LineOrigin>,
        |
        prompt,
    }

    struct Message {
        #[serde(rename = "role")]
        _role: String,
        |
        content,
    }

    struct EventContentBlock {
        #[serde(rename = "type")]
        kind: String,
        text: String,
        thinking: String,
        id: String,
        name: String,
        tool_use_id: String,
        is_error: bool,
        |
        input,
        arguments,
        content,
    }

    struct CodexEvent {
        #[serde(rename = "type")]
        kind: String,
        message: String,
        text: String,
        error: String,
        item: CodexItem,
    }

    struct CodexItem {
        #[serde(rename = "type")]
        kind: String,
        |
        content,
    }

    struct CodexResponse {
        #[serde(rename = "type")]
        kind: String,
        role: String,
        name: String,
        call_id: String,
        status: String,
        error: String,
        |
        content,
        input,
        arguments,
        output,
    }

    struct CodexError {
        |
        message,
        error,
    }
}

struct ParsedEventLine {
    events: Vec<Event>,
    assistant_echo_candidate: bool,
}

impl ParsedEventLine {
    fn may_echo(&self) -> bool {
        self.assistant_echo_candidate
            && matches!(&self.events[..], [event] if event.kind == EventKind::Assistant)
    }

    /// Codex writes what the assistant says twice, as an event and as a response item.
    fn echoes(&self, previous: Option<&Event>) -> bool {
        self.may_echo()
            && previous.is_some_and(|previous| {
                previous.kind == EventKind::Assistant && previous.text == self.events[0].text
            })
    }
}

type Render = fn(&Raw) -> String;

/// How Claude Code starts the lines that it writes as the user's when a command that the user ran printed something.
const COMMAND_OUTPUT: [&str; 4] = [
    "<bash-stdout>",
    "<bash-stderr>",
    "<local-command-stdout>",
    "<local-command-stderr>",
];

/// Whether Claude Code wrote the line as the user's, though the user did not say it.
fn is_written_for_user(event: &Event) -> bool {
    let text = event.text.trim();
    event.kind == EventKind::User
        && (CLAUDE_INTERRUPT_MARKERS.contains(&text)
            || COMMAND_OUTPUT.iter().any(|tag| text.starts_with(tag)))
}

fn parse_said_by_claude(envelope: &EventEnvelope, render: Render) -> Vec<Event> {
    if envelope.is_meta || envelope.is_sidechain {
        return Vec::new();
    }
    let mut events = match envelope.kind.as_str() {
        "attachment" => said_during_a_turn(envelope, render),
        _ => parse_claude_event(envelope, render),
    };
    events.retain(|event| !is_written_for_user(event));
    events
}

/// The words that the user typed while Claude Code worked. They join the turn as an attachment and get no line of the
/// user's.
fn said_during_a_turn(envelope: &EventEnvelope, render: Render) -> Vec<Event> {
    let queued: QueuedCommand = envelope.attachment.read().unwrap_or_default();
    let by_user = queued.origin.is_some_and(|origin| origin.kind == "human");
    if queued.kind != "queued_command" || queued.mode != "prompt" || !by_user {
        return Vec::new();
    }
    let user = Some(EventKind::User);
    parse_message_events(&envelope.timestamp, user, &queued.prompt, render)
}

fn parse_event_line(format: Format, line: &[u8], said: bool) -> ParsedEventLine {
    let envelope: EventEnvelope = gojson::read(line).unwrap_or_default();
    let render: Render = if said { |_| String::new() } else { render };
    let events = match format {
        Format::Claude if said => parse_said_by_claude(&envelope, render),
        Format::Claude => parse_claude_event(&envelope, render),
        Format::Codex => parse_codex_event(&envelope, render),
        Format::None => Vec::new(),
    };
    ParsedEventLine {
        events: without_state_markers(events),
        assistant_echo_candidate: format == Format::Codex && envelope.kind == "response_item",
    }
}

fn without_state_markers(events: Vec<Event>) -> Vec<Event> {
    let shown = |mut event: Event| {
        if event.kind == EventKind::Assistant {
            event.text = statemarker::strip(&event.text);
            if event.text.trim().is_empty() {
                return None;
            }
        }
        Some(event)
    };
    events.into_iter().filter_map(shown).collect()
}

/// The events of a line, and `previous` moved on to the last of them.
pub(super) fn decode_event_record(
    format: Format,
    line: &[u8],
    previous: &mut Option<Event>,
) -> Vec<Event> {
    decode_record(format, line, previous, false)
}

fn decode_record(
    format: Format,
    line: &[u8],
    previous: &mut Option<Event>,
    said: bool,
) -> Vec<Event> {
    let parsed = parse_event_line(format, line, said);
    if parsed.echoes(previous.as_ref()) {
        return Vec::new();
    }
    if let Some(last) = parsed.events.last() {
        *previous = Some(last.clone());
    }
    parsed.events
}

fn parse_codex_event(envelope: &EventEnvelope, render: Render) -> Vec<Event> {
    let said = |kind, role, text: &str| text_event(&envelope.timestamp, kind, role, text);
    match envelope.kind.as_str() {
        "event_msg" => {
            let Some(event) = envelope.payload.read::<CodexEvent>() else {
                return Vec::new();
            };
            match event.kind.as_str() {
                "user_message" => said(EventKind::User, "user", &event.message),
                "item_completed" if event.item.kind == "UserMessage" => {
                    let text = extract_event_content_text(&event.item.content);
                    said(EventKind::User, "user", &text)
                }
                "agent_message" => said(EventKind::Assistant, "assistant", &event.message),
                "agent_reasoning" => said(EventKind::Thinking, "assistant", &event.text),
                kind if kind.contains("error") || !event.error.is_empty() => {
                    let text = first_non_empty([event.error, event.message]);
                    said(EventKind::Error, "", &text)
                }
                _ => Vec::new(),
            }
        }
        "response_item" => {
            let Some(item) = envelope.payload.read::<CodexResponse>() else {
                return Vec::new();
            };
            let failed = equal_fold(&item.status, "failed");
            match item.kind.as_str() {
                "message" if item.role == "assistant" => {
                    let text = extract_event_content_text(&item.content);
                    said(EventKind::Assistant, "assistant", &text)
                }
                "custom_tool_call" | "function_call" => vec![Event {
                    timestamp: envelope.timestamp.clone(),
                    kind: EventKind::ToolCall,
                    text: first_non_empty([&item.input, &item.arguments].map(render)),
                    tool_name: item.name,
                    tool_call_id: item.call_id,
                    is_error: failed,
                    ..Event::default()
                }],
                "custom_tool_call_output" | "function_call_output" => {
                    let text = render(&item.output);
                    vec![Event {
                        timestamp: envelope.timestamp.clone(),
                        kind: EventKind::ToolResult,
                        tool_call_id: item.call_id,
                        is_error: failed || !item.error.is_empty() || redact::is_failure(&text),
                        text,
                        ..Event::default()
                    }]
                }
                kind if kind.contains("error") || !item.error.is_empty() => {
                    said(EventKind::Error, "", &item.error)
                }
                _ => Vec::new(),
            }
        }
        "error" => {
            let error: CodexError = envelope.payload.read().unwrap_or_default();
            let texts = [error.error, error.message];
            let text = first_non_empty(texts.map(|text| text.read().unwrap_or_default()));
            said(EventKind::Error, "", &text)
        }
        _ => Vec::new(),
    }
}

fn parse_claude_event(envelope: &EventEnvelope, render: Render) -> Vec<Event> {
    let from_elsewhere = || {
        let origin = envelope.origin.as_ref();
        origin.is_some_and(|origin| origin.kind != "human")
    };
    let speaker = match envelope.kind.as_str() {
        "assistant" => Some(EventKind::Assistant),
        "user" if from_elsewhere() => None,
        "user" if envelope.is_compact_summary => Some(EventKind::Compaction),
        "user" => Some(EventKind::User),
        "system" | "result" => {
            if !envelope.is_error
                && !envelope.subtype.contains("error")
                && envelope.error.is_empty()
            {
                return Vec::new();
            }
            let message = extract_event_message_text(&envelope.message);
            let text = first_non_empty([envelope.error.clone(), envelope.result.clone(), message]);
            return text_event(&envelope.timestamp, EventKind::Error, "", &text);
        }
        _ => return Vec::new(),
    };
    match envelope.message.read::<Message>() {
        Some(message) => {
            parse_message_events(&envelope.timestamp, speaker, &message.content, render)
        }
        None => Vec::new(),
    }
}

fn parse_message_events(
    timestamp: &str,
    speaker: Option<EventKind>,
    content: &Raw,
    render: Render,
) -> Vec<Event> {
    let mut texts = Vec::new();
    let mut events = Vec::new();
    for block in decode_event_content(content) {
        let event = Event {
            timestamp: timestamp.into(),
            ..Event::default()
        };
        match block.kind.as_str() {
            "text" | "input_text" | "output_text" if !block.text.trim().is_empty() => {
                texts.push(block.text);
            }
            "thinking" if !block.thinking.trim().is_empty() => events.push(Event {
                kind: EventKind::Thinking,
                role: "assistant".into(),
                text: block.thinking,
                ..event
            }),
            "tool_use" | "toolCall" => events.push(Event {
                kind: EventKind::ToolCall,
                text: render(if block.kind == "tool_use" {
                    &block.input
                } else {
                    &block.arguments
                }),
                tool_name: block.name,
                tool_call_id: block.id,
                ..event
            }),
            "tool_result" => events.push(Event {
                kind: EventKind::ToolResult,
                tool_call_id: block.tool_use_id,
                text: render(&block.content),
                is_error: block.is_error,
                ..event
            }),
            _ => {}
        }
    }
    if let Some(speaker) = speaker {
        let role = match speaker {
            EventKind::Compaction => "",
            speaker => speaker.as_str(),
        };
        let said = text_event(timestamp, speaker, role, &texts.join("\n"));
        events.splice(..0, said);
    }
    events
}

fn decode_event_content(content: &Raw) -> Vec<EventContentBlock> {
    if let Some(text) = content.read::<String>() {
        return vec![EventContentBlock {
            kind: "text".into(),
            text,
            ..EventContentBlock::default()
        }];
    }
    content.list().unwrap_or_default()
}

fn extract_event_message_text(message: &Raw) -> String {
    if let Some(text) = message.read::<String>() {
        return text;
    }
    let message: Message = message.read().unwrap_or_default();
    extract_event_content_text(&message.content)
}

fn extract_event_content_text(content: &Raw) -> String {
    let blocks = decode_event_content(content).into_iter();
    let texts = blocks
        .map(|block| block.text)
        .filter(|text| !text.trim().is_empty());
    texts.collect::<Vec<_>>().join("\n")
}

fn text_event(timestamp: &str, kind: EventKind, role: &str, text: &str) -> Vec<Event> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    vec![Event {
        timestamp: timestamp.into(),
        kind,
        role: role.into(),
        text: text.into(),
        ..Event::default()
    }]
}

fn render(value: &Raw) -> String {
    render_json(value.text())
}

fn redact_event(event: &mut Event) {
    event.timestamp = event.timestamp.trim().into();
    event.role = event.role.trim().into();
    event.tool_name = redact_text(event.tool_name.trim());
    event.tool_call_id = redact_text(event.tool_call_id.trim());
    event.text = redact_text(event.text.trim());
}

pub fn shown(events: Vec<Event>) -> Vec<Event> {
    let mut events = without_state_markers(events);
    events.iter_mut().for_each(redact_event);
    events
}

fn first_non_empty<const N: usize>(values: [String; N]) -> String {
    let mut values = values.into_iter();
    values
        .find(|value| !value.trim().is_empty())
        .unwrap_or_default()
}
