use std::sync::Arc;

use attn_documents::bot;
use attn_documents::bot::{Bot, FOLDERS_DIR, INSTRUCTIONS, Version, unread_change};
use attn_foundation::command::{HandlerError, refuse};
use attn_foundation::protocol::SESSION_KIND_CHAT;
use attn_foundation::setting::{BOTS_ENABLED, CHAT_AGENTS_ENABLED, MODULES_ENABLED, parse_bool};
use attn_harness::chatlog::{Data, End};
use attn_harness::harness::BotTold;
use attn_protocol::{Bot as WireBot, ChatModelMessage, SessionID, SpawnSessionMessage};
use attn_rt::bus::Event;
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files};
use attn_store::{BotChange, Kind, SessionClose, StoreError};
use attn_transcript::prompts::render_text;
use serde_json::json;
use uuid::Uuid;

use crate::prelude::*;
use crate::routine_cards::BotCard;
use attnd_base::crew::{failed, filled};
use attnd_base::daemon::facts::{BOT_CHANGED, SESSION_RENAMED};
use attnd_base::daemon::route::Nothing;
use attnd_base::sessions::spawn_pipeline::SpawnPolicy;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub(super) const BOT_NOT_FOUND: &str = "not_found";

const BAD_NAME: &str = "bad_name";

const EXISTS: &str = "exists";

const NOTHING_TO_SET: &str = "nothing_to_set";

pub(super) const NOTHING_TO_REVERT: &str = "nothing_to_revert";

pub(super) const NOT_NEWEST: &str = "not_newest";

pub(super) const BOTS_MODULE: &str = "bots";

pub(super) const BOT_CHANGE_SCREEN: &str = "change";

pub(super) const BOT_RUN_SCREEN: &str = "run";

pub(super) const BOT_ASK_SCREEN: &str = "question";

pub(super) const BOT_WORKERS_SCREEN: &str = "workers";

pub(super) const BOT_EXCHANGE_SCREEN: &str = "exchange";

pub(super) const BOT_ASK_CARDS: &str = "ask/";

/// The same for the same list, also after a restart.
fn mark_of_list(list: &str) -> i64 {
    let hash = attn_documents::notebook::hash(list.as_bytes());
    i64::from_str_radix(&hash[..15], 16).unwrap_or_default()
}

/// What a bot is given anew, and by whom. An empty model or effort keeps what its chat has.
pub(super) struct ChangedBot {
    pub stored: BotChange,
    pub model: String,
    pub effort: String,
    pub from: SessionID,
}

fn bad_name(err: impl ToString) -> HandlerError {
    let why = err.to_string();
    let why = why.strip_prefix("bad bot name: ").unwrap_or(&why);
    refuse(BAD_NAME, why).into()
}

fn name_held_by(bot: &Bot) -> HandlerError {
    refuse(EXISTS, format!("the bot {} has that name", bot.name)).into()
}

/// The refusal of a name that another bot took since it was looked for.
fn name_refusal(err: HandlerError) -> HandlerError {
    match attn_harness::cause::<StoreError>(&*err) {
        Some(taken) if taken.is(Kind::BotNameTaken) => {
            let why = err.to_string();
            let why = why.strip_prefix("bot name taken: ").unwrap_or(&why);
            refuse(EXISTS, why).into()
        }
        _ => err,
    }
}

#[methods]
impl Daemon {
    /// Why bots are off: one of the settings that they need is.
    pub(super) fn bots_refusal(&self) -> Result<(), HandlerError> {
        let needed = [&BOTS_ENABLED, &CHAT_AGENTS_ENABLED, &MODULES_ENABLED];
        let off = needed
            .iter()
            .find(|setting| !parse_bool(&self.setting(setting)));
        off.map_or(Ok(()), |setting| Err(setting.refusal().into()))
    }

    pub fn bots_on(&self) -> bool {
        self.bots_refusal().is_ok()
    }

    /// The bot of the profile that a name or an id means.
    pub async fn bot_named(&self, profile: &str, named: &str) -> Result<Bot, HandlerError> {
        let bots = self.store.for_profile(profile).bots().await?;
        let found = bot::resolve(named, &bots).cloned();
        found.ok_or_else(|| {
            let why = format!("this profile has no bot {}", named.trim());
            refuse(BOT_NOT_FOUND, why).into()
        })
    }

    pub async fn bot_of_session(&self, session: &str) -> Option<Bot> {
        let bot = self.store.bot_of_session(&session.to_string()).await;
        bot.unwrap_or_else(|err| {
            self.logf(&format!("bots: read the bot of session {session}: {err}"));
            None
        })
    }

    /// The bot that holds a name in the profile, apart from the one with the id `except`.
    async fn require_bot_name_free(
        &self,
        profile: &str,
        name: &str,
        except: &str,
    ) -> Result<(), HandlerError> {
        let bots = self.store.for_profile(profile).bots().await?;
        match bot::resolve(name, &bots) {
            Some(held) if held.id != except => Err(name_held_by(held)),
            _ => Ok(()),
        }
    }

    pub(super) async fn new_bot(
        self: &Arc<Self>,
        profile: &str,
        name: &str,
    ) -> Result<Bot, HandlerError> {
        let name: String = bot::parse_name(name).map_err(bad_name)?.into();
        self.require_bot_name_free(profile, &name, "").await?;
        let scaffold = self.ensure_notebook_scaffold(profile).await;
        let (root, _) = scaffold
            .map_err(|err| failed("prepare the Notebook for the bot folder", err.into()))?;
        let parent = filepath::join(&[&root, FOLDERS_DIR]);
        let named = name.clone();
        let reserved = files::outside(move |fs| bot::reserve_folder(fs, &parent, &named)).await;
        let folder = reserved.map_err(|err| failed("make the bot folder", err.into()))?;
        let made = Bot {
            id: bot::new_id(),
            profile_id: profile.into(),
            name,
            folder: filepath::base(&folder).into(),
            session_id: Uuid::new_v4().to_string(),
            ..Bot::default()
        };
        let message = SpawnSessionMessage {
            id: made.session_id.clone(),
            cwd: folder.clone(),
            profile_id: profile.into(),
            kind: Some(SESSION_KIND_CHAT.into()),
            cols: 80,
            rows: 24,
            label: Some(made.name.clone()),
            ..SpawnSessionMessage::default()
        };
        let policy = SpawnPolicy {
            bot: Some(made.clone()),
            ..SpawnPolicy::default()
        };
        let started = Box::pin(self.run_spawn_pipeline(message, policy, None)).await;
        if let Err(rejected) = started {
            let _ = files::outside(move |fs| fs.remove_dir(&folder)).await;
            #[expect(
                clippy::disallowed_methods,
                reason = "the bot was not started, so nothing of it was stored"
            )]
            self.publish_fact(BOT_CHANGED, &made.id).await;
            return Err(name_refusal(rejected));
        }
        self.keep_skills(&made).await;
        Ok(made)
    }

    pub(super) async fn set_bot(
        self: &Arc<Self>,
        profile: &str,
        named: &str,
        change: ChangedBot,
    ) -> Result<Bot, HandlerError> {
        let mut stored = change.stored;
        let texts = [&stored.name, &stored.description, &stored.instructions];
        let chooses_model = !change.model.is_empty() || !change.effort.is_empty();
        if !chooses_model && texts.into_iter().all(Option::is_none) {
            let why = "pass at least one of name, description, instructions, model or effort";
            return Err(refuse(NOTHING_TO_SET, why).into());
        }
        let current = self.bot_named(profile, named).await?;
        stored.by = Some(self.change_author_of(&current, &change.from).await);
        if let Some(name) = &mut stored.name {
            *name = bot::parse_name(name).map_err(bad_name)?.into();
            self.require_bot_name_free(profile, name, &current.id)
                .await?;
        }
        if let Some(description) = &mut stored.description {
            *description = description.trim().into();
        }
        if chooses_model {
            let chosen = ChatModelMessage {
                session_id: current.session_id.clone(),
                model: change.model,
                effort: Some(change.effort),
                ..ChatModelMessage::new()
            };
            self.call::<_, Nothing>(&CancelCtx::background(), chosen)
                .await?;
        }
        let facts = vec![
            Event::new(BOT_CHANGED, &current.id),
            Event::new(SESSION_RENAMED, &current.session_id),
        ];
        let store = self.store.for_profile(profile);
        let saved = store.set_bot(&current.id, stored, facts).await;
        let saved = saved.map_err(|err| name_refusal(err.into()))?;
        let bot = &saved.bot;
        if saved.written {
            self.announce_committed().await;
            if bot.name != current.name {
                self.link_renamed(&bot.session_id, &bot.name).await;
            }
        }
        for version in &saved.versions {
            self.place_bot_change(bot, version).await;
        }
        Ok(saved.bot)
    }

    /// An `only` that is not 0 is the version that must be the newest.
    pub(super) async fn revert_bot(
        self: &Arc<Self>,
        profile: &str,
        named: &str,
        what: &str,
        only: i64,
        from: &str,
    ) -> Result<Bot, HandlerError> {
        let current = self.bot_named(profile, named).await?;
        let (id, name) = (&current.id, &current.name);
        let by = Some(self.change_author_of(&current, from).await);
        let facts = vec![Event::new(BOT_CHANGED, id)];
        let store = self.store.for_profile(profile);
        let reverted = store.revert_bot(id, what, only, by, facts).await;
        let (reverted, version) = reverted.map_err(|err| -> HandlerError {
            if err.is(Kind::BotNothingToRevert) {
                let why = format!("attn keeps no {what} of {name} from before the newest change");
                refuse(NOTHING_TO_REVERT, why).into()
            } else if err.is(Kind::BotVersionSuperseded) {
                let why =
                    format!("version {only} is not the newest version of the {what} of {name}");
                refuse(NOT_NEWEST, why).into()
            } else {
                err.into()
            }
        })?;
        self.announce_committed().await;
        self.place_bot_change(&reverted, &version).await;
        Ok(reverted)
    }

    pub(super) async fn remove_bot(
        self: &Arc<Self>,
        profile: &str,
        named: &str,
    ) -> Result<Bot, HandlerError> {
        let bot = self.bot_named(profile, named).await?;
        self.remove_routines_of(&bot).await?;
        let closed = SessionClose {
            reason: format!("the bot {} was removed", bot.name),
            with_its_bot: true,
            ..SessionClose::default()
        };
        for worker in self.open_workers_of(&bot).await {
            let teardown = self.begin_session_close_or_abandon(&worker, closed.clone());
            self.finish_session_close(teardown.await?).await;
        }
        let teardown = self.begin_session_close(&bot.session_id, closed, None);
        self.finish_session_close(teardown.await?).await;
        self.queue_kept_chat_logs_prune().await;
        Ok(bot)
    }

    async fn place_bot_change(self: &Arc<Self>, bot: &Bot, version: &Version) {
        let (what, number) = (&version.what, version.version);
        let card = BotCard {
            screen: BOT_CHANGE_SCREEN,
            key: String::new(),
            subject: json!({"bot": bot.id, "what": what, "version": number}),
            text: version.title.clone(),
            by_agent: false,
        };
        if let Err(err) = self.place_bot_card(bot, card).await {
            let id = &bot.id;
            self.logf(&format!(
                "bots: place the card of version {number} of the {what} of {id}: {err}"
            ));
        }
    }

    /// How the newest run of a chat ended, or None before the first end.
    pub(super) async fn newest_end(&self, session: &str) -> Result<Option<End>, HandlerError> {
        let chat = self.open_chat_log().await?.chat(session);
        let newest = chat.last_end().await?;
        if newest == 0 {
            return Ok(None);
        }
        let ends = chat.ends(newest - 1).await?;
        Ok(ends.entries.last().and_then(|entry| match &*entry.data {
            Data::End(end) => Some(end.clone()),
            _ => None,
        }))
    }

    /// The bots that the app shows, which are none while bots are off.
    pub async fn bots_for(&self, profile: &str) -> Vec<WireBot> {
        if !self.bots_on() || profile.is_empty() {
            return Vec::new();
        }
        let bots = self.store.for_profile(profile).bots().await;
        let bots = bots.unwrap_or_else(|err| {
            self.logf(&format!("bots: read the bots of profile {profile}: {err}"));
            Vec::new()
        });
        let mut shown = Vec::new();
        for bot in &bots {
            shown.push(self.bot_wire(bot).await);
        }
        shown
    }

    pub(super) async fn bot_wire(&self, bot: &Bot) -> WireBot {
        WireBot {
            id: bot.id.clone(),
            profile_id: bot.profile_id.clone(),
            name: bot.name.clone(),
            description: filled(&bot.description),
            description_version: bot.description_version,
            instructions: bot.instructions.clone(),
            instructions_version: bot.instructions_version,
            skills_version: bot.skills_version,
            memory_version: bot.memory_version,
            folder: self.bot_folder(bot).await,
            session_id: bot.session_id.clone(),
            last_line: filled(&bot.last_line),
            last_line_at: filled(&bot.last_line_at),
            unread: Some(bot.unread).filter(|unread| *unread > 0),
            start_error: None,
            versions: None,
        }
    }

    /// Empty while the profile's Notebook cannot be reached.
    pub async fn bot_folder(&self, bot: &Bot) -> String {
        match self.notebook_root(&bot.profile_id).await {
            Ok(root) => filepath::join(&[&root, FOLDERS_DIR, &bot.folder]),
            Err(_) => String::new(),
        }
    }

    /// What others changed in the bot that the session runs since its agent was last told, and what it is told of then.
    pub async fn bot_notes(
        &self,
        _: &CancelCtx,
        session: &str,
        mut told: BotTold,
    ) -> (Vec<String>, BotTold) {
        let Some(bot) = self.bot_running(session).await else {
            return (Vec::new(), told);
        };
        let (id, mut notes) = (&bot.id, Vec::new());
        match self
            .others_changed_instructions(&bot, told.instructions)
            .await
        {
            Ok((note, _)) => {
                told.instructions = Some(bot.instructions_version);
                notes.extend(filled(&note));
            }
            Err(err) => {
                let had = told.instructions.unwrap_or_default();
                self.logf(&format!(
                    "bots: read what changed in the instructions of {id} since version {had}: {err}"
                ));
            }
        }
        if let Some(list) = self.skill_list_now(&bot).await
            && let now = mark_of_list(&list)
            && (told.skills.replace(now)).is_some_and(|had| had != now)
        {
            let note = render_text("session", "skills-note", &[("bot_skills", &list)]);
            notes.extend(filled(&note));
        }
        match self.memory_note(&bot, session, told.memory).await {
            Ok((note, newest)) => {
                told.memory = Some(newest);
                notes.extend(filled(&note));
            }
            Err(err) => self.logf(&format!("bots: read the memory of {id}: {err}")),
        }
        if bot.session_id != session {
            return (notes, told);
        }
        match self
            .others_changed_routines(&bot, told.routine_changes)
            .await
        {
            Ok((changed, newest)) => {
                told.routine_changes = Some(newest);
                notes.extend(changed);
            }
            Err(err) => self.logf(&format!(
                "bots: read what changed in the routines of {id}: {err}"
            )),
        }
        (notes, told)
    }

    /// The note on what others changed in the bot's instructions since version `had`, empty for none, and the version that
    /// their newest change made.
    pub(super) async fn others_changed_instructions(
        &self,
        bot: &Bot,
        had: Option<i64>,
    ) -> Result<(String, i64), HandlerError> {
        let Some(had) = had.filter(|had| *had != bot.instructions_version) else {
            return Ok(Default::default());
        };
        let mut kept = self
            .store
            .for_profile(&bot.profile_id)
            .bot_versions(&bot.id)
            .await?;
        kept.retain(|version| version.what == INSTRUCTIONS);
        kept.reverse();
        let Some(unread) = unread_change(&kept, had) else {
            return Ok(Default::default());
        };
        let note = render_text(
            "session",
            "instructions-note",
            &[
                ("reverted", &unread.reverted.to_string()),
                ("unlisted", &unread.unlisted.to_string()),
                ("removed", &unread.removed.join("\n")),
                ("added", &unread.added.join("\n")),
            ],
        );
        Ok((note, unread.newest))
    }
}
