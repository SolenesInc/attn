use attn_documents::bot::Maker;
use attn_documents::bot::memory::{FactVersion, Quote};
use attn_foundation::protocol;
use attn_rt::bus::Event;
use rusqlite::params;

use crate::bots::bot_in;
use crate::bus::append;
use crate::error::Result;
use crate::sql::{Row, Sql};
use crate::store::Store;

const VERSION_COLUMNS: &str = "fact, version, change, text, quote, quoted_at, doubt, doubted_at, removed, restored_from, made_by, made_in, saved_at";

fn quote(words: String, at: String) -> Option<Quote> {
    Some(Quote { words, at }).filter(|quote| !quote.words.is_empty())
}

fn version_row(row: &Row) -> rusqlite::Result<FactVersion> {
    Ok(FactVersion {
        fact: row.get(0)?,
        version: row.get(1)?,
        change: row.get(2)?,
        text: row.get(3)?,
        quote: quote(row.get(4)?, row.get(5)?),
        doubt: quote(row.get(6)?, row.get(7)?),
        removed: row.get(8)?,
        restored_from: row.get(9)?,
        made_by: Maker::read(&row.get::<String>(10)?),
        made_in: row.get(11)?,
        saved_at: row.get(12)?,
    })
}

impl Store {
    /// Every version of every fact of a bot, the oldest change first.
    pub async fn bot_memory(&self, bot: &str) -> Result<Vec<FactVersion>> {
        let bot = bot.to_string();
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT {VERSION_COLUMNS} FROM bot_memory WHERE bot_id = ? ORDER BY change"
                );
                Ok(files.home().all(&query, [bot], version_row)?)
            })
            .await
    }

    /// Keeps the version as the newest change of the bot's memory. A fact numbered 0 is new and gets the next number.
    pub async fn save_bot_fact(
        &self,
        bot: &str,
        mut saved: FactVersion,
        facts: Vec<Event>,
    ) -> Result<FactVersion> {
        let bot = bot.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                bot_in(&tx, &bot)?;
                let newest = "SELECT COALESCE(MAX(change), 0) FROM bot_memory WHERE bot_id = ?";
                saved.change = tx.value::<i64>(newest, [&bot])? + 1;
                if saved.fact == 0 {
                    let last = "SELECT COALESCE(MAX(fact), 0) FROM bot_memory WHERE bot_id = ?";
                    saved.fact = tx.value::<i64>(last, [&bot])? + 1;
                }
                let of_fact = "SELECT COALESCE(MAX(version), 0) FROM bot_memory WHERE bot_id = ? AND fact = ?";
                saved.version = tx.value::<i64>(of_fact, params![bot, saved.fact])? + 1;
                let now = files.store.clock.wall();
                saved.saved_at = protocol::timestamp(now);
                let quote = saved.quote.clone().unwrap_or_default();
                let doubt = saved.doubt.clone().unwrap_or_default();
                let made_by = saved.made_by.map_or("", Maker::as_str);
                tx.exec(
                    "INSERT INTO bot_memory (bot_id, fact, version, change, text, quote, quoted_at, doubt, doubted_at, removed, restored_from, made_by, made_in, saved_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                    params![bot, saved.fact, saved.version, saved.change, saved.text, quote.words, quote.at, doubt.words, doubt.at, saved.removed, saved.restored_from, made_by, saved.made_in, saved.saved_at],
                )?;
                append(&tx, &facts, now)?;
                tx.commit()?;
                Ok(saved)
            })
            .await
    }
}
