use std::fmt;
use std::sync::Arc;
use std::time::SystemTime;

use attn_asks::automation::{
    API_VERSION, DefinitionSpec, ScheduleError, ScheduleSpec, ScheduledInput, TriggerSpec, Zone,
    machine_time_zone,
};
use attn_documents::bot::Bot;
use attn_foundation::command::{HandlerError, refuse};
use attn_harness::cause;
use attn_protocol::SessionID;
use attn_rt::bus::Event;
use attn_rt::files::Fs;
use attn_rt::golang::text::equal_fold;
use attn_rt::{CancelCtx, files, golang};
use attn_store::{AutomationDefinition, AutomationRun, RoutineChat, SessionClose};

use crate::automations_definitions::{
    AutomationChange, AutomationRefusal, CheckedSpec, NOTHING_TO_REVERT, REVISION_CONFLICT,
    VALIDATION, refused, unguarded,
};
use crate::prelude::*;
use attnd_base::daemon::facts::SESSION_RENAMED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub(super) const ROUTINE_NOT_FOUND: &str = "not_found";

const EXISTS: &str = "exists";

const BAD_SCHEDULE: &str = "bad_schedule";

const PASSED: &str = "passed";

const INVALID: &str = "invalid";

const NOTHING_TO_SET: &str = "nothing_to_set";

const SCHEDULED: &str = "scheduled";

const LATEST: &str = "latest";

/// Who acts on routines, where, and as which bot.
pub struct RoutineScope {
    pub profile: String,
    pub by: SessionID,
    pub bot: Option<Bot>,
}

impl RoutineScope {
    /// The user, in the app.
    pub(super) fn of_app(profile: &str) -> RoutineScope {
        RoutineScope {
            profile: profile.into(),
            by: SessionID::default(),
            bot: None,
        }
    }

    fn change(&self) -> AutomationChange {
        AutomationChange {
            by: self.by.clone(),
            reverted: false,
        }
    }
}

/// What a routine is given anew. None keeps what it has.
#[derive(Default)]
pub(super) struct RoutineChange {
    pub name: Option<String>,
    pub cron: Option<String>,
    pub at: Option<String>,
    pub time_zone: Option<String>,
    pub catch_up: Option<String>,
    pub prompt: Option<String>,
    pub enabled: Option<bool>,
    /// The revision that was changed, when the caller saw one.
    pub revision: Option<i64>,
}

impl RoutineChange {
    fn changes_spec(&self) -> bool {
        let texts = [
            &self.name,
            &self.cron,
            &self.at,
            &self.time_zone,
            &self.catch_up,
            &self.prompt,
        ];
        texts.into_iter().any(Option::is_some)
    }

    pub fn apply_to(self, spec: &mut DefinitionSpec) {
        if let Some(name) = self.name {
            spec.name = name.trim().into();
        }
        if let Some(prompt) = self.prompt {
            spec.prompt = prompt;
        }
        if let Some(catch_up) = self.catch_up {
            spec.trigger.catch_up = catch_up;
        }
        let schedule = spec.trigger.schedule.get_or_insert_default();
        if let Some(cron) = self.cron {
            (schedule.cron, schedule.at) = (cron, String::new());
        }
        if let Some(at) = self.at {
            (schedule.cron, schedule.at) = (String::new(), at);
        }
        if let Some(time_zone) = self.time_zone {
            schedule.time_zone = time_zone;
        }
    }
}

fn routine_moved(routine: &AutomationDefinition) -> HandlerError {
    let (name, revision) = (&routine.name, routine.revision);
    let why = format!("the routine {name} is at revision {revision} now");
    refuse(REVISION_CONFLICT, why).into()
}

fn routine_refusal(err: HandlerError) -> HandlerError {
    let Some(refusal) = cause::<AutomationRefusal>(&*err) else {
        return err;
    };
    let message = refusal.to_string();
    let (code, message) = match refusal.code {
        REVISION_CONFLICT => (REVISION_CONFLICT, message),
        NOTHING_TO_REVERT => (
            NOTHING_TO_REVERT,
            "the routine has no earlier version".into(),
        ),
        _ if cause::<RoutineNameTaken>(&*err).is_some() => (EXISTS, message),
        _ => match cause::<ScheduleError>(&*err) {
            Some(ScheduleError::TimePassed(_)) => (PASSED, message),
            Some(ScheduleError::Invalid(_)) => (BAD_SCHEDULE, message.replace("schedule.", "")),
            None => (INVALID, message),
        },
    };
    refuse(code, message).into()
}

#[derive(Debug)]
pub(super) struct RoutineNameTaken {
    bot: String,
    name: String,
}

impl fmt::Display for RoutineNameTaken {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            to,
            "the bot {} has the routine {} already",
            self.bot, self.name
        )
    }
}

impl std::error::Error for RoutineNameTaken {}

/// What a stored definition says, or nothing when it cannot be read.
pub(super) fn spec_of(spec_json: &str) -> DefinitionSpec {
    serde_json::from_str(spec_json).unwrap_or_default()
}

/// Empty when this machine does not say where it is, which reads as UTC.
pub(super) fn home_time_zone(fs: &Fs) -> String {
    machine_time_zone(fs).unwrap_or_default()
}

/// UTC for a zone that this machine does not know.
fn zone_named(fs: &Fs, name: &str) -> Zone {
    Zone::load(fs, name).unwrap_or_else(|_| Zone::utc())
}

pub(super) async fn home_zone() -> Zone {
    files::run(|fs| zone_named(fs, &home_time_zone(fs))).await
}

/// The zone in which a run of the automation is told to the user.
pub(super) async fn run_zone(spec: &DefinitionSpec) -> Zone {
    let of_bot = !spec.bot.is_empty();
    let named = spec.trigger.schedule.as_ref();
    let named = named.map(|schedule| schedule.time_zone.clone());
    files::run(move |fs| match of_bot {
        true => zone_named(fs, &home_time_zone(fs)),
        false => zone_named(fs, &named.unwrap_or_default()),
    })
    .await
}

#[methods]
impl Daemon {
    /// The time that a run was meant for, which is when it was made for one that no schedule started.
    pub(super) async fn routine_run_due(&self, run: &AutomationRun) -> SystemTime {
        let occurrence = self.store.automation_occurrence(&run.occurrence_id).await;
        let payload = occurrence.ok().flatten().map(|found| found.payload_json);
        let scheduled: Option<ScheduledInput> =
            payload.and_then(|payload| serde_json::from_str(&payload).ok());
        scheduled
            .and_then(|scheduled| golang::parse_rfc3339(&scheduled.intended_at))
            .unwrap_or(run.created_at)
    }

    pub(super) async fn routine_by_id(
        &self,
        profile: &str,
        id: i64,
        removed_too: bool,
    ) -> Result<AutomationDefinition, HandlerError> {
        let store = self.store.for_profile(profile);
        let found = match removed_too {
            true => store.automation_definition_including_deleted(id).await?,
            false => store.automation_definition(id).await?,
        };
        let routine = found.filter(|found| !spec_of(&found.spec_json).bot.is_empty());
        routine.ok_or_else(|| {
            let why = format!("this profile has no routine {id}");
            refuse(ROUTINE_NOT_FOUND, why).into()
        })
    }

    #[expect(clippy::too_many_arguments, reason = "each is a field of the routine")]
    pub(super) async fn new_routine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &RoutineScope,
        bot: &Bot,
        name: &str,
        prompt: String,
        schedule: ScheduleSpec,
        catch_up: &str,
    ) -> Result<AutomationDefinition, HandlerError> {
        let catch_up = if catch_up.is_empty() {
            LATEST
        } else {
            catch_up
        };
        let spec = DefinitionSpec {
            api_version: API_VERSION.into(),
            name: name.trim().into(),
            bot: bot.id.clone(),
            prompt,
            trigger: TriggerSpec {
                kind: SCHEDULED.into(),
                schedule: Some(schedule),
                catch_up: catch_up.into(),
                ..TriggerSpec::default()
            },
            ..DefinitionSpec::default()
        };
        self.save_routine(ctx, scope, spec, None).await
    }

    pub(super) async fn set_routine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &RoutineScope,
        mut routine: AutomationDefinition,
        change: RoutineChange,
    ) -> Result<AutomationDefinition, HandlerError> {
        let enabled = change.enabled;
        if !change.changes_spec() && enabled.is_none() {
            return Err(refuse(NOTHING_TO_SET, "nothing to change").into());
        }
        if change.cron.is_some() && change.at.is_some() {
            let why = "a routine has a cron or an at, not both";
            return Err(refuse(BAD_SCHEDULE, why).into());
        }
        if change.revision.is_some_and(|seen| seen != routine.revision) {
            return Err(routine_moved(&routine));
        }
        if change.changes_spec() {
            let mut spec = spec_of(&routine.spec_json);
            change.apply_to(&mut spec);
            let saved = self.save_routine(ctx, scope, spec, Some(routine.revision));
            routine = saved.await?;
        }
        if let Some(enabled) = enabled {
            routine = self
                .automation_set_enabled(ctx, &scope.profile, routine.id, enabled)
                .await?;
        }
        Ok(routine)
    }

    async fn save_routine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &RoutineScope,
        spec: DefinitionSpec,
        revision: Option<i64>,
    ) -> Result<AutomationDefinition, HandlerError> {
        let profile = &scope.profile;
        let raw = golang::json(&spec)?;
        let checked = self.validate_automation_spec(&raw, profile).await;
        let checked = checked.map_err(|err| routine_refusal(refused(VALIDATION, err)))?;
        let unmoved = |existing: Option<&AutomationDefinition>| {
            let same = |existing: &AutomationDefinition| {
                existing.deleted_at.is_none() && Some(existing.revision) == revision
            };
            if revision.is_none() || existing.is_some_and(same) {
                return Ok(());
            }
            let why = "the routine changed while you were changing it";
            Err(refused(REVISION_CONFLICT, why))
        };
        let saved =
            self.save_automation(ctx, checked, profile, &unmoved, None, false, scope.change());
        saved.await.map_err(routine_refusal)
    }

    pub(super) async fn remove_routine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &RoutineScope,
        routine: &AutomationDefinition,
        revision: Option<i64>,
    ) -> Result<AutomationDefinition, HandlerError> {
        let unmoved = |existing: Option<&AutomationDefinition>| match (revision, existing) {
            (Some(seen), Some(existing)) if existing.revision != seen => {
                Err(routine_moved(existing))
            }
            _ => Ok(()),
        };
        let (profile, id) = (&scope.profile, routine.id);
        self.automation_remove(ctx, profile, id, &unmoved, scope.change())
            .await?;
        self.routine_by_id(profile, id, true).await
    }

    pub(super) async fn revert_routine(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        scope: &RoutineScope,
        routine: &AutomationDefinition,
        revision: Option<i64>,
    ) -> Result<AutomationDefinition, HandlerError> {
        if revision.is_some_and(|seen| seen != routine.revision) {
            return Err(routine_moved(routine));
        }
        let reverted = self.automation_revert(ctx, &scope.profile, routine.id, scope.by.clone());
        reverted.await.map_err(routine_refusal)
    }

    pub(super) async fn close_routine_chat(
        self: &Arc<Self>,
        chat: &RoutineChat,
        reason: String,
    ) -> Result<(), HandlerError> {
        if self
            .store
            .for_profile(&chat.profile_id)
            .session(chat.session.as_str())
            .await
            .is_none()
        {
            return Ok(());
        }
        let closed = SessionClose {
            reason,
            ..SessionClose::default()
        };
        let teardown = self.begin_session_close(chat.session.as_str(), closed, None);
        self.finish_session_close(teardown.await?).await;
        Ok(())
    }

    /// Whether the chat of a removed routine has a turn or a worker to wait for. What came of the worker is read there.
    pub(super) async fn removed_routine_still_works(&self, routine: i64) -> bool {
        match self.store.routine_chat_of(routine).await {
            Ok(Some(chat)) => {
                self.chat_works(chat.session.as_str()).await
                    || !self
                        .open_workers_below(chat.session.as_str())
                        .await
                        .is_empty()
            }
            Ok(None) => false,
            Err(err) => {
                self.logf(&format!("routines: read the chat of {routine}: {err}"));
                true
            }
        }
    }

    pub(super) async fn close_removed_routine_chat(
        self: &Arc<Self>,
        routine: i64,
    ) -> Result<(), HandlerError> {
        match self.store.routine_chat_of(routine).await? {
            Some(chat) => {
                let reason = format!("the routine {} was removed", chat.name);
                self.close_routine_chat(&chat, reason).await
            }
            None => Ok(()),
        }
    }

    pub(super) async fn remove_routines_of(
        self: &Arc<Self>,
        bot: &Bot,
    ) -> Result<(), HandlerError> {
        for routine in self.store.routines(&bot.id).await? {
            self.remove_automation(self.life.ctx(), &bot.profile_id, routine.id, &unguarded)
                .await?;
        }
        for chat in self.store.routine_chats().await? {
            if chat.bot == bot.id {
                let reason = format!("the bot {} was removed", bot.name);
                self.close_routine_chat(&chat, reason).await?;
            }
        }
        Ok(())
    }

    async fn require_routine_name_free(
        &self,
        bot: &Bot,
        name: &str,
        except: i64,
    ) -> Result<(), HandlerError> {
        let routines = self.store.routines(&bot.id).await?;
        let mut others = routines.into_iter().filter(|routine| routine.id != except);
        match others.find(|routine| equal_fold(&routine.name, name)) {
            None => Ok(()),
            Some(taken) => Err(RoutineNameTaken {
                bot: bot.name.clone(),
                name: taken.name,
            }
            .into()),
        }
    }

    pub(super) async fn address_routine(
        &self,
        checked: CheckedSpec,
        existing: Option<&AutomationDefinition>,
        profile: &str,
        names_desktop: bool,
    ) -> Result<CheckedSpec, HandlerError> {
        let was = existing.map(|existing| spec_of(&existing.spec_json).bot);
        let had_bot = was.as_ref().is_some_and(|was| !was.is_empty());
        if checked.spec.bot.is_empty() && !had_bot {
            return Ok(checked);
        }
        let mut checked = checked;
        if !checked.spec.bot.is_empty() {
            if names_desktop {
                return Err(
                    "an automation that runs as a bot opens no desktop; leave out the launch desktop"
                        .into(),
                );
            }
            let (addressed, bot) = self.address_automation_bot(checked.spec, profile).await?;
            let spec = &addressed.spec;
            self.require_routine_name_free(&bot, &spec.name, spec.id)
                .await?;
            checked = addressed;
        }
        if was.is_some_and(|was| was != checked.spec.bot) {
            return Err(
                "an automation keeps the bot it was made with; make a new one instead".into(),
            );
        }
        Ok(checked)
    }

    /// Names the bot by its id, as it is stored.
    pub(super) async fn address_automation_bot(
        &self,
        mut spec: DefinitionSpec,
        profile: &str,
    ) -> Result<(CheckedSpec, Bot), HandlerError> {
        self.bots_refusal()?;
        let bot = self.bot_named(profile, &spec.bot).await;
        let bot = bot.map_err(|err| attnd_base::crew::failed("bot", err))?;
        spec.bot = bot.id.clone();
        let canonical = golang::json(&spec)?;
        Ok((CheckedSpec { spec, canonical }, bot))
    }

    pub(super) async fn bot_with_id(&self, id: &str) -> Result<Option<Bot>, HandlerError> {
        let mut bots = self.store.all_bots().await?.into_iter();
        Ok(bots.find(|bot| bot.id == id))
    }

    /// The bot that the session runs, as its own chat or for one of its routines.
    pub async fn bot_running(&self, session: &str) -> Option<Bot> {
        if session.is_empty() {
            return None;
        }
        if let Some(bot) = self.bot_of_session(session).await {
            return Some(bot);
        }
        let chat = self.routine_chat_of_session(session).await?;
        self.bot_with_id(&chat.bot).await.unwrap_or_else(|err| {
            self.logf(&format!(
                "routines: read the bot of session {session}: {err}"
            ));
            None
        })
    }

    /// Gives the chat of a routine the routine's name.
    pub(super) async fn rename_routine_chat(self: &Arc<Self>, definition: &AutomationDefinition) {
        let Ok(Some(chat)) = self.store.routine_chat_of(definition.id).await else {
            return;
        };
        let store = self.store.for_profile(&definition.profile_id);
        let session = store.session(chat.session.as_str()).await;
        let Some(session) = session.filter(|session| session.label != definition.name) else {
            return;
        };
        let (id, name) = (session.id.as_str(), &definition.name);
        let facts = vec![Event::new(SESSION_RENAMED, id)];
        if let Err(err) = store.update_session_label(id, name, facts).await {
            let routine = definition.id;
            return self.logf(&format!(
                "routines: rename the routine chat of {routine}: {err}"
            ));
        }
        self.announce_committed().await;
        self.link_renamed(id, name).await;
    }
}
