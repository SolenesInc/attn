use attn_foundation::{setting, statemarker};

use super::{Chat, Data, Entry, Kind, NEWEST, Outcome, name};
use crate::Error;

/// Tells which texts of one run are messages for the person, from every entry of the run that it heard. The other texts
/// with words fold in with the run's steps.
#[derive(Clone, Debug, Default)]
pub struct Texts {
    /// The run's bot_chat_shows. Empty reads as all.
    pub value: String,
    outcome: Outcome,
    card: bool,
    newest: Option<Entry>,
    sent: Option<Entry>,
}

pub fn has_words(text: &str) -> bool {
    !statemarker::strip(text).trim().is_empty()
}

fn keep_newer(held: &mut Option<Entry>, entry: &Entry) {
    if entry.seq > held.as_ref().map_or(0, |held| held.seq) {
        *held = Some(entry.clone());
    }
}

impl Texts {
    pub fn of(value: &str) -> Texts {
        Texts {
            value: value.into(),
            ..Texts::default()
        }
    }

    pub fn hear(&mut self, entry: &Entry) {
        match &*entry.data {
            Data::End(end) => {
                self.value.clone_from(&end.shows);
                self.outcome.clone_from(&end.outcome);
            }
            Data::Card(card) => self.card |= card.by_agent && !card.run.is_empty(),
            Data::Assistant(said) if has_words(&said.text) => {
                keep_newer(&mut self.newest, entry);
                if said.sent {
                    keep_newer(&mut self.sent, entry);
                }
            }
            _ => {}
        }
    }

    /// Adds what another part of the same run told.
    pub fn join(&mut self, part: &Texts) {
        if !part.value.is_empty() {
            self.value.clone_from(&part.value);
        }
        if !part.outcome.is_empty() {
            self.outcome.clone_from(&part.outcome);
        }
        self.card |= part.card;
        if let Some(newest) = &part.newest {
            keep_newer(&mut self.newest, newest);
        }
        if let Some(sent) = &part.sent {
            keep_newer(&mut self.sent, sent);
        }
    }

    pub fn folds(&self) -> bool {
        self.value == setting::BOT_CHAT_SHOWS_LAST || self.value == setting::BOT_CHAT_SHOWS_SENT
    }

    /// The newest text of a run that folds which is a message.
    pub fn newest(&self) -> Option<&Entry> {
        let sent_nothing = self.outcome == Outcome::ANSWERED && self.sent.is_none() && !self.card;
        if self.outcome == Outcome::NO_REPLY {
            None
        } else if self.value == setting::BOT_CHAT_SHOWS_SENT && !sent_nothing {
            self.sent.as_ref()
        } else {
            self.newest.as_ref()
        }
    }

    pub fn message(&self, entry: &Entry) -> bool {
        let Data::Assistant(said) = &*entry.data else {
            return false;
        };
        if self.outcome == Outcome::NO_REPLY {
            false
        } else if !self.folds() {
            true
        } else if self.value == setting::BOT_CHAT_SHOWS_SENT && said.sent {
            has_words(&said.text)
        } else {
            self.newest().is_some_and(|newest| newest.seq == entry.seq)
        }
    }
}

impl Chat {
    /// What the entries before that place tell of the texts of the run that is open there.
    pub async fn texts_before(&self, before: i64) -> Result<Texts, Error> {
        let ended = self
            .read_entries(
                "chat = ? AND seq >= ? AND kind = ? ORDER BY seq LIMIT 1",
                vec![before.into(), name(Kind::End)],
            )
            .await?;
        let mut texts = Texts::of(match ended.entries.first().map(|entry| &*entry.data) {
            Some(Data::End(end)) => &end.shows,
            _ => &ended.applied.shows,
        });
        if !texts.folds() {
            return Ok(texts);
        }
        let told = self
            .read_entries(
                "chat = ?1 AND seq < ?2 AND kind IN (?3, ?4) AND seq > COALESCE((SELECT seq FROM @entry WHERE chat = ?1 AND seq < ?2 AND kind = ?5 ORDER BY seq DESC LIMIT 1), 0) ORDER BY seq",
                vec![
                    before.into(),
                    name(Kind::Assistant),
                    name(Kind::Card),
                    name(Kind::End),
                ],
            )
            .await?;
        for entry in &told.entries {
            texts.hear(entry);
        }
        Ok(texts)
    }

    /// What the open run tells of its texts.
    pub async fn open_texts(&self) -> Result<Texts, Error> {
        self.texts_before(NEWEST).await
    }

    /// What the whole run that the end ended tells of its texts.
    pub async fn texts_until(&self, end: &Entry) -> Result<Texts, Error> {
        let mut texts = Texts::default();
        texts.hear(end);
        if texts.folds() {
            texts = self.texts_before(end.seq).await?;
            texts.hear(end);
        }
        Ok(texts)
    }
}
