use attn_harness::chatlog::{Assistant, Data, Reasoning};
use serde::{Deserialize, Serialize};

/// Who an agent says words to: the person, or itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Words {
    Assistant,
    Reasoning,
}

impl Words {
    pub fn entry(self, text: &str, at: i64) -> Data {
        let text = text.into();
        match self {
            Words::Assistant => Data::Assistant(Assistant {
                text,
                at,
                ..Assistant::default()
            }),
            Words::Reasoning => Data::Reasoning(Reasoning { text, at }),
        }
    }

    /// Whether the entry holds words of this kind.
    pub fn is_kind_of(self, entry: &Data) -> bool {
        match self {
            Words::Assistant => matches!(entry, Data::Assistant(_)),
            Words::Reasoning => matches!(entry, Data::Reasoning(_)),
        }
    }
}
