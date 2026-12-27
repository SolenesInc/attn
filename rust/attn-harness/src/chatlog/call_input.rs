use serde::{Deserialize, Serialize};

use crate::RawJson;

/// What an agent passed to a call, in its own words. The code for its protocol in attn-chats reads them, and fills the
/// other fields of the call from them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CallInput(RawJson);

impl CallInput {
    /// The text is JSON, or empty.
    pub fn new(text: impl Into<String>) -> CallInput {
        CallInput(RawJson::new(text))
    }

    pub fn in_words_of_agent(&self) -> &str {
        self.0.text()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
