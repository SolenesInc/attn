use std::collections::BTreeMap;

use attn_claude_sdk::claudesdk::{
    ASSISTANT_ERROR_AUTHENTICATION_FAILED, ASSISTANT_ERROR_BILLING_ERROR,
    ASSISTANT_ERROR_CLOUD_CREDENTIAL_ERROR, ASSISTANT_ERROR_MODEL_NOT_FOUND,
    ASSISTANT_ERROR_OAUTH_ORG_NOT_ALLOWED, ASSISTANT_ERROR_OVERLOADED, ASSISTANT_ERROR_RATE_LIMIT,
    TERMINAL_BLOCKING_LIMIT, TERMINAL_PROMPT_TOO_LONG,
};
use attn_harness::chatlog::{self, Cost, End, Failure, FailureKind, Outcome, Usage};
use attn_rt::gojson::{from_json, is_default, parse};
use serde::{Deserialize, Serialize};

use super::effects::Fx;
use super::mapper::config_of;

/// How long the longest prompt cache that a call wrote lives, and the shorter one, in milliseconds.
const CACHE_1H: i64 = 60 * 60 * 1000;
const CACHE_5M: i64 = 5 * 60 * 1000;

from_json! {
    struct RunResult {
        subtype: String,
        is_error: bool,
        terminal_reason: String,
        errors: Vec<String>,
        result: String,
        api_error_status: Option<i64>,
        total_cost_usd: Option<f64>,
        usage: Option<CallUsage>,
        #[serde(rename = "modelUsage")]
        model_usage: BTreeMap<String, ModelUsage>,
    }

    struct ModelUsage {
        #[serde(rename = "contextWindow")]
        context_window: i64,
    }

    /// The tokens of a call as the program writes them.
    pub(super) struct CallUsage {
        input_tokens: i64,
        output_tokens: i64,
        cache_read_input_tokens: i64,
        cache_creation_input_tokens: i64,
        cache_creation: CallCacheCreation,
    }

    struct CallCacheCreation {
        ephemeral_5m_input_tokens: i64,
        ephemeral_1h_input_tokens: i64,
    }

    /// The counts that a call's end corrects.
    pub(super) struct TokenDelta {
        input_tokens: Option<i64>,
        output_tokens: Option<i64>,
        cache_read_input_tokens: Option<i64>,
        cache_creation_input_tokens: Option<i64>,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct CacheCreation {
    #[serde(skip_serializing_if = "is_default")]
    ephemeral_5m_input_tokens: i64,
    #[serde(skip_serializing_if = "is_default")]
    ephemeral_1h_input_tokens: i64,
}

impl CacheCreation {
    fn lifetime(self) -> i64 {
        if self.ephemeral_1h_input_tokens > 0 {
            CACHE_1H
        } else if self.ephemeral_5m_input_tokens > 0 {
            CACHE_5M
        } else {
            0
        }
    }
}

/// The tokens of the run's newest model call, and when it began.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Tokens {
    #[serde(skip_serializing_if = "is_default")]
    input_tokens: i64,
    #[serde(skip_serializing_if = "is_default")]
    output_tokens: i64,
    #[serde(skip_serializing_if = "is_default")]
    cache_read_input_tokens: i64,
    #[serde(skip_serializing_if = "is_default")]
    cache_creation_input_tokens: i64,
    #[serde(skip_serializing_if = "is_default")]
    cache_creation: CacheCreation,
    #[serde(skip_serializing_if = "is_default")]
    at: i64,
}

impl Tokens {
    pub(super) fn begun(usage: &CallUsage, at: i64) -> Tokens {
        let created = &usage.cache_creation;
        Tokens {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_read_input_tokens: usage.cache_read_input_tokens,
            cache_creation_input_tokens: usage.cache_creation_input_tokens,
            cache_creation: CacheCreation {
                ephemeral_5m_input_tokens: created.ephemeral_5m_input_tokens,
                ephemeral_1h_input_tokens: created.ephemeral_1h_input_tokens,
            },
            at,
        }
    }

    pub(super) fn corrected(self, by: &TokenDelta) -> Tokens {
        let created = by.cache_creation_input_tokens;
        Tokens {
            input_tokens: by.input_tokens.unwrap_or(self.input_tokens),
            output_tokens: by.output_tokens.unwrap_or(self.output_tokens),
            cache_read_input_tokens: by
                .cache_read_input_tokens
                .unwrap_or(self.cache_read_input_tokens),
            cache_creation_input_tokens: created.unwrap_or(self.cache_creation_input_tokens),
            ..self
        }
    }

    fn total(&self) -> i64 {
        self.input_tokens
            + self.output_tokens
            + self.cache_read_input_tokens
            + self.cache_creation_input_tokens
    }
}

fn is_aborted(terminal_reason: &str) -> bool {
    let rest = terminal_reason.strip_prefix("aborted_");
    rest.is_some_and(|rest| !rest.is_empty())
}

/// The kind of an error that Claude Code names on a reply or a retry, or else of the status that the provider answered.
pub(super) fn error_kind(error: &str, status: Option<i64>) -> FailureKind {
    match error {
        ASSISTANT_ERROR_AUTHENTICATION_FAILED | ASSISTANT_ERROR_OAUTH_ORG_NOT_ALLOWED => {
            FailureKind::SignedOut
        }
        ASSISTANT_ERROR_CLOUD_CREDENTIAL_ERROR => FailureKind::KeyRefused,
        ASSISTANT_ERROR_BILLING_ERROR => FailureKind::NoCredit,
        ASSISTANT_ERROR_RATE_LIMIT => FailureKind::RateLimited,
        ASSISTANT_ERROR_OVERLOADED => FailureKind::Overloaded,
        ASSISTANT_ERROR_MODEL_NOT_FOUND => FailureKind::ModelNotOffered,
        _ => match status {
            Some(401) => FailureKind::SignedOut,
            Some(402) => FailureKind::NoCredit,
            Some(404) => FailureKind::ModelNotOffered,
            Some(429) => FailureKind::RateLimited,
            Some(529) => FailureKind::Overloaded,
            _ => FailureKind::Unknown,
        },
    }
}

fn details(result: &RunResult) -> String {
    let said = Some(&result.result).filter(|said| result.is_error && !said.is_empty());
    let stopped = Some(&result.terminal_reason).filter(|why| !why.is_empty());
    let why = result.errors.first().or(said).or(stopped);
    let why = why.unwrap_or(&result.subtype);
    format!("Claude Code ended the run: {why}")
}

impl Fx<'_> {
    pub(super) fn result_end(&self, raw: &str, last_call: Tokens) -> End {
        let result: RunResult = match parse(raw.as_bytes()) {
            Ok(result) => result,
            Err(err) => {
                let why = "Claude Code ended the run with a result attn cannot read";
                let why = format!("{why}: {err}");
                return End::failed(Failure::new(FailureKind::Unknown, why));
            }
        };
        let mut end = End::default();
        if self.m.turn.stopped && is_aborted(&result.terminal_reason) {
            end.outcome = Outcome::INTERRUPTED;
        } else if !result.is_error && result.subtype == "success" {
            end.outcome = Outcome::ANSWERED;
        } else {
            let kind = match &result.terminal_reason[..] {
                TERMINAL_PROMPT_TOO_LONG | TERMINAL_BLOCKING_LIMIT => FailureKind::ContextFull,
                _ => error_kind(&self.s.reply_error, result.api_error_status),
            };
            end = End::failed(Failure::new(kind, details(&result)));
        }
        end.usage = result.usage.map(|usage| Usage {
            input: usage.input_tokens,
            output: usage.output_tokens,
            cached_read: usage.cache_read_input_tokens,
            cached_write: usage.cache_creation_input_tokens,
        });
        end.cost = result.total_cost_usd.map(|amount| Cost {
            amount,
            currency: "USD".into(),
        });
        let mut models = result.model_usage.keys();
        end.model = match (models.next(), models.next()) {
            (Some(only), None) => only.clone(),
            _ => config_of(&self.st.head.agent_config).model,
        };
        let window = result.model_usage.get(&end.model);
        let (used, size) = (
            last_call.total(),
            window.map_or(0, |model| model.context_window),
        );
        end.context = (used > 0 && size > 0).then_some(chatlog::Context { used, size });
        let lifetime = last_call.cache_creation.lifetime();
        if lifetime > 0 && last_call.at > 0 {
            end.cache_expires_at = last_call.at + lifetime;
        }
        end.stop_reason = result.terminal_reason;
        end
    }
}
