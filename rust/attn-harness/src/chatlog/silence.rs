use std::collections::HashSet;
use std::sync::Arc;

use attn_foundation::statemarker;

use super::{Card, Chat, Data, Entry, NoticeEvent, Outcome};
use crate::Error;

const LAST_SAID_PAGE: i64 = 64;

/// Starts the id of a card's entry. The card's key follows, when it has one.
pub const CARD_ENTRY: &str = "card/";

/// Starts the id of the entry of an input that an agent took. The input's id follows.
pub const HANDED_ENTRY: &str = "u/";

/// What an agent writes, and nothing else, when attn's input needs nothing from the person.
pub const NO_REPLY_TEXT: &str = "NO_REPLY";

/// What a run has said so far to the person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Speech {
    begun: bool,
    continued: bool,
    by_attn: bool,
    shows: bool,
    words: bool,
}

impl Speech {
    pub(super) fn begun() -> Speech {
        Speech {
            begun: true,
            ..Speech::default()
        }
    }

    pub fn hear(&mut self, data: &Data) {
        if let Data::Notice(notice) = data
            && notice.event == NoticeEvent::CONTINUED
            && !self.begun
        {
            self.continued = true;
            self.by_attn = notice.by_attn;
        }
        if !data.in_run() {
            return;
        }
        if !self.begun {
            let attns = matches!(data, Data::Attn(_));
            self.begun = true;
            self.by_attn = attns && (self.by_attn || !self.continued);
        }
        match data {
            Data::User(_) => self.shows = true,
            Data::Assistant(said) => {
                let said = said.text.trim();
                self.shows |= !NO_REPLY_TEXT.starts_with(said);
                self.words |= !said.is_empty() && said != NO_REPLY_TEXT;
            }
            _ => {}
        }
    }

    /// Holds for a run that attn's input started, and for one that continues such a run.
    pub fn by_attn(&self) -> bool {
        self.begun && self.by_attn
    }

    /// Holds while all the open run said could still become NO_REPLY_TEXT.
    pub fn holds_words(&self) -> bool {
        self.by_attn() && !self.shows
    }

    /// Holds while the open run shows nothing. A run that the person continued shows from its start.
    pub fn waits(&self) -> bool {
        self.holds_words() && !self.continued
    }

    pub(super) fn silent(&self) -> bool {
        self.holds_words() && !self.words
    }
}

impl Chat {
    /// The newest entry with words for the person: a reply, or a card whose key speaks. A run that showed nothing has no
    /// reply.
    pub async fn last_said(&self, speaks: impl Fn(&str) -> bool) -> Result<Option<Entry>, Error> {
        let mut silent = self.speech().await?.holds_words();
        let mut before = 0;
        loop {
            let read = self.page(before, LAST_SAID_PAGE).await?;
            let Some(oldest) = read.entries.first() else {
                return Ok(None);
            };
            before = oldest.seq;
            for entry in read.entries.into_iter().rev() {
                let says = match &*entry.data {
                    Data::End(end) => {
                        silent = end.outcome == Outcome::NO_REPLY;
                        false
                    }
                    Data::Card(_) => speaks(entry.id.strip_prefix(CARD_ENTRY).unwrap_or(&entry.id)),
                    Data::Assistant(said) => {
                        !silent && !statemarker::strip(&said.text).trim().is_empty()
                    }
                    _ => false,
                };
                if says {
                    return Ok(Some(entry));
                }
            }
        }
    }
}

/// A run's entries that a person sees while the run shows nothing: cards, notices, and calls that wait for an answer with
/// the calls that started their subagents.
pub fn shown(run: &[Entry]) -> Vec<Entry> {
    let mut asked = HashSet::new();
    let mut shown = Vec::new();
    for entry in run.iter().rev() {
        let mut entry = entry.clone();
        match &*entry.data {
            Data::Card(card) => {
                let card = Card {
                    run: String::new(),
                    ..card.clone()
                };
                entry.data = Arc::new(Data::Card(card));
            }
            Data::Notice(_) => {}
            Data::Call(call) => {
                if !call.waits() && !asked.contains(&entry.id) {
                    continue;
                }
                asked.insert(call.parent.clone());
            }
            _ => continue,
        }
        shown.push(entry);
    }
    shown.reverse();
    shown
}

/// Leaves of each run that ended with no reply only what shown keeps. The entries may start inside a run, and the answer
/// tells too whether one that did was silent.
pub fn without_silent_runs(entries: &[Entry]) -> (Vec<Entry>, bool) {
    let mut kept = Vec::with_capacity(entries.len());
    let (mut run, mut first_was_silent) = (0, false);
    for (i, entry) in entries.iter().enumerate() {
        let Data::End(end) = &*entry.data else {
            continue;
        };
        let ended = &entries[run..=i];
        if end.outcome == Outcome::NO_REPLY {
            kept.extend(shown(ended));
            first_was_silent |= run == 0;
        } else {
            kept.extend_from_slice(ended);
        }
        run = i + 1;
    }
    kept.extend_from_slice(&entries[run..]);
    (kept, first_was_silent)
}
