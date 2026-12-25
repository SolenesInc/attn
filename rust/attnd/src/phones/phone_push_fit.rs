//! What a push says to a phone, and how it is cut to the size that Apple and Google carry.

use attn_rt::golang;
use serde::Serialize;

pub const WAITING: &str = "waiting";
pub const RUN_FAILED: &str = "run_failed";
pub const NEEDS_APPROVAL: &str = "needs_approval";
pub const ASK: &str = "ask";

// The hard floor caps title, home_name and profile_name: 3 * 64 = 192 B of JSON string content, which leaves more than
// 2.5 KB for the ids and the envelope.
const FALLBACK_NAME_BYTES: usize = 64;
const ELLIPSIS: &str = "…";

#[derive(Clone, Default, Serialize)]
pub struct PushAskChoice {
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Clone, Default, Serialize)]
pub struct PushAsk {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub question_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub question_kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<PushAskChoice>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub recommended: String,
    pub question_count: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inline_reply: bool,
}

#[derive(Clone, Default, Serialize)]
pub struct PushApproval {
    pub call: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub partial: bool,
}

#[derive(Clone, Default, Serialize)]
pub struct PushNote {
    pub v: i64,
    #[serde(rename = "type")]
    pub kind_of_push: &'static str,
    pub id: String,
    pub time: i64,
    pub home_id: String,
    pub home_name: String,
    pub profile_id: String,
    pub profile_name: String,
    pub session_id: String,
    pub title: String,
    pub kind: String,
    pub text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ask_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ask: Option<PushAsk>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<PushApproval>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub chat_reply: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub inline_reply: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub truncated: bool,
}

pub struct Fitted {
    pub plaintext: Vec<u8>,
    pub truncated: bool,
    pub inline_reply: bool,
}

/// Each takes something out of the note, and tells whether it held any. A push that fits after one keeps the rest.
const CUTS: [fn(&mut PushNote, usize) -> bool; 11] = [
    |note, _| note.clear_inline_reply(),
    |note, _| {
        let choices = note.ask.iter_mut().flat_map(|ask| &mut ask.choices);
        let mut described = choices.filter(|choice| !choice.description.is_empty());
        described
            .by_ref()
            .map(|choice| choice.description.clear())
            .count()
            > 0
    },
    |note, _| {
        let waits = note.kind == WAITING && !note.text.is_empty();
        if waits {
            note.text.clear();
        }
        waits
    },
    |note, limit| {
        let asked =
            |note: &mut PushNote| note.ask.as_mut().map(|ask| std::mem::take(&mut ask.prompt));
        let Some(prompt) = asked(note).filter(|prompt| !prompt.is_empty()) else {
            return false;
        };
        note.set_prompt("x".into());
        let room = (limit + 1).saturating_sub(note.size());
        note.set_prompt(clip_to_json_bytes(&prompt, room));
        true
    },
    |note, _| match &mut note.ask {
        Some(ask) if !ask.choices.is_empty() => {
            ask.choices.clear();
            ask.recommended.clear();
            true
        }
        _ => false,
    },
    |note, _| match &mut note.ask {
        Some(ask) if !ask.recommended.is_empty() => {
            ask.recommended.clear();
            true
        }
        _ => false,
    },
    |note, limit| note.kind != WAITING && note.clip(|note| &mut note.text, limit),
    |note, _| {
        note.text.clear();
        note.ask = None;
        for name in [&mut note.title, &mut note.home_name, &mut note.profile_name] {
            *name = clip_to_json_bytes(name, FALLBACK_NAME_BYTES);
        }
        true
    },
    |note, limit| note.clip(|note| &mut note.profile_name, limit),
    |note, limit| note.clip(|note| &mut note.home_name, limit),
    |note, limit| note.clip(|note| &mut note.title, limit),
];

impl PushNote {
    fn encoded(&self) -> Result<Vec<u8>, String> {
        let written = golang::json(self).map_err(|err| err.to_string())?;
        Ok(written.into_bytes())
    }

    fn size(&self) -> usize {
        self.encoded().map_or(usize::MAX, |encoded| encoded.len())
    }

    fn set_prompt(&mut self, prompt: String) {
        if let Some(ask) = &mut self.ask {
            ask.prompt = prompt;
        }
    }

    /// Cuts a text to what the rest of the note leaves of the limit. False when it is empty.
    fn clip(&mut self, of: fn(&mut PushNote) -> &mut String, limit: usize) -> bool {
        let text = std::mem::take(of(self));
        let room = limit.saturating_sub(self.size());
        *of(self) = clip_to_json_bytes(&text, room);
        !text.is_empty()
    }

    fn has_inline_reply(&self) -> bool {
        self.inline_reply || self.ask.as_ref().is_some_and(|ask| ask.inline_reply)
    }

    fn clear_inline_reply(&mut self) -> bool {
        let had = self.has_inline_reply() || self.approval.is_some();
        self.inline_reply = false;
        self.approval = None;
        if let Some(ask) = &mut self.ask {
            ask.inline_reply = false;
        }
        had
    }

    fn fitted(&self, limit: usize) -> Result<Option<Fitted>, String> {
        let plaintext = self.encoded()?;
        Ok((plaintext.len() <= limit).then(|| Fitted {
            plaintext,
            truncated: self.truncated,
            inline_reply: self.has_inline_reply(),
        }))
    }

    /// Cuts the note until it fits, the least needed first. A note that was cut takes no reply in the notification, for
    /// the user has not read it whole.
    pub fn fit(mut self, limit: usize) -> Result<Fitted, String> {
        if let Some(whole) = self.fitted(limit)? {
            return Ok(whole);
        }
        self.truncated = true;
        for cut in CUTS {
            if cut(&mut self, limit)
                && let Some(fitted) = self.fitted(limit)?
            {
                return Ok(fitted);
            }
        }
        let size = self.size();
        Err(format!(
            "note core fields take {size} bytes, over the {limit}-byte push limit"
        ))
    }
}

/// The start of the text whose JSON, without its quotes, takes at most this many bytes.
fn clip_to_json_bytes(text: &str, limit: usize) -> String {
    if text.chars().map(json_bytes).sum::<usize>() <= limit {
        return text.into();
    }
    let room = limit.saturating_sub(ELLIPSIS.len());
    let mut used = 0;
    let fits = text.char_indices().take_while(|(_, c)| {
        used += json_bytes(*c);
        used <= room
    });
    let end = fits.last().map_or(0, |(at, c)| at + c.len_utf8());
    match text[..end].trim_end() {
        "" => String::new(),
        start => format!("{start}{ELLIPSIS}"),
    }
}

fn json_bytes(c: char) -> usize {
    match c {
        '\\' | '"' | '\n' | '\r' | '\t' => 2,
        '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => 6,
        c if c < ' ' => 6,
        c => c.len_utf8(),
    }
}
