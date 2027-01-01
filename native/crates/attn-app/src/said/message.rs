use std::ops::Range;

use attn_protocol::TextMark;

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

    /// The speaker in one short word, for the narrow column of a row.
    pub(crate) fn short(self) -> &'static str {
        match self {
            Speaker::Agent | Speaker::AgentReply => SHORT[0],
            Speaker::User | Speaker::UserToAsk => SHORT[1],
            Speaker::Brief | Speaker::Attn => SHORT[2],
        }
    }
}

/// Every [`Speaker::short`].
pub(crate) const SHORT: [&str; 3] = ["agent", "you", "attn"];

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
    joined(text, ranges)
}

/// `marks` with those that only spaces part on one line of `text` joined, as they are of words that
/// follow each other.
pub(super) fn joined(text: &str, marks: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut joined: Vec<Range<usize>> = Vec::with_capacity(marks.len());
    for mark in marks {
        match joined.last_mut() {
            Some(last) if text[last.end..mark.start].chars().all(|c| c == ' ') => {
                last.end = mark.end;
            }
            _ => joined.push(mark),
        }
    }
    joined
}

/// What a message says after the words that attn puts before an answer to an ask.
pub(super) fn after_attns_words(text: &str) -> usize {
    match text.starts_with(ANSWERED_ASK) {
        true => ANSWERED_ASK.len(),
        false => 0,
    }
}

/// Where the words of `query` stand in `name`, which they found.
pub(crate) fn found_in_name(name: &str, query: &str) -> Vec<Range<usize>> {
    let words = query.split_whitespace().map(|word| word.trim_matches('"'));
    let words: Vec<String> = words.map(str::to_lowercase).collect();
    let length = |from: usize, word: &str| {
        let mut wanted = word.chars().peekable();
        for (at, c) in name[from..].char_indices() {
            for c in c.to_lowercase() {
                wanted.next_if_eq(&c)?;
            }
            if wanted.peek().is_none() {
                return Some(at + c.len_utf8());
            }
        }
        None
    };
    let mut found: Vec<Range<usize>> = Vec::new();
    for (from, _) in name.char_indices() {
        let longest = words.iter().filter_map(|word| length(from, word)).max();
        let Some(longest) = longest else { continue };
        match found.last_mut() {
            Some(last) if from <= last.end => last.end = last.end.max(from + longest),
            _ => found.push(from..from + longest),
        }
    }
    joined(name, found)
}
