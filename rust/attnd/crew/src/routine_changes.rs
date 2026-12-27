use attn_documents::bot::{Bot, Maker};
use attn_foundation::command::HandlerError;
use attn_foundation::textdiff;
use attn_foundation::textdiff::standing;
use attn_harness::chatlog::{CARD_ENTRY, Chat, Data};
use attn_rt::gojson;
use attn_store::AutomationVersion;
use attn_transcript::prompts::render_text;
use serde::Deserialize;

use crate::automation_states::trigger_words;
use crate::prelude::*;
use crate::routine_cards::{ROUTINE_CHANGE_CARDS, routine_change_cards_of};
use crate::routine_runs::TalkPart;
use crate::routines::spec_of;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const MADE: &str = "made";

/// A change of a routine as its card in the bot's chat tells it.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct PlacedChange {
    routine: i64,
    name: String,
    change: String,
    version: i64,
    by: String,
    reverted: bool,
    #[serde(skip)]
    seq: i64,
    #[serde(skip)]
    at: i64,
}

impl PlacedChange {
    fn is_by(&self, maker: Maker) -> bool {
        self.by == maker.as_str()
    }

    fn by_others(&self) -> bool {
        !self.is_by(Maker::Bot) && self.change != MADE
    }

    fn made_by_others(&self) -> bool {
        !self.is_by(Maker::Bot) && self.change == MADE
    }
}

type Values = Vec<(&'static str, String)>;

fn rendered(event: &str, values: &Values) -> String {
    let values: Vec<(&str, &str)> = values.iter().map(|(key, value)| (*key, &**value)).collect();
    render_text("automation", event, &values)
}

async fn placed_changes(bot_chat: &Chat, prefix: &str) -> Result<Vec<PlacedChange>, HandlerError> {
    let prefix = format!("{CARD_ENTRY}{prefix}");
    let placed = bot_chat.entries_with_prefix(&prefix).await?;
    let mut changes = Vec::new();
    for entry in placed.entries {
        if let Data::Card(card) = &*entry.data {
            changes.push(PlacedChange {
                seq: entry.seq,
                at: card.at,
                ..gojson::parse(card.subject.text().as_bytes())?
            });
        }
    }
    Ok(changes)
}

fn version_text(version: &AutomationVersion) -> String {
    if version.removed {
        return String::new();
    }
    let spec = spec_of(&version.spec_json);
    format!("{} · {}\n{}", spec.name, trigger_words(&spec), spec.prompt)
}

#[methods]
impl Daemon {
    pub(super) async fn others_changed_routine(
        &self,
        bot_chat: &Chat,
        routine: i64,
        since: i64,
    ) -> Result<TalkPart, HandlerError> {
        let cards = placed_changes(bot_chat, &routine_change_cards_of(routine)).await?;
        let others = cards
            .iter()
            .filter(|card| card.at > since && card.by_others());
        let others: Vec<&PlacedChange> = others.collect();
        let change = self.standing_change(&cards, &others).await?;
        let (Some(change), Some(newest)) = (change, others.last()) else {
            return Ok(TalkPart::default());
        };
        Ok(TalkPart {
            seq: newest.seq,
            text: rendered("routine-changed", &change),
        })
    }

    /// The notes on what others changed in the bot's routines after the entry `told` of its chat, one for each routine,
    /// and the entry of the newest change of any, 0 when there is none.
    pub(super) async fn others_changed_routines(
        &self,
        bot: &Bot,
        told: Option<i64>,
    ) -> Result<(Vec<String>, i64), HandlerError> {
        let chat = self.open_chat_log().await?.chat(&bot.session_id);
        let cards = placed_changes(&chat, ROUTINE_CHANGE_CARDS).await?;
        let newest = cards.last().map_or(0, |card| card.seq);
        let Some(told) = told else {
            return Ok((Vec::new(), newest));
        };
        let mut changed = Vec::new();
        for card in &cards {
            if card.seq > told && card.by_others() && !changed.contains(&card.routine) {
                changed.push(card.routine);
            }
        }
        let mut notes = Vec::new();
        for routine in changed {
            let own = cards.iter().filter(|card| card.routine == routine);
            let own: Vec<PlacedChange> = own.cloned().collect();
            notes.extend(self.routine_note(&own, told).await?);
        }
        Ok((notes, newest))
    }

    async fn routine_note(
        &self,
        cards: &[PlacedChange],
        told: i64,
    ) -> Result<Option<String>, HandlerError> {
        let mut untold: Vec<&PlacedChange> = cards.iter().filter(|card| card.seq > told).collect();
        if let Some(made) = untold.iter().position(|card| card.made_by_others()) {
            untold.drain(..made);
            let Some(known) = untold.iter().position(|card| card.is_by(Maker::Bot)) else {
                return Ok(None);
            };
            untold.drain(..known);
        }
        untold.retain(|card| card.by_others());
        let Some(mut change) = self.standing_change(cards, &untold).await? else {
            return Ok(None);
        };
        let name = cards.last().map(|card| card.name.clone());
        change.push(("definition", name.unwrap_or_default()));
        Ok(Some(rendered("routine-note", &change)))
    }

    /// What the changes by others did to a routine that still holds, or None for nothing. `cards` are all the changes of
    /// the routine.
    async fn standing_change(
        &self,
        cards: &[PlacedChange],
        others: &[&PlacedChange],
    ) -> Result<Option<Values>, HandlerError> {
        let Some(earliest) = others.first() else {
            return Ok(None);
        };
        let mut oldest_first = self.store.automation_versions(earliest.routine).await?;
        oldest_first.reverse();
        let author = |version: &AutomationVersion| {
            let by = |card: &&PlacedChange| card.version == version.revision;
            cards.iter().rev().find(by)
        };
        let own =
            |version: &AutomationVersion| author(version).is_none_or(|card| card.is_by(Maker::Bot));
        if oldest_first
            .last()
            .is_some_and(|newest| newest.removed && own(newest))
        {
            return Ok(None);
        }
        let first = oldest_first
            .iter()
            .position(|version| version.revision == earliest.version);
        let Some(before) = first.and_then(|first| first.checked_sub(1)) else {
            return Ok(Some(vec![("something_removed", true.to_string())]));
        };
        let known = &oldest_first[before..];
        let texts: Vec<String> = known.iter().map(version_text).collect();
        let versions = known.iter().zip(&texts);
        let versions: Vec<textdiff::Version> = versions
            .map(|(version, text)| textdiff::Version {
                text,
                own: own(version),
            })
            .collect();
        let (removed, added) = standing(&versions);
        if removed.is_empty() && added.is_empty() {
            return Ok(None);
        }
        let reverts_the_bots = others.len() == 1
            && earliest.reverted
            && earliest.is_by(Maker::User)
            && author(&known[0]).is_some_and(|card| card.is_by(Maker::Bot));
        Ok(Some(vec![
            ("reverted", reverts_the_bots.to_string()),
            ("removed", removed.join("\n")),
            ("added", added.join("\n")),
            ("something_removed", (!removed.is_empty()).to_string()),
        ]))
    }
}
