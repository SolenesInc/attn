use std::ops::Range;

use attn_protocol::{SaidMessage, TextMark};

/// The longest part of a message that a row shows, in characters: two lines of the list at its widest.
const EXCERPT_CHARS: usize = 230;

/// How much stands before the first match in an excerpt, in characters.
const LEAD_CHARS: usize = 60;

const ANSWERED_ASK: &str = "🙋 The user answered the ask ";

const TO_ASK: &str = "🙋 ";

const BRIEF: &str = "Your assignment is";

const FROM_ATTN: [&str; 3] = [
    "The user changed the auth",
    "The user commented on",
    "The attn ",
];

/// Who a message is from, as its start tells: attn types briefs and the answers to asks in the user's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Speaker {
    Agent,
    AgentReply,
    User,
    UserToAsk,
    Brief,
    Attn,
}

impl Speaker {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Speaker::Agent => "agent",
            Speaker::AgentReply => "agent’s reply",
            Speaker::User => "you",
            Speaker::UserToAsk => "you answered an ask",
            Speaker::Brief => "brief",
            Speaker::Attn => "from attn",
        }
    }
}

pub(crate) fn speaker(who: &str, opening: &str) -> Speaker {
    match who {
        "final" => Speaker::AgentReply,
        "user" if opening.starts_with(TO_ASK) => Speaker::UserToAsk,
        "user" if opening.starts_with(BRIEF) => Speaker::Brief,
        "user" if FROM_ATTN.iter().any(|start| opening.starts_with(start)) => Speaker::Attn,
        "user" => Speaker::User,
        _ => Speaker::Agent,
    }
}

/// The marks as byte ranges of `text`, which the wire counts in characters.
pub(crate) fn mark_ranges(text: &str, marks: &[TextMark]) -> Vec<Range<usize>> {
    let mut chars = text.char_indices().zip(0i64..).peekable();
    let mut byte_of = |char: i64| {
        while chars.next_if(|(_, nth)| *nth < char).is_some() {}
        chars.peek().map_or(text.len(), |((byte, _), _)| *byte)
    };
    let mut ranges = Vec::with_capacity(marks.len());
    for mark in marks {
        let start = byte_of(mark.start);
        ranges.push(start..byte_of(mark.end));
    }
    ranges
}

/// A short part of a message on one line, without the signs of its markdown, with its matches in bytes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Excerpt {
    pub(crate) text: String,
    pub(crate) marks: Vec<(usize, usize)>,
}

/// The characters to show, each with whether it is in a match.
fn plain(message: &SaidMessage) -> Vec<(char, bool)> {
    let chars: Vec<char> = message.text.chars().collect();
    let skipped = match message.text.starts_with(ANSWERED_ASK) {
        true => ANSWERED_ASK.chars().count(),
        false => 0,
    };
    let mut marks = message.marks.iter().peekable();
    let mut shown: Vec<(char, bool)> = Vec::new();
    let mut line_starts = true;
    for (at, &c) in chars.iter().enumerate() {
        let place = at as i64;
        while marks.next_if(|mark| mark.end <= place).is_some() {}
        let marked = marks.peek().is_some_and(|mark| mark.start <= place);
        let next_to =
            |same: char| chars.get(at + 1) == Some(&same) || at > 0 && chars[at - 1] == same;
        let is_heading = || {
            let after = chars[at..].iter().find(|c| **c != '#');
            line_starts && after == Some(&' ')
        };
        let is_sign = c == '`' || c == '*' && next_to('*') || c == '#' && is_heading();
        line_starts = c == '\n' || line_starts && (c == '#' || c == ' ');
        if at < skipped || is_sign {
            continue;
        }
        if !c.is_whitespace() {
            shown.push((c, marked));
        } else if shown.last().is_some_and(|(last, _)| *last != ' ') {
            shown.push((' ', marked));
        }
    }
    shown
}

pub(crate) fn excerpt(message: &SaidMessage) -> Excerpt {
    let shown = plain(message);
    let first = shown.iter().position(|(_, marked)| *marked).unwrap_or(0);
    let earliest = first.saturating_sub(LEAD_CHARS);
    let start = match earliest {
        0 => 0,
        _ => (earliest..first)
            .find(|at| shown[*at].0 == ' ')
            .map_or(earliest, |space| space + 1),
    };
    let end = shown.len().min(start + EXCERPT_CHARS);
    let mut excerpt = Excerpt::default();
    if start > 0 && shown[start].0 != '…' {
        excerpt.text.push('…');
    }
    for (c, marked) in &shown[start..end] {
        let from = excerpt.text.len();
        excerpt.text.push(*c);
        let to = excerpt.text.len();
        match excerpt.marks.last_mut() {
            Some((_, end)) if *marked && *end == from => *end = to,
            _ if *marked => excerpt.marks.push((from, to)),
            _ => {}
        }
    }
    if end < shown.len() {
        excerpt.text.push('…');
    }
    excerpt
}
