use serde::{Deserialize, Serialize};

use super::{Author, Document, Splice, does_not_fit, fits, moved};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SuggestionState {
    Pending,
    Ready,
    Failed,
    Stale,
    #[serde(untagged)]
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SuggestionMode {
    Replace,
    InsertAfter,
    #[serde(untagged)]
    Other(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suggestion {
    pub id: String,
    pub edit: String,
    pub author: Author,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub action: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ask: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub start: i64,
    pub end: i64,
    #[serde(default)]
    pub asked: String,
    pub state: SuggestionState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    pub mode: SuggestionMode,
}

impl Document {
    pub fn suggest(&mut self, suggestion: Suggestion) -> Result<(), String> {
        if suggestion.id.is_empty() || suggestion.edit.is_empty() {
            return Err("a suggestion needs an id and an edit".to_owned());
        }
        let (start, end) = (suggestion.start, suggestion.end);
        let text = &self.fragment.text;
        if !fits(text, start, end) {
            return Err(does_not_fit("suggestion", &suggestion.id, start, end, text));
        }
        let same = |old: &&mut Suggestion| old.id == suggestion.id;
        match self.suggestions.iter_mut().find(same) {
            Some(old) => *old = suggestion,
            None => self.suggestions.push(suggestion),
        }
        Ok(())
    }

    pub fn dismiss(&mut self, id: &str) {
        self.suggestions.retain(|suggestion| suggestion.id != id);
    }

    pub fn suggestion(&self, id: &str) -> Option<&Suggestion> {
        self.suggestions
            .iter()
            .find(|suggestion| suggestion.id == id)
    }
}

impl Suggestion {
    pub fn go_through(&mut self, splices: &[Splice]) {
        for splice in splices {
            let changed;
            (self.start, self.end, changed) = moved(self.start, self.end, splice);
            let open = matches!(
                self.state,
                SuggestionState::Pending | SuggestionState::Ready
            );
            if changed && open {
                self.state = SuggestionState::Stale;
            }
        }
    }
}
