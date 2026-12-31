use attn_claude_sdk::claudesdk::{Raw, State, raw};
use attn_harness::chatlog::CompactTrigger;
use attn_rt::gojson::is_default;
use attn_rt::golang;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::ends::Tokens;
use super::limits::Limit;
use super::text::Stream;

const STATE_SCHEMA: i64 = 1;

/// What the mapper keeps of its agent beside the chat's log, in the state of the agent's journal.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Saved {
    schema: i64,
    #[serde(serialize_with = "write_core", deserialize_with = "read_core")]
    pub(super) core: State,
    /// The number of the line that carried the running turn's prompt.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) sent: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) sent_input: String,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) replied: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) interrupted: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) steering: Vec<Steering>,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) compact: CompactTrigger,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) compact_input: String,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) model: Model,
    /// The model that the agent is asked for, until it answers.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) switching: Option<Model>,
    /// The permission mode step that the agent is asked for, until it answers.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) mode_switching: String,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) asking_usage: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) stream: Stream,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) tokens: Tokens,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) limit: Option<Limit>,
    /// The error that Claude Code names on the newest reply of the run.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) reply_error: String,
    /// The notice that says that Claude Code asks the model again, until the model replies.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) retry: String,
    /// The newest message of the run that the session keeps, by its UUID.
    #[serde(skip_serializing_if = "is_default")]
    pub(super) newest: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Model {
    #[serde(skip_serializing_if = "is_default")]
    pub(super) id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub(super) effort: String,
}

/// An input that a message to the running turn carried, until the agent says that it took the message.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Steering {
    pub(super) input: String,
    pub(super) uuid: String,
}

fn write_core<S: Serializer>(core: &State, to: S) -> Result<S::Ok, S::Error> {
    raw(core.encode()).serialize(to)
}

fn read_core<'de, D: Deserializer<'de>>(from: D) -> Result<State, D::Error> {
    let text = Raw::deserialize(from)?;
    State::decode(text.get().as_bytes()).map_err(serde::de::Error::custom)
}

impl Saved {
    pub(super) fn new(core: State, model: Model) -> Saved {
        Saved {
            schema: STATE_SCHEMA,
            core,
            model,
            ..Saved::default()
        }
    }

    pub(super) fn steering_inputs(&self) -> Vec<String> {
        self.steering
            .iter()
            .map(|sent| sent.input.clone())
            .collect()
    }

    pub(super) fn encode(&self) -> serde_json::Result<Vec<u8>> {
        golang::json(self).map(String::into_bytes)
    }

    /// Refuses a schema or a field that this build does not know, so that it never drives an agent with state it would drop.
    pub(super) fn decode(bytes: &[u8]) -> Result<Saved, String> {
        let saved: Saved = serde_json::from_slice(bytes)
            .map_err(|err| format!("streamjson: read the chat's state: {err}"))?;
        match saved.schema {
            STATE_SCHEMA => Ok(saved),
            schema => Err(format!(
                "streamjson: the chat's state has schema {schema}, and this build reads {STATE_SCHEMA}"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Saved;

    const BACKGROUND_WORK: &str = include_str!(
        "../../../../internal/harness/internal/streamjson/testdata/states/schema-1-background-work.json"
    );

    #[test]
    fn a_state_that_a_release_stored_is_read_and_written_as_it_was() {
        let saved = Saved::decode(BACKGROUND_WORK.as_bytes()).unwrap();
        assert!(saved.core.ready() && saved.core.run_open() && saved.replied);
        assert_eq!((saved.core.tasks().len(), saved.sent), (1, 2));
        let written = String::from_utf8(saved.encode().unwrap()).unwrap();
        let without_empty_lists = BACKGROUND_WORK.replace(r#""calls":[],"#, "");
        assert_eq!(written, without_empty_lists.trim_end());
    }

    #[test]
    fn a_state_with_a_field_of_a_later_build_is_refused() {
        let later = BACKGROUND_WORK.replacen('{', r#"{"from_a_later_build":true,"#, 1);
        assert!(Saved::decode(later.as_bytes()).is_err());
    }
}
