use std::collections::BTreeMap;

use attn_harness::Error;
use attn_harness::chatlog::BackgroundTask;
use attn_protocol::ChatPicture;
use attn_rt::gojson::{self, is_default};
use attn_rt::golang;
use serde::{Deserialize, Serialize};

use super::wire::Mode;
use crate::chat::{Words, doing};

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
    /// What attnx was given and has not stored. The next agent is given it again.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) sending: Vec<Sending>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) steering: Vec<Steering>,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) stopping: bool,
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
    /// How many agents in a row ended in the middle of a run and stored nothing.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) cut: i64,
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

    pub(super) fn steering_inputs(&self) -> Vec<String> {
        let steering = self.steering.iter();
        steering.map(|steered| steered.input.clone()).collect()
    }
}

/// What the agents of a chat said of themselves, which outlives each of them.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct Config {
    /// The chat left in the middle of a run, which attnx stops once it opens the session again.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) stop_on_open: bool,
    /// The place in attnx's own log up to which this chat has it.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) after: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) models: Vec<Offered>,
    /// The newest problem of each MCP server.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) problems: BTreeMap<String, String>,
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

    pub(super) fn ids(&self) -> Vec<String> {
        self.models.iter().map(|model| model.id.clone()).collect()
    }

    /// The context window of the model, and zero when attnx did not say.
    pub(super) fn window(&self, model: &str) -> i64 {
        let offered = self.models.iter().find(|offered| offered.id == model);
        offered.map_or(0, |offered| offered.window)
    }
}
