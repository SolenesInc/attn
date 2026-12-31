use std::sync::Arc;
use std::time::UNIX_EPOCH;

use attn_asks::automation::{ScheduleSpec, Zone};
use attn_documents::bot::Bot;
use attn_foundation::command::{
    CODE_NOT_IN_A_RUN, Caller, HandlerError, Refusal, RoutineLsArgs, RoutineNewArgs,
    RoutineRemoveArgs, RoutineReportArgs, RoutineRevertArgs, RoutineRunArgs, RoutineSetArgs,
    RoutineShowArgs, Then, refuse, usage,
};
use attn_harness::cause;
use attn_harness::chatlog::{Batch, Change, NotRunning, Notice, NoticeEvent};
use attn_protocol::{
    Routine, RoutineCatchUp, RoutineListResult, RoutineNewMessage, RoutineRemoveMessage,
    RoutineReportOutcome, RoutineReportResult, RoutineRevertMessage, RoutineRun, RoutineRunMessage,
    RoutineSetMessage, SessionID,
};
use attn_rt::CancelCtx;
use attn_rt::golang::text::equal_fold;
use attn_rt::receive::{Beside, Denied, From, Recovery, Rules, within_profile};
use attn_store::{AUTOMATION_CANCEL_REASON_ROUTINE_CHAT_BUSY, AutomationDefinition, AutomationRun};

use crate::automation_states::trigger_words;
use crate::automations::{RunAsked, new_run_id};
use crate::bot_commands::answers_request;
use crate::bots::BOT_NOT_FOUND;
use crate::prelude::*;
use crate::routine_runs::{RunLine, SKIPPED, skipped_words};
use crate::routines::{ROUTINE_NOT_FOUND, RoutineChange, RoutineScope, home_zone, spec_of};
use attnd_base::crew::filled;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const NO_BOT: &str = "no_bot";

const NO_SUCH_BOT: &str = "bot_not_found";

const OFF: &str = "off";

const WORKING: &str = "working";

const RUNS_LISTED: i64 = 1;

const RUNS_SHOWN: i64 = 10;

pub fn register(f: &mut Features) {
    f.catalog_legacy("routine ls", Daemon::run_routine_ls);
    f.catalog_legacy("routine show", Daemon::run_routine_show);
    f.catalog_legacy("routine new", Daemon::run_routine_new);
    f.catalog_legacy("routine set", Daemon::run_routine_set);
    f.catalog_legacy("routine remove", Daemon::run_routine_remove);
    f.catalog_legacy("routine revert", Daemon::run_routine_revert);
    f.catalog_legacy("routine report", Daemon::run_routine_report);
    f.catalog_legacy("routine run", Daemon::run_routine_run);
    f.commands.app(
        Daemon::routine_new_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &RoutineNewMessage| {
            Box::pin(d.require_bot_in_profile(profile, &m.bot))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::routine_set_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &RoutineSetMessage| {
            Box::pin(d.require_routine_in_profile(profile, m.routine))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::routine_remove_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &RoutineRemoveMessage| {
            Box::pin(d.require_routine_in_profile(profile, m.routine))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::routine_run_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &RoutineRunMessage| {
            Box::pin(d.require_routine_in_profile(profile, m.routine))
        }),
        Recovery::Served,
        answers_request!(),
    );
    f.commands.app(
        Daemon::routine_revert_app,
        Beside,
        within_profile(|d: &Daemon, profile, m: &RoutineRevertMessage| {
            Box::pin(d.require_routine_in_profile(profile, m.routine))
        }),
        Recovery::Served,
        answers_request!(),
    );
}

fn no_bot() -> HandlerError {
    refuse(NO_BOT, "name the bot").into()
}

#[methods]
impl Daemon {
    async fn routine_scope(
        &self,
        caller: &Caller,
        named: &str,
    ) -> Result<RoutineScope, HandlerError> {
        let profile = self.bots_profile(caller).await?;
        let bot = match named.trim() {
            "" => self.bot_running(&caller.session).await,
            named => Some(self.routine_bot(profile.as_str(), named).await?),
        };
        Ok(RoutineScope {
            profile: profile.into_inner(),
            by: SessionID::new(&caller.session),
            bot,
        })
    }

    pub(super) async fn bot_asked(
        &self,
        caller: &Caller,
        named: &str,
    ) -> Result<Bot, HandlerError> {
        let scope = self.routine_scope(caller, named).await?;
        scope.bot.ok_or_else(no_bot)
    }

    async fn routine_bot(&self, profile: &str, named: &str) -> Result<Bot, HandlerError> {
        self.bot_named(profile, named)
            .await
            .map_err(|err| match err.downcast_ref::<Refusal>() {
                Some(refusal) if refusal.code == BOT_NOT_FOUND => {
                    refuse(NO_SUCH_BOT, refusal.message.clone()).into()
                }
                _ => err,
            })
    }

    /// The routine that a name or a number means. A number finds a removed one too, where that is asked for.
    async fn routine_named(
        &self,
        scope: &RoutineScope,
        named: &str,
        removed_too: bool,
    ) -> Result<AutomationDefinition, HandlerError> {
        let named = named.trim();
        if let Some(bot) = &scope.bot {
            let routines = self.store.routines(&bot.id).await?;
            let mut routines = routines.into_iter();
            if let Some(routine) = routines.find(|routine| equal_fold(&routine.name, named)) {
                return Ok(routine);
            }
        }
        let Ok(id) = named.parse::<i64>() else {
            let bot = &scope.bot.as_ref().ok_or_else(no_bot)?.name;
            let why = format!("the bot {bot} has no routine {named}");
            return Err(refuse(ROUTINE_NOT_FOUND, why).into());
        };
        let routine = self.routine_by_id(&scope.profile, id, removed_too).await?;
        match &scope.bot {
            Some(bot) if spec_of(&routine.spec_json).bot != bot.id => {
                let why = format!("the bot {} has no routine {id}", bot.name);
                Err(refuse(ROUTINE_NOT_FOUND, why).into())
            }
            _ => Ok(routine),
        }
    }

    async fn routine_asked(
        &self,
        caller: &Caller,
        bot: &str,
        named: &str,
        removed_too: bool,
    ) -> Result<(RoutineScope, AutomationDefinition), HandlerError> {
        let scope = self.routine_scope(caller, bot).await?;
        let routine = self.routine_named(&scope, named, removed_too).await?;
        Ok((scope, routine))
    }

    async fn run_routine_ls(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: RoutineLsArgs,
    ) -> Result<Then, HandlerError> {
        let bot = self.bot_asked(&caller, &args.bot).await?;
        let mut routines = Vec::new();
        for routine in self.store.routines(&bot.id).await? {
            routines.push(self.routine_wire(&routine, RUNS_LISTED).await?);
        }
        Then::answer(&RoutineListResult { routines })
    }

    async fn run_routine_show(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: RoutineShowArgs,
    ) -> Result<Then, HandlerError> {
        let asked = self.routine_asked(&caller, &args.bot, &args.routine, true);
        let (_, routine) = asked.await?;
        Then::answer(&self.routine_wire(&routine, RUNS_SHOWN).await?)
    }

    async fn run_routine_new(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: RoutineNewArgs,
    ) -> Result<Then, HandlerError> {
        let scope = self.routine_scope(&caller, &args.bot).await?;
        let bot = scope.bot.as_ref().ok_or_else(no_bot)?;
        let schedule = ScheduleSpec {
            cron: args.cron,
            at: args.at,
            time_zone: args.time_zone,
        };
        let (name, prompt, catch_up) = (&args.name, args.prompt, &args.catch_up);
        let made = self.new_routine(&ctx, &scope, bot, name, prompt, schedule, catch_up);
        Then::answer(&self.routine_wire(&made.await?, 0).await?)
    }

    async fn run_routine_set(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: RoutineSetArgs,
    ) -> Result<Then, HandlerError> {
        let asked = self.routine_asked(&caller, &args.bot, &args.routine, false);
        let (scope, routine) = asked.await?;
        let change = RoutineChange {
            name: filled(&args.name),
            cron: filled(&args.cron),
            at: filled(&args.at),
            time_zone: args.time_zone,
            catch_up: filled(&args.catch_up),
            prompt: filled(&args.prompt),
            enabled: args.enabled,
            revision: None,
        };
        let set = self.set_routine(&ctx, &scope, routine, change).await?;
        Then::answer(&self.routine_wire(&set, 0).await?)
    }

    async fn run_routine_remove(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: RoutineRemoveArgs,
    ) -> Result<Then, HandlerError> {
        let asked = self.routine_asked(&caller, &args.bot, &args.routine, false);
        let (scope, routine) = asked.await?;
        let removed = self.remove_routine(&ctx, &scope, &routine, None).await?;
        Then::answer(&self.routine_wire(&removed, 0).await?)
    }

    async fn run_routine_revert(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: RoutineRevertArgs,
    ) -> Result<Then, HandlerError> {
        let asked = self.routine_asked(&caller, &args.bot, &args.routine, true);
        let (scope, routine) = asked.await?;
        let reverted = self.revert_routine(&ctx, &scope, &routine, None).await?;
        Then::answer(&self.routine_wire(&reverted, 0).await?)
    }

    async fn run_routine_run(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: RoutineRunArgs,
    ) -> Result<Then, HandlerError> {
        let asked = self.routine_asked(&caller, &args.bot, &args.routine, false);
        let (scope, routine) = asked.await?;
        let run = self.run_routine_now(&ctx, &scope.profile, &routine).await?;
        Then::answer(&self.routine_run_wire(run, &home_zone().await).await)
    }

    async fn run_routine_now(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        routine: &AutomationDefinition,
    ) -> Result<AutomationRun, HandlerError> {
        let name = &routine.name;
        if !routine.enabled {
            return Err(refuse(OFF, format!("the routine {name} is off")).into());
        }
        let asked = RunAsked {
            scope: profile,
            id: routine.id,
            request: &new_run_id(),
            wait: true,
        };
        let run = self.run_automation(ctx, asked, "{}").await?;
        if run.cancel_reason == AUTOMATION_CANCEL_REASON_ROUTINE_CHAT_BUSY {
            let why =
                format!("the last run of the routine {name} still works, or was just stopped");
            return Err(refuse(WORKING, why).into());
        }
        Ok(run)
    }

    async fn run_routine_report(
        self: Arc<Self>,
        ctx: CancelCtx,
        caller: Caller,
        args: RoutineReportArgs,
    ) -> Result<Then, HandlerError> {
        let report = args.report.trim();
        if report.is_empty() {
            return Err(usage("{report} is empty").into());
        }
        let not_in_a_run = || {
            let why = "{attn routine report} works only in a routine's run.";
            refuse(CODE_NOT_IN_A_RUN, why).into()
        };
        if self
            .routine_chat_of_session(&caller.session)
            .await
            .is_none()
        {
            return Err(not_in_a_run());
        }
        let noted = self.note_on_run(&ctx, &caller.session, NoticeEvent::REPORTED, report);
        noted
            .await
            .map_err(|err| match cause::<NotRunning>(&*err) {
                Some(_) => not_in_a_run(),
                None => err,
            })?;
        let outcome = RoutineReportOutcome::HandedAtEnd;
        Then::answer(&RoutineReportResult { outcome })
    }

    /// Puts a notice on the run that the chat is in.
    pub async fn note_on_run(
        &self,
        ctx: &CancelCtx,
        session: &str,
        event: NoticeEvent,
        text: &str,
    ) -> Result<(), HandlerError> {
        self.chat_of(session).await?.hear(ctx, session).await?;
        let log = self.open_chat_log().await?;
        let now = self.clock.now().duration_since(UNIX_EPOCH);
        let notice = Notice {
            event,
            text: text.into(),
            at: now.unwrap_or_default().as_millis() as i64,
            ..Notice::default()
        };
        let batch = Batch {
            entries: vec![Change::Note(notice)],
            ..Batch::default()
        };
        log.chat(session).commit(batch).await?;
        Ok(())
    }

    async fn routine_new_app(self: Arc<Self>, from: From<Self>, m: RoutineNewMessage) {
        let profile = from.profile;
        let made = async {
            self.bots_refusal()?;
            let bot = self.routine_bot(&profile, &m.bot).await?;
            let scope = RoutineScope::of_app(&profile);
            let schedule = ScheduleSpec {
                cron: m.cron.unwrap_or_default(),
                at: m.at.unwrap_or_default(),
                time_zone: m.time_zone.unwrap_or_default(),
            };
            let catch_up = m.catch_up.unwrap_or_default();
            let ctx = self.life.ctx();
            self.new_routine(
                ctx,
                &scope,
                &bot,
                &m.name,
                m.prompt,
                schedule,
                catch_up.as_str(),
            )
            .await
        };
        let made = made.await.map(drop);
        self.answer_bot_command(&from.client, &m.request_id, made);
    }

    async fn routine_set_app(self: Arc<Self>, from: From<Self>, m: RoutineSetMessage) {
        let profile = from.profile;
        let set = async {
            self.bots_refusal()?;
            let routine = self.routine_by_id(&profile, m.routine, false).await?;
            let change = RoutineChange {
                name: m.name,
                cron: m.cron,
                at: m.at,
                time_zone: m.time_zone,
                catch_up: m.catch_up.map(|c| c.as_str().to_owned()),
                prompt: m.prompt,
                enabled: m.enabled,
                revision: m.revision,
            };
            let scope = RoutineScope::of_app(&profile);
            self.set_routine(self.life.ctx(), &scope, routine, change)
                .await
        };
        let set = set.await.map(drop);
        self.answer_bot_command(&from.client, &m.request_id, set);
    }

    async fn routine_remove_app(self: Arc<Self>, from: From<Self>, m: RoutineRemoveMessage) {
        let profile = from.profile;
        let removed = async {
            self.bots_refusal()?;
            let routine = self.routine_by_id(&profile, m.routine, false).await?;
            let scope = RoutineScope::of_app(&profile);
            self.remove_routine(self.life.ctx(), &scope, &routine, m.revision)
                .await
        };
        let removed = removed.await.map(drop);
        self.answer_bot_command(&from.client, &m.request_id, removed);
    }

    async fn routine_run_app(self: Arc<Self>, from: From<Self>, m: RoutineRunMessage) {
        let profile = from.profile;
        let run = async {
            self.bots_refusal()?;
            let routine = self.routine_by_id(&profile, m.routine, false).await?;
            self.run_routine_now(self.life.ctx(), &profile, &routine)
                .await
        };
        let run = run.await.map(drop);
        self.answer_bot_command(&from.client, &m.request_id, run);
    }

    async fn routine_revert_app(self: Arc<Self>, from: From<Self>, m: RoutineRevertMessage) {
        let profile = from.profile;
        let reverted = async {
            self.bots_refusal()?;
            let routine = self.routine_by_id(&profile, m.routine, true).await?;
            let scope = RoutineScope::of_app(&profile);
            self.revert_routine(self.life.ctx(), &scope, &routine, m.revision)
                .await
        };
        let reverted = reverted.await.map(drop);
        self.answer_bot_command(&from.client, &m.request_id, reverted);
    }

    async fn require_routine_in_profile(&self, profile: &str, id: i64) -> Result<(), Denied> {
        let found = self.routine_by_id(profile, id, true).await;
        found.map(drop).map_err(|err| Denied {
            reason: err.to_string(),
            refusal: None,
        })
    }

    async fn routine_wire(
        &self,
        definition: &AutomationDefinition,
        runs: i64,
    ) -> Result<Routine, HandlerError> {
        let spec = spec_of(&definition.spec_json);
        let id = definition.id;
        let schedule = spec.trigger.schedule.as_ref();
        let schedule = schedule.ok_or_else(|| format!("routine {id} has no schedule"))?;
        let removed = definition.deleted_at.is_some();
        let next = self
            .automation_next_run(definition, schedule, self.clock.now())
            .await;
        let mut session = None;
        if let Some(chat) = self.store.routine_chat_of(id).await? {
            let store = self.store.for_profile(&definition.profile_id);
            if store.session(chat.session.as_str()).await.is_some() {
                session = Some(chat.session);
            }
        }
        let mut shown = Vec::new();
        if runs > 0 {
            let zone = home_zone().await;
            for line in self.routine_run_lines(id, runs).await? {
                match line {
                    RunLine::Ran(run) => shown.push(self.routine_run_wire(run, &zone).await),
                    RunLine::Skipped(_) if runs == RUNS_LISTED => {}
                    RunLine::Skipped(times) => shown.push(RoutineRun {
                        at: zone.rfc3339(self.routine_run_due(&times.newest).await),
                        id: times.newest.id,
                        state: SKIPPED.into(),
                        outcome: None,
                        line: Some(skipped_words(times.count)),
                    }),
                }
            }
        }
        Ok(Routine {
            id,
            name: definition.name.clone(),
            cron: filled(&schedule.cron),
            at: filled(&schedule.at),
            time_zone: filled(&schedule.time_zone),
            when: trigger_words(&spec),
            bot: spec.bot,
            catch_up: RoutineCatchUp::from_wire(spec.trigger.catch_up),
            prompt: spec.prompt,
            enabled: definition.enabled,
            revision: definition.revision,
            removed,
            next_run_at: next.filter(|_| !removed).map(|next| next.text),
            session,
            runs: Some(shown).filter(|runs| !runs.is_empty()),
        })
    }

    async fn routine_run_wire(&self, run: AutomationRun, home: &Zone) -> RoutineRun {
        RoutineRun {
            at: home.rfc3339(self.routine_run_due(&run).await),
            id: run.id,
            state: run.state,
            outcome: filled(&run.outcome),
            line: filled(&run.line),
        }
    }
}
