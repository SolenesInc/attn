use std::collections::BTreeMap;
use std::sync::Arc;

use attn_documents::bot::Bot;
use attn_documents::bot::skills::{
    Found, KeptFile, SKILL_FILE, SKILLS_DIR, SkillFile, SkillFiles, SkillText, SkillVersion,
    edited_skill_text, kept_files, new_skill_text, parse_skill, read_files, read_skills,
    skill_name, write_skill,
};
use attn_foundation::command::{HandlerError, refuse};
use attn_protocol::go_values::{STATE_IDLE, STATE_WAITING_INPUT};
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

const SKILL_NOT_FOUND: &str = "skill_not_found";

const SKILL_INCOMPLETE: &str = "skill_incomplete";

/// Five times the largest of 140 skills on a machine in December 2026, which held 3 MB.
pub(super) const SKILL_BYTES: u64 = 16 << 20;

pub fn register(f: &mut Features) {
    f.step(Step::KeepBotSkills, |d, _| async move {
        let keeping = d.clone();
        d.life.go("keepBotSkills", async move {
            keeping.keep_skills_of_every_bot().await;
        });
        Ok(())
    });
}

pub(super) fn newest_of(kept: Vec<SkillVersion>) -> BTreeMap<String, SkillVersion> {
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

pub(super) enum SkillChange {
    /// What is given takes the place of what SKILL.md says.
    Says {
        title: Option<String>,
        description: Option<String>,
        steps: Option<String>,
    },
    File(String, String),
    Without(String),
    Removed,
}

fn no_file(skill: &str, path: &str) -> HandlerError {
    refuse(SKILL_NOT_FOUND, format!("{skill} has no other file {path}")).into()
}

/// The texts as SKILL.md gives them back, with a name and when to use the skill.
fn checked(says: SkillText) -> Result<SkillText, HandlerError> {
    let one_line = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let says = SkillText {
        title: one_line(says.title),
        description: one_line(says.description),
        steps: says.steps.trim().to_owned(),
    };
    let incomplete = |what| Err(refuse(SKILL_INCOMPLETE, format!("A skill needs {what}")).into());
    if says.title.is_empty() {
        incomplete("a name")
    } else if says.description.is_empty() {
        incomplete("when to use it")
    } else {
        Ok(says)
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

    /// Makes the skill's folder hold `with`, while it still holds what the newest version says.
    async fn put_skill(
        self: &Arc<Self>,
        bot: &Bot,
        newest: Option<&SkillVersion>,
        holds: SkillSave,
    ) -> Result<Option<SkillVersion>, HandlerError> {
        let home = self.bot_folder(bot).await;
        let folder = filepath::join(&[&home, SKILLS_DIR, &holds.skill]);
        let kept = newest.map_or_else(Vec::new, |newest| newest.files.clone());
        let (at, with) = (folder.clone(), holds.files.clone());
        let written = files::outside(move |fs| {
            if home.is_empty() || !fs.metadata(&home).is_ok_and(|held| held.is_dir()) {
                return Err("the bot's folder is not there".into());
            }
            let held = read_files(fs, &at, SKILL_BYTES)?;
            let changed = |file: &KeptFile| {
                let kept = kept.iter().find(|kept| kept.path == file.path);
                kept.is_none_or(|kept| kept.hash != file.hash)
            };
            if kept_files(&held).iter().any(changed) {
                return Err(format!(
                    "{SKILL_FILE} cannot be read, and it changed after the newest version"
                ));
            }
            write_skill(fs, &at, &held, &with).map_err(|err| err.to_string())
        });
        written.await.map_err(|why: String| {
            let why = format!("attn did not change {folder}: {why}");
            refuse(SKILL_UNREADABLE, why)
        })?;
        self.keep_skill(bot, newest, holds).await
    }

    /// The kept versions of a skill, newest first. An `only` that is not 0 is the version that must be the newest.
    async fn versions_to_change(
        &self,
        bot: &Bot,
        skill: &str,
        only: i64,
    ) -> Result<Vec<SkillVersion>, HandlerError> {
        let mut kept = self.store.bot_skill_versions(&bot.id).await?;
        kept.retain(|version| version.skill == skill);
        match kept.first() {
            Some(newest) if only != 0 && only != newest.version => {
                let why = format!("version {only} is not the newest version of {skill}");
                Err(refuse(NOT_NEWEST, why).into())
            }
            _ => Ok(kept),
        }
    }

    /// Brings back the skill from before its newest change.
    pub(super) async fn revert_skill(
        self: &Arc<Self>,
        bot: &Bot,
        skill: &str,
        only: i64,
    ) -> Result<SkillVersion, HandlerError> {
        let _held = self.crew.skills.lock(bot.id.clone()).await;
        self.keep_changed_skills(bot).await?;
        let mut kept = self.versions_to_change(bot, skill, only).await?.into_iter();
        let nothing = || {
            let why = format!(
                "attn keeps no {skill} of {} from before its newest change",
                bot.name
            );
            refuse(NOTHING_TO_REVERT, why)
        };
        let newest = kept.next().ok_or_else(nothing)?;
        let before = match kept.next() {
            Some(before) => before,
            None if newest.version == 1 => SkillVersion {
                title: newest.title.clone(),
                ..SkillVersion::default()
            },
            None => return Err(nothing().into()),
        };
        let holds = SkillSave {
            skill: skill.into(),
            files: self.store.bot_skill_files(&bot.id, &before).await?,
            title: before.title,
            restored_from: Some(before.version),
        };
        let saved = self.put_skill(bot, Some(&newest), holds).await?;
        saved.ok_or_else(|| nothing().into())
    }

    pub(super) async fn new_skill(
        self: &Arc<Self>,
        bot: &Bot,
        says: SkillText,
    ) -> Result<(), HandlerError> {
        let says = checked(says)?;
        let _held = self.crew.skills.lock(bot.id.clone()).await;
        self.keep_changed_skills(bot).await?;
        let there = self.bot_skills(bot).await.unwrap_or_default();
        let taken: Vec<String> = there.into_iter().map(|(name, _)| name).collect();
        let skill = skill_name(&says.title, &taken);
        let newest = self.versions_to_change(bot, &skill, 0).await?;
        let text = new_skill_text(&skill, &says).map_err(|why| refuse(SKILL_UNREADABLE, why))?;
        let file = SkillFile {
            content: text.into_bytes(),
            executable: false,
        };
        let holds = SkillSave {
            skill,
            title: says.title,
            files: SkillFiles::from([(SKILL_FILE.into(), file)]),
            restored_from: None,
        };
        self.put_skill(bot, newest.first(), holds).await.map(drop)
    }

    pub(super) async fn set_skill(
        self: &Arc<Self>,
        bot: &Bot,
        skill: &str,
        only: i64,
        change: SkillChange,
    ) -> Result<(), HandlerError> {
        let _held = self.crew.skills.lock(bot.id.clone()).await;
        self.keep_changed_skills(bot).await?;
        let gone = || {
            refuse(
                SKILL_NOT_FOUND,
                format!("{} has no skill {skill}", bot.name),
            )
        };
        let kept = self.versions_to_change(bot, skill, only).await?;
        let newest = kept.first().ok_or_else(gone)?;
        let mut files = self.store.bot_skill_files(&bot.id, newest).await?;
        let mut title = newest.title.clone();
        let held = files.get_mut(SKILL_FILE).ok_or_else(gone)?;
        match change {
            SkillChange::Says {
                title: new,
                description,
                steps,
            } => {
                let text = String::from_utf8_lossy(&held.content).into_owned();
                let unreadable = |why| refuse(SKILL_UNREADABLE, why);
                let said = parse_skill(skill, &text).map_err(unreadable)?;
                let says = checked(SkillText {
                    title: new.unwrap_or(said.title),
                    description: description.unwrap_or(said.description),
                    steps: steps.unwrap_or(said.steps),
                })?;
                let text = edited_skill_text(skill, &text, &says).map_err(unreadable)?;
                held.content = text.into_bytes();
                title = says.title;
            }
            SkillChange::File(path, text) => {
                let file = files.get_mut(&path).filter(|_| path != SKILL_FILE);
                file.ok_or_else(|| no_file(skill, &path))?.content = text.into_bytes();
            }
            SkillChange::Without(path) => {
                let gone = files.remove(&path).filter(|_| path != SKILL_FILE);
                gone.ok_or_else(|| no_file(skill, &path))?;
            }
            SkillChange::Removed => files.clear(),
        }
        let holds = SkillSave {
            skill: skill.into(),
            title,
            files,
            restored_from: None,
        };
        self.put_skill(bot, Some(newest), holds).await.map(drop)
    }
}
