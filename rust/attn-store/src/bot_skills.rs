use attn_documents::bot::skills::{KeptFile, SkillFile, SkillFiles, SkillVersion, kept_files};
use attn_foundation::protocol;
use attn_rt::bus::Event;
use rusqlite::{Connection, OptionalExtension, params};

use crate::bot_versions::BOT_VERSIONS_KEPT;
use crate::bots::bot_in;
use crate::bus::append;
use crate::error::Result;
use crate::sql::{Row, Sql};
use crate::store::Store;

const VERSION_COLUMNS: &str = "skill, version, title, description, files, restored_from, saved_at";

/// What a skill holds now. Without files it is gone.
#[derive(Debug, Clone, Default)]
pub struct SkillSave {
    pub skill: String,
    pub title: String,
    pub description: String,
    pub files: SkillFiles,
    pub restored_from: Option<i64>,
}

fn version_row(row: &Row) -> rusqlite::Result<(SkillVersion, String)> {
    let version = SkillVersion {
        skill: row.get(0)?,
        version: row.get(1)?,
        title: row.get(2)?,
        description: row.get(3)?,
        files: Vec::new(),
        restored_from: row.get(5)?,
        saved_at: row.get(6)?,
    };
    Ok((version, row.get(4)?))
}

fn with_files((version, files): (SkillVersion, String)) -> Result<SkillVersion> {
    let files = serde_json::from_str(&files)?;
    Ok(SkillVersion { files, ..version })
}

fn newest_in(tx: &Connection, bot: &str, skill: &str) -> Result<Option<SkillVersion>> {
    let query = format!(
        "SELECT {VERSION_COLUMNS} FROM bot_skill_versions WHERE bot_id = ? AND skill = ? ORDER BY version DESC LIMIT 1"
    );
    let newest = tx.one(&query, [bot, skill], version_row).optional()?;
    newest.map(with_files).transpose()
}

fn drop_old(tx: &Connection, bot: &str, saved: &SkillVersion) -> Result<()> {
    tx.exec(
        "DELETE FROM bot_skill_versions WHERE bot_id = ? AND skill = ? AND version <= ?",
        params![bot, saved.skill, saved.version - BOT_VERSIONS_KEPT],
    )?;
    tx.exec(
        "DELETE FROM bot_skill_files WHERE bot_id = ?1 AND hash NOT IN (
			SELECT json_extract(file.value, '$.hash') FROM bot_skill_versions, json_each(files) AS file WHERE bot_id = ?1)",
        [bot],
    )?;
    Ok(())
}

impl Store {
    /// The kept versions of all skills of a bot, the newest of each skill first.
    pub async fn bot_skill_versions(&self, bot: &str) -> Result<Vec<SkillVersion>> {
        let bot = bot.to_string();
        self.0
            .read(move |files| {
                let query = format!(
                    "SELECT {VERSION_COLUMNS} FROM bot_skill_versions WHERE bot_id = ? ORDER BY skill, version DESC"
                );
                let kept = files.home().all(&query, [bot], version_row)?;
                kept.into_iter().map(with_files).collect()
            })
            .await
    }

    pub async fn bot_skill_files(&self, bot: &str, version: &SkillVersion) -> Result<SkillFiles> {
        let (bot, kept) = (bot.to_string(), version.files.clone());
        self.0
            .read(move |files| {
                let content = |file: KeptFile| {
                    let query = "SELECT content FROM bot_skill_files WHERE bot_id = ? AND hash = ?";
                    let content = files.home().value(query, [&bot, &file.hash])?;
                    let executable = file.executable;
                    Ok((
                        file.path,
                        SkillFile {
                            content,
                            executable,
                        },
                    ))
                };
                kept.into_iter().map(content).collect()
            })
            .await
    }

    /// Keeps what a skill holds as its newest version. None when that is what it held.
    pub async fn save_bot_skill(
        &self,
        bot: &str,
        save: SkillSave,
        facts: Vec<Event>,
    ) -> Result<Option<SkillVersion>> {
        let bot = bot.to_string();
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                bot_in(&tx, &bot)?;
                let before = newest_in(&tx, &bot, &save.skill)?;
                let kept = kept_files(&save.files);
                let held = before.as_ref().map_or(&[][..], |before| &before.files);
                if held == kept {
                    return Ok(None);
                }
                let now = files.store.clock.wall();
                let saved = SkillVersion {
                    skill: save.skill,
                    version: before.as_ref().map_or(0, |before| before.version) + 1,
                    title: save.title,
                    description: save.description,
                    files: kept,
                    restored_from: save.restored_from,
                    saved_at: protocol::timestamp(now),
                };
                for (kept, file) in saved.files.iter().zip(save.files.values()) {
                    tx.exec(
                        "INSERT OR IGNORE INTO bot_skill_files (bot_id, hash, content) VALUES (?, ?, ?)",
                        params![bot, kept.hash, file.content],
                    )?;
                }
                let listed = serde_json::to_string(&saved.files)?;
                tx.exec(
                    "INSERT INTO bot_skill_versions (bot_id, skill, version, title, description, files, restored_from, saved_at) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                    params![bot, saved.skill, saved.version, saved.title, saved.description, listed, saved.restored_from, saved.saved_at],
                )?;
                drop_old(&tx, &bot, &saved)?;
                append(&tx, &facts, now)?;
                tx.commit()?;
                Ok(Some(saved))
            })
            .await
    }
}
