use std::time::SystemTime;

use attn_documents::bot::{
    Bot, DESCRIPTION, INSTRUCTIONS, Line, Maker, Mention, Version, change_title,
};
use attn_foundation::protocol;
use attn_protocol::{BotLineMention, SessionID};
use attn_rt::bus::Event;
use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, ToSql, params, params_from_iter};

use crate::bot_messages::forget_messages_of_removed_bots;
use crate::bot_versions::delete_bot_versions;
use crate::bot_versions::{bot_text, save_bot_text};
use crate::bus::{append, append_facts_for_ids};
use crate::error::{Doing, Kind, Result, StoreError};
use crate::sql::{Row, Sql};
use crate::store::Store;
use attn_protocol::Session;

/// What a bot is given anew. None keeps what it has.
#[derive(Debug, Clone, Default)]
pub struct BotChange {
    pub name: Option<String>,
    pub description: Option<String>,
    pub instructions: Option<String>,
    pub by: Option<Maker>,
}

#[derive(Debug, Clone, Default)]
pub struct BotSaved {
    pub bot: Bot,
    pub written: bool,
    pub versions: Vec<Version>,
}

const BOT_COLUMNS: &str = "id, profile_id, name, folder, session_id, last_line, last_line_mentions, description_version, instructions_version, last_line_at, unread,
	COALESCE((SELECT text FROM bot_versions WHERE bot_id = bots.id AND what = 'description' AND version = description_version), ''),
	COALESCE((SELECT text FROM bot_versions WHERE bot_id = bots.id AND what = 'instructions' AND version = instructions_version), '')";

fn bot_row(row: &Row) -> rusqlite::Result<(Bot, String)> {
    let bot = Bot {
        id: row.get(0)?,
        profile_id: row.get(1)?,
        name: row.get(2)?,
        folder: row.get(3)?,
        session_id: row.get(4)?,
        last_line: Line {
            text: row.get(5)?,
            mentions: Vec::new(),
        },
        description_version: row.get(7)?,
        instructions_version: row.get(8)?,
        last_line_at: row.get(9)?,
        unread: row.get(10)?,
        description: row.get(11)?,
        instructions: row.get(12)?,
    };
    Ok((bot, row.get(6)?))
}

fn read_mentions((mut bot, mentions): (Bot, String)) -> Result<Bot> {
    let read = serde_json::from_str::<Option<Vec<BotLineMention>>>(&mentions)
        .doing(|| format!("read what the last line of the bot {} names", bot.id))?;
    let named = read.unwrap_or_default().into_iter();
    bot.last_line.mentions = named
        .map(|BotLineMention { at, kind, id }| Mention { at, kind, id })
        .collect();
    Ok(bot)
}

pub(crate) fn bot_in(tx: &Connection, id: &str) -> Result<Bot> {
    let query = format!("SELECT {BOT_COLUMNS} FROM bots WHERE id = ?");
    let row = tx.one(&query, [id], bot_row).optional()?;
    read_mentions(row.ok_or_else(|| StoreError::of(Kind::BotNotFound, "bot not found"))?)
}

pub(crate) fn write_bot(tx: &Connection, bot: &Bot) -> Result<()> {
    tx.exec(
        "UPDATE bots SET name = ?, description_version = ?, instructions_version = ? WHERE id = ?",
        params![
            bot.name,
            bot.description_version,
            bot.instructions_version,
            bot.id
        ],
    )?;
    Ok(())
}

fn name_held(tx: &Connection, profile: &str, name: &str, except: &str) -> Result<()> {
    let holder: Option<String> = tx
        .value(
            "SELECT name FROM bots WHERE profile_id = ? AND name = ? COLLATE NOCASE AND id != ?",
            [profile, name, except],
        )
        .optional()?;
    match holder {
        Some(holder) => Err(StoreError::of(
            Kind::BotNameTaken,
            format!("bot name taken: the bot {holder} has that name"),
        )),
        None => Ok(()),
    }
}

#[allow(dead_code)]
pub(crate) fn remove_session_bot(
    tx: &Connection,
    session: &str,
    fact: &str,
    at: SystemTime,
) -> Result<()> {
    delete_bot_versions(tx, "session_id", session)?;
    let removed: Vec<String> = tx.column(
        "DELETE FROM bots WHERE session_id = ? RETURNING id",
        [session],
    )?;
    forget_messages_of_removed_bots(tx)?;
    append_facts_for_ids(tx, fact, &removed, at)
}

impl Store {
    async fn bots_where(&self, condition: &'static str, args: Vec<String>) -> Result<Vec<Bot>> {
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT {BOT_COLUMNS} FROM bots WHERE {condition} ORDER BY name COLLATE NOCASE, id"
                );
                let args: Vec<&dyn ToSql> = args.iter().map(|arg| arg as &dyn ToSql).collect();
                let rows = files.home().all(&query, params_from_iter(args), bot_row)?;
                rows.into_iter().map(read_mentions).collect()
            })
            .await
    }

    pub async fn bots(&self, profile: &str) -> Result<Vec<Bot>> {
        self.bots_where("profile_id = ?", vec![profile.to_string()])
            .await
    }

    pub async fn all_bots(&self) -> Result<Vec<Bot>> {
        self.bots_where("1", Vec::new()).await
    }

    pub async fn bot_of_session(&self, session: &SessionID) -> Result<Option<Bot>> {
        let bots = self
            .bots_where("session_id = ?", vec![session.to_string()])
            .await?;
        Ok(bots.into_iter().next())
    }

    /// Adds the bot together with the session of its chat. The answer is that of `add_checked`.
    pub async fn add_bot_chat(
        &self,
        session: &SessionID,
        bot: Bot,
        chat: Session,
        facts: Vec<Event>,
    ) -> Result<Session> {
        let session = session.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                name_held(&tx, &bot.profile_id, &bot.name, &bot.id)?;
                let chat = files.add_checked_in(&tx, chat, &bot.name, true)?;
                let created = protocol::timestamp(files.store.clock.wall());
                tx.exec(
                    "INSERT INTO bots (id, profile_id, name, folder, session_id, created_at) VALUES (?, ?, ?, ?, ?, ?)",
                    params![bot.id, bot.profile_id, bot.name, bot.folder, session, created],
                )?;
                append(&tx, &facts, files.store.clock.wall())?;
                tx.commit()?;
                Ok(chat)
            })
            .await
    }

    pub async fn set_bot(
        &self,
        id: &str,
        change: BotChange,
        facts: Vec<Event>,
    ) -> Result<BotSaved> {
        let id = id.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let current = bot_in(&tx, &id)?;
                let mut next = current.clone();
                if let Some(name) = change.name {
                    next.name = name;
                }
                let mut versions = Vec::new();
                let texts = [
                    (INSTRUCTIONS, change.instructions),
                    (DESCRIPTION, change.description),
                ];
                for (what, text) in texts {
                    let before = bot_text(&mut next, what).0.clone();
                    let Some(text) = text.filter(|text| *text != before) else {
                        continue;
                    };
                    let changed = Version {
                        what: what.into(),
                        title: change_title(what, &before, &text),
                        text,
                        made_by: change.by,
                        ..Version::default()
                    };
                    let now = files.store.clock.wall();
                    versions.push(save_bot_text(&tx, &mut next, changed, now)?);
                }
                let renamed = next.name != current.name;
                if !renamed && versions.is_empty() {
                    return Ok(BotSaved {
                        bot: current,
                        ..BotSaved::default()
                    });
                }
                if renamed {
                    let bot = &next;
                    name_held(&tx, &bot.profile_id, &bot.name, &bot.id)?;
                    tx.exec(
                        "UPDATE sessions SET user_label = ? WHERE id = ? AND closed_at = ''",
                        params![bot.name, bot.session_id],
                    )?;
                }
                write_bot(&tx, &next)?;
                append(&tx, &facts, files.store.clock.wall())?;
                tx.commit()?;
                Ok(BotSaved {
                    bot: next,
                    written: true,
                    versions,
                })
            })
            .await
    }

    /// False when no bot has the session or its row shows this already.
    pub async fn set_bot_row(
        &self,
        session: &SessionID,
        line: &Line,
        at: &str,
        unread: i64,
        facts: Vec<Event>,
    ) -> Result<bool> {
        let (session, text) = (session.to_string(), line.text.clone());
        let (mentions, at) = (golang::json(&line.mentions)?, at.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let changed = tx.exec(
                    "UPDATE bots SET last_line = ?1, last_line_mentions = ?2, last_line_at = ?3, unread = ?4
		WHERE session_id = ?5 AND (last_line != ?1 OR last_line_mentions != ?2 OR last_line_at != ?3 OR unread != ?4)",
                    params![text, mentions, at, unread, session],
                )?;
                if changed == 0 {
                    return Ok(false);
                }
                append(&tx, &facts, files.store.clock.wall())?;
                tx.commit()?;
                Ok(true)
            })
            .await
    }
}
