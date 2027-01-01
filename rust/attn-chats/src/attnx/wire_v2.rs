//! The lines between attn and the attnx server of a profile, which many chats share.

use std::collections::BTreeMap;

use attn_rt::gojson::from_json;
use attn_rt::golang;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::spawn::McpServer;

pub(super) const PROTOCOL_V2: i64 = 2;

/// It does not know the arguments.
pub(super) const EXIT_USAGE: i32 = 2;
/// The database is corrupt, so it can be set aside.
pub(super) const EXIT_CORRUPT: i32 = 10;
/// A newer attnx wrote the database, which must stay where it is.
pub(super) const EXIT_NEWER_SCHEMA: i32 = 11;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Subject {
    Conversation(i64),
    Program(i64),
}

/// The chat that a conversation belongs to, as the tools of attn hear it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Actor {
    pub(super) session: String,
    pub(super) anchor: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub(super) struct Fork {
    pub(super) from: i64,
    pub(super) after: i64,
}

/// The keys as the server is to have them. An empty one is taken away.
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Auth {
    pub(super) openai_api_key: String,
    pub(super) anthropic_api_key: String,
    pub(super) opencode_api_key: String,
    pub(super) reload_chatgpt: bool,
}

#[derive(Default, Serialize)]
pub(super) struct Mcp {
    pub(super) servers: BTreeMap<String, McpServer>,
}

/// What the server works with besides its chats. It takes a new one without a restart.
#[derive(Serialize)]
pub(super) struct ServerConfig {
    pub(super) auth: Auth,
    pub(super) catalog: &'static str,
    pub(super) mcp: Mcp,
}

pub(super) const RELOAD_CATALOG: &str = "reload";

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(super) enum ServerCommand<'a> {
    Hello {
        protocol: i64,
        #[serde(flatten)]
        config: Option<&'a ServerConfig>,
    },
    UpdateConfig {
        #[serde(flatten)]
        config: &'a ServerConfig,
    },
    SubscribeProfile,
    Create {
        request: &'a str,
        setup: &'a Value,
        actor: &'a Actor,
        #[serde(skip_serializing_if = "Option::is_none")]
        fork: Option<Fork>,
    },
    Follow {
        conversation: i64,
        #[serde(skip_serializing_if = "Option::is_none")]
        after: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        setup: Option<&'a Value>,
        actor: &'a Actor,
    },
    FollowProgram {
        program: i64,
    },
    Leave {
        subject: Subject,
    },
    /// Gives an agent that waits for it the session that it is to have, or refuses it one.
    Bind {
        conversation: i64,
        request: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        session: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        anchor: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        refusal: Option<&'a str>,
    },
    /// Deletes the conversations, each once nothing hangs on it any more.
    Prune {
        conversations: &'a [i64],
    },
    /// The operation is an object whose field `op` names it.
    Work {
        subject: Subject,
        request: &'a str,
        #[serde(flatten)]
        operation: &'a Map<String, Value>,
    },
}

impl ServerCommand<'_> {
    pub(super) fn encode(&self) -> String {
        golang::json(self).expect("a command holds nothing that JSON has no form for")
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Phase {
    #[default]
    Idle,
    Binding,
    Refused,
    Working,
    Asking,
    Failed,
    Archived,
    Foreground,
    Background,
}

impl Phase {
    /// Whether a restart of the server would interrupt it.
    pub(super) fn is_active(self) -> bool {
        matches!(
            self,
            Phase::Binding | Phase::Working | Phase::Asking | Phase::Foreground | Phase::Background
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct HoldRef {
    pub(super) call: String,
    pub(super) task: i64,
}

/// The call that started a program.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct Origin {
    pub(super) generation: i64,
    pub(super) call: String,
}

/// A conversation or a program as the server's registry has it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Work {
    pub(super) subject: Subject,
    /// The conversation of the person's chat above, or itself.
    #[serde(default)]
    pub(super) root: i64,
    #[serde(default)]
    pub(super) session: Option<String>,
    /// The conversation that started this one, or that a program belongs to.
    pub(super) owner: i64,
    #[serde(default)]
    pub(super) origin: Option<Origin>,
    #[serde(default)]
    pub(super) title: String,
    #[serde(default)]
    pub(super) model: Option<String>,
    #[serde(default)]
    pub(super) effort: Option<String>,
    #[serde(default)]
    pub(super) bind_request: Option<String>,
    #[serde(default)]
    pub(super) phase: Phase,
    #[serde(default)]
    pub(super) archived: bool,
    #[serde(default)]
    pub(super) holds: Vec<HoldRef>,
    #[serde(default)]
    pub(super) last_entry: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub(super) struct Unreadable {
    pub(super) subject: Subject,
    pub(super) why: String,
}

from_json! {
    /// What the server says. The frame of a stream stays as it is written, for the chat that it is for.
    pub(super) struct ServerMessage {
        #[serde(rename = "type")]
        pub(super) kind: String,

        pub(super) protocol: i64,
        pub(super) conversation: i64,
        pub(super) subject: Option<Subject>,
        pub(super) request: String,
        pub(super) accepted: bool,
        pub(super) reason: String,
        pub(super) why: String,

        pub(super) full: bool,
        pub(super) changed: Vec<Work>,
        pub(super) removed: Vec<Subject>,
        pub(super) unreadable: Vec<Unreadable>,
        |
        pub(super) models,
        pub(super) frame,
    }
}
