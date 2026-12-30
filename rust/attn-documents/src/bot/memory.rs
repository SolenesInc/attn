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

/// Each letter and digit in lower case with its place in the text. A sign inside a number or a word counts as part of it.
fn letters(text: &[char]) -> Vec<(char, usize)> {
    let at = |place: Option<usize>| place.and_then(|place| text.get(place)).copied();
    let mut letters = Vec::new();
    for (place, &c) in text.iter().enumerate() {
        let around = [at(place.checked_sub(1)), at(Some(place + 1))];
        let inside = |kind: fn(char) -> bool| around.iter().all(|c| c.is_some_and(kind));
        match c {
            _ if c.is_alphanumeric() => letters.extend(c.to_lowercase().map(|c| (c, place))),
            '.' | ',' if inside(|c| c.is_ascii_digit()) => letters.push((c, place)),
            '\'' | '’' if inside(char::is_alphabetic) => letters.push(('\'', place)),
            _ => {}
        }
    }
    letters
}

/// The words as the user wrote them, when they wrote these whole words. A bot copies them with other quotation marks,
/// spaces and line breaks. The lines that the user quotes with `>` are somebody else's.
pub fn words_of_user(written: &str, words: &str) -> Option<String> {
    let own = written.lines().filter(|line| !line.starts_with('>'));
    let own: Vec<char> = own.collect::<Vec<_>>().join("\n").chars().collect();
    let said = letters(&own);
    let words: Vec<char> = words.chars().collect();
    let sought: Vec<char> = letters(&words).into_iter().map(|(c, _)| c).collect();
    if sought.is_empty() {
        return None;
    }
    let cuts_a_word = |at: usize| at > 0 && at < said.len() && said[at].1 <= said[at - 1].1 + 1;
    let start = (0..said.len()).find(|&start| {
        let end = start + sought.len();
        said.get(start..end)
            .is_some_and(|part| part.iter().map(|(c, _)| c).eq(&sought))
            && !cuts_a_word(start)
            && !cuts_a_word(end)
    })?;
    let last = said[start + sought.len() - 1].1;
    let found: String = own[said[start].1..=last].iter().collect();
    Some(found.split_whitespace().collect::<Vec<_>>().join(" "))
}

fn said(version: &FactVersion, day_of: impl Fn(&str) -> String) -> String {
    match &version.quote {
        Some(quote) => format!("the user said “{}” on {}", quote.words, day_of(&quote.at)),
        None => format!("the user wrote this on {}", day_of(&version.saved_at)),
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

/// A current fact as the bot's agent reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FactLine {
    pub fact: i64,
    /// Its newest change.
    pub change: i64,
    pub line: String,
}

/// The current facts, by number.
pub fn fact_lines(memory: &Memory, day_of: impl Fn(&str) -> String) -> Vec<FactLine> {
    let lines = memory.iter().filter_map(|(&fact, versions)| {
        let change = versions.first()?.change;
        let line = fact_line(versions, &day_of)?;
        Some(FactLine { fact, change, line })
    });
    lines.collect()
}

/// The facts that changed last, as many as fit in so many characters, by number.
pub fn newest_that_fit(mut facts: Vec<FactLine>, chars: usize) -> Vec<FactLine> {
    facts.sort_by_key(|fact| std::cmp::Reverse(fact.change));
    let mut left = chars;
    let fits = facts.iter().take_while(|fact| {
        let rest = left.checked_sub(fact.line.chars().count());
        left = rest.unwrap_or_default();
        rest.is_some()
    });
    let kept = fits.count();
    facts.truncate(kept);
    facts.sort_by_key(|fact| fact.fact);
    facts
}

/// A fact in one line, as the bot's agent reads it, with the days that `day_of` gives. None for a removed one.
pub fn fact_line(versions: &[FactVersion], day_of: impl Fn(&str) -> String) -> Option<String> {
    let newest = versions.first().filter(|newest| !newest.removed)?;
    let mut line = format!(
        "{}. {} ({}",
        newest.fact,
        newest.text,
        said(newest, &day_of)
    );
    if let Some(before) = text_before(versions) {
        line += &format!("; before: {}", before.text);
    }
    line += ")";
    if let Some(doubt) = &newest.doubt {
        let (words, at) = (&doubt.words, day_of(&doubt.at));
        line += &format!(" Not sure: later the user said “{words}” on {at}.");
    }
    Some(line)
}
