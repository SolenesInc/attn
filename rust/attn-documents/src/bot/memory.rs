use std::collections::BTreeMap;

use super::Maker;

/// Words of the user in the bot's chat, and when they wrote them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Quote {
    pub words: String,
    pub at: String,
}

/// What a fact in a bot's memory says after one of its changes. attn keeps every version.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FactVersion {
    /// The number of the fact in the bot's memory, which it keeps through every change.
    pub fact: i64,
    pub version: i64,
    /// One more with each change of any fact of the bot.
    pub change: i64,
    pub text: String,
    /// The words that the fact rests on. None when the user wrote the fact itself.
    pub quote: Option<Quote>,
    /// Later words of the user that may make the fact wrong.
    pub doubt: Option<Quote>,
    pub removed: bool,
    pub restored_from: Option<i64>,
    pub made_by: Option<Maker>,
    /// The session that made the change, empty for the user.
    pub made_in: String,
    pub saved_at: String,
}

impl FactVersion {
    /// Whether both say the same, whoever made them.
    pub fn says_as(&self, other: &FactVersion) -> bool {
        let says = |of: &FactVersion| (of.text.clone(), of.doubt.clone(), of.removed);
        says(self) == says(other)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FactChange {
    Made,
    Changed,
    Doubted,
    Settled,
    Removed,
    Restored,
}

impl FactChange {
    pub fn between(before: Option<&FactVersion>, after: &FactVersion) -> FactChange {
        let Some(before) = before else {
            return FactChange::Made;
        };
        if after.removed {
            FactChange::Removed
        } else if after.restored_from.is_some() {
            FactChange::Restored
        } else if after.doubt.is_some() && after.doubt != before.doubt {
            FactChange::Doubted
        } else if before.doubt.is_some() && after.text == before.text {
            FactChange::Settled
        } else {
            FactChange::Changed
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            FactChange::Made => "made",
            FactChange::Changed => "changed",
            FactChange::Doubted => "doubted",
            FactChange::Settled => "settled",
            FactChange::Removed => "removed",
            FactChange::Restored => "restored",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            FactChange::Made => "Remembered",
            FactChange::Changed => "Changed in memory",
            FactChange::Doubted => "Not sure",
            FactChange::Settled => "Still right",
            FactChange::Removed => "Removed from memory",
            FactChange::Restored => "Restored in memory",
        }
    }
}

/// Every version of each fact by its number, the newest first.
pub type Memory = BTreeMap<i64, Vec<FactVersion>>;

pub fn memory_of(versions: Vec<FactVersion>) -> Memory {
    let mut memory = Memory::new();
    for version in versions {
        memory.entry(version.fact).or_default().push(version);
    }
    for versions in memory.values_mut() {
        versions.sort_by_key(|version| std::cmp::Reverse(version.version));
    }
    memory
}

fn letters(text: &str) -> String {
    let letters = text.chars().filter(|c| c.is_alphanumeric());
    letters.flat_map(char::to_lowercase).collect()
}

/// Whether the words are in what the user wrote. A bot copies them with other quotation marks, spaces and line breaks.
pub fn holds_words(written: &str, words: &str) -> bool {
    let words = words.trim();
    if words.is_empty() {
        return false;
    }
    let sought = letters(words);
    written.contains(words) || !sought.is_empty() && letters(written).contains(&sought)
}

fn day(at: &str) -> &str {
    at.get(..10).unwrap_or(at)
}

fn said(version: &FactVersion) -> String {
    match &version.quote {
        Some(quote) => format!("the user said “{}” on {}", quote.words, day(&quote.at)),
        None => format!("the user wrote this on {}", day(&version.saved_at)),
    }
}

/// The text that a fact had before its newest one, without what a revert took back.
fn text_before(versions: &[FactVersion]) -> Option<&FactVersion> {
    let newest = versions.first()?;
    let mut at = newest;
    while at.text == newest.text {
        let before = at.restored_from.unwrap_or(at.version - 1);
        at = versions.iter().find(|version| version.version == before)?;
    }
    Some(at)
}

/// A fact in one line, as the bot's agent reads it. None for a removed one.
pub fn fact_line(versions: &[FactVersion]) -> Option<String> {
    let newest = versions.first().filter(|newest| !newest.removed)?;
    let mut line = format!("{}. {} ({}", newest.fact, newest.text, said(newest));
    if let Some(before) = text_before(versions) {
        line += &format!("; before: {}", before.text);
    }
    line += ")";
    if let Some(doubt) = &newest.doubt {
        let (words, at) = (&doubt.words, day(&doubt.at));
        line += &format!(" Not sure: later the user said “{words}” on {at}.");
    }
    Some(line)
}
