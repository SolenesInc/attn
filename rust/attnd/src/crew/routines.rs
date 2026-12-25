use std::fmt;
use std::time::SystemTime;

use attn_asks::automation::{DefinitionSpec, ScheduledInput, Zone, machine_time_zone};
use attn_documents::bot::Bot;
use attn_foundation::command::HandlerError;
use attn_rt::bus::Event;
use attn_rt::files::{self, Fs};
use attn_rt::golang;
use attn_rt::golang::text::equal_fold;
use attn_store::{AutomationDefinition, AutomationRun};

use super::automations_definitions::CheckedSpec;
use crate::daemon::Daemon;
use crate::daemon::facts::SESSION_RENAMED;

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
        let bot = bot.map_err(|err| super::failed("bot", err))?;
        spec.bot = bot.id.clone();
        let canonical = golang::json(&spec)?;
        Ok((CheckedSpec { spec, canonical }, bot))
    }

    pub(super) async fn bot_with_id(&self, id: &str) -> Result<Option<Bot>, HandlerError> {
        let mut bots = self.store.all_bots().await?.into_iter();
        Ok(bots.find(|bot| bot.bot.id == id).map(|bot| bot.bot))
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
    pub(super) async fn rename_routine_chat(&self, definition: &AutomationDefinition) {
        let Ok(Some(chat)) = self.store.routine_chat_of(definition.id).await else {
            return;
        };
        let store = self.store.for_profile(&definition.profile_id);
        let session = store.session(&chat.session).await;
        let Some(session) = session.filter(|session| session.label != definition.name) else {
            return;
        };
        let (id, name) = (&session.id, &definition.name);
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
