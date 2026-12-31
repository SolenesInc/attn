use std::time::{Duration, SystemTime};

use attn_harness::Error;
use attn_harness::harness::{AssistantWindow, ConversationRef, TranscriptUnavailable};
use attn_rt::CancelCtx;
use attn_rt::golang::{rfc3339_nano, text::to_lower};
use attn_transcript::transcript::{
    self, ANNOTATABLE_WINDOW_LIMITS, AssistantWindow as Window, Event, EventKind, EventPage,
    PageOptions, matches_query, render_json, shown,
};

use super::api::{Endpoint, ServerMessage, why_failed};
use super::harness::{OpenCode, instructions_id};
use super::server::Held;

const HISTORY_PAGE: usize = 50;
const REPLY_SEARCH: usize = 20;
const FORWARD_ANCHOR: &str = "after:";

const ANCHOR_PAGE: char = '@';

impl OpenCode {
    async fn history(&self, ctx: &CancelCtx, of: &ConversationRef) -> Result<Held, Error> {
        let profile = self.0.profile_of(of).await;
        if of.id.is_empty() || profile.is_empty() || !self.0.serves(&profile).await {
            return Err(TranscriptUnavailable.into());
        }
        self.0.reach_held(ctx, &profile).await
    }

    /// The history while its server runs. What reads along must not start a server for it.
    async fn running_history(&self, ctx: &CancelCtx, of: &ConversationRef) -> Result<Held, Error> {
        let profile = self.0.profile_of(of).await;
        if of.id.is_empty() || profile.is_empty() {
            return Err(TranscriptUnavailable.into());
        }
        let held = self.0.held_if_running(ctx, &profile).await;
        Ok(held.ok_or(TranscriptUnavailable)?)
    }

    pub async fn read_page(
        &self,
        ctx: &CancelCtx,
        of: &ConversationRef,
        options: PageOptions<'_>,
    ) -> Result<EventPage, Error> {
        let Held { at, lease } = match options.said {
            true => self.running_history(ctx, of).await?,
            false => self.history(ctx, of).await?,
        };
        let limit = match options.limit {
            1..=HISTORY_PAGE => options.limit,
            _ => HISTORY_PAGE,
        };
        let options = PageOptions { limit, ..options };
        let page = match options.forward {
            true if options.said => said_forward(ctx, &at, &of.id, options).await,
            true => page_forward(ctx, &at, &of.id, options).await,
            false => page_backward(ctx, &at, &of.id, options).await,
        };
        drop(lease);
        page
    }

    pub async fn read_last_reply(
        &self,
        ctx: &CancelCtx,
        of: &ConversationRef,
        max: usize,
    ) -> Result<String, Error> {
        let Held { at, lease } = self.history(ctx, of).await?;
        let reply = last_reply(ctx, &at, &of.id, max).await;
        drop(lease);
        reply
    }

    pub async fn read_window(
        &self,
        ctx: &CancelCtx,
        of: &ConversationRef,
    ) -> Result<AssistantWindow, Error> {
        let Held { at, lease } = self.history(ctx, of).await?;
        let window = window(ctx, &at, &of.id).await;
        drop(lease);
        window
    }
}

async fn page_forward(
    ctx: &CancelCtx,
    at: &Endpoint,
    conversation: &str,
    options: PageOptions<'_>,
) -> Result<EventPage, Error> {
    let PageOptions { cursor, limit, .. } = options;
    let needle = to_lower(options.query);
    let anchor = cursor.strip_prefix(FORWARD_ANCHOR);
    let mut from = match anchor {
        Some(_) => String::new(),
        None => cursor.to_string(),
    };
    let mut seen_anchor = anchor.is_none();
    let mut out = EventPage::default();
    loop {
        let page = at
            .messages(ctx, conversation, "asc", &from, "", limit)
            .await?;
        let next = page.cursor.next;
        out.at_end = page.data.len() < limit || next.is_empty() || next == from;
        for (i, message) in page.data.iter().enumerate() {
            if !seen_anchor {
                seen_anchor = anchor == Some(&message.id[..]);
                continue;
            }
            let Some(events) = message_events(conversation, message) else {
                out.at_end = true;
                out.next_cursor = from.clone();
                if i > 0 {
                    let done = at.messages(ctx, conversation, "asc", &from, "", i).await?;
                    out.next_cursor = done.cursor.next;
                }
                if out.next_cursor.is_empty() {
                    out.next_cursor = cursor.into();
                }
                return Ok(out);
            };
            out.events.extend(matching(events, &message.id, &needle));
        }
        let kept = if from.is_empty() { cursor } else { &from };
        out.next_cursor = match &next[..] {
            "" => kept.into(),
            next => next.into(),
        };
        let found = !out.events.is_empty();
        let enough = needle.is_empty() && (anchor.is_none() || found) || out.events.len() >= limit;
        if out.at_end || seen_anchor && enough {
            return Ok(out);
        }
        from = next;
    }
}

/// The next page with messages of the user or the agent. Its cursor names the last message that was read and the page that
/// has it, because the server gives no cursor for its newest page.
async fn said_forward(
    ctx: &CancelCtx,
    at: &Endpoint,
    conversation: &str,
    options: PageOptions<'_>,
) -> Result<EventPage, Error> {
    let PageOptions { cursor, limit, .. } = options;
    let anchor = cursor.strip_prefix(FORWARD_ANCHOR);
    let anchor = anchor.and_then(|anchor| anchor.split_once(ANCHOR_PAGE));
    let (mut unseen, mut from) = match anchor {
        Some((message, from)) => (Some(message), from.to_string()),
        None if cursor.is_empty() => (None, String::new()),
        None => return Err(transcript::Error::InvalidCursor.into()),
    };
    let mut out = EventPage {
        next_cursor: cursor.into(),
        ..EventPage::default()
    };
    loop {
        let page = at
            .messages(ctx, conversation, "asc", &from, "", limit)
            .await?;
        let next = page.cursor.next;
        out.at_end = page.data.len() < limit || next.is_empty() || next == from;
        for message in &page.data {
            if let Some(anchor) = unseen {
                unseen = unseen.filter(|_| anchor != message.id);
                continue;
            }
            let Some(events) = message_events(conversation, message) else {
                out.at_end = true;
                return Ok(out);
            };
            let said = events.into_iter().filter(|event| is_said(message, event));
            out.events.extend(said.enumerate().map(|(i, event)| Event {
                cursor: format!("{}.{i}", message.id),
                ..event
            }));
            out.next_cursor = format!("{FORWARD_ANCHOR}{}{ANCHOR_PAGE}{from}", message.id);
        }
        if unseen.is_some() {
            return Err(transcript::Error::CursorMismatch.into());
        }
        if out.at_end || !out.events.is_empty() {
            return Ok(out);
        }
        from = next;
    }
}

async fn page_backward(
    ctx: &CancelCtx,
    at: &Endpoint,
    conversation: &str,
    options: PageOptions<'_>,
) -> Result<EventPage, Error> {
    let PageOptions {
        cursor,
        limit,
        said,
        ..
    } = options;
    let needle = to_lower(options.query);
    let mut from = cursor.to_string();
    let mut out = EventPage {
        at_end: cursor.is_empty(),
        ..EventPage::default()
    };
    loop {
        let page = at
            .messages(ctx, conversation, "desc", &from, "", limit)
            .await?;
        for message in &page.data {
            let Some(mut events) = message_events(conversation, message) else {
                continue;
            };
            if cursor.is_empty() && out.next_cursor.is_empty() && !events.is_empty() {
                out.next_cursor = format!("{FORWARD_ANCHOR}{}", message.id);
            }
            events.retain(|event| !said || is_said(message, event));
            events.reverse();
            out.events.extend(matching(events, &message.id, &needle));
        }
        let next = page.cursor.next;
        if page.data.len() < limit || next.is_empty() || next == from {
            out.at_start = true;
            return Ok(out);
        }
        if needle.is_empty() || out.events.len() >= limit {
            out.before_cursor = next;
            return Ok(out);
        }
        from = next;
    }
}

/// The events of a message that match, each with the message as its place.
fn matching(events: Vec<Event>, message: &str, needle: &str) -> impl Iterator<Item = Event> {
    let placed = events.into_iter().map(move |event| Event {
        cursor: message.into(),
        ..event
    });
    placed.filter(move |event| matches_query(event, needle))
}

/// The conversation's last answer with words in it, cut to its last characters. A maximum of zero cuts nothing.
async fn last_reply(
    ctx: &CancelCtx,
    at: &Endpoint,
    conversation: &str,
    max: usize,
) -> Result<String, Error> {
    let mut cursor = String::new();
    for _ in 0..REPLY_SEARCH {
        let page = at
            .messages(
                ctx,
                conversation,
                "desc",
                &cursor,
                "assistant",
                HISTORY_PAGE,
            )
            .await?;
        let mut done = page.data.iter().filter(|m| m.time.completed != 0);
        if let Some(message) = done.find(|m| !m.reply().trim().is_empty()) {
            return Ok(last_characters(message.reply(), max).into());
        }
        let next = page.cursor.next;
        if page.data.len() < HISTORY_PAGE || next.is_empty() || next == cursor {
            break;
        }
        cursor = next;
    }
    Ok(String::new())
}

fn last_characters(text: &str, max: usize) -> &str {
    if max == 0 {
        return text;
    }
    let mut from_the_end = text.char_indices().rev();
    from_the_end
        .nth(max - 1)
        .map_or(text, |(at, _)| &text[at..])
}

/// The last answers, as many as a window keeps.
async fn window(
    ctx: &CancelCtx,
    at: &Endpoint,
    conversation: &str,
) -> Result<AssistantWindow, Error> {
    let mut recent = Recent::default();
    let mut cursor = String::new();
    loop {
        let page = at
            .messages(
                ctx,
                conversation,
                "desc",
                &cursor,
                "assistant",
                HISTORY_PAGE,
            )
            .await?;
        let mut messages = page.data.iter();
        let all = messages.all(|message| recent.add(conversation, message));
        let next = page.cursor.next;
        if !all || page.data.len() < HISTORY_PAGE || next.is_empty() || next == cursor {
            break;
        }
        cursor = next;
    }
    recent.collected.reverse();
    let mut window = Window::annotatable();
    if recent.older {
        window.mark_prefix_omitted();
    }
    window.apply(&recent.collected);
    let (messages, report) = window.snapshot();
    Ok(AssistantWindow {
        status: attn_protocol::SessionMessageWindowStatus::Ready,
        messages,
        report,
        detail: String::new(),
    })
}

/// Answers from the last one back, until a window is full.
#[derive(Default)]
struct Recent {
    collected: Vec<Event>,
    count: usize,
    size: usize,
    /// Older answers with words were left out.
    older: bool,
}

impl Recent {
    /// False once the window is full.
    fn add(&mut self, conversation: &str, message: &ServerMessage) -> bool {
        let limits = ANNOTATABLE_WINDOW_LIMITS;
        let events = message_events(conversation, message).unwrap_or_default();
        for (i, event) in events.into_iter().enumerate().rev() {
            if event.kind != EventKind::Assistant || event.text.is_empty() {
                continue;
            }
            let size = event.text.len();
            let oversize = size > limits.max_message_chars;
            if self.count >= limits.max_messages
                || !oversize && self.size + size > limits.max_total_chars
            {
                self.older = true;
                return false;
            }
            self.collected.push(Event {
                cursor: format!("{}.{i}", message.id),
                ..event
            });
            if !oversize {
                self.count += 1;
                self.size += size;
            }
        }
        true
    }
}

/// Whether the user or the agent said it. The server keeps what attn says as a synthetic message.
fn is_said(message: &ServerMessage, event: &Event) -> bool {
    message.kind != "synthetic" && event.kind.is_said()
}

/// The events of a message, or None while the server still writes it.
pub(super) fn message_events(conversation: &str, message: &ServerMessage) -> Option<Vec<Event>> {
    if message.id == instructions_id(conversation) {
        return Some(Vec::new());
    }
    let event = |kind, role: &str, text: String| Event {
        timestamp: stamp(message.time.created),
        kind,
        role: role.into(),
        text,
        ..Event::default()
    };
    let mut events = Vec::new();
    match (&message.kind[..], &message.outcome[..]) {
        ("user" | "synthetic", _) => {
            events.push(event(EventKind::User, "user", message.said().into()));
        }
        ("assistant", _) => {
            if message.time.completed == 0 {
                return None;
            }
            for part in &message.content {
                let said = |kind| event(kind, "assistant", part.text.clone());
                match &part.kind[..] {
                    "text" => events.push(said(EventKind::Assistant)),
                    "reasoning" => events.push(said(EventKind::Thinking)),
                    "tool" => {
                        let of_tool = |kind, text| Event {
                            tool_name: part.name.clone(),
                            tool_call_id: part.id.clone(),
                            ..event(kind, "", text)
                        };
                        let state = &part.state;
                        let output: Vec<&str> = state.content.iter().map(|c| &c.text[..]).collect();
                        let output = match output.is_empty() {
                            true => render_json(state.error.text()),
                            false => output.join("\n"),
                        };
                        let input = render_json(state.input.text());
                        events.push(of_tool(EventKind::ToolCall, input));
                        events.push(Event {
                            is_error: state.status != "completed",
                            ..of_tool(EventKind::ToolResult, output)
                        });
                    }
                    _ => {}
                }
            }
        }
        ("idle", "failed") => {
            let why = why_failed(message.error.as_ref());
            events.push(event(EventKind::Error, "", why));
        }
        ("idle", "interrupted") => {
            events.push(event(EventKind::Error, "", "the turn was stopped".into()));
        }
        _ => {}
    }
    Some(shown(events))
}

fn stamp(ms: i64) -> String {
    let since = Duration::from_millis(ms.unsigned_abs());
    let at = match ms {
        0 => return String::new(),
        1.. => SystemTime::UNIX_EPOCH.checked_add(since),
        _ => SystemTime::UNIX_EPOCH.checked_sub(since),
    };
    at.map_or(String::new(), rfc3339_nano)
}
