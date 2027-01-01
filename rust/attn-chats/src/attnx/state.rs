use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use attn_harness::Error;
use attn_harness::chatlog::{BackgroundTask, Head};
use attn_protocol::ChatPicture;
use attn_rt::gojson::{self, is_default};
use attn_rt::golang;
use serde::{Deserialize, Serialize};

use super::wire::{FIRST_CONVERSATION, Mode};
use crate::chat::{Words, doing};

/// What the name of a session begins with that is in the database of a profile's server. Any other is in a file of its chat.
pub(super) const IN_SERVER: &str = "server/";

pub(super) fn is_in_server(session: &str) -> bool {
    session.starts_with(IN_SERVER)
}

/// What the chat's log keeps of its agent, so that the next one goes on where this one ended.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Saved {
    pub(super) session: String,
    /// The providers whose models the agent was given a key or a sign-in for.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) keys: Vec<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) release: String,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) dir: String,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) opened: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) refused: bool,
    /// How many agents in a row ended in the middle of a run and stored nothing.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) cut: i64,
    #[serde(flatten)]
    pub(super) stream: StreamState,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct StreamState {
    /// What attnx was given and has not stored. The next agent is given it again.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) sending: Vec<Sending>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) steering: Vec<Steering>,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) stopping: bool,
    /// attn gave the agent before this one up, so attnx may still have its run open.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) given_up: bool,
    /// Whether attnx has a run open. The chat's turn opens before that, as soon as words are sent.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) running: bool,
    /// The chat's turn has only a message of another agent, for which attnx may start no run.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) heard: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) answer: i64,
    /// The texts of the answer, in their order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) said: Vec<Said>,
    /// The entry of attnx's that ended the newest run.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) ended: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) retried: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) balance_paid: f64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) background: Vec<BackgroundTask>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Sending {
    pub(super) request: String,
    pub(super) text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) pictures: Vec<ChatPicture>,
    pub(super) mode: Mode,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) compacts: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) taken: bool,
}

/// An input that a request carries into the run.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Steering {
    pub(super) input: String,
    pub(super) request: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) struct Said {
    pub(super) entry: String,
    pub(super) kind: Words,
    /// When its entry was added, and zero while it has none.
    #[serde(default, skip_serializing_if = "is_default")]
    pub(super) at: i64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub(super) blank: bool,
}

impl Saved {
    pub(super) fn decode(raw: &[u8]) -> Result<Saved, Error> {
        if raw.is_empty() {
            return Ok(Saved::default());
        }
        gojson::parse(raw).map_err(|err| doing("read the chat's state", err))
    }

    pub(super) fn encode(&self) -> Result<Vec<u8>, Error> {
        Ok(golang::json(self)?.into_bytes())
    }
}

impl StreamState {
    pub(super) fn steering_inputs(&self) -> Vec<String> {
        let steering = self.steering.iter();
        steering.map(|steered| steered.input.clone()).collect()
    }

    pub(super) fn has_unsent(&self) -> bool {
        self.sending.iter().any(|sending| !sending.taken)
    }

    pub(super) fn reset_for_run_end(&mut self) {
        (self.stopping, self.retried, self.answer) = (false, false, 0);
        self.heard = false;
        self.said.clear();
    }

    pub(super) fn clear_after_refusal(&mut self) {
        self.sending.clear();
        self.steering.clear();
    }
}

/// Where a run ended in a session's file, which the chat's log keeps as conversation/entry.
pub(super) struct Place {
    pub(super) conversation: i64,
    pub(super) after: i64,
}

impl fmt::Display for Place {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{}/{}", self.conversation, self.after)
    }
}

impl Place {
    fn named(name: &str) -> Place {
        let (conversation, after) = name.split_once('/').unwrap_or_default();
        Place {
            conversation: conversation.parse().unwrap_or_default(),
            after: after.parse().unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct StreamConfig {
    /// The chat left in the middle of a run, which attnx stops once it opens the session again.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) stop_on_open: bool,
    /// The conversation of the session's file that the chat goes on in. Zero while attnx named none.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) conversation: i64,
    /// The place in attnx's own log up to which this chat has it.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) after: i64,
    /// The newest call of a model whose usage the chat has. A server tells it again to a chat that comes back.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) usage: i64,
}

impl StreamConfig {
    pub(super) fn of_new_session(self) -> StreamConfig {
        StreamConfig {
            stop_on_open: false,
            conversation: 0,
            after: 0,
            usage: 0,
        }
    }

    /// Whether attnx has to open another conversation than the first. An older attnx opens the first one all the same.
    pub(super) fn needs_conversations(&self, head: &Head) -> bool {
        head.open_from.is_some() || self.conversation > FIRST_CONVERSATION
    }
}

/// What the agents of a chat said of themselves, which outlives each of them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Config {
    #[serde(flatten)]
    pub(super) stream: StreamConfig,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) models: Vec<Offered>,
    /// The problems of each MCP server that the chat shows. attnx reports all of them again each time it starts.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) shown_problems: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Offered {
    pub(super) id: String,
    pub(super) window: i64,
}

impl Config {
    pub(super) fn of(raw: &str) -> Config {
        gojson::read(raw.as_bytes()).unwrap_or_default()
    }

    /// What the agent of that chat goes on from. A chat that went back goes on from the place it went back to, and a new
    /// session has none of what the one before it said.
    pub(super) fn at(head: &Head) -> Config {
        let config = Config::of(&head.agent_config);
        match &head.open_from {
            Some(from) => {
                let Place {
                    conversation,
                    after,
                } = Place::named(&from.at);
                Config {
                    stream: StreamConfig {
                        stop_on_open: false,
                        conversation,
                        after,
                        usage: config.stream.usage,
                    },
                    ..config
                }
            }
            None if head.agent_session.is_empty() => config.of_new_session(),
            None => config,
        }
    }

    pub(super) fn of_new_session(self) -> Config {
        Config {
            stream: self.stream.of_new_session(),
            ..self
        }
    }

    pub(super) fn needs_conversations(&self, head: &Head) -> bool {
        self.stream.needs_conversations(head)
    }
}

/// The context window of the model, and zero when attnx did not say.
pub(super) fn model_window(models: &[Offered], model: &str) -> i64 {
    let offered = models.iter().find(|offered| offered.id == model);
    offered.map_or(0, |offered| offered.window)
}
