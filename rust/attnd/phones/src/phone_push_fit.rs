//! What a push says to a phone, and how it is cut to the size that Apple and Google carry.

use attnd_base::phones::phone_push_fit::PushNote;
use attnd_macros::methods;

pub const WAITING: &str = "waiting";

pub const RUN_FAILED: &str = "run_failed";

pub const NEEDS_APPROVAL: &str = "needs_approval";

pub const ASK: &str = "ask";

// The hard floor caps title, home_name and profile_name: 3 * 64 = 192 B of JSON string content, which leaves more than
// 2.5 KB for the ids and the envelope.
const FALLBACK_NAME_BYTES: usize = 64;

const ELLIPSIS: &str = "…";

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

#[methods]
impl PushNote {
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
