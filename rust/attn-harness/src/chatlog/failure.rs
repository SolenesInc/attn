use std::fmt;

use attn_protocol::{ChatFailure, ChatFailureKind};
use attn_rt::gojson::is_default;
use serde::{Deserialize, Deserializer, Serialize};

use super::is_storage_failure;
use crate::Error;
use crate::error::cause;
use crate::harness::CHOOSE_MODEL;
use crate::names::{Named, known, names};

names! {
    /// Why an agent run or a chat task ended without success.
    pub enum FailureKind {
        SignedOut = "signed_out",
        KeyRefused = "key_refused",
        NoCredit = "no_credit",
        RateLimited = "rate_limited",
        Overloaded = "overloaded",
        ModelNotOffered = "model_not_offered",
        ContextFull = "context_full",
        AgentExited = "agent_exited",
        AgentSilent = "agent_silent",
        NotStarted = "not_started",
        AttnFailed = "attn_failed",
        StorageFailed = "storage_failed",
        SwitchFailed = "switch_failed",
        ModeFailed = "mode_failed",
        Unknown = "unknown",
    }

    /// What a person can do about a failure.
    pub enum FailureStep {
        SignIn = "sign_in",
        Connect = "connect",
        SwitchModel = "switch_model",
        ChooseModel = "choose_model",
        Compact = "compact",
        Install = "install",
        Retry = "retry",
        Details = "details",
    }
}

impl FailureKind {
    pub fn sentence(self) -> &'static str {
        match self {
            FailureKind::SignedOut => "The agent has no valid sign-in or key.",
            FailureKind::KeyRefused => "The provider refused the API key.",
            FailureKind::NoCredit => "The account has no credit left.",
            FailureKind::RateLimited => "The agent reached a usage limit.",
            FailureKind::Overloaded => "The provider is overloaded.",
            FailureKind::ModelNotOffered => "This model is not available.",
            FailureKind::ContextFull => "The conversation is too long for the model.",
            FailureKind::AgentExited => "The agent stopped before it answered.",
            FailureKind::AgentSilent => "The agent stopped responding.",
            FailureKind::NotStarted => "The agent did not start.",
            FailureKind::AttnFailed => "attn could not go on with this chat.",
            FailureKind::StorageFailed => "attn could not save this chat.",
            FailureKind::SwitchFailed => "Could not switch the model.",
            FailureKind::ModeFailed => "Could not change the mode.",
            FailureKind::Unknown => "Something went wrong.",
        }
    }

    pub fn steps(self) -> &'static [FailureStep] {
        match self {
            FailureKind::SignedOut => &[FailureStep::SignIn],
            FailureKind::KeyRefused | FailureKind::NoCredit => &[FailureStep::Connect],
            FailureKind::RateLimited => &[FailureStep::SwitchModel, FailureStep::Retry],
            FailureKind::Overloaded => &[FailureStep::ChooseModel, FailureStep::Retry],
            FailureKind::ModelNotOffered => &[FailureStep::ChooseModel],
            FailureKind::ContextFull => &[FailureStep::Compact],
            FailureKind::NotStarted => &[FailureStep::Install, FailureStep::Retry],
            FailureKind::SwitchFailed | FailureKind::ModeFailed => &[FailureStep::Details],
            FailureKind::AgentExited
            | FailureKind::AgentSilent
            | FailureKind::AttnFailed
            | FailureKind::StorageFailed
            | FailureKind::Unknown => &[FailureStep::Retry, FailureStep::Details],
        }
    }

    /// Whether this failure offers a fix of its own beyond retrying or reading details.
    pub fn has_own_fix(self) -> bool {
        match self {
            FailureKind::SignedOut
            | FailureKind::KeyRefused
            | FailureKind::NoCredit
            | FailureKind::RateLimited
            | FailureKind::Overloaded
            | FailureKind::ModelNotOffered
            | FailureKind::NotStarted => true,
            FailureKind::ContextFull
            | FailureKind::AgentExited
            | FailureKind::AgentSilent
            | FailureKind::AttnFailed
            | FailureKind::StorageFailed
            | FailureKind::SwitchFailed
            | FailureKind::ModeFailed
            | FailureKind::Unknown => false,
        }
    }
}

/// The record of a failure. Its sentence and next steps follow from its kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredFailure")]
pub struct Failure {
    #[serde(deserialize_with = "kind_or_unknown")]
    pub kind: FailureKind,
    /// What the agent or attn said, as it said it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub details: String,
    /// The model it happened with, by the id that the chat chose it by.
    #[serde(default, skip_serializing_if = "is_default")]
    pub model: String,
    /// The usage limit that was reached, as a person reads it.
    #[serde(default, skip_serializing_if = "is_default")]
    pub limit: String,
    /// When that limit resets, in seconds since the epoch.
    #[serde(default, skip_serializing_if = "is_default")]
    pub resets_at: i64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub no_model: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub not_sent: bool,
}

#[derive(Deserialize)]
struct StoredFailure {
    #[serde(deserialize_with = "kind_or_unknown")]
    kind: FailureKind,
    #[serde(default)]
    details: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    limit: String,
    #[serde(default)]
    resets_at: i64,
    #[serde(default)]
    no_model: Option<bool>,
    #[serde(default)]
    not_sent: bool,
}

fn infer_no_model(kind: FailureKind, details: &str, explicit: Option<bool>) -> bool {
    explicit.unwrap_or_else(|| kind == FailureKind::ModelNotOffered && details == CHOOSE_MODEL)
}

impl From<StoredFailure> for Failure {
    fn from(stored: StoredFailure) -> Failure {
        let no_model = infer_no_model(stored.kind, &stored.details, stored.no_model);
        Failure {
            kind: stored.kind,
            details: stored.details,
            model: stored.model,
            limit: stored.limit,
            resets_at: stored.resets_at,
            no_model,
            not_sent: stored.not_sent,
        }
    }
}

fn kind_or_unknown<'de, D: Deserializer<'de>>(from: D) -> Result<FailureKind, D::Error> {
    Ok(known(from)?.unwrap_or(FailureKind::Unknown))
}

impl Failure {
    pub fn new(kind: FailureKind, details: impl Into<String>) -> Failure {
        Failure {
            kind,
            details: details.into(),
            model: String::new(),
            limit: String::new(),
            resets_at: 0,
            no_model: false,
            not_sent: false,
        }
    }

    /// The failure that the error carries, or one of the kind with the error as its details.
    pub fn from_error(err: &Error, kind: FailureKind) -> Failure {
        if let Some(failure) = cause::<Failure>(&**err) {
            return Failure {
                details: err.to_string(),
                ..failure.clone()
            };
        }
        let kind = match is_storage_failure(err) {
            true => FailureKind::StorageFailed,
            false => kind,
        };
        Failure::new(kind, err.to_string())
    }

    /// Its details, or its sentence when it has none.
    pub fn said(&self) -> &str {
        match self.details.is_empty() {
            true => self.kind.sentence(),
            false => &self.details,
        }
    }

    /// Its sentence and then its details, for details that say nothing on their own.
    pub(super) fn explained(&self) -> String {
        match self.details.is_empty() {
            true => self.kind.sentence().into(),
            false => format!("{} {}", self.kind.sentence(), self.details),
        }
    }

    /// The failure that another daemon sent.
    pub fn of_wire(sent: ChatFailure) -> Failure {
        let kind = FailureKind::read(sent.kind.as_str()).unwrap_or(FailureKind::Unknown);
        let details = sent.details.unwrap_or_default();
        let no_model = infer_no_model(kind, &details, sent.no_model);
        Failure {
            kind,
            details,
            model: sent.model.unwrap_or_default(),
            limit: sent.limit.unwrap_or_default(),
            resets_at: sent.resets_at.unwrap_or_default(),
            no_model,
            not_sent: sent.not_sent.unwrap_or_default(),
        }
    }

    pub fn wire(&self) -> ChatFailure {
        let filled = |text: &String| Some(text.clone()).filter(|text| !text.is_empty());
        ChatFailure {
            kind: ChatFailureKind::from_wire(self.kind.as_str()),
            text: self.kind.sentence().into(),
            details: filled(&self.details),
            steps: (self.kind.steps().iter())
                .map(|step| step.as_str().into())
                .collect(),
            model: filled(&self.model),
            limit: filled(&self.limit),
            resets_at: Some(self.resets_at).filter(|at| *at != 0),
            no_model: self.no_model.then_some(true),
            not_sent: self.not_sent.then_some(true),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(self.said())
    }
}

impl std::error::Error for Failure {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_and_wire_failure_infer_no_model_when_field_is_absent() {
        let legacy: Failure = serde_json::from_str(&format!(
            r#"{{"kind":"model_not_offered","details":"{CHOOSE_MODEL}"}}"#
        ))
        .unwrap();
        assert!(legacy.no_model);
        assert_eq!(legacy.wire().no_model, Some(true));

        let other: Failure = serde_json::from_str(
            r#"{"kind":"model_not_offered","details":"model foo is not offered"}"#,
        )
        .unwrap();
        assert!(!other.no_model);
        assert_eq!(other.wire().no_model, None);

        let reworded: Failure = serde_json::from_str(
            r#"{"kind":"model_not_offered","details":"Pick any model","no_model":true}"#,
        )
        .unwrap();
        assert!(reworded.no_model);

        let wire_legacy = Failure::of_wire(ChatFailure {
            kind: ChatFailureKind::ModelNotOffered,
            text: String::new(),
            details: Some(CHOOSE_MODEL.into()),
            steps: Vec::new(),
            model: None,
            limit: None,
            resets_at: None,
            no_model: None,
            not_sent: None,
        });
        assert!(wire_legacy.no_model);

        let wire_reworded = Failure::of_wire(ChatFailure {
            kind: ChatFailureKind::ModelNotOffered,
            text: String::new(),
            details: Some("Pick any model".into()),
            steps: Vec::new(),
            model: None,
            limit: None,
            resets_at: None,
            no_model: Some(true),
            not_sent: None,
        });
        assert!(wire_reworded.no_model);
    }
}
