use std::time::SystemTime;

use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{Connection, ToSql, params, params_from_iter};

use crate::bus::append;
use crate::error::Result;
use crate::sql::{Row, Sql};
use crate::store::Store;

/// What one bot wrote to another. The messages of an exchange are between the same two bots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BotMessage {
    pub id: String,
    pub profile_id: String,
    /// The id of the exchange's first message.
    pub exchange: String,
    pub from: String,
    pub from_name: String,
    pub to: String,
    pub to_name: String,
    pub text: String,
    pub answer_wanted: bool,
    /// The turn of the writer that sent it, empty when no turn did.
    pub turn: String,
    pub sent_at: String,
    /// Why the reader could not start for it, until it has read it.
    pub not_started: String,
    /// The newest ask that the reader opened in the turn that got it.
    pub ask: String,
}

/// What a bot sent another a short while ago.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BotMessageCounts {
    pub is_repeated: bool,
    pub sent: usize,
}

const COLUMNS: &str = "id, profile_id, exchange_id, from_bot, from_name, to_bot, to_name, text, answer_wanted, turn, sent_at, not_started, ask_id";

fn message(row: &Row) -> rusqlite::Result<BotMessage> {
    Ok(BotMessage {
        id: row.get(0)?,
        profile_id: row.get(1)?,
        exchange: row.get(2)?,
        from: row.get(3)?,
        from_name: row.get(4)?,
        to: row.get(5)?,
        to_name: row.get(6)?,
        text: row.get(7)?,
        answer_wanted: row.get(8)?,
        turn: row.get(9)?,
        sent_at: row.get(10)?,
        not_started: row.get(11)?,
        ask: row.get(12)?,
    })
}

/// Drops the exchanges that no bot is left of, and what a removed bot has not read.
pub(crate) fn forget_messages_of_removed_bots(tx: &Connection) -> Result<()> {
    tx.exec(
        "DELETE FROM bot_messages WHERE from_bot NOT IN (SELECT id FROM bots) AND to_bot NOT IN (SELECT id FROM bots)",
        [],
    )?;
    tx.exec(
        "UPDATE bot_messages SET read_at = sent_at WHERE read_at = '' AND to_bot NOT IN (SELECT id FROM bots)",
        [],
    )?;
    Ok(())
}

impl Store {
    async fn bot_messages_where(
        &self,
        condition: &'static str,
        args: Vec<String>,
    ) -> Result<Vec<BotMessage>> {
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT {COLUMNS} FROM bot_messages WHERE {condition} ORDER BY sent_at, rowid"
                );
                let args: Vec<&dyn ToSql> = args.iter().map(|arg| arg as &dyn ToSql).collect();
                Ok(files.home().all(&query, params_from_iter(args), message)?)
            })
            .await
    }

    async fn change_bot_messages(
        &self,
        query: &'static str,
        args: Vec<String>,
        facts: Vec<Event>,
    ) -> Result<bool> {
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                if tx.exec(query, params_from_iter(args))? == 0 {
                    return Ok(false);
                }
                append(&tx, &facts, files.store.clock.wall())?;
                tx.commit()?;
                Ok(true)
            })
            .await
    }

    pub async fn bot_message(&self, id: &str) -> Result<Option<BotMessage>> {
        let found = self.bot_messages_where("id = ?", vec![id.into()]).await?;
        Ok(found.into_iter().next())
    }

    /// Those that their readers have still to read, in every profile.
    pub async fn unread_bot_messages(&self) -> Result<Vec<BotMessage>> {
        self.bot_messages_where("read_at = ''", Vec::new()).await
    }

    /// The first messages of the exchanges that the bot began and that its own chat does not show yet.
    pub async fn unplaced_bot_messages(&self, from: &str) -> Result<Vec<BotMessage>> {
        self.bot_messages_where("in_writers_chat = 0 AND from_bot = ?", vec![from.into()])
            .await
    }

    /// The first of the exchanges that a bot began in the same turn as this one and that want an answer. An exchange that
    /// wants none is on its own.
    pub async fn first_begun_with(&self, first: &BotMessage) -> Result<String> {
        if first.turn.is_empty() || !first.answer_wanted {
            return Ok(first.id.clone());
        }
        let begun = "id = exchange_id AND answer_wanted AND from_bot = ? AND turn = ?";
        let args = vec![first.from.clone(), first.turn.clone()];
        let begun = self.bot_messages_where(begun, args).await?;
        Ok(begun
            .first()
            .map_or_else(|| first.id.clone(), |begun| begun.id.clone()))
    }

    pub async fn count_bot_messages(
        &self,
        from: &str,
        to: &str,
        text: &str,
        repeated_since: SystemTime,
        sent_since: SystemTime,
    ) -> Result<BotMessageCounts> {
        let (from, to, text) = (from.to_string(), to.to_string(), text.to_string());
        self.0
            .read(move |files| {
                Ok(files.home().one(
                    "SELECT EXISTS (SELECT 1 FROM bot_messages WHERE from_bot = ?1 AND to_bot = ?2 AND text = ?3 AND sent_at >= ?4),
		(SELECT COUNT(*) FROM bot_messages WHERE from_bot = ?1 AND to_bot = ?2 AND sent_at >= ?5)",
                    params![
                        from,
                        to,
                        text,
                        golang::sortable(repeated_since),
                        golang::sortable(sent_since)
                    ],
                    |row| {
                        Ok(BotMessageCounts {
                            is_repeated: row.get(0)?,
                            sent: row.get::<i64>(1)? as usize,
                        })
                    },
                )?)
            })
            .await
    }

    /// A question that begins an exchange joins the one that the same bot began with a question to the same bot in the
    /// same turn.
    pub async fn add_bot_message(
        &self,
        mut added: BotMessage,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<()> {
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                if added.id == added.exchange && added.answer_wanted && !added.turn.is_empty() {
                    let begun = "SELECT id FROM bot_messages WHERE id = exchange_id AND answer_wanted AND from_bot = ? AND to_bot = ? AND turn = ?";
                    let of_turn = params![added.from, added.to, added.turn];
                    let begun: Vec<String> = tx.all(begun, of_turn, |row| row.get(0))?;
                    added.exchange = begun.into_iter().next().unwrap_or(added.exchange);
                }
                let begins = added.id == added.exchange;
                tx.exec(
                    "INSERT INTO bot_messages (id, profile_id, exchange_id, from_bot, from_name, to_bot, to_name, text, answer_wanted, turn, sent_at, in_writers_chat) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    params![
                        added.id,
                        added.profile_id,
                        added.exchange,
                        added.from,
                        added.from_name,
                        added.to,
                        added.to_name,
                        added.text,
                        added.answer_wanted,
                        added.turn,
                        golang::sortable(at),
                        !begins
                    ],
                )?;
                append(&tx, &facts, files.store.clock.wall())?;
                Ok(tx.commit()?)
            })
            .await
    }

    pub async fn bot_message_placed(&self, id: &str) -> Result<()> {
        let query = "UPDATE bot_messages SET in_writers_chat = 1 WHERE id = ?";
        self.change_bot_messages(query, vec![id.into()], Vec::new())
            .await?;
        Ok(())
    }

    /// False when it was said already.
    pub async fn bot_message_not_started(
        &self,
        id: &str,
        why: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let query = "UPDATE bot_messages SET not_started = ?1 WHERE id = ?2 AND not_started != ?1 AND read_at = ''";
        self.change_bot_messages(query, vec![why.into(), id.into()], facts)
            .await
    }

    pub async fn bot_message_read(
        &self,
        id: &str,
        at: SystemTime,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let query =
            "UPDATE bot_messages SET read_at = ?, not_started = '' WHERE id = ? AND read_at = ''";
        self.change_bot_messages(query, vec![golang::sortable(at), id.into()], facts)
            .await
    }

    pub async fn bot_message_asked_about(
        &self,
        id: &str,
        ask: &str,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let query = "UPDATE bot_messages SET ask_id = ? WHERE id = ?";
        self.change_bot_messages(query, vec![ask.into(), id.into()], facts)
            .await
    }

    /// The exchange of each id, with those that the same bot began in the same turn when they want an answer.
    pub async fn bot_exchanges(
        &self,
        profile: &str,
        ids: &[String],
    ) -> Result<Vec<Vec<BotMessage>>> {
        let (profile, ids) = (profile.to_string(), golang::json(&ids)?);
        self.0
            .read(move |files| {
                let named = "SELECT id, from_bot, turn, answer_wanted FROM bot_messages WHERE id = exchange_id AND profile_id = ?1 AND id IN (SELECT value FROM json_each(?2))";
                let query = format!(
                    "WITH named AS ({named}) SELECT {COLUMNS} FROM bot_messages WHERE profile_id = ?1 AND exchange_id IN (
		SELECT id FROM named UNION SELECT m.id FROM bot_messages m JOIN named n ON m.from_bot = n.from_bot AND m.turn = n.turn
		WHERE m.id = m.exchange_id AND m.answer_wanted AND n.answer_wanted AND n.turn != '') ORDER BY sent_at, rowid"
                );
                let messages = files.home().all(&query, params![profile, ids], message)?;
                let mut exchanges: Vec<Vec<BotMessage>> = Vec::new();
                for message in messages {
                    let known = exchanges
                        .iter_mut()
                        .find(|known| known[0].exchange == message.exchange);
                    match known {
                        Some(known) => known.push(message),
                        None => exchanges.push(vec![message]),
                    }
                }
                Ok(exchanges)
            })
            .await
    }
}
