use std::time::SystemTime;

use attn_documents::bot::{Bot, DESCRIPTION, Maker, Version, revert_title};
use attn_foundation::protocol;
use attn_rt::bus::Event;
use rusqlite::{Connection, OptionalExtension, params};

use crate::bots::{bot_in, write_bot};
use crate::bus::append;
use crate::error::{Kind, Result, StoreError};
use crate::sql::Sql;
use crate::store::Store;

pub(crate) const BOT_VERSIONS_KEPT: i64 = 10;

fn nothing_to_revert() -> StoreError {
    StoreError::of(
        Kind::BotNothingToRevert,
        "no kept version before the newest",
    )
}

/// The text that `what` names, with the number of its newest version.
pub(crate) fn bot_text<'a>(bot: &'a mut Bot, what: &str) -> (&'a mut String, &'a mut i64) {
    if what == DESCRIPTION {
        return (&mut bot.description, &mut bot.description_version);
    }
    (&mut bot.instructions, &mut bot.instructions_version)
}

pub(crate) fn save_bot_text(
    tx: &Connection,
    bot: &mut Bot,
    mut saved: Version,
    now: SystemTime,
) -> Result<Version> {
    saved.version = *bot_text(bot, &saved.what).1 + 1;
    saved.saved_at = protocol::timestamp(now);
    let made_by = saved.made_by.map_or("", Maker::as_str);
    tx.exec(
        "INSERT INTO bot_versions (bot_id, what, version, title, text, restored_from, saved_at, made_by) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        params![bot.id, saved.what, saved.version, saved.title, saved.text, saved.restored_from, saved.saved_at, made_by],
    )?;
    tx.exec(
        "DELETE FROM bot_versions WHERE bot_id = ? AND what = ? AND version <= ?",
        params![bot.id, saved.what, saved.version - BOT_VERSIONS_KEPT],
    )?;
    let (text, version) = bot_text(bot, &saved.what);
    text.clone_from(&saved.text);
    *version = saved.version;
    Ok(saved)
}

pub(crate) fn delete_bot_versions(tx: &Connection, bot_column: &str, value: &str) -> Result<()> {
    for table in [
        "bot_versions",
        "bot_skill_versions",
        "bot_skill_files",
        "bot_memory",
    ] {
        let query = format!(
            "DELETE FROM {table} WHERE bot_id IN (SELECT id FROM bots WHERE {bot_column} = ?)"
        );
        tx.exec(&query, [value])?;
    }
    Ok(())
}

impl Store {
    pub(crate) async fn bot_versions(&self, id: &str) -> Result<Vec<Version>> {
        let id = id.to_string();
        self.0
            .read(move |files| {
                let query = "SELECT what, version, title, text, restored_from, saved_at, made_by FROM bot_versions WHERE bot_id = ? ORDER BY what DESC, version DESC";
                Ok(files.home().all(query, [id], |row| {
                    Ok(Version {
                        what: row.get(0)?,
                        version: row.get(1)?,
                        title: row.get(2)?,
                        text: row.get(3)?,
                        restored_from: row.get(4)?,
                        saved_at: row.get(5)?,
                        made_by: Maker::read(&row.get::<String>(6)?),
                    })
                })?)
            })
            .await
    }

    /// Goes back to the text before the newest of `what`. An `only` that is not 0 is the version that must be the newest.
    pub(crate) async fn revert_bot(
        &self,
        id: &str,
        what: &str,
        only: i64,
        by: Option<Maker>,
        facts: Vec<Event>,
    ) -> Result<(Bot, Version)> {
        let (id, what) = (id.to_string(), what.to_string());
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                let mut bot = bot_in(&tx, &id)?;
                let newest = *bot_text(&mut bot, &what).1;
                if newest == 0 {
                    return Err(nothing_to_revert());
                }
                if only != 0 && only != newest {
                    return Err(StoreError::of(
                        Kind::BotVersionSuperseded,
                        "a newer version exists",
                    ));
                }
                let before = newest - 1;
                let text: String = if before > 0 {
                    tx.value(
                        "SELECT text FROM bot_versions WHERE bot_id = ? AND what = ? AND version = ?",
                        params![id, what, before],
                    )
                    .optional()?
                    .ok_or_else(nothing_to_revert)?
                } else {
                    String::new()
                };
                let reverted = Version {
                    title: revert_title(&what),
                    what,
                    text,
                    restored_from: Some(before),
                    made_by: by,
                    ..Version::default()
                };
                let saved = save_bot_text(&tx, &mut bot, reverted, files.store.clock.wall())?;
                write_bot(&tx, &bot)?;
                append(&tx, &facts, files.store.clock.wall())?;
                tx.commit()?;
                Ok((bot, saved))
            })
            .await
    }
}
