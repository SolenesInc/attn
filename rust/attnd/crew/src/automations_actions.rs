use std::sync::Arc;
use std::time::SystemTime;

use attn_adapters::builtinfacts;
use attn_asks::automation::{
    CommandSpec, DefinitionSpec, LocationSpec, ScheduleSpec, Snapshot, Target, compile_schedule,
    marshal_definition_yaml, starter_definition, starter_template_yaml,
};
use attn_foundation::command::HandlerError;
use attn_foundation::protocol::timestamp;
use attn_foundation::who::{Actor, or_nobody};
use attn_harness::harness::Kind;
use attn_protocol::go_values::LAUNCH_DESKTOP_KIND_AUTOMATION;
use attn_protocol::{
    ActorView, AutomationCommand, AutomationCommandRun, AutomationDefinitionSummary,
    AutomationGuardCheck, AutomationRunFix, AutomationRunSummary, ProfileID,
};
use attn_rt::{files, golang};
use attn_store::{
    AUTOMATION_RUN_STATE_PENDING, AutomationDefinition, AutomationProvenanceRecord, AutomationRun,
    AutomationRunWithOccurrenceKey,
};

use crate::automations_definitions::refuse_passed_one_time;
use crate::launch_desktops::wire_launch_setting;
use crate::prelude::*;
use crate::routines::home_time_zone;
use attnd_base::crew::automation_provenance::automation_provenance;
use attnd_base::crew::automations_actions::NextRun;
use attnd_base::crew::filled;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const RUN_SUMMARY_LIST_CAP: usize = 100;

const SCHEDULE_PREVIEW_RUNS: usize = 5;

/// A definition as an editor opens it. The one with id 0 is the start of a new automation, which has no summary.
pub struct ShownDefinition {
    pub summary: Option<AutomationDefinitionSummary>,
    pub spec_yaml: String,
    pub spec_json: String,
}

pub(super) fn definition_yaml(definition: &AutomationDefinition) -> Result<String, HandlerError> {
    let spec: DefinitionSpec = serde_json::from_str(&definition.spec_json).map_err(|err| {
        let what = format!("parse stored definition {}", definition.id);
        attnd_base::crew::failed(&what, err.into())
    })?;
    Ok(marshal_definition_yaml(&spec))
}

pub(super) fn command_view(command: &CommandSpec, location: &LocationSpec) -> AutomationCommand {
    AutomationCommand {
        run: command.run.clone(),
        directory: location.path.clone(),
        time_limit: command.time_limit.clone(),
    }
}

fn approval_notice(driver: &str) -> Option<String> {
    let options = builtinfacts::adapter(driver, Kind::Terminal)?.options;
    if options.auto_approve || !options.auto_approve_unreviewed {
        return None;
    }
    let name = builtinfacts::harness(driver)?.display_name;
    Some(format!(
        "{name} runs this automation with no approval prompts: {name} has no reviewer, so what it would ask about is approved without review. Calls its rules deny stay denied."
    ))
}

#[methods]
impl Daemon {
    pub(super) async fn automation_summaries(
        &self,
        scope: &str,
    ) -> Result<Vec<AutomationDefinitionSummary>, HandlerError> {
        let definitions = self
            .store
            .for_profile(scope)
            .automation_definitions()
            .await?;
        let mut last_runs = self.store.latest_automation_run_per_definition().await?;
        let mut summaries = Vec::with_capacity(definitions.len());
        for definition in &definitions {
            let last_run = last_runs.remove(&definition.id);
            summaries.push(self.automation_summary(definition, last_run).await);
        }
        Ok(summaries)
    }

    pub(super) async fn automation_shown(
        &self,
        scope: &str,
        id: i64,
    ) -> Result<ShownDefinition, HandlerError> {
        if id == 0 {
            return Ok(ShownDefinition {
                summary: None,
                spec_yaml: starter_template_yaml(),
                spec_json: golang::json(&starter_definition())?,
            });
        }
        let store = self.store.for_profile(scope);
        let found = store.automation_definition(id).await?;
        let definition = found.ok_or("automation definition not found")?;
        let spec_yaml = definition_yaml(&definition)?;
        let runs = store.automation_runs_with_occurrence_keys(id, 1).await?;
        let last_run = runs.into_iter().next();
        Ok(ShownDefinition {
            summary: Some(self.automation_summary(&definition, last_run).await),
            spec_yaml,
            spec_json: definition.spec_json,
        })
    }

    /// The newest runs, and whether there are more.
    pub(super) async fn automation_run_summaries(
        &self,
        scope: &str,
        id: i64,
    ) -> Result<(Vec<AutomationRunSummary>, bool), HandlerError> {
        let store = self.store.for_profile(scope);
        let one_more = RUN_SUMMARY_LIST_CAP as i64 + 1;
        let mut runs = store
            .automation_runs_with_occurrence_keys(id, one_more)
            .await?;
        let truncated = runs.len() > RUN_SUMMARY_LIST_CAP;
        runs.truncate(RUN_SUMMARY_LIST_CAP);
        let mut summaries = Vec::with_capacity(runs.len());
        for run in runs {
            summaries.push(self.automation_run_summary(run).await);
        }
        Ok((summaries, truncated))
    }

    pub(super) async fn automation_validate(
        self: &Arc<Self>,
        yaml: &str,
        scope: &str,
    ) -> Result<(), HandlerError> {
        let spec = self.validate_automation_spec(yaml, scope).await?.spec;
        let schedule = spec.trigger.schedule.clone();
        match spec.target() {
            Target::Agent | Target::Command(_) => {}
            Target::Member(_) => {
                let profile = self.requested_or_recent_profile(scope).await?.id;
                self.address_automation_member(spec, profile.as_str())
                    .await?;
            }
            Target::Bot(_) => {
                let profile = self.requested_or_recent_profile(scope).await?.id;
                self.address_automation_bot(spec, profile.as_str()).await?;
            }
        }
        refuse_passed_one_time(schedule.as_ref(), self.clock.now()).await
    }

    pub(super) async fn automation_schedule_preview(
        &self,
        schedule: ScheduleSpec,
    ) -> Result<Vec<String>, HandlerError> {
        let now = self.clock.now();
        let previewed = files::run(move |fs| -> Result<_, HandlerError> {
            let compiled = compile_schedule(fs, &schedule)?;
            schedule.refuse_passed_one_time(fs, now)?;
            let upcoming = compiled.upcoming(now, SCHEDULE_PREVIEW_RUNS).into_iter();
            Ok(upcoming.map(|at| compiled.rfc3339(at)).collect())
        });
        previewed.await
    }

    pub(super) async fn automation_summary(
        &self,
        definition: &AutomationDefinition,
        last_run: Option<AutomationRunWithOccurrenceKey>,
    ) -> AutomationDefinitionSummary {
        let id = definition.id;
        let mut summary = AutomationDefinitionSummary {
            profile_id: ProfileID::new(&definition.profile_id),
            id,
            name: definition.name.clone(),
            enabled: definition.enabled,
            revision: definition.revision,
            updated_at: timestamp(definition.updated_at),
            ..AutomationDefinitionSummary::default()
        };
        let store = self.store.for_profile(&definition.profile_id);
        let item = id.to_string();
        let item = store.launch_desktop_item(LAUNCH_DESKTOP_KIND_AUTOMATION, &item);
        match item.await {
            Ok(item) => {
                summary.launch_desktop = Some(wire_launch_setting(&item));
                summary.profile_name = Some(item.profile_name);
            }
            Err(err) => self.logf(&format!("automation launch desktop {id}: {err}")),
        }
        if let Some(run) = last_run {
            summary.last_run = Some(self.automation_run_summary(run).await);
        }
        let spec: DefinitionSpec = match serde_json::from_str(&definition.spec_json) {
            Ok(spec) => spec,
            Err(err) => {
                self.logf(&format!("automation definition summary parse {id}: {err}"));
                return summary;
            }
        };
        if !spec.trigger.guard.is_empty() {
            match store.automation_guard_check(id).await {
                Ok(check) => {
                    summary.guard_check = check.map(|check| AutomationGuardCheck {
                        checked_at: timestamp(check.checked_at),
                        outcome: check.outcome,
                        checks_since_run: check.checks_since_run,
                        detail: filled(&check.detail),
                    });
                }
                Err(err) => self.logf(&format!("automation guard summary {id}: {err}")),
            }
        }
        summary.trigger_type = spec.trigger.kind.clone();
        let member = self.automation_member_view(&spec.member).await;
        if let Some(command) = &spec.command {
            summary.launch_desktop = None;
            summary.location_type = Some(spec.location.kind.clone());
            summary.command = Some(command_view(command, &spec.location));
            summary.changed_by = self.definition_author(definition).await;
        } else if member.is_some() {
            (summary.member, summary.launch_desktop) = (member, None);
        } else if !spec.bot.is_empty() {
            (summary.bot, summary.launch_desktop) = (Some(spec.bot.clone()), None);
        } else {
            summary.location_type = Some(spec.location.kind.clone());
            summary.approval_notice = approval_notice(&spec.launch.driver);
        }
        if let Some(schedule) = &spec.trigger.schedule {
            if schedule.one_time() {
                summary.schedule_at = Some(schedule.at.clone());
            } else {
                summary.schedule_cron = Some(schedule.cron.clone());
            }
            summary.schedule_time_zone = filled(&schedule.time_zone);
            let next = self.automation_next_run(definition, schedule, self.clock.now());
            summary.next_run_at = next.await.map(|next| next.text);
        }
        summary
    }

    async fn definition_author(&self, definition: &AutomationDefinition) -> Option<ActorView> {
        let author = or_nobody(Some(&definition.changed_by), Actor::parse);
        let author = author.ok().flatten()?;
        Some(self.parties_now().await.actor(Some(&author)))
    }

    /// None for an automation that is off or that has no run to come.
    pub async fn automation_next_run(
        &self,
        definition: &AutomationDefinition,
        schedule: &ScheduleSpec,
        now: SystemTime,
    ) -> Option<NextRun> {
        if !definition.enabled {
            return None;
        }
        let (id, schedule) = (definition.id, schedule.clone());
        let compiled = files::run(move |fs| {
            compile_schedule(fs, &schedule.on_home_clock(&home_time_zone(fs)))
        });
        let compiled = match compiled.await {
            Ok(compiled) => compiled,
            Err(err) => {
                self.logf(&format!("automation next run compile {id}: {err}"));
                return None;
            }
        };
        let store = self.store.for_profile(&definition.profile_id);
        let cursor = match store.automation_schedule_cursor(id).await {
            Ok(cursor) => cursor.unwrap_or(now),
            Err(err) => {
                self.logf(&format!("automation next run cursor {id}: {err}"));
                return None;
            }
        };
        let first = |after| compiled.upcoming(after, 1).pop();
        let mut next = first(cursor);
        if next.is_some_and(|next| next <= now) {
            next = first(now);
        }
        next.map(|at| NextRun {
            at,
            text: compiled.rfc3339(at),
        })
    }

    async fn automation_run_summary(
        &self,
        run: AutomationRunWithOccurrenceKey,
    ) -> AutomationRunSummary {
        let record = Some(run.provenance).filter(|record| !record.run_id.is_empty());
        self.summary_of_run(run.run, run.occurrence_key, record)
            .await
    }

    /// The summary of a run just asked for, without the key it was claimed with.
    pub(super) async fn asked_run_summary(&self, run: AutomationRun) -> AutomationRunSummary {
        self.summary_of_run(run, String::new(), None).await
    }

    async fn summary_of_run(
        &self,
        run: AutomationRun,
        occurrence_key: String,
        record: Option<AutomationProvenanceRecord>,
    ) -> AutomationRunSummary {
        let mut summary = AutomationRunSummary {
            definition_id: run.definition_id,
            state: run.state,
            seed_id: Some(run.seed_id),
            session_id: Some(run.session_id),
            created_at: timestamp(run.created_at),
            updated_at: timestamp(run.updated_at),
            occurrence_key: Some(occurrence_key),
            last_error: filled(&run.last_error),
            failed_attempts: Some(run.attempts).filter(|&attempts| attempts > 0),
            fix: run.fix.map(|fix| AutomationRunFix {
                agent: fix.agent,
                directory: fix.directory,
            }),
            cancel_reason: filled(&run.cancel_reason),
            delivered_at: run.delivered_at.map(timestamp),
            id: run.id,
            ..AutomationRunSummary::default()
        };
        let id = &summary.id;
        let snapshot: Snapshot = serde_json::from_str(&run.snapshot_json).unwrap_or_else(|err| {
            self.logf(&format!("automation run {id} snapshot: {err}"));
            Snapshot::default()
        });
        let record = if record.is_none() {
            let store = self.store.for_profile(&run.profile_id);
            store
                .automation_provenance_record(id)
                .await
                .unwrap_or_else(|err| {
                    self.logf(&format!("automation run {id} provenance: {err}"));
                    None
                })
        } else {
            record
        };
        if let Some(record) = record {
            let (provenance, _, complete) = automation_provenance(&record);
            if let Err(err) = complete {
                self.logf(&format!("automation run {id} provenance: {err}"));
            }
            summary.automation = Some(provenance);
        }
        let member = self.automation_member_view(&snapshot.member).await;
        if member.is_some() {
            summary.member = member;
            (summary.seed_id, summary.session_id) = (None, None);
        }
        if snapshot.command.is_some() {
            (summary.seed_id, summary.session_id) = (None, None);
            summary.command = Some(AutomationCommandRun {
                running: summary.state == AUTOMATION_RUN_STATE_PENDING,
                started_at: run.launched_at.map(timestamp),
                ended_at: run.ended_at.map(timestamp),
                exit_code: run.exit_code,
            });
        }
        if !snapshot.bot.is_empty() {
            summary.seed_id = None;
            (summary.outcome, summary.line) = (filled(&run.outcome), filled(&run.line));
        }
        summary
    }
}
