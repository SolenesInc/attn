use std::fs::File;
use std::time::SystemTime;

use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;
use attn_rt::golang::{parse_rfc3339, tolerant_text, zero_time};

use super::lines::{each_line_reverse, open};
use crate::gojson::{self, Raw, from_json};

from_json! {
    struct ContentBlock {
        #[serde(rename = "type")]
        kind: String,
        text: String,
    }

    struct TranscriptEntry {
        #[serde(rename = "type")]
        kind: String,
        #[serde(rename = "uuid")]
        _uuid: String,
        message: EntryMessage,
    }

    struct EntryMessage {
        role: String,
        |
        content,
    }

    struct CodexEnvelope {
        #[serde(rename = "type")]
        kind: String,
        |
        payload,
    }

    pub(super) struct EventMessage {
        #[serde(rename = "type")]
        pub(super) kind: String,
        pub(super) message: String,
    }

    pub(super) struct ResponseMessage {
        #[serde(rename = "type")]
        pub(super) kind: String,
        pub(super) role: String,
        |
        pub(super) content,
    }

    struct LineTimestamp {
        timestamp: String,
    }

    struct LineUuid {
        uuid: String,
    }

    struct CustomTitle {
        #[serde(rename = "type")]
        kind: String,
        #[serde(rename = "customTitle")]
        custom_title: String,
    }

    #[serde(rename_all = "camelCase")]
    struct ClaudeUserLine {
        #[serde(rename = "type")]
        kind: String,
        interrupted_message_id: String,
        timestamp: String,
        prompt_source: String,
        permission_mode: String,
        message: EntryContent,
        |
        origin,
    }

    struct EntryContent {
        |
        content,
    }

    struct CodexEventLine {
        #[serde(rename = "type")]
        kind: String,
        timestamp: String,
        |
        payload,
    }

    struct AbortedTurn {
        #[serde(rename = "type")]
        kind: String,
        reason: String,
        turn_id: String,
    }
}

fn is_user_entry(line: &[u8]) -> bool {
    if let Some(entry) = gojson::read::<TranscriptEntry>(line)
        && (entry.kind == "user" || entry.message.role == "user")
    {
        return true;
    }
    let Some(codex) = gojson::read::<CodexEnvelope>(line) else {
        return false;
    };
    match codex.kind.as_str() {
        "event_msg" => {
            let event = codex.payload.read::<EventMessage>().unwrap_or_default();
            event.kind == "user_message" && !event.message.is_empty()
        }
        "response_item" => {
            let item = codex.payload.read::<ResponseMessage>().unwrap_or_default();
            item.kind == "message" && item.role == "user"
        }
        _ => false,
    }
}

fn line_timestamp(line: &[u8]) -> Option<SystemTime> {
    parse_transcript_time(&gojson::read::<LineTimestamp>(line)?.timestamp)
}

fn line_uuid(line: &[u8]) -> String {
    let line: LineUuid = gojson::read(line).unwrap_or_default();
    line.uuid.trim().into()
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AssistantTurn {
    pub content: String,
    pub timestamp: Option<SystemTime>,
    pub user_timestamp: Option<SystemTime>,
    pub uuid: String,
}

impl AssistantTurn {
    fn read(line: &[u8]) -> Option<AssistantTurn> {
        let content = extract_assistant_content(line);
        (!content.is_empty()).then(|| AssistantTurn {
            content,
            timestamp: line_timestamp(line),
            user_timestamp: None,
            uuid: line_uuid(line),
        })
    }

    fn within(mut self, max_chars: usize) -> AssistantTurn {
        self.content = last_bytes(self.content, max_chars);
        self
    }
}

fn last_bytes(text: String, most: usize) -> String {
    match text.len().checked_sub(most) {
        None | Some(0) => text,
        Some(cut) => tolerant_text(&text.as_bytes()[cut..]).into_owned(),
    }
}

pub fn extract_last_assistant_message(
    fs: &Fs,
    path: &str,
    max_chars: usize,
) -> Result<String, PathError> {
    Ok(extract_last_assistant_turn(fs, path, max_chars)?.content)
}

/// For a file that the caller has open. It reads the disk.
pub fn extract_last_assistant_message_from(
    file: &File,
    max_chars: usize,
) -> Result<String, PathError> {
    Ok(last_assistant_turn_from(file, max_chars)?.content)
}

pub fn extract_last_assistant_turn(
    fs: &Fs,
    path: &str,
    max_chars: usize,
) -> Result<AssistantTurn, PathError> {
    last_assistant_turn_from(&open(fs, path)?, max_chars)
}

fn last_assistant_turn_from(file: &File, max_chars: usize) -> Result<AssistantTurn, PathError> {
    let mut last = None;
    each_line_reverse(file, |line| {
        last = AssistantTurn::read(line);
        last.is_some()
    })?;
    Ok(last.unwrap_or_default().within(max_chars))
}

/// The last thing the assistant said up to `to`, or nothing when that was before `from`.
pub fn extract_last_assistant_message_between(
    fs: &Fs,
    path: &str,
    max_chars: usize,
    from: SystemTime,
    to: SystemTime,
) -> Result<String, PathError> {
    let mut message = String::new();
    each_line_reverse(&open(fs, path)?, |line| {
        let content = extract_assistant_content(line);
        if content.is_empty() {
            return false;
        }
        let at = line_timestamp(line).unwrap_or_else(zero_time);
        if at > to {
            return false;
        }
        if at >= from {
            message = content;
        }
        true
    })?;
    Ok(last_bytes(message, max_chars))
}

/// Empty when the user spoke last.
pub fn extract_last_assistant_turn_after_last_user(
    fs: &Fs,
    path: &str,
    max_chars: usize,
) -> Result<AssistantTurn, PathError> {
    let mut last: Option<AssistantTurn> = None;
    each_line_reverse(&open(fs, path)?, |line| {
        if is_user_entry(line) {
            if let Some(turn) = &mut last {
                turn.user_timestamp = line_timestamp(line);
            }
            return true;
        }
        if last.is_none() {
            last = AssistantTurn::read(line);
        }
        false
    })?;
    Ok(last.unwrap_or_default().within(max_chars))
}

pub fn extract_assistant_content(line: &[u8]) -> String {
    if let Some(entry) = gojson::read::<TranscriptEntry>(line)
        && (entry.kind == "assistant" || entry.message.role == "assistant")
    {
        let content = extract_text_content(&entry.message.content);
        if !content.is_empty() {
            return content;
        }
    }
    let codex = gojson::read::<CodexEnvelope>(line).unwrap_or_default();
    match codex.kind.as_str() {
        "event_msg" => match codex.payload.read::<EventMessage>() {
            Some(event) if event.kind == "agent_message" => event.message,
            _ => String::new(),
        },
        "response_item" => match codex.payload.read::<ResponseMessage>() {
            Some(item) if item.kind == "message" && item.role == "assistant" => {
                extract_text_content(&item.content)
            }
            _ => String::new(),
        },
        _ => String::new(),
    }
}

const CLAUDE_INTERRUPT_MARKER: &str = "[Request interrupted by user]";
const CLAUDE_INTERRUPT_MARKER_FOR_TOOL_USE: &str = "[Request interrupted by user for tool use]";
pub(super) const CLAUDE_INTERRUPT_MARKERS: [&str; 2] = [
    CLAUDE_INTERRUPT_MARKER,
    CLAUDE_INTERRUPT_MARKER_FOR_TOOL_USE,
];
const CODEX_USER_ABORT_REASON: &str = "interrupted";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TurnAbort {
    pub reason: String,
    pub turn: String,
    pub user_halt: bool,
    pub at: Option<SystemTime>,
}

pub fn claude_custom_title(line: &[u8]) -> Option<String> {
    let entry: CustomTitle = gojson::read(line)?;
    let title = one_line(&entry.custom_title);
    (entry.kind == "custom-title" && !title.is_empty()).then_some(title)
}

pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn claude_turn_aborted(line: &[u8]) -> Option<TurnAbort> {
    let entry: ClaudeUserLine = gojson::read(line)?;
    if entry.kind != "user" {
        return None;
    }
    let set = |text: &str| !text.trim().is_empty();
    let submitted =
        set(&entry.prompt_source) || set(&entry.permission_mode) || entry.origin.is_present();
    let marker = claude_interrupt_marker(&entry.message.content);
    let reason = match marker {
        Some(marker) if set(&entry.interrupted_message_id) || !submitted => marker,
        None if set(&entry.interrupted_message_id) => CLAUDE_INTERRUPT_MARKER,
        _ => return None,
    };
    Some(TurnAbort {
        reason: reason.into(),
        turn: String::new(),
        user_halt: true,
        at: parse_transcript_time(&entry.timestamp),
    })
}

fn claude_interrupt_marker(content: &Raw) -> Option<&'static str> {
    let blocks: Vec<ContentBlock> = content.list()?;
    let [block] = blocks.as_slice() else {
        return None;
    };
    CLAUDE_INTERRUPT_MARKERS
        .into_iter()
        .find(|marker| block.kind == "text" && block.text.trim() == *marker)
}

pub fn codex_turn_aborted(line: &[u8]) -> Option<TurnAbort> {
    let envelope: CodexEventLine = gojson::read(line)?;
    if envelope.kind != "event_msg" {
        return None;
    }
    let payload: AbortedTurn = envelope.payload.read()?;
    if payload.kind != "turn_aborted" {
        return None;
    }
    let reason = match payload.reason.trim() {
        "" => "aborted",
        reason => reason,
    };
    Some(TurnAbort {
        reason: reason.into(),
        turn: payload.turn_id,
        user_halt: reason == CODEX_USER_ABORT_REASON,
        at: parse_transcript_time(&envelope.timestamp),
    })
}

fn parse_transcript_time(raw: &str) -> Option<SystemTime> {
    parse_rfc3339(raw.trim())
}

pub(super) fn extract_text_content(content: &Raw) -> String {
    if let Some(text) = content.read::<String>() {
        return text;
    }
    let blocks: Vec<ContentBlock> = content.list().unwrap_or_default();
    let is_text = |kind: &str| matches!(kind, "text" | "input_text" | "output_text");
    let texts = blocks.into_iter().filter(|block| is_text(&block.kind));
    let texts = texts
        .map(|block| block.text)
        .filter(|text| !text.is_empty());
    texts.collect::<Vec<_>>().join("\n")
}
