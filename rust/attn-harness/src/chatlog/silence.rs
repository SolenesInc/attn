use std::collections::HashSet;
use std::sync::Arc;

use super::texts::ended_at;
use super::{Card, Chat, Data, Entry, NoticeEvent, Outcome, has_words};
use crate::Error;

const LAST_SAID_PAGE: i64 = 64;

/// Starts the id of a card's entry. The card's key follows, when it has one.
pub const CARD_ENTRY: &str = "card/";

/// Starts the id of the entry of an input that an agent took. The input's id follows.
pub const HANDED_ENTRY: &str = "u/";

/// Starts the id of an input that continues a run which ended short of an answer. The id of that end's entry follows.
pub const CONTINUING_INPUT: &str = "continue/";

/// What a run has said so far to the person.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Speech {
    begun: bool,
    continued: bool,
    by_attn: bool,
    held: bool,
    hidden: bool,
    pub(super) wrote: bool,
    words: bool,
}

impl Speech {
    pub(super) fn begun(wrote: bool) -> Speech {
        Speech {
            begun: true,
            wrote,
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
        if let Data::Notice(notice) = data
            && notice.event == NoticeEvent::HIDDEN
        {
            self.hidden = true;
        }
        if !data.in_run() {
            return;
        }
        if !self.begun {
            let attns = matches!(data, Data::Attn(_));
            self.held = matches!(data, Data::Attn(handed) if handed.held);
            self.begun = true;
            self.by_attn = attns && (self.by_attn || !self.continued);
        }
        match data {
            Data::User(_) => self.wrote = true,
            Data::Assistant(said) => self.words |= !said.text.trim().is_empty(),
            _ => {}
        }
    }

    pub(crate) fn hear_meta(&mut self, meta: &super::EntryMeta) {
        if let super::EntryMeta::Notice(notice) = meta
            && notice.event == NoticeEvent::CONTINUED
            && !self.begun
        {
            self.continued = true;
            self.by_attn = notice.by_attn;
        }
        if let super::EntryMeta::Notice(notice) = meta
            && notice.event == NoticeEvent::HIDDEN
        {
            self.hidden = true;
        }
        let in_run = matches!(
            meta,
            super::EntryMeta::User(_)
                | super::EntryMeta::Attn { .. }
                | super::EntryMeta::Assistant { .. }
                | super::EntryMeta::Reasoning { .. }
                | super::EntryMeta::Call { .. }
        );
        if !in_run {
            return;
        }
        if !self.begun {
            let attns = matches!(meta, super::EntryMeta::Attn { .. });
            self.held = matches!(meta, super::EntryMeta::Attn { held: true, .. });
            self.begun = true;
            self.by_attn = attns && (self.by_attn || !self.continued);
        }
        match meta {
            super::EntryMeta::User(_) => self.wrote = true,
            super::EntryMeta::Assistant {
                has_trim_words: true,
                ..
            } => self.words = true,
            _ => {}
        }
    }

    /// Holds for a run that attn's input started, and for one that continues such a run.
    pub fn by_attn(&self) -> bool {
        self.begun && self.by_attn
    }

    /// Holds while the person may still never read what the open run said.
    pub fn holds_words(&self) -> bool {
        self.by_attn() && !self.wrote && (self.held || !self.words)
    }

    /// Holds while the open run shows nothing. A run that the person continued shows from its start.
    pub fn waits(&self) -> bool {
        self.holds_words() && !self.continued
    }

    /// Holds while the open run has said nothing and a screen does not show that it works. A held run shows that it works.
    pub fn unseen(&self) -> bool {
        self.waits() && !self.held
    }

    pub(super) fn silent(&self) -> bool {
        self.by_attn() && !self.wrote && (self.hidden || !self.words)
    }
}

/// What a chat said to the person after a time.
#[derive(Debug, Default)]
pub struct Said {
    /// Newest first.
    pub entries: Vec<Entry>,
    /// The seq of the newest end that was read. No message before it is added or changes.
    pub newest_end: Option<i64>,
    /// The end that the reader had read before was found, so `entries` holds only what came after it.
    pub joined: bool,
}

impl Chat {
    /// The newest entry with words for the person: a text that is a message, or a card whose key speaks. A run that
    /// showed nothing has neither.
    pub async fn last_said(&self, speaks: impl Fn(&str) -> bool) -> Result<Option<Entry>, Error> {
        let said = self.said(i64::MIN, None, 1, speaks).await?;
        Ok(said.entries.into_iter().next())
    }

    /// The entries with words for the person that were said after that time in milliseconds, read back to the end that
    /// has the seq `read_to`, when the chat still has it.
    pub async fn said_since(
        &self,
        at: i64,
        read_to: Option<i64>,
        speaks: impl Fn(&str) -> bool,
    ) -> Result<Said, Error> {
        self.said(at, read_to, usize::MAX, speaks).await
    }

    async fn said(
        &self,
        since: i64,
        read_to: Option<i64>,
        most: usize,
        speaks: impl Fn(&str) -> bool,
    ) -> Result<Said, Error> {
        let mut found = Said::default();
        let mut held = self.speech().await?.holds_words();
        let mut texts = self.open_texts().await?;
        let mut before = 0;
        loop {
            let read = self.page(before, LAST_SAID_PAGE).await?;
            let Some(oldest) = read.entries.first() else {
                return Ok(found);
            };
            before = oldest.seq;
            for entry in read.entries.into_iter().rev() {
                let says = match &*entry.data {
                    Data::End(_) if Some(entry.seq) == read_to => {
                        found.joined = true;
                        return Ok(found);
                    }
                    Data::End(_) if ended_at(&entry) <= since => return Ok(found),
                    Data::End(_) => {
                        found.newest_end.get_or_insert(entry.seq);
                        held = false;
                        texts = self.texts_until(&entry).await?;
                        false
                    }
                    Data::Card(card) => {
                        card.at > since
                            && speaks(entry.id.strip_prefix(CARD_ENTRY).unwrap_or(&entry.id))
                    }
                    Data::Assistant(said) => {
                        said.at > since && !held && has_words(&said.text) && texts.message(&entry)
                    }
                    _ => false,
                };
                if says {
                    found.entries.push(entry);
                    if found.entries.len() == most {
                        return Ok(found);
                    }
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
