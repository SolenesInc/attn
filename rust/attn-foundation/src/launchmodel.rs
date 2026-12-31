//! The model that a session is asked for, and the exact one that attn launches it with.

use attn_protocol::{HarnessModel, ModelCapabilitySupport};
use attn_rt::golang::quote;
use serde::{Deserialize, Serialize};

/// What released attn saved for no model of one's own.
const SAVED_AS_UNSET: &str = "default";

/// The model that a request or a saved setting names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ModelChoice {
    Unset,
    Named(String),
}

impl ModelChoice {
    pub fn named(&self) -> Option<&str> {
        match self {
            ModelChoice::Unset => None,
            ModelChoice::Named(named) => Some(named),
        }
    }
}

impl From<&str> for ModelChoice {
    fn from(text: &str) -> ModelChoice {
        match text.trim() {
            "" | SAVED_AS_UNSET => ModelChoice::Unset,
            named => ModelChoice::Named(named.into()),
        }
    }
}

impl From<&Option<String>> for ModelChoice {
    fn from(text: &Option<String>) -> ModelChoice {
        text.as_deref().unwrap_or_default().into()
    }
}

/// One version of a model, by the id that its harness lists it by.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExactModel(String);

impl ExactModel {
    pub fn id(&self) -> &str {
        &self.0
    }
}

/// What a session launches with, and what is recorded of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum LaunchModel {
    Exact(ExactModel),
    /// The harness runs a model that it has not named yet.
    #[default]
    Unknown,
}

impl LaunchModel {
    /// The model of a session's record, or of what its harness reports in the catalog's words.
    pub fn recorded(id: &str) -> LaunchModel {
        match id.trim() {
            "" => LaunchModel::Unknown,
            id => LaunchModel::Exact(ExactModel(id.into())),
        }
    }

    /// Empty while it is unknown.
    pub fn id(&self) -> &str {
        match self {
            LaunchModel::Exact(model) => model.id(),
            LaunchModel::Unknown => "",
        }
    }

    pub fn is_unknown(&self) -> bool {
        *self == LaunchModel::Unknown
    }
}

impl From<String> for LaunchModel {
    fn from(id: String) -> LaunchModel {
        LaunchModel::recorded(&id)
    }
}

impl From<LaunchModel> for String {
    fn from(model: LaunchModel) -> String {
        model.id().into()
    }
}

/// Why no session starts with the model that was named.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotOffered {
    /// With the ids of those that are.
    Unlisted(Vec<String>),
    /// In the harness's words, which can be empty.
    NoAccess(String),
}

impl NotOffered {
    pub fn text(&self, harness: &str, kind: &str, model: &str) -> String {
        let model = quote(model);
        match self {
            NotOffered::Unlisted(offered) => format!(
                "{harness} offers no model {model} in a {kind}; pick one of {}",
                offered.join(", ")
            ),
            NotOffered::NoAccess(detail) if detail.is_empty() => {
                format!("{harness}'s model {model} cannot answer on this machine")
            }
            NotOffered::NoAccess(detail) => detail.clone(),
        }
    }
}

/// The one rule for what a launch runs. A harness that lists no model launches what was named.
pub fn resolve(choice: &ModelChoice, listed: &[HarnessModel]) -> Result<LaunchModel, NotOffered> {
    let named = match choice {
        ModelChoice::Unset => {
            let default = listed.iter().find(|model| model.default == Some(true));
            let default = default.map(|model| LaunchModel::recorded(&model.id));
            return Ok(default.unwrap_or_default());
        }
        ModelChoice::Named(named) => named,
    };
    let usable = |model: &&HarnessModel| model.access != ModelCapabilitySupport::Unsupported;
    match listed.iter().find(|model| model.id == *named) {
        Some(model) if !usable(&model) => Err(NotOffered::NoAccess(model.detail.clone())),
        None if !listed.is_empty() => {
            let offered = listed.iter().filter(usable);
            Err(NotOffered::Unlisted(
                offered.map(|model| model.id.clone()).collect(),
            ))
        }
        _ => Ok(LaunchModel::recorded(named)),
    }
}
