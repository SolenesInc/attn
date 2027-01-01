//! The lines between attn and attnx serve.

use std::fmt;
use std::time::Duration;

use attn_harness::chatlog;
use attn_harness::harness::ModelCall;
use attn_rt::gojson::from_json;
use attn_rt::golang;
use attn_transcript::sessioncost;
use serde::{Deserialize, Serialize};

pub(super) const PROTOCOL_VERSION: i64 = 1;

/// The conversation that every session starts with, and the only one that an older attnx opens.
pub(super) const FIRST_CONVERSATION: i64 = 1;

pub(super) const ANSWERED: &str = "answered";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(super) struct ModelRef {
    pub(super) provider: String,
    pub(super) model: String,
}

impl fmt::Display for ModelRef {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{}/{}", self.provider, self.model)
    }
}

impl ModelRef {
    /// The model with that id, which is provider/model.
    pub(super) fn of(id: &str) -> Option<ModelRef> {
        let (provider, model) = id.split_once('/')?;
        let is_whole = !provider.is_empty() && !model.is_empty();
        is_whole.then(|| ModelRef {
            provider: provider.into(),
            model: model.into(),
        })
    }
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Setup {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) cwd: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) model: Option<ModelRef>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) effort: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub(super) instructions: String,
    pub(super) free_tools: Vec<String>,
    /// The withheld tools that the chat has all the same.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) extra_tools: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(super) enum Part {
    Text {
        #[serde(skip_serializing_if = "String::is_empty")]
        text: String,
    },
    Image {
        #[serde(skip_serializing_if = "String::is_empty")]
        data: String,
        #[serde(rename = "mimeType", skip_serializing_if = "String::is_empty")]
        mime_type: String,
    },
}

/// How attnx takes the words. A compaction has none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Mode {
    #[default]
    #[serde(rename = "")]
    NoWords,
    #[serde(rename = "steer")]
    Steers,
    #[serde(rename = "followUp")]
    FollowUp,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(super) enum Command {
    Open {
        protocol: i64,
        #[serde(skip_serializing_if = "attn_rt::gojson::is_default")]
        conversation: i64,
        #[serde(skip_serializing_if = "attn_rt::gojson::is_default")]
        after: i64,
        #[serde(skip_serializing_if = "attn_rt::gojson::is_default")]
        fork: bool,
        setup: Setup,
    },
    Configure {
        setup: Setup,
    },
    Submit {
        request: String,
        content: Vec<Part>,
        mode: Mode,
    },
    Decide {
        call: String,
        #[serde(flatten)]
        decision: Decided,
    },
    Withdraw {
        request: String,
    },
    Compact {
        request: String,
    },
    #[serde(rename = "askBeside")]
    AskBeside {
        request: String,
        question: String,
    },
    Stop,
}

#[derive(Debug, Serialize)]
#[serde(tag = "decision", rename_all = "lowercase")]
pub(super) enum Decided {
    Allow,
    Refuse {
        #[serde(skip_serializing_if = "String::is_empty")]
        words: String,
    },
}

impl Command {
    pub(super) fn encode(&self) -> String {
        golang::json(self).expect("a command holds nothing that JSON has no form for")
    }
}

from_json! {
    pub(super) struct Message {
        #[serde(rename = "type")]
        pub(super) kind: String,

        pub(super) protocol: i64,
        /// Zero from an attnx that does not know conversations.
        pub(super) conversation: i64,
        pub(super) models: Vec<Offer>,
        pub(super) skills: Vec<Skill>,

        pub(super) id: String,
        pub(super) item: Item,
        pub(super) at: i64,
        pub(super) text: String,

        pub(super) answer: i64,
        pub(super) texts: i64,

        pub(super) after: i64,

        pub(super) working: bool,
        pub(super) retry: Option<Retry>,

        pub(super) request: String,
        pub(super) status: String,
        pub(super) entry: i64,

        pub(super) calls: Vec<String>,

        pub(super) server: String,
        pub(super) why: String,
        pub(super) reason: String,

        pub(super) usage: Usage,

        pub(super) event: Event,
    }

    pub(super) struct Event {
        pub(super) event: String,
        provider: String,
        model: String,
        attempt: i64,
        end: String,
        milliseconds: i64,
        #[serde(rename = "firstPieceMilliseconds")]
        first_piece: Option<i64>,
        usage: Usage,
        #[serde(rename = "listCost")]
        list_cost: Option<f64>,
        cost: Option<f64>,
        payer: Option<String>,
    }

    pub(super) struct Offer {
        pub(super) provider: String,
        id: String,
        pub(super) name: String,
        #[serde(rename = "contextWindow")]
        pub(super) window: i64,
        #[serde(rename = "compactAt")]
        pub(super) compact_at: i64,
        pub(super) more: bool,
        pub(super) price: Option<attn_protocol::ModelPrice>,
        pub(super) efforts: Vec<String>,
    }

    pub(super) struct Skill {
        pub(super) name: String,
        pub(super) description: String,
    }

    pub(super) struct Retry {
        pub(super) error: String,
    }

    pub(super) struct Failure {
        pub(super) kind: String,
        #[serde(rename = "resetsAt")]
        pub(super) resets_at: Option<i64>,
    }

    pub(super) struct Item {
        pub(super) kind: String,
        pub(super) text: String,

        pub(super) request: String,
        pub(super) call: String,
        pub(super) by: String,

        pub(super) tool: String,
        pub(super) status: String,
        pub(super) end: String,
        pub(super) details: Details,

        pub(super) detail: String,
        pub(super) failure: Option<Failure>,
        pub(super) usage: Usage,
        pub(super) context: Usage,

        pub(super) reason: String,
        pub(super) before: i64,
        pub(super) after: i64,
        pub(super) why: String,
        |
        pub(super) arguments,
    }

    pub(super) struct Details {
        pub(super) patch: String,
    }

    pub(super) struct Usage {
        pub(super) input: i64,
        pub(super) output: i64,
        #[serde(rename = "cacheRead")]
        pub(super) cache_read: i64,
        #[serde(rename = "cacheWrite")]
        pub(super) cache_write: i64,
    }
}

impl Offer {
    pub(super) fn model(&self) -> ModelRef {
        ModelRef {
            provider: self.provider.clone(),
            model: self.id.clone(),
        }
    }
}

fn millis(count: i64) -> Duration {
    Duration::from_millis(count.try_into().unwrap_or_default())
}

impl Event {
    pub(super) fn model_call(self) -> ModelCall {
        ModelCall {
            provider: self.provider,
            model: self.model,
            attempt: self.attempt,
            answered: self.end == ANSWERED,
            took: millis(self.milliseconds),
            first_token: self.first_piece.map(millis),
            list_cost: self.list_cost.filter(|cost| *cost >= 0.0),
            cost: self.cost.filter(|cost| *cost >= 0.0),
            payer: self.payer.map(|payer| match payer.as_str() {
                "key" => "key",
                "plan" => "plan",
                "go" => "go",
                "go-plus" => "go-plus",
                "balance" => "balance",
                "byok" => "byok",
                "free" => "free",
                _ => "other",
            }),
            usage: sessioncost::Usage {
                input_tokens: self.usage.input,
                output_tokens: self.usage.output,
                cache_read_input_tokens: self.usage.cache_read,
                cache_write_5m_input_tokens: self.usage.cache_write,
                ..sessioncost::Usage::default()
            },
        }
    }
}

impl Usage {
    pub(super) fn tokens(&self) -> chatlog::Usage {
        chatlog::Usage {
            input: self.input,
            output: self.output,
            cached_read: self.cache_read,
            cached_write: self.cache_write,
        }
    }

    pub(super) fn total(&self) -> i64 {
        [self.output, self.cache_read, self.cache_write]
            .into_iter()
            .fold(self.input, i64::wrapping_add)
    }
}
