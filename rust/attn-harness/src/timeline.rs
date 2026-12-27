//! A chat as a person reads it: rows made from the log's entries, sent whole at first and then as the changes to them.

mod diff;
mod present;
mod project;
mod rows;
mod source;

pub use diff::*;
pub use present::*;
pub use project::*;
pub use rows::*;
pub use source::*;

use std::sync::Arc;

use attn_protocol::{ChatSlashCommand, ChatState};
use attn_rt::golang::json;
use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};
use serde_json::value::RawValue;

/// How many of the newest entries a window holds at least: the window the app's chat reader was built and tested against
/// (3c47d5f).
pub const WINDOW_MIN: usize = 50;
/// How many entries a window holds before the oldest leave it down to WINDOW_MIN.
pub const WINDOW_MAX: usize = 2 * WINDOW_MIN;
/// How many rows chat_rows answers when its caller names no limit, a default the app overrides.
pub const PAGE_ROWS: usize = 40;

#[derive(Clone, Debug, Default)]
pub struct Timeline {
    pub conversation: String,
    pub rows: Vec<Row>,
    /// The entry that older rows come before, 0 when there are none.
    pub before: i64,
    /// Holds no commands: they are beside it, because they seldom change and are many.
    pub state: ChatState,
    pub commands: Arc<[ChatSlashCommand]>,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub id: String,
    pub json: Box<RawValue>,
}

impl Serialize for Row {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        self.json.serialize(to)
    }
}

impl Serialize for Timeline {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let state = ChatState {
            commands: (!self.commands.is_empty()).then(|| self.commands.to_vec()),
            ..self.state.clone()
        };
        let mut wire = to.serialize_struct("ChatTimeline", 4)?;
        if self.before != 0 {
            wire.serialize_field("before", &self.before)?;
        }
        wire.serialize_field("conversation", &self.conversation)?;
        wire.serialize_field("rows", &self.rows)?;
        wire.serialize_field("state", &state)?;
        wire.end()
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Page {
    #[serde(skip_serializing_if = "attn_rt::gojson::is_default")]
    pub before: i64,
    pub rows: Vec<Row>,
}

/// The harness that runs the chat, which can take it back to an earlier message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GoesBack {
    pub harness: String,
    /// It keeps the turns that leave, so that the chat can bring them back.
    pub keeps_turns: bool,
    /// It can also go back to the chat's first message, which has no mark.
    pub to_first: bool,
    /// Its agent can write about the turns that would leave.
    pub writes_notes: bool,
}

/// What a client calls the line of turns that a timeline shows. Going back starts another one, so that no client joins
/// rows of the two.
pub fn conversation(chat: &str, turned_at: i64) -> String {
    match turned_at {
        0 => chat.into(),
        at => format!("{chat}/{at}"),
    }
}

fn nonzero(n: i64) -> Option<i64> {
    (n != 0).then_some(n)
}

/// The load that begins a stream.
pub fn start(timeline: &Timeline) -> serde_json::Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Start<'a> {
        _tag: &'a str,
        timeline: &'a Timeline,
    }
    let load = [Start {
        _tag: "timeline",
        timeline,
    }];
    Ok(json(&load)?.into_bytes())
}

/// The load that changes the timeline of the loads before it.
pub fn change(ops: &[Op]) -> serde_json::Result<Vec<u8>> {
    #[derive(Serialize)]
    struct Change<'a> {
        _tag: &'a str,
        ops: &'a [Op],
    }
    let load = [Change {
        _tag: "change",
        ops,
    }];
    Ok(json(&load)?.into_bytes())
}
