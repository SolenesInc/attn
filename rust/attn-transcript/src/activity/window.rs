use std::fmt;

use attn_rt::files::Fs;
use attn_rt::golang::zero_if_null;
use serde::{Deserialize, Serialize};

use crate::prompts::cut_at_rune;
use crate::transcript::{self, Event, EventKind, EventPage, Format, one_line};

pub const CLIP_THINKING: usize = 600;
pub const CLIP_ASSISTANT: usize = 400;
pub const CLIP_USER: usize = 300;
pub const CLIP_TOOL_CALL: usize = 200;
pub const CLIP_TOOL_RESULT: usize = 150;

pub const MAX_EVENTS: usize = 200;
pub const MAX_CHARS: usize = 32000;
pub const MAX_PAGES: usize = 50;

/// Its JSON goes from the machine that keeps the transcript to the home.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Window {
    #[serde(deserialize_with = "zero_if_null")]
    pub events: Vec<Event>,
    pub next_cursor: String,
    pub report: Report,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Report {
    pub dropped_old: usize,
    pub total_events: usize,
    pub hit_event_cap: bool,
    pub hit_char_cap: bool,
}

impl Report {
    pub fn truncated(&self) -> bool {
        self.dropped_old > 0
    }
}

/// Empty when nothing was dropped.
impl fmt::Display for Report {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.truncated() {
            return Ok(());
        }
        write!(
            to,
            "dropped {} of {} events",
            self.dropped_old, self.total_events
        )?;
        if self.hit_event_cap {
            write!(to, " (max_events={MAX_EVENTS})")
        } else if self.hit_char_cap {
            write!(to, " (max_chars={MAX_CHARS})")
        } else {
            Ok(())
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum ReadError<E> {
    DeltaTooLarge,
    Page(E),
}

impl<E: fmt::Display> fmt::Display for ReadError<E> {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::DeltaTooLarge => write!(
                to,
                "activity: delta exceeds {MAX_PAGES} pages of {MAX_EVENTS} events"
            ),
            ReadError::Page(err) => err.fmt(to),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for ReadError<E> {}

pub fn read(
    fs: &Fs,
    path: &str,
    format: Format,
    cursor: &str,
) -> Result<Window, ReadError<transcript::Error>> {
    read_pages(cursor, |at, limit| {
        transcript::read_event_page(fs, path, format, at, limit)
    })
}

/// The newest events after the cursor, from a reader that answers with the page at a cursor.
pub fn read_pages<E>(
    cursor: &str,
    mut read_page: impl FnMut(&str, usize) -> Result<EventPage, E>,
) -> Result<Window, ReadError<E>> {
    let mut window = Window {
        next_cursor: cursor.into(),
        ..Window::default()
    };
    for _ in 0..MAX_PAGES {
        let page = read_page(&window.next_cursor, MAX_EVENTS + 1).map_err(ReadError::Page)?;
        window.report.total_events += page.events.len();
        window.next_cursor = page.next_cursor;
        window.events.extend(page.events);
        window.keep_newest(MAX_EVENTS + 1);
        if page.at_end {
            window.cap();
            return Ok(window);
        }
    }
    Err(ReadError::DeltaTooLarge)
}

pub fn seed_cursor(fs: &Fs, path: &str) -> Result<String, transcript::Error> {
    transcript::head_cursor(fs, path)
}

impl Window {
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    fn keep_newest(&mut self, most: usize) {
        let old = self.events.len().saturating_sub(most);
        self.events.drain(..old);
    }

    fn cap(&mut self) {
        if self.report.total_events > MAX_EVENTS {
            self.report.dropped_old = self.report.total_events - MAX_EVENTS;
            self.report.hit_event_cap = true;
        }
        self.keep_newest(MAX_EVENTS);
        let mut total = 0;
        let fitting = self.events.iter().rev().take_while(|event| {
            total += clip(event).len() + 24;
            total <= MAX_CHARS
        });
        let fitting = fitting.count();
        if fitting < self.events.len() {
            self.report.dropped_old += self.events.len() - fitting;
            self.report.hit_char_cap = true;
            self.keep_newest(fitting);
        }
    }

    pub fn render(&self) -> String {
        let mut lines = String::new();
        for event in &self.events {
            let text = clip(event);
            if text.is_empty() {
                continue;
            }
            lines += &match event.kind {
                EventKind::ToolCall => format!("tool_call {}: {text}\n", event.tool_name),
                EventKind::ToolResult if event.is_error => format!("tool_result ERROR: {text}\n"),
                kind => format!("{}: {text}\n", kind.as_str()),
            };
        }
        if self.report.truncated() {
            lines += &format!("\n[window truncated: {}]\n", self.report);
        }
        lines.trim_end_matches('\n').into()
    }
}

fn clip_for(kind: EventKind) -> usize {
    match kind {
        EventKind::Thinking => CLIP_THINKING,
        EventKind::Assistant => CLIP_ASSISTANT,
        EventKind::User | EventKind::Attn => CLIP_USER,
        EventKind::ToolCall => CLIP_TOOL_CALL,
        _ => CLIP_TOOL_RESULT,
    }
}

fn clip(event: &Event) -> String {
    let text = one_line(&event.text);
    let budget = clip_for(event.kind);
    if text.len() <= budget {
        return text;
    }
    format!("{}…", cut_at_rune(&text, budget))
}
