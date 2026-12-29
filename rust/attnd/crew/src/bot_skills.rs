use std::collections::BTreeMap;
use std::sync::Arc;

use attn_documents::bot::Bot;
use attn_documents::bot::skills::{
    Found, SKILL_FILE, SKILLS_DIR, SkillFiles, SkillVersion, kept_files, read_files, read_skills,
    write_skill,
};
use attn_foundation::command::{
    BotSkillLsArgs, BotSkillRevertArgs, Caller, HandlerError, Then, refuse,
};
use attn_protocol::go_values::{STATE_IDLE, STATE_WAITING_INPUT};
use attn_protocol::{BotSkill, BotSkillListResult, BotSkillRevertResult, BotSkillUnreadable};
use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use attn_rt::files;
use attn_rt::golang::filepath;
use attn_store::SkillSave;
use serde_json::json;

use crate::bots::{BOT_CHANGE_SCREEN, NOT_NEWEST, NOTHING_TO_REVERT};
use crate::prelude::*;
use crate::routine_cards::BotCard;
use attnd_base::crew::failed;
use attnd_base::daemon::facts::BOT_CHANGED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const SKILL_CHANGE: &str = "skill";

const SKILL_CHANGE_CARDS: &str = "skill/";

const SKILL_UNREADABLE: &str = "unreadable";

/// Five times the largest of 140 skills on a machine in December 2026, which held 3 MB.
pub(super) const SKILL_BYTES: u64 = 16 << 20;

pub fn register(f: &mut Features) {
    f.catalog("bot skill ls", Daemon::run_bot_skill_ls);
    f.catalog("bot skill revert", Daemon::run_bot_skill_revert);
    f.step(Step::KeepBotSkills, |d, _| async move {
        let keeping = d.clone();
        d.life.go("keepBotSkills", async move {
            keeping.keep_skills_of_every_bot().await;
        });
        Ok(())
    });
}

fn newest_of(kept: Vec<SkillVersion>) -> BTreeMap<String, SkillVersion> {
    let mut newest = BTreeMap::new();
    for version in kept {
        newest.entry(version.skill.clone()).or_insert(version);
    }
    newest
}

/// What was done to a skill, with its title.
fn change_of(before: Option<&SkillVersion>, after: &SkillVersion) -> (&'static str, &'static str) {
    let was_there = before.is_some_and(|before| !before.files.is_empty());
    match (was_there, after.files.is_empty()) {
        (_, true) => ("removed", "Removed"),
        (true, _) => ("changed", "Changed"),
        _ if after.restored_from.is_some() => ("restored", "Restored"),
        _ => ("made", "Made"),
    }
}

/// The paths of the files that differ, in order.
fn changed_files(before: Option<&SkillVersion>, after: &SkillVersion) -> Vec<String> {
    let before = before.map_or(&[][..], |before| &before.files);
    let new = after.files.iter().filter(|file| !before.contains(file));
    let still = |path: &str| after.files.iter().any(|file| file.path == path);
    let gone = before.iter().filter(|file| !still(&file.path));
    let mut changed: Vec<String> = new.chain(gone).map(|file| file.path.clone()).collect();
    changed.sort();
    changed
}

fn skill_card(bot: &Bot, before: Option<&SkillVersion>, after: &SkillVersion) -> BotCard {
    let (change, done) = change_of(before, after);
    let (skill, version, title) = (&after.skill, after.version, &after.title);
    BotCard {
        screen: BOT_CHANGE_SCREEN,
        key: format!("{SKILL_CHANGE_CARDS}{skill}/{version}"),
        subject: json!({
            "bot": bot.id, "what": SKILL_CHANGE, "skill": skill, "name": title, "change": change,
            "version": version, "files": changed_files(before, after),
            "reverted": after.restored_from.is_some(),
        }),
        text: format!("{done} the skill {title}"),
        by_agent: false,
    }
}

/// Whether a change at `path` can change what is in the folder.
fn touches(path: &str, folder: &str) -> bool {
    let within = |path: &str, folder: &str| {
        let rest = path.strip_prefix(folder);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    within(path, folder) || within(folder, path)
}

#[methods]
impl Daemon {
    pub(super) async fn bot_skills_folder(&self, bot: &Bot) -> String {
        match self.bot_folder(bot).await {
            folder if folder.is_empty() => folder,
            folder => filepath::join(&[&folder, SKILLS_DIR]),
        }
    }

    /// What the folders of a bot's skills hold now, by name. None while the bot's folder is not there.
    pub(super) async fn bot_skills(&self, bot: &Bot) -> Option<Vec<(String, Found)>> {
        let folder = self.bot_folder(bot).await;
        if folder.is_empty() {
            return None;
        }
        files::outside(move |fs| {
            fs.metadata(&folder).ok().filter(|held| held.is_dir())?;
            read_skills(fs, &filepath::join(&[&folder, SKILLS_DIR]), SKILL_BYTES)
        })
        .await
    }

    async fn keep_skills_of_every_bot(self: &Arc<Self>) {
        if !self.bots_on() {
            return;
        }
        let bots = self.store.all_bots().await.unwrap_or_else(|err| {
            self.logf(&format!("bots: read every bot: {err}"));
            Vec::new()
        });
        for bot in bots {
            self.keep_skills(&bot).await;
        }
    }

    /// Keeps the skills whose files are among those that changed. The end of a bot's run keeps what the run wrote.
    pub async fn files_changed_for_bots(self: &Arc<Self>, root: &str, paths: &[String]) {
        if !self.bots_on() || !self.role.active() || !self.enrollment_status().is_home() {
            return;
        }
        let Ok(bots) = self.store.all_bots().await else {
            return;
        };
        for bot in bots {
            let folder = self.bot_skills_folder(&bot).await;
            let mut paths = paths.iter().map(|path| filepath::join(&[root, path]));
            if folder.is_empty() || !paths.any(|path| touches(&path, &folder)) {
                continue;
            }
            let view = self.session_runtime_view(&bot.session_id).await;
            let rests = view.is_none_or(|view| {
                matches!(&view.state.state[..], "" | STATE_IDLE | STATE_WAITING_INPUT)
            });
            if rests {
                let keeping = self.clone();
                self.life.go("keepBotSkills", async move {
                    keeping.keep_skills(&bot).await;
                });
            }
        }
    }

    /// Keeps a version of each skill that is not as its newest version says, and shows each change in the bot's chat.
    pub(super) async fn keep_skills(self: &Arc<Self>, bot: &Bot) {
        let _held = self.crew.skills.lock(bot.id.clone()).await;
        if let Err(err) = self.keep_changed_skills(bot).await {
            self.logf(&format!("bots: keep the skills of {}: {err}", bot.id));
        }
    }

    async fn keep_changed_skills(self: &Arc<Self>, bot: &Bot) -> Result<(), HandlerError> {
        if let Ok(root) = self.notebook_root(&bot.profile_id).await {
            self.ensure_notebook_watcher(&root).await;
        }
        let Some(found) = self.bot_skills(bot).await else {
            return Ok(());
        };
        let mut newest = newest_of(self.store.bot_skill_versions(&bot.id).await?);
        for (skill, found) in found {
            let before = newest.remove(&skill);
            if let Found::Skill(text, files) = found {
                let title = text.title;
                let holds = SkillSave {
                    skill,
                    title,
                    files,
                    restored_from: None,
                };
                self.keep_skill(bot, before.as_ref(), holds).await?;
            }
        }
        for (skill, before) in newest {
            let removed = SkillSave {
                skill,
                title: before.title.clone(),
                files: SkillFiles::new(),
                restored_from: None,
            };
            self.keep_skill(bot, Some(&before), removed).await?;
        }
        Ok(())
    }

    /// Shows the change before it is kept. A stop between the two has the next start find the change again and place the
    /// same card.
    async fn keep_skill(
        self: &Arc<Self>,
        bot: &Bot,
        before: Option<&SkillVersion>,
        holds: SkillSave,
    ) -> Result<Option<SkillVersion>, HandlerError> {
        let after = SkillVersion {
            skill: holds.skill.clone(),
            version: before.map_or(0, |before| before.version) + 1,
            title: holds.title.clone(),
            files: kept_files(&holds.files),
            restored_from: holds.restored_from,
            saved_at: String::new(),
        };
        if before.map_or(&[][..], |before| &before.files) == after.files {
            return Ok(None);
        }
        let (skill, version) = (&after.skill, after.version);
        let card = skill_card(bot, before, &after);
        self.place_bot_card(bot, card).await.map_err(|err| {
            failed(
                &format!("place the card of version {version} of {skill}"),
                err,
            )
        })?;
        let facts = vec![Event::new(BOT_CHANGED, &bot.id)];
        let saved = self.store.save_bot_skill(&bot.id, holds, facts).await?;
        self.announce_committed().await;
        Ok(saved.map(|(_, saved)| saved))
    }

    /// Brings back the skill from before its newest change. An `only` that is not 0 is the version that must be the newest.
    pub(super) async fn revert_skill(
        self: &Arc<Self>,
        bot: &Bot,
        skill: &str,
        only: i64,
    ) -> Result<SkillVersion, HandlerError> {
        let _held = self.crew.skills.lock(bot.id.clone()).await;
        self.keep_changed_skills(bot).await?;
        let kept = self.store.bot_skill_versions(&bot.id).await?;
        let mut kept = kept.into_iter().filter(|version| version.skill == skill);
        let nothing = || {
            let why = format!(
                "attn keeps no {skill} of {} from before its newest change",
                bot.name
            );
            refuse(NOTHING_TO_REVERT, why)
        };
        let newest = kept.next().ok_or_else(nothing)?;
        if only != 0 && only != newest.version {
            let why = format!("version {only} is not the newest version of {skill}");
            return Err(refuse(NOT_NEWEST, why).into());
        }
        let before = match kept.next() {
            Some(before) => before,
            None if newest.version == 1 => SkillVersion {
                title: newest.title.clone(),
                ..SkillVersion::default()
            },
            None => return Err(nothing().into()),
        };
        let with = self.store.bot_skill_files(&bot.id, &before).await?;
        let folder = filepath::join(&[&self.bot_skills_folder(bot).await, skill]);
        let (at, files, kept) = (folder.clone(), with.clone(), newest.files.clone());
        let written = files::outside(move |fs| {
            let held = read_files(fs, &at, SKILL_BYTES)?;
            if held.iter().any(|(path, file)| {
                let kept = kept.iter().find(|kept| kept.path == *path);
                kept.is_none_or(|kept| kept.hash != attn_documents::notebook::hash(&file.content))
            }) {
                return Err(
                    "SKILL.md cannot be read, and it changed after the newest version".into(),
                );
            }
            write_skill(fs, &at, &held, &files).map_err(|err| err.to_string())
        });
        written.await.map_err(|why: String| {
            refuse(
                SKILL_UNREADABLE,
                format!("attn did not change {folder}: {why}"),
            )
        })?;
        let save = SkillSave {
            skill: skill.into(),
            title: before.title,
            files: with,
            restored_from: Some(before.version),
        };
        let saved = self.keep_skill(bot, Some(&newest), save).await?;
        saved.ok_or_else(|| nothing().into())
    }

    async fn run_bot_skill_ls(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotSkillLsArgs,
    ) -> Result<Then, HandlerError> {
        let bot = self.bot_asked(&caller, &args.bot).await?;
        let folder = self.bot_skills_folder(&bot).await;
        let newest = newest_of(self.store.bot_skill_versions(&bot.id).await?);
        let (mut skills, mut unreadable) = (Vec::new(), Vec::new());
        for (name, found) in self.bot_skills(&bot).await.unwrap_or_default() {
            match found {
                Found::Skill(text, files) => {
                    let other = files.into_keys().filter(|path| path != SKILL_FILE);
                    skills.push(BotSkill {
                        path: filepath::join(&[&folder, &name, SKILL_FILE]),
                        version: newest.get(&name).map_or(0, |newest| newest.version),
                        title: text.title,
                        description: text.description,
                        files: other.collect(),
                        name,
                    });
                }
                Found::Unreadable(why) => unreadable.push(BotSkillUnreadable {
                    path: filepath::join(&[&folder, &name]),
                    why,
                }),
                Found::Nothing => {}
            }
        }
        let unreadable = Some(unreadable).filter(|found| !found.is_empty());
        Then::answer(&BotSkillListResult { skills, unreadable })
    }

    async fn run_bot_skill_revert(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: BotSkillRevertArgs,
    ) -> Result<Then, HandlerError> {
        let bot = self.bot_asked(&caller, &args.bot).await?;
        let only = args.version.unwrap_or_default();
        let reverted = self.revert_skill(&bot, args.skill.trim(), only).await?;
        Then::answer(&BotSkillRevertResult {
            removed: reverted.files.is_empty(),
            skill: reverted.skill,
            version: reverted.version,
        })
    }
}
