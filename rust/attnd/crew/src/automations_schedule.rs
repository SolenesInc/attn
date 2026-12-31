use std::env::var;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_asks::automation::{
    DefinitionSpec, GuardResult, ScheduledInput, Target, compile_schedule, effective,
    resolved_trigger_policy, run_guard, scheduled_occurrence_key,
};
use attn_foundation::command::HandlerError;
use attn_machine::jobs::HandlerConfig;
use attn_rt::golang::parse_duration;
use attn_rt::{CancelCtx, files, golang, pausepoint};
use attn_store::{
    AUTOMATION_BINDING_RELEASED_OTHER_MACHINE, AUTOMATION_BINDING_RELEASED_UNRESUMABLE,
    AUTOMATION_RUN_STATE_DELIVERED, AUTOMATION_RUN_STATE_FAILED, AUTOMATION_RUN_STATE_PENDING,
    AutomationDefinition, AutomationGuardCheck,
};
use futures_util::future::join_all;

use crate::automations_broadcast::automation_changed;
use crate::prelude::*;
use crate::routines::home_time_zone;
use attnd_base::pausepoints::AUTOMATION_RUN_RESERVED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const KIND: &str = "automation_schedule";

const EVERY: Duration = Duration::from_secs(60);

const TICK_TIMEOUT: Duration = Duration::from_secs(2 * 60);

/// How late a run that skips what it missed may still start.
const SKIP_GRACE: Duration = Duration::from_secs(5 * 60);

/// A schedule that missed more times than this starts over from now.
const MAX_MISSED: usize = 1_000_000;

const SINGLETON: &str = "singleton";

pub fn register(f: &mut Features) {
    let config = HandlerConfig {
        timeout: TICK_TIMEOUT,
        ..HandlerConfig::default()
    };
    f.cron(
        KIND,
        Runs::AtHome,
        |_| Some(interval()),
        config,
        |d, ctx, _| async move {
            d.observe_schedules(&ctx).await;
            Ok("null".into())
        },
    );
}

/// A positive duration of the environment, or the usual one.
pub(super) fn interval_from_env(name: &str, usual: Duration) -> Duration {
    let set = var(name).ok().and_then(|set| parse_duration(set.trim()));
    set.filter(|every| !every.is_zero()).unwrap_or(usual)
}

fn interval() -> Duration {
    interval_from_env("ATTN_AUTOMATION_SCHEDULE_INTERVAL", EVERY)
}

/// An automation whose time has come.
pub struct Due {
    definition: AutomationDefinition,
    spec: DefinitionSpec,
    intended: SystemTime,
    /// None before its guard ran, and when it has none.
    guarded: Option<GuardResult>,
}

#[methods]
impl Daemon {
    async fn observe_schedules(self: &Arc<Self>, job: &CancelCtx) {
        if self.is_recovering() || self.move_holds_agents().is_some() {
            return;
        }
        let Some(home) = self.role.context() else {
            return;
        };
        let Some(_held) = self.life.hold("observeDueSchedules") else {
            return;
        };
        let (ctx, _guard) = job.with_cancel();
        let observed = self.observe_due_schedules(&ctx, self.clock.now());
        tokio::pin!(observed);
        tokio::select! {
            () = &mut observed => {}
            _ = home.done() => {
                ctx.cancel();
                observed.await;
            }
        }
    }

    async fn observe_due_schedules(self: &Arc<Self>, ctx: &CancelCtx, now: SystemTime) {
        {
            let _automations = self.crew.automations.lock().await;
            if let Err(err) = self.save_launched_runs().await {
                self.logf(&format!("automation launch persistence: {err}"));
            }
        }
        let definitions = match self
            .store
            .across_profiles("daemon-wide scheduler scans all automations")
            .automation_definitions()
            .await
        {
            Ok(definitions) => definitions,
            Err(err) => {
                return self.logf(&format!(
                    "automation schedule observation list definitions: {err}"
                ));
            }
        };
        let home_zone = files::run(home_time_zone).await;
        let (mut due, mut one_time) = (Vec::new(), Vec::new());
        for definition in definitions {
            let id = definition.id;
            let mut spec: DefinitionSpec = match serde_json::from_str(&definition.spec_json) {
                Ok(spec) => spec,
                Err(err) => {
                    self.logf(&format!(
                        "automation schedule observation parse {id}: {err}"
                    ));
                    continue;
                }
            };
            if let Some(schedule) = &mut spec.trigger.schedule {
                *schedule = schedule.on_home_clock(&home_zone);
                if schedule.one_time() {
                    one_time.push(id);
                }
            }
            if definition.enabled && spec.trigger.kind == "scheduled" {
                due.extend(self.due_automation(definition, spec, now).await);
            }
        }
        if !self.run_guards(ctx, &mut due).await {
            return;
        }
        for due in due {
            let id = due.definition.id;
            if !due.spec.trigger.guard.is_empty() {
                let Some(result) = &due.guarded else {
                    continue;
                };
                match self.guard_lets_run(&due, result, now).await {
                    Ok(true) => {}
                    Ok(false) => {
                        self.advance_schedule(id, now).await;
                        continue;
                    }
                    Err(err) => {
                        self.logf(&format!("automation guard check {id}: {err}"));
                        continue;
                    }
                }
            }
            if let Err(err) = self.start_scheduled_run(&due, now).await {
                self.logf(&format!("automation schedule observation {id}: {err}"));
                continue;
            }
            self.advance_schedule(id, now).await;
        }
        self.remove_finished_one_time_automations(&one_time, &home_zone, now)
            .await;
    }

    /// Runs the guards beside each other. False when the time for them ended.
    async fn run_guards(&self, ctx: &CancelCtx, due: &mut [Due]) -> bool {
        let guarded = |due: &Due| !due.spec.trigger.guard.is_empty();
        if due.iter().any(guarded) {
            let env = self.login_env.latest(ctx).await;
            if let Some(err) = ctx.err() {
                self.logf(&format!("automation guards not run: {err}"));
                return false;
            }
            let env = Some(&env[..]).filter(|env| !env.is_empty());
            let checks = due
                .iter_mut()
                .filter(|due| guarded(due))
                .map(|due| async move {
                    let trigger = &due.spec.trigger;
                    let run = run_guard(ctx, &due.spec.location.path, env, &trigger.guard);
                    due.guarded = self.life.run("automationGuard", run).await;
                });
            join_all(checks).await;
        }
        ctx.err().is_none()
    }

    /// Removes each automation that ran at its one time, or was off then.
    async fn remove_finished_one_time_automations(
        self: &Arc<Self>,
        ids: &[i64],
        home_zone: &str,
        now: SystemTime,
    ) {
        if ids.is_empty() {
            return;
        }
        let _automations = self.crew.automations.lock().await;
        for &id in ids {
            let removed = async {
                match self
                    .one_time_automation_finished(id, home_zone, now)
                    .await?
                {
                    true => self.remove_automation_held(id, now).await,
                    false => Ok(()),
                }
            };
            if let Err(err) = removed.await {
                self.logf(&format!(
                    "automation schedule observation remove one-time {id}: {err}"
                ));
            }
        }
    }

    async fn one_time_automation_finished(
        &self,
        id: i64,
        home_zone: &str,
        now: SystemTime,
    ) -> Result<bool, HandlerError> {
        let Some(definition) = self
            .store
            .across_profiles("check one-time automation completion by id")
            .automation_definition(id)
            .await?
        else {
            return Ok(false);
        };
        let spec: DefinitionSpec = serde_json::from_str(&definition.spec_json)?;
        let runs_command = matches!(spec.target(), Target::Command(_));
        let Some(schedule) = spec.trigger.schedule else {
            return Ok(false);
        };
        let schedule = Arc::new(schedule.on_home_clock(home_zone));
        let passed = |at: SystemTime| {
            let schedule = schedule.clone();
            files::run(move |fs| schedule.one_time_passed(fs, at))
        };
        if !passed(now).await? {
            return Ok(false);
        }
        if definition.enabled {
            match self
                .store
                .for_profile(&definition.profile_id)
                .automation_schedule_cursor(id)
                .await?
            {
                Some(handled) if passed(handled).await? => {}
                _ => return Ok(false),
            }
        }
        if runs_command && self.newest_run_failed(id).await? {
            return Ok(false);
        }
        Ok(!self.store.automation_has_pending_run(id).await?)
    }

    async fn newest_run_failed(&self, id: i64) -> Result<bool, HandlerError> {
        let newest = self
            .store
            .across_profiles("check newest run of one-time automation by id")
            .automation_runs_with_occurrence_keys(id, 1)
            .await?;
        Ok(newest
            .first()
            .is_some_and(|newest| newest.run.state == AUTOMATION_RUN_STATE_FAILED))
    }

    /// Whether the guard found something that no earlier run was started for. The automation is skipped otherwise.
    async fn guard_lets_run(
        &self,
        due: &Due,
        result: &GuardResult,
        now: SystemTime,
    ) -> Result<bool, HandlerError> {
        let (id, guard) = (due.definition.id, &due.spec.trigger.guard);
        let previous = self
            .store
            .for_profile(&due.definition.profile_id)
            .automation_guard_check(id)
            .await?;
        let handled = previous.filter(|previous| {
            let handling = [AUTOMATION_RUN_STATE_PENDING, AUTOMATION_RUN_STATE_DELIVERED];
            previous.guard == *guard && handling.contains(&&previous.handled_run_state[..])
        });
        let handled = handled.map(|previous| previous.handled_output);
        let outcome = if !result.failure.is_empty() {
            self.logf(&format!("automation guard {id} failed: {}", result.failure));
            "failed"
        } else if result.output.is_empty() {
            "empty"
        } else if handled.as_ref() == Some(&result.output) {
            "unchanged"
        } else {
            return Ok(true);
        };
        let detail = &result.failure;
        self.store
            .record_automation_guard_skip(id, guard, outcome, detail, now, automation_changed(id))
            .await?;
        self.announce_committed().await;
        Ok(false)
    }

    async fn advance_schedule(&self, id: i64, now: SystemTime) {
        if let Err(err) = self.store.set_automation_schedule_cursor(id, now).await {
            self.logf(&format!(
                "automation schedule observation advance {id}: {err}"
            ));
        }
    }

    /// Whether the automation runs its command already. Its next time then waits for the end of that.
    async fn command_still_runs(&self, id: i64, spec: &DefinitionSpec) -> bool {
        if !matches!(spec.target(), Target::Command(_)) {
            return false;
        }
        let pending = self.store.automation_has_pending_run(id).await;
        pending.unwrap_or_else(|err| {
            self.logf(&format!("automation schedule observation {id}: {err}"));
            true
        })
    }

    /// The automation with the last of its times since it was looked at, or None when none came.
    async fn due_automation(
        &self,
        definition: AutomationDefinition,
        spec: DefinitionSpec,
        now: SystemTime,
    ) -> Option<Due> {
        let id = definition.id;
        let Some(schedule) = spec.trigger.schedule.clone() else {
            self.logf(&format!(
                "automation schedule observation {id}: scheduled trigger has no schedule"
            ));
            return None;
        };
        let compiled = files::run(move |fs| compile_schedule(fs, &schedule)).await;
        let compiled = compiled
            .map_err(|err| {
                self.logf(&format!(
                    "automation schedule observation compile {id}: {err}"
                ))
            })
            .ok()?;
        let cursor = self
            .store
            .for_profile(&definition.profile_id)
            .automation_schedule_cursor(id)
            .await;
        let cursor = cursor
            .map_err(|err| {
                self.logf(&format!(
                    "automation schedule observation cursor {id}: {err}"
                ))
            })
            .ok()?;
        let Some(cursor) = cursor else {
            if let Err(err) = self.store.set_automation_schedule_cursor(id, now).await {
                self.logf(&format!(
                    "automation schedule observation anchor {id}: {err}"
                ));
            }
            return None;
        };
        if self.command_still_runs(id, &spec).await {
            return None;
        }
        let (missed, complete) = compiled.due_instants(cursor, now, MAX_MISSED);
        if !complete {
            self.logf(&format!(
                "automation schedule observation {id}: replay storm guard hit, cursor advanced to now"
            ));
            self.advance_schedule(id, now).await;
            return None;
        }
        let intended = missed.last().copied()?;
        let late = now.duration_since(intended).unwrap_or_default();
        if spec.trigger.catch_up == "skip" && late > SKIP_GRACE {
            self.advance_schedule(id, now).await;
            return None;
        }
        Some(Due {
            definition,
            spec,
            intended,
            guarded: None,
        })
    }

    /// Claims the run of a time and delivers it. Fails only when it could not be claimed, and then its time is tried again.
    async fn start_scheduled_run(
        self: &Arc<Self>,
        due: &Due,
        now: SystemTime,
    ) -> Result<(), HandlerError> {
        let (id, revision) = (due.definition.id, due.definition.revision);
        let found = due.guarded.as_ref().map(|result| result.output.clone());
        let payload = ScheduledInput {
            guard_output: found.clone().unwrap_or_default(),
            ..ScheduledInput::new(due.intended, now)
        };
        let snapshot = effective(&due.spec, revision)?;
        let continuity = match resolved_trigger_policy(&due.spec).0 {
            SINGLETON => SINGLETON,
            _ => "",
        };
        if !continuity.is_empty() {
            self.release_continuity_from_another_machine(id, continuity)
                .await?;
            self.release_unresumable_singleton(id, &snapshot.launch.agent)
                .await?;
        }
        let reservation = self.new_automation_reservation(&snapshot).await?;
        let check = found.map(|output| AutomationGuardCheck {
            guard: due.spec.trigger.guard.clone(),
            handled_output: output,
            checked_at: now,
            outcome: String::new(),
            detail: String::new(),
            checks_since_run: 0,
            handled_run_id: String::new(),
            handled_run_state: String::new(),
        });
        let key = scheduled_occurrence_key(due.intended);
        let (payload, snapshot) = (golang::json(&payload)?, golang::json(&snapshot)?);
        let claimed = self.store.claim_scheduled_automation_run(
            id,
            &key,
            continuity,
            revision,
            &payload,
            &snapshot,
            now,
            reservation,
            check,
            automation_changed(id),
        );
        let run = claimed.await?.0.ok_or("automation run missing")?;
        self.announce_committed().await;
        pausepoint::at(AUTOMATION_RUN_RESERVED).await;
        if let Err(err) = self.deliver_unattended_run(&run.id).await {
            self.logf(&format!(
                "automation schedule observation deliver {id}: {err}"
            ));
        }
        Ok(())
    }

    /// Lets the next run start afresh when the session of the runs before it cannot go on.
    async fn release_unresumable_singleton(
        &self,
        id: i64,
        agent: &str,
    ) -> Result<(), HandlerError> {
        let binding = self
            .store
            .active_automation_continuity_binding(id, SINGLETON);
        let Some(binding) = binding.await? else {
            return Ok(());
        };
        let Some(origin) = self
            .store
            .across_profiles("load singleton continuity origin run by id")
            .automation_run(&binding.origin_run_id)
            .await?
        else {
            return Ok(());
        };
        let session = binding.session_id.as_str();
        let started = match &origin.state[..] {
            AUTOMATION_RUN_STATE_DELIVERED => true,
            AUTOMATION_RUN_STATE_FAILED => self
                .store
                .for_profile(&origin.profile_id)
                .session_ledger_entry(session)
                .await
                .is_some(),
            _ => false,
        };
        if !started || self.session_live(session).await {
            return Ok(());
        }
        let resume = self.store.resume_session_id(session).await;
        if self.conversation_ready(agent, resume.trim()).await {
            return Ok(());
        }
        let why = AUTOMATION_BINDING_RELEASED_UNRESUMABLE;
        self.store
            .release_automation_continuity_bindings(id, why, self.clock.wall())
            .await?;
        Ok(())
    }

    /// Lets the next run start here when the session of the runs before it was on an outpost.
    pub(super) async fn release_continuity_from_another_machine(
        &self,
        id: i64,
        key: &str,
    ) -> Result<(), HandlerError> {
        let binding = self.store.active_automation_continuity_binding(id, key);
        let Some(binding) = binding.await? else {
            return Ok(());
        };
        let entry = self
            .store
            .across_profiles("check continuity session host by id")
            .session_ledger_entry(binding.session_id.as_str())
            .await;
        let host = entry.and_then(|entry| entry.host).unwrap_or_default();
        if host.is_empty() {
            return Ok(());
        }
        let why = AUTOMATION_BINDING_RELEASED_OTHER_MACHINE;
        self.store
            .release_automation_continuity_binding(id, key, why, self.clock.wall())
            .await?;
        Ok(())
    }
}
