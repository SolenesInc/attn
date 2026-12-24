use attn_rt::files::Fs;
use attn_rt::golang::text::PathError;

use super::lines::{each_line, open};
use super::parser::{EventMessage, ResponseMessage, extract_text_content};
use crate::gojson::{self, from_json};
use crate::prompts::{cut_at_rune, render_text};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ConversationSlice {
    pub brief: String,
    pub rescoping: Vec<String>,
    pub summary: String,
    pub agent_turns: Vec<String>,
    pub human_count: usize,
    pub agent_count: usize,
}

impl ConversationSlice {
    pub fn is_empty(&self) -> bool {
        self.brief.is_empty()
            && self.rescoping.is_empty()
            && self.summary.is_empty()
            && self.agent_turns.is_empty()
    }

    pub fn render(&self) -> String {
        let has = |empty: bool| if empty { "false" } else { "true" };
        render_text(
            "conversation-evidence",
            "slice",
            &[
                ("has_brief", has(self.brief.is_empty())),
                ("has_rescoping", has(self.rescoping.is_empty())),
                ("has_summary", has(self.summary.is_empty())),
                ("has_agent_turns", has(self.agent_turns.is_empty())),
                ("brief", &self.brief),
                ("rescoping", &self.rescoping.join("\n---\n")),
                ("summary", &self.summary),
                ("agent_turns", &self.agent_turns.join("\n---\n")),
            ],
        )
    }
}

/// Zero stands for the default. Go counts characters in bytes.
#[derive(Clone, Copy, Debug)]
pub struct SliceOptions {
    pub max_rescoping_turns: usize,
    pub max_agent_turns: usize,
    pub turn_char_cap: usize,
    pub summary_char_cap: usize,
}

impl Default for SliceOptions {
    fn default() -> SliceOptions {
        SliceOptions {
            max_rescoping_turns: 4,
            max_agent_turns: 6,
            turn_char_cap: 3000,
            summary_char_cap: 12000,
        }
    }
}

impl SliceOptions {
    fn resolved(self) -> SliceOptions {
        let or = |set: usize, default: usize| if set == 0 { default } else { set };
        let default = SliceOptions::default();
        SliceOptions {
            max_rescoping_turns: or(self.max_rescoping_turns, default.max_rescoping_turns),
            max_agent_turns: or(self.max_agent_turns, default.max_agent_turns),
            turn_char_cap: or(self.turn_char_cap, default.turn_char_cap),
            summary_char_cap: or(self.summary_char_cap, default.summary_char_cap),
        }
    }
}

from_json! {
    pub(super) struct LineOrigin {
        pub(super) kind: String,
    }

    struct SliceLine {
        #[serde(rename = "type")]
        kind: String,
        #[serde(rename = "isCompactSummary")]
        is_compact_summary: bool,
        origin: Option<LineOrigin>,
        message: SliceMessage,
        data: SliceData,
        |
        payload,
    }

    struct SliceMessage {
        |
        content,
    }

    struct SliceData {
        content: String,
    }

    struct ItemMetadata {
        content_item_kinds: Vec<Option<String>>,
    }

    struct SliceResponseMessage {
        #[serde(rename = "internal_chat_message_metadata_passthrough")]
        metadata: Option<ItemMetadata>,
    }
}

/// The last `most` of what it is given, and how many there were.
#[derive(Default)]
struct Tail {
    most: usize,
    texts: Vec<String>,
    count: usize,
}

impl Tail {
    fn of(most: usize) -> Tail {
        Tail {
            most,
            ..Tail::default()
        }
    }

    fn add(&mut self, text: &str) {
        self.count += 1;
        self.texts.push(text.into());
        if self.texts.len() > self.most {
            self.texts.remove(0);
        }
    }
}

struct HumanTurns {
    first: String,
    last: String,
    later: Tail,
}

impl HumanTurns {
    fn of(most: usize) -> HumanTurns {
        HumanTurns {
            first: String::new(),
            last: String::new(),
            later: Tail::of(most),
        }
    }

    /// A turn that repeats the one before it is the same turn, written twice.
    fn add(&mut self, text: &str) {
        if text == self.last {
            return;
        }
        self.last = text.into();
        if self.first.is_empty() {
            self.first = text.into();
        } else {
            self.later.add(text);
        }
    }

    fn count(&self) -> usize {
        self.later.count + usize::from(!self.first.is_empty())
    }
}

/// What one of the two records of a conversation says. Codex writes both, as events and as response items.
struct Said {
    strict: HumanTurns,
    permissive: HumanTurns,
    agent: Tail,
}

impl Said {
    fn of(opts: SliceOptions) -> Said {
        Said {
            strict: HumanTurns::of(opts.max_rescoping_turns),
            permissive: HumanTurns::of(opts.max_rescoping_turns),
            agent: Tail::of(opts.max_agent_turns),
        }
    }

    fn add_human(&mut self, text: &str, stamped: bool) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if stamped {
            self.strict.add(text);
        }
        self.permissive.add(text);
    }

    fn add_agent(&mut self, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            self.agent.add(text);
        }
    }

    fn humans(&self) -> &HumanTurns {
        if self.strict.count() > 0 {
            &self.strict
        } else {
            &self.permissive
        }
    }
}

struct SliceBuilder {
    opts: SliceOptions,
    events: Said,
    responses: Said,
    last_summary: String,
}

impl SliceBuilder {
    fn process_line(&mut self, line: &[u8]) {
        let Some(entry) = gojson::read::<SliceLine>(line) else {
            return;
        };
        let content = || extract_text_content(&entry.message.content);
        match entry.kind.as_str() {
            "user" if entry.is_compact_summary => {
                let summary = content();
                if !summary.trim().is_empty() {
                    self.last_summary = summary.trim().into();
                }
            }
            "user" => match &entry.origin {
                None => self.events.add_human(&content(), false),
                Some(origin) if origin.kind == "human" => self.events.add_human(&content(), true),
                Some(_) => {}
            },
            "assistant" => self.events.add_agent(&content()),
            "event_msg" => match entry.payload.read::<EventMessage>() {
                Some(event) if event.kind == "user_message" => {
                    self.events.add_human(&event.message, true);
                }
                Some(event) if event.kind == "agent_message" => {
                    self.events.add_agent(&event.message);
                }
                _ => {}
            },
            "response_item" => self.process_response(&entry),
            "user.message" => self.events.add_human(&entry.data.content, true),
            "assistant.message" => self.events.add_agent(&entry.data.content),
            _ => {}
        }
    }

    fn process_response(&mut self, entry: &SliceLine) {
        let (Some(message), Some(SliceResponseMessage { metadata })) = (
            entry.payload.read::<ResponseMessage>(),
            entry.payload.read(),
        ) else {
            return;
        };
        if message.kind != "message" {
            return;
        }
        let content = extract_text_content(&message.content);
        let typed = |metadata: ItemMetadata| {
            let mut kinds = metadata.content_item_kinds.iter();
            kinds.any(|kind| kind.as_deref() == Some("user.text"))
        };
        match message.role.as_str() {
            "assistant" => self.responses.add_agent(&content),
            "user" => match metadata.map(typed) {
                Some(false) => {}
                stamped => self.responses.add_human(&content, stamped.is_some()),
            },
            _ => {}
        }
    }

    fn slice(self) -> ConversationSlice {
        let opts = self.opts;
        let mut humans = self.events.humans();
        if humans.count() == 0 {
            humans = self.responses.humans();
        }
        let mut agent = &self.events.agent;
        if agent.count == 0 {
            agent = &self.responses.agent;
        }
        let turns = |tail: &Tail| {
            let turns = tail.texts.iter();
            turns
                .map(|text| cap_text(text, opts.turn_char_cap))
                .collect()
        };
        ConversationSlice {
            brief: cap_text(&humans.first, opts.turn_char_cap),
            rescoping: turns(&humans.later),
            summary: cap_text(&self.last_summary, opts.summary_char_cap),
            agent_turns: turns(agent),
            human_count: humans.count(),
            agent_count: agent.count,
        }
    }
}

fn cap_text(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.into();
    }
    render_text(
        "conversation-evidence",
        "truncated",
        &[
            ("text", cut_at_rune(text, limit)),
            ("total", &text.len().to_string()),
        ],
    )
}

pub fn extract_conversation_slice(
    fs: &Fs,
    path: &str,
    opts: SliceOptions,
) -> Result<ConversationSlice, PathError> {
    let opts = opts.resolved();
    let mut builder = SliceBuilder {
        opts,
        events: Said::of(opts),
        responses: Said::of(opts),
        last_summary: String::new(),
    };
    let file = open(fs, path)?;
    each_line(&file, |line| builder.process_line(line))
        .map_err(|err| PathError::new("read", path, err))?;
    Ok(builder.slice())
}
