use attn_claude_sdk::claudesdk::{Assistant, LocalCommandOutput, PartialAssistant, User};
use attn_harness::chatlog::{self, Add, Change, Data};
use attn_rt::gojson::{from_json, is_default};
use serde::{Deserialize, Serialize};

use super::calls::Told;
use super::effects::{Fx, read};
use super::ends::{CallUsage, TokenDelta, Tokens};
use super::notices::is_compact_output;
use crate::chat::Words;

/// The message that the program streams, and the entry that its open block goes to.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Stream {
    #[serde(skip_serializing_if = "is_default")]
    message: String,
    #[serde(skip_serializing_if = "is_default")]
    entry: String,
    #[serde(skip_serializing_if = "is_default")]
    kind: Option<Words>,
    #[serde(skip_serializing_if = "is_default")]
    added: bool,
}

from_json! {
    struct StreamEvent {
        #[serde(rename = "type")]
        kind: String,
        message: StreamedMessage,
        content_block: Block,
        delta: Delta,
        usage: TokenDelta,
    }

    struct StreamedMessage {
        id: String,
        usage: CallUsage,
    }

    struct Delta {
        #[serde(rename = "type")]
        kind: String,
        text: String,
        thinking: String,
    }

    pub(super) struct Block {
        #[serde(rename = "type")]
        pub(super) kind: String,
        id: String,
        name: String,
        pub(super) text: String,
        thinking: String,
        |
        input,
    }

    struct Reply {
        id: String,
        content: Vec<Block>,
    }
}

impl Block {
    fn said(&self) -> Option<(Words, &str)> {
        match &self.kind[..] {
            "text" => Some((Words::Assistant, &self.text)),
            "thinking" => Some((Words::Reasoning, &self.thinking)),
            _ => None,
        }
    }
}

impl Fx<'_> {
    pub(super) async fn streamed(&mut self, partial: &PartialAssistant) {
        if partial.parent_tool_use_id.is_some() {
            return;
        }
        let event = partial.event.as_ref().map_or("", |event| event.get());
        let Some(event) = read::<StreamEvent>(event) else {
            return;
        };
        match &event.kind[..] {
            "message_start" => {
                self.s.stream = Stream {
                    message: event.message.id,
                    ..Stream::default()
                };
                self.s.tokens = Tokens::begun(&event.message.usage, self.st.now());
                self.dirty = true;
            }
            "message_delta" => {
                self.s.tokens = self.s.tokens.corrected(&event.usage);
                self.dirty = true;
            }
            "content_block_start" => {
                let block = &event.content_block;
                if let Some((kind, _)) = block.said() {
                    self.s.stream.entry = self.line_id("m");
                    (self.s.stream.kind, self.s.stream.added) = (Some(kind), false);
                    self.dirty = true;
                }
                if block.kind == "tool_use" {
                    self.call_started(&block.id, &block.name).await;
                }
            }
            "content_block_delta" => match &event.delta.kind[..] {
                "text_delta" => self.say(Words::Assistant, &event.delta.text),
                "thinking_delta" => self.say(Words::Reasoning, &event.delta.thinking),
                _ => {}
            },
            _ => {}
        }
    }

    fn say(&mut self, kind: Words, text: &str) {
        let at = self.at();
        let open = &mut self.s.stream;
        if text.is_empty() || open.entry.is_empty() || open.kind != Some(kind) {
            return;
        }
        let id = open.entry.clone();
        if open.added {
            let text = text.into();
            return self.st.change(Change::Append { id, text });
        }
        open.added = true;
        self.dirty = true;
        let data = kind.entry(text, at);
        self.st.change(Change::Add(Add { id, data }));
    }

    /// Shows a whole reply, which says again what its stream said.
    pub(super) async fn assistant(&mut self, reply: &Assistant) {
        if !reply.error.is_empty() {
            return;
        }
        let message = reply.message.as_ref().map_or("", |message| message.get());
        let Some(message) = read::<Reply>(message) else {
            return;
        };
        if let Some(parent) = &reply.parent_tool_use_id {
            return self.subagent_calls(parent, &message.content).await;
        }
        for (i, block) in message.content.iter().enumerate() {
            if block.kind == "tool_use" {
                let (id, name, input) = (&block.id, &block.name, block.input.text());
                self.call_input(id, name, input, "").await;
                continue;
            }
            let Some((kind, text)) = block.said().filter(|(_, text)| !text.is_empty()) else {
                continue;
            };
            let streams = &self.s.stream;
            let streamed = streams.message == message.id && streams.kind == Some(kind);
            if streamed && !streams.entry.is_empty() {
                if !streams.added {
                    self.say(kind, text);
                }
                continue;
            }
            self.st.change(Change::Add(Add {
                id: format!("{}/{i}", self.line_id("m")),
                data: kind.entry(text, self.at()),
            }));
        }
    }

    async fn subagent_calls(&mut self, parent: &str, content: &[Block]) {
        for block in content.iter().filter(|block| block.kind == "tool_use") {
            let parent = self.parent_of(parent).await;
            let (id, name, input) = (&block.id, &block.name, block.input.text());
            self.call_input(id, name, input, &parent).await;
        }
    }

    pub(super) fn replayed(&mut self, user: &User) {
        let raw = user.raw.as_ref().map_or("", |raw| raw.get());
        if !user.is_replay || user.parent_tool_use_id.is_some() || is_compact_output(raw) {
            return;
        }
        let message = user.message.as_ref().map_or("", |message| message.get());
        let told: Option<Told> = read(message);
        let text = told.and_then(|told| told.content.read::<String>());
        if let Some(output) = text.and_then(|text| command_output(&text)) {
            self.reply(output);
        }
    }

    pub(super) fn local_command(&mut self, output: &LocalCommandOutput) {
        let text = command_output(&output.content);
        self.reply(text.unwrap_or_else(|| output.content.trim().into()));
    }

    fn reply(&mut self, text: String) {
        if !text.is_empty() {
            let (id, at) = (self.line_id("m"), self.at());
            let data = Data::Assistant(chatlog::Assistant {
                text,
                at,
                ..chatlog::Assistant::default()
            });
            self.st.change(Change::Add(Add { id, data }));
        }
    }

    pub(super) fn line_id(&self, prefix: &str) -> String {
        format!("{prefix}/{}/{}", self.m.agent, self.end())
    }
}

/// What a command of the CLI printed, from the tags that it wraps its output in.
fn command_output(text: &str) -> Option<String> {
    let inner = |tag: &str| {
        let (_, rest) = text.split_once(&format!("<{tag}>"))?;
        let inner = rest.split_once(&format!("</{tag}>"));
        let inner = inner.map_or(rest, |(inner, _)| inner).trim();
        (!inner.is_empty()).then_some(inner)
    };
    let tags = ["local-command-stdout", "local-command-stderr"];
    let parts: Vec<&str> = tags.into_iter().filter_map(inner).collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}
