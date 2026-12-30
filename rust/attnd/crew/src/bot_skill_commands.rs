use std::sync::Arc;

use attn_documents::bot::Bot;
use attn_documents::bot::skills::{
    Found, SKILL_FILE, SkillFile, SkillFiles, SkillText, SkillVersion, parse_skill,
};
use attn_foundation::command::{BotSkillLsArgs, BotSkillRevertArgs, Caller, HandlerError, Then};
use attn_protocol::{
    BotSkill, BotSkillChange, BotSkillChangeGetMessage, BotSkillChangeMessage, BotSkillFile,
    BotSkillFileChange, BotSkillListResult, BotSkillNewMessage, BotSkillRemoveMessage,
    BotSkillRevertMessage, BotSkillRevertResult, BotSkillSetMessage, BotSkillShown,
    BotSkillUnreadable, BotSkillsGetMessage, BotSkillsMessage,
};
use attn_rt::CancelCtx;
use attn_rt::golang::filepath;
use attn_rt::receive::{Beside, From, Recovery, Rules, within_profile};

use crate::bot_commands::answers_request;
use crate::bot_skills::{SkillChange, newest_of};
use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

/// Five times what the 99th in a hundred of the files beside the skills on a machine held in December 2026, 55 KB.
const SHOWN_TEXT_BYTES: usize = 256 << 10;

pub fn register(f: &mut Features) {
    f.catalog_legacy("bot skill ls", Daemon::run_bot_skill_ls);
    f.catalog_legacy("bot skill revert", Daemon::run_bot_skill_revert);
    f.commands.app(
        Daemon::bot_skills_get,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotSkillsGetMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::bot_skill_change_get,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotSkillChangeGetMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.app(
        Daemon::bot_skill_new_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotSkillNewMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::bot_skill_set_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotSkillSetMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::bot_skill_remove_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotSkillRemoveMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::bot_skill_revert_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &BotSkillRevertMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
}

/// The text of a file that a page or a card shows.
fn shown_text(content: &[u8]) -> Option<String> {
    let short = Some(content).filter(|held| held.len() <= SHOWN_TEXT_BYTES && !held.contains(&0));
    short
        .and_then(|held| std::str::from_utf8(held).ok())
        .map(str::to_owned)
}

/// What a card shows of a file. The top of SKILL.md shows as the names that the page has for it.
fn changed_text(skill: &str, path: &str, file: Option<&SkillFile>) -> Option<String> {
    let text = shown_text(&file?.content)?;
    let says = (path == SKILL_FILE).then_some(&text);
    match says.and_then(|text| parse_skill(skill, text).ok()) {
        Some(says) => Some(format!(
            "{} · {}\n{}",
            says.title, says.description, says.steps
        )),
        None => Some(text),
    }
}

#[methods]
impl Daemon {
    /// What the skills of a bot hold now, by title.
    pub async fn bot_skills_shown(&self, bot: &Bot) -> Vec<BotSkillShown> {
        let kept = self.store.bot_skill_versions(&bot.id).await;
        let newest = newest_of(kept.unwrap_or_else(|err| {
            self.logf(&format!("bots: read the skills of {}: {err}", bot.id));
            Vec::new()
        }));
        let folder = self.bot_skills_folder(bot).await;
        let mut shown = Vec::new();
        for (skill, found) in self.bot_skills(bot).await.unwrap_or_default() {
            let Found::Skill(says, files) = found else {
                continue;
            };
            let others = files.into_iter().filter(|(path, _)| path != SKILL_FILE);
            let files = others.map(|(path, file)| BotSkillFile {
                full_path: filepath::join(&[&folder, &skill, &path]),
                path,
                size: i64::try_from(file.content.len()).unwrap_or(i64::MAX),
                text: shown_text(&file.content),
            });
            shown.push(BotSkillShown {
                title: says.title,
                description: says.description,
                steps: says.steps,
                version: newest.get(&skill).map_or(0, |newest| newest.version),
                files: files.collect(),
                skill,
            });
        }
        shown.sort_by_key(|skill| skill.title.to_lowercase());
        shown
    }

    /// The change that made a version of a skill. None when attn does not keep the version before it.
    pub async fn bot_skill_change(
        &self,
        bot: &str,
        skill: &str,
        version: i64,
    ) -> Option<BotSkillChange> {
        let read = self.read_skill_change(bot, skill, version).await;
        read.unwrap_or_else(|err| {
            self.logf(&format!(
                "bots: read version {version} of {skill} of {bot}: {err}"
            ));
            None
        })
    }

    async fn read_skill_change(
        &self,
        bot: &str,
        skill: &str,
        version: i64,
    ) -> Result<Option<BotSkillChange>, HandlerError> {
        let mut kept = self.store.bot_skill_versions(bot).await?;
        kept.retain(|version| version.skill == skill);
        let of = |version: i64| kept.iter().find(|kept| kept.version == version);
        let nothing = SkillVersion::default();
        let before = if version == 1 {
            Some(&nothing)
        } else {
            of(version - 1)
        };
        let (Some(newest), Some(before), Some(after)) = (kept.first(), before, of(version)) else {
            return Ok(None);
        };
        let had = self.store.bot_skill_files(bot, before).await?;
        let has = self.store.bot_skill_files(bot, after).await?;
        let mut paths: Vec<&String> = has.keys().chain(had.keys()).collect();
        paths.sort_by_key(|path| (*path != SKILL_FILE, *path));
        paths.dedup();
        paths.retain(|path| had.get(*path) != has.get(*path));
        let text = |files: &SkillFiles, path: &str| changed_text(skill, path, files.get(path));
        let files = paths.into_iter().map(|path| BotSkillFileChange {
            path: path.clone(),
            before: text(&had, path),
            after: text(&has, path),
        });
        Ok(Some(BotSkillChange {
            skill: skill.into(),
            version,
            saved_at: after.saved_at.clone(),
            newest: newest.version == version,
            reverted: of(version + 1).is_some_and(|next| next.restored_from.is_some()),
            removed: newest.files.is_empty(),
            files: files.collect(),
        }))
    }

    async fn bot_skills_get(self: Arc<Self>, from: From<Self>, m: BotSkillsGetMessage) {
        let Some(bot) = self.bot_to_show(&from.profile, &m.bot).await else {
            return;
        };
        let answer = BotSkillsMessage {
            skills: self.bot_skills_shown(&bot).await,
            bot: bot.id,
            ..BotSkillsMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn bot_skill_change_get(self: Arc<Self>, from: From<Self>, m: BotSkillChangeGetMessage) {
        let Some(bot) = self.bot_to_show(&from.profile, &m.bot).await else {
            return;
        };
        let answer = BotSkillChangeMessage {
            change: self.bot_skill_change(&bot.id, &m.skill, m.version).await,
            bot: bot.id,
            skill: m.skill,
            version: m.version,
            ..BotSkillChangeMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    pub(super) async fn bot_to_show(&self, profile: &str, bot: &str) -> Option<Bot> {
        if !self.bots_on() {
            return None;
        }
        self.bot_named(profile, bot).await.ok()
    }

    async fn bot_skill_new_app(self: Arc<Self>, from: From<Self>, m: BotSkillNewMessage) {
        let made = async {
            self.bots_refusal()?;
            let bot = self.bot_named(&from.profile, &m.bot).await?;
            let says = SkillText {
                title: m.title,
                description: m.description,
                steps: m.steps,
            };
            self.new_skill(&bot, says).await
        };
        self.answer_bot_command(&from.client, &m.request_id, made.await);
    }

    async fn bot_skill_set_app(self: Arc<Self>, from: From<Self>, m: BotSkillSetMessage) {
        let set = async {
            self.bots_refusal()?;
            let bot = self.bot_named(&from.profile, &m.bot).await?;
            let change = match m.file {
                Some(file) => SkillChange::File(file.path, file.text),
                None => SkillChange::Says {
                    title: m.title,
                    description: m.description,
                    steps: m.steps,
                },
            };
            let only = m.version.unwrap_or_default();
            self.set_skill(&bot, &m.skill, only, change).await
        };
        self.answer_bot_command(&from.client, &m.request_id, set.await);
    }

    async fn bot_skill_remove_app(self: Arc<Self>, from: From<Self>, m: BotSkillRemoveMessage) {
        let removed = async {
            self.bots_refusal()?;
            let bot = self.bot_named(&from.profile, &m.bot).await?;
            let change = m.file.map_or(SkillChange::Removed, SkillChange::Without);
            let only = m.version.unwrap_or_default();
            self.set_skill(&bot, &m.skill, only, change).await
        };
        self.answer_bot_command(&from.client, &m.request_id, removed.await);
    }

    async fn bot_skill_revert_app(self: Arc<Self>, from: From<Self>, m: BotSkillRevertMessage) {
        let reverted = async {
            self.bots_refusal()?;
            let bot = self.bot_named(&from.profile, &m.bot).await?;
            let only = m.version.unwrap_or_default();
            self.revert_skill(&bot, &m.skill, only).await.map(drop)
        };
        self.answer_bot_command(&from.client, &m.request_id, reverted.await);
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
                Found::Unreadable(why, _) => unreadable.push(BotSkillUnreadable {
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
