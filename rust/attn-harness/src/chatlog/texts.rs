use attn_foundation::statemarker;

use super::{Chat, Data, Entry, Kept, Kind, NEWEST, Outcome, Read};
use crate::Error;

/// Tells which texts of one run are messages for the person, from every entry of the run that it heard.
#[derive(Clone, Debug, Default)]
pub struct Texts {
    /// Whether the chat is a bot's own. Every text is a message in any other chat.
    pub bots_own: bool,
    outcome: Outcome,
    card: bool,
    reacted: bool,
    newest: Option<Entry>,
    sent: Option<Entry>,
}

pub fn has_words(text: &str) -> bool {
    statemarker::has_other_words(text)
}

fn keep_newer(held: &mut Option<Entry>, entry: &Entry) {
    if entry.seq > held.as_ref().map_or(0, |held| held.seq) {
        *held = Some(entry.clone());
    }
}

pub(super) fn ended_at(entry: &Entry) -> i64 {
    match &*entry.data {
        Data::End(end) => end.at,
        _ => 0,
    }
}

impl Texts {
    pub fn of(bots_own: bool) -> Texts {
        Texts {
            bots_own,
            ..Texts::default()
        }
    }

    pub(crate) fn from_parts(
        bots_own: bool,
        outcome: Outcome,
        card: bool,
        reacted: bool,
        newest: Option<Entry>,
        sent: Option<Entry>,
    ) -> Texts {
        Texts {
            bots_own,
            outcome,
            card,
            reacted,
            newest,
            sent,
        }
    }

    pub fn hear(&mut self, entry: &Entry) {
        match &*entry.data {
            Data::End(end) => self.outcome.clone_from(&end.outcome),
            Data::User(said) => self.reacted |= !said.reaction.is_empty(),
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
        self.bots_own |= part.bots_own;
        if !part.outcome.is_empty() {
            self.outcome.clone_from(&part.outcome);
        }
        self.card |= part.card;
        self.reacted |= part.reacted;
        if let Some(newest) = &part.newest {
            keep_newer(&mut self.newest, newest);
        }
        if let Some(sent) = &part.sent {
            keep_newer(&mut self.sent, sent);
        }
    }

    /// The newest text of the run that is a message.
    pub fn newest(&self) -> Option<&Entry> {
        let answered_without_words = self.card || self.reacted;
        let sent_nothing =
            self.outcome == Outcome::ANSWERED && self.sent.is_none() && !answered_without_words;
        if self.outcome == Outcome::NO_REPLY {
            None
        } else if self.bots_own && !sent_nothing {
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
        } else if !self.bots_own {
            true
        } else if said.sent {
            has_words(&said.text)
        } else {
            self.newest().is_some_and(|newest| newest.seq == entry.seq)
        }
    }
}

impl Chat {
    pub(crate) async fn is_bots_own(&self) -> Result<bool, Error> {
        Ok(self.head().await?.desired.bot)
    }

    /// What the entries before that place tell of the texts of the run that is open there.
    pub async fn texts_before(&self, before: i64) -> Result<Texts, Error> {
        let mut texts = Texts::of(self.is_bots_own().await?);
        if !texts.bots_own {
            return Ok(texts);
        }
        let told = self.told_before(before).await?;
        for entry in &told.entries {
            texts.hear(entry);
        }
        Ok(texts)
    }

    async fn told_before(&self, before: i64) -> Result<Read, Error> {
        let side = self.side;
        let told = async move |kept: &mut Kept| {
            let run = kept.last_end(side, before);
            let told = [Kind::Assistant, Kind::Card, Kind::User];
            kept.between(side, run, before, &told).await
        };
        self.read(told).await
    }

    /// Whether the newest run ended after that time, in milliseconds, and answered the person with an emoji alone.
    pub async fn only_reacted_since(&self, at: i64) -> Result<bool, Error> {
        let Some(end) = self.first(self.last_end().await? - 1, Kind::End).await? else {
            return Ok(false);
        };
        let texts = self.texts_before(end.seq).await?;
        Ok(ended_at(&end) > at && texts.reacted && texts.sent.is_none() && !texts.card)
    }

    /// What the open run tells of its texts.
    pub async fn open_texts(&self) -> Result<Texts, Error> {
        self.texts_before(NEWEST).await
    }

    /// When the first run ended that shows a message sent at that time or later, in milliseconds. It finds that place in
    /// the log by halves, and then reads one run after another.
    pub async fn told_since(&self, at: i64) -> Result<Option<i64>, Error> {
        let (mut before, mut until) = (0, self.last_end().await?);
        while before < until {
            let middle = before + (until - before) / 2;
            match self.first(middle, Kind::End).await? {
                Some(end) if ended_at(&end) < at => before = end.seq,
                _ => until = middle,
            }
        }
        while let Some(end) = self.first(before, Kind::End).await? {
            let mut texts = Texts::of(self.is_bots_own().await?);
            for entry in &self.told_before(end.seq).await?.entries {
                texts.hear(entry);
            }
            texts.hear(&end);
            let message = texts.newest().map(|message| &*message.data);
            if matches!(message, Some(Data::Assistant(said)) if said.at >= at) {
                return Ok(Some(ended_at(&end)));
            }
            before = end.seq;
        }
        Ok(None)
    }

    /// What the whole run that the end ended tells of its texts.
    pub async fn texts_until(&self, end: &Entry) -> Result<Texts, Error> {
        let mut texts = self.texts_before(end.seq).await?;
        texts.hear(end);
        Ok(texts)
    }
}
