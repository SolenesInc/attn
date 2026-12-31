use std::error::Error;
use std::fmt;
use std::sync::Arc;

use attn_asks::automation::{DeliveryIds, DeliveryResult, Snapshot, WorkRequest};
use attn_foundation::command::HandlerError;
use attn_foundation::crashpoint;
use attn_garden::garden::events::{Occurrence, WORK_READY, WorkReadyPayload};
use attn_harness::cause;
use attn_harness::harness::FixableError;
use attn_machine::jobs::{NewJob, State};
use attn_protocol::SessionID;
use attn_rt::{CancelCtx, pausepoint};
use attn_store::{AUTOMATION_RUN_STATE_PENDING, AutomationRun, AutomationRunFix, StoreError};
use futures_util::future::BoxFuture;
use serde_json::value::RawValue;

use crate::automations_broadcast::automation_changed;
use crate::crew_jobs::{job_of, unlimited};
use crate::joined;
use crate::prelude::*;
use attnd_base::crew::crew_jobs::{EndedRun, RUN_ENDED_KIND};
use attnd_base::crew::failed;
use attnd_base::garden::log::SeedChange;
use attnd_base::pausepoints::{
    AUTOMATION_AGENT_STARTED, AUTOMATION_OUTCOME_RECORDED, AUTOMATION_RUN_FINALIZING,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};
use attnd_state::sessions::launch_watch::LaunchWatch;

/// A delivery that is tried again at the next start or look, because nothing about the run is wrong.
#[derive(Debug)]
pub(super) struct TriedAgain(pub HandlerError);

impl fmt::Display for TriedAgain {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(to)
    }
}

impl Error for TriedAgain {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&*self.0)
    }
}

pub(super) fn failure_comment(run: &AutomationRun, message: &str) -> String {
    format!(
        "Automation delivery failed: {message} (automation run {})",
        run.id
    )
}

/// The error with what failed while it was being recorded.
fn with(err: HandlerError, failures: Vec<HandlerError>) -> HandlerError {
    let mut all = vec![err];
    all.extend(failures);
    match joined(all) {
        Err(err) => err,
        Ok(()) => unreachable!("one failure is there"),
    }
}

fn disk_is_full(err: &HandlerError) -> bool {
    if cause::<StoreError>(&**err).is_some_and(|err| err.is(attn_store::Kind::DiskFull)) {
        return true;
    }
    if cause::<attn_git::Error>(&**err).is_some_and(attn_git::Error::is_disk_full) {
        return true;
    }
    if cause::<attn_rt::golang::text::PathError>(&**err).is_some_and(|err| {
        err.err.kind() == std::io::ErrorKind::StorageFull
            || err.err.raw_os_error() == Some(libc::ENOSPC)
    }) {
        return true;
    }
    cause::<std::io::Error>(&**err).is_some_and(|err| {
        err.kind() == std::io::ErrorKind::StorageFull || err.raw_os_error() == Some(libc::ENOSPC)
    })
}

/// What the run was started with, as JSON.
pub(super) fn context_of(request: &WorkRequest) -> &str {
    request
        .context
        .as_deref()
        .map(RawValue::get)
        .unwrap_or_default()
}

pub fn register(f: &mut Features) {
    f.job(
        RUN_ENDED_KIND,
        Runs::AtHome,
        unlimited(),
        |d, _, job| async move {
            let reported = d.report_ended_run(job.decode_payload()?).await;
            reported.map_err(|err| err.to_string())?;
            Ok(String::new())
        },
    );
}

#[methods]
impl Daemon {
    /// The caller holds the automations.
    pub(super) async fn deliver_or_fail(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        run: &AutomationRun,
    ) -> Result<(), HandlerError> {
        match self.deliver_automation_run(ctx, run).await {
            Ok(()) => Ok(()),
            Err(err) => Err(self.automation_delivery_failed(run, err).await),
        }
    }

    /// Records why a run was not delivered. The caller holds the automations.
    pub(super) async fn automation_delivery_failed(
        self: &Arc<Self>,
        run: &AutomationRun,
        err: HandlerError,
    ) -> HandlerError {
        if self.crew.launched.lock().contains_key(&run.id) {
            return err;
        }
        let (message, disk_full) = (err.to_string(), disk_is_full(&err));
        if !disk_full && (self.life.ended() || !self.role.active()) {
            return err;
        }
        let mut failures = Vec::new();
        let facts = automation_changed(run.definition_id);
        if !disk_full && cause::<TriedAgain>(&*err).is_some() {
            let now = self.clock.wall();
            let recorded = self
                .store
                .record_automation_run_retryable_failure(&run.id, &message, now, facts);
            failures.extend(recorded.await.err().map(HandlerError::from));
            self.announce_committed().await;
            return with(err, failures);
        }
        let fix = cause::<FixableError>(&*err).map(|fixable| AutomationRunFix {
            agent: fixable.fix.harness.to_string(),
            directory: fixable.fix.dir.clone(),
        });
        let comment = failure_comment(run, &message);
        let ended = self.end_automation_run(run, comment, Some(message.clone()), |job| {
            let now = self.clock.wall();
            self.store.mark_automation_run_failed(
                &run.id,
                &message,
                fix,
                disk_full,
                now,
                facts,
                Some(job),
            )
        });
        failures.extend(ended.await.err());
        with(err, failures)
    }

    /// Saves how a run ended together with the job that reports it, and waits for the report.
    async fn end_automation_run<S>(
        &self,
        run: &AutomationRun,
        comment: String,
        not_started: Option<String>,
        mark: impl FnOnce(NewJob) -> S + Send,
    ) -> Result<(), HandlerError>
    where
        S: Future<Output = Result<(), StoreError>> + Send,
    {
        let ended = EndedRun {
            profile: run.profile_id.clone(),
            run: run.id.clone(),
            comment,
            not_started,
        };
        let job = job_of(RUN_ENDED_KIND, &ended)?;
        let id = job.id.clone();
        let saved = self.save_and_follow(&id, mark(job)).await;
        match saved.map_err(|err| failed("mark how the run ended", err.into()))? {
            ((), Some(job)) if job.state != State::Done => Err(job.last_error.into()),
            _ => Ok(()),
        }
    }

    async fn report_ended_run(self: &Arc<Self>, ended: EndedRun) -> Result<(), HandlerError> {
        let Some(run) = self
            .store
            .for_profile(&ended.profile)
            .automation_run(&ended.run)
            .await?
        else {
            return Ok(());
        };
        let mut failures = Vec::new();
        if let Some(why) = &ended.not_started {
            failures.extend(self.routine_run_failed_to_start(&run, why).await.err());
        }
        let recorded = self.record_automation_outcome(&run, &ended.comment).await;
        failures.extend(recorded.err());
        crashpoint::at(AUTOMATION_OUTCOME_RECORDED).await;
        joined(failures)
    }

    /// Saves the deliveries whose agents started and that could not be saved then. The caller holds the automations.
    pub(super) async fn save_launched_runs(self: &Arc<Self>) -> Result<(), HandlerError> {
        let launched = self.crew.launched.lock().clone();
        let mut failures = Vec::new();
        for (id, result) in launched {
            match self
                .store
                .across_profiles("save launched automation runs across profiles")
                .automation_run(&id)
                .await
            {
                Err(err) => failures.push(err.into()),
                Ok(Some(run)) if run.state == AUTOMATION_RUN_STATE_PENDING => {
                    failures.extend(self.finish_automation_run(&run, &result).await.err());
                }
                Ok(_) => {
                    self.crew.launched.lock().remove(&id);
                }
            }
        }
        joined(failures)
    }

    /// Ends a run that waits. One that has launched its agent goes on. The caller holds the automations.
    pub async fn cancel_automation_run(
        self: &Arc<Self>,
        run: &AutomationRun,
        reason: &str,
        message: &str,
    ) -> Result<(), HandlerError> {
        let launched = self.crew.launched.lock().get(&run.id).cloned();
        if let Some(result) = launched {
            return self.finish_automation_run(run, &result).await;
        }
        if self.cancel_command_run(&run.id, reason).await || run.launched_at.is_some() {
            return Ok(());
        }
        let comment = failure_comment(run, message);
        let ended = self.end_automation_run(run, comment, None, |job| {
            let (now, facts) = (self.clock.wall(), automation_changed(run.definition_id));
            self.store
                .mark_automation_run_cancelled(&run.id, reason, now, facts, Some(job))
        });
        ended.await
    }

    /// Whether the run goes on with the seed and the session of an earlier one.
    pub(super) async fn automation_run_continues(
        &self,
        definition: i64,
        seed: &str,
        run: &str,
    ) -> Result<bool, HandlerError> {
        let origin = self
            .store
            .origin_automation_run_id_for_seed(definition, seed);
        let origin = origin.await?;
        Ok(!origin.is_empty() && origin != run)
    }

    async fn work_ready(&self, run: &AutomationRun) -> Result<Occurrence, HandlerError> {
        let continues = self.automation_run_continues(run.definition_id, &run.seed_id, &run.id);
        let cause = match continues.await? {
            true => SessionID::default(),
            false => run.session_id.clone(),
        };
        let ready = WorkReadyPayload {
            automation_run_id: run.id.clone(),
            caused_by: self.session_or_attn(cause.as_str()).await.to_string(),
            caused_by_session_id: cause,
        };
        Ok(WORK_READY.occur(&run.seed_id, &ready)?)
    }

    /// The caller holds the automations.
    /// The future is boxed for the compiler: every start of an agent nests in it.
    pub(super) fn deliver_automation_run<'a>(
        self: &'a Arc<Self>,
        ctx: &'a CancelCtx,
        run: &'a AutomationRun,
    ) -> BoxFuture<'a, Result<(), HandlerError>> {
        Box::pin(async move {
            let launched = self.crew.launched.lock().get(&run.id).cloned();
            if let Some(result) = launched {
                return self.finish_automation_run(run, &result).await;
            }
            if self.crew.confirming.lock().contains(&run.id) {
                return Ok(());
            }
            let request = self.automation_request(run).await?;
            if let Some(command) = &request.command {
                return self.start_command_run(run, &request, command).await;
            }
            if !request.member.is_empty() {
                return self.deliver_automation_message(run, &request).await;
            }
            if !request.bot.is_empty() {
                return self.deliver_routine_run(ctx, run, &request).await;
            }
            self.require_continuation_holds(&request).await?;
            let started = self.materialize_automation_run(ctx, run, &request);
            let (result, launch) = started.await?;
            pausepoint::at(AUTOMATION_AGENT_STARTED).await;
            let now = self.clock.wall();
            if let Err(err) = self.store.set_automation_run_launched(&run.id, now).await {
                self.logf(&format!("automation run {} save launched: {err}", run.id));
            }
            if let Some(launch) = launch {
                let agent = &request.launch.agent;
                return self
                    .confirm_automation_launch(run, agent, result, launch)
                    .await;
            }
            self.finish_launched_run(run, &result).await
        })
    }

    /// Ends the run of an agent that started, and keeps what it started while the store cannot.
    pub(super) async fn finish_launched_run(
        self: &Arc<Self>,
        run: &AutomationRun,
        result: &DeliveryResult,
    ) -> Result<(), HandlerError> {
        self.keep_launched(&run.id, result);
        self.finish_automation_run(run, result).await
    }

    fn keep_launched(&self, run: &str, result: &DeliveryResult) {
        let mut launched = self.crew.launched.lock();
        launched.insert(run.into(), result.clone());
    }

    async fn automation_request(&self, run: &AutomationRun) -> Result<WorkRequest, HandlerError> {
        let mut snapshot: Snapshot = serde_json::from_str(&run.snapshot_json)?;
        if snapshot.starts_agent() {
            snapshot.launch = snapshot.launch.with_legacy_defaults();
            let valid = snapshot.launch.validate();
            valid.map_err(|err| format!("invalid unattended launch contract: {err}"))?;
        }
        let occurrence = self.store.automation_occurrence(&run.occurrence_id).await?;
        let occurrence = occurrence.ok_or("automation occurrence missing")?;
        let continuity_key = match &snapshot.continuity[..] {
            "per_subject" => occurrence.subject_key.clone(),
            "singleton" => "singleton".into(),
            _ => String::new(),
        };
        Ok(WorkRequest {
            run_id: run.id.clone(),
            definition_id: run.definition_id,
            subject_key: occurrence.subject_key,
            continuity_key,
            provider: occurrence.provider,
            prompt: snapshot.prompt,
            member: snapshot.member,
            bot: snapshot.bot,
            command: snapshot.command,
            context: Some(RawValue::from_string(occurrence.payload_json)?),
            launch: snapshot.launch,
            location: snapshot.location,
            ids: DeliveryIds {
                seed_id: run.seed_id.clone(),
                session_id: run.session_id.to_string(),
                profile_id: run.profile_id.clone(),
            },
        })
    }

    pub(super) async fn refuse_disabled_automation(&self, id: i64) -> Result<(), HandlerError> {
        match self
            .store
            .across_profiles("check whether automation is enabled before delivery")
            .automation_definition(id)
            .await?
        {
            Some(definition) if definition.enabled => Ok(()),
            _ => Err("automation definition is disabled; refusing pending delivery".into()),
        }
    }

    /// Saves that the agent of a run has the work. The caller holds the automations.
    pub(super) async fn finish_automation_run(
        &self,
        run: &AutomationRun,
        result: &DeliveryResult,
    ) -> Result<(), HandlerError> {
        pausepoint::at(AUTOMATION_RUN_FINALIZING).await;
        let ready = SeedChange {
            events: vec![self.work_ready(run).await?.into()],
            ..SeedChange::default()
        };
        let event = ready
            .log()?
            .events
            .pop()
            .ok_or("work ready writes one event")?;
        let resolved = result.resolved.as_ref().map(|resolved| resolved.get());
        let now = self.clock.wall();
        let saved = self.store.mark_automation_run_delivered_with_event(
            &run.id,
            resolved.unwrap_or_default(),
            event,
            now,
            automation_changed(run.definition_id),
        );
        let (_, inserted) = saved.await?;
        if inserted {
            self.announce_garden_commit().await;
        }
        self.crew.launched.lock().remove(&run.id);
        self.announce_committed().await;
        Ok(())
    }

    async fn materialize_automation_run(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        run: &AutomationRun,
        request: &WorkRequest,
    ) -> Result<(DeliveryResult, Option<LaunchWatch>), HandlerError> {
        let seed = self.ensure_automation_seed(request).await;
        let seed = seed.map_err(|err| failed("ensure seed", err))?;
        let launched = self.launch_automation_run(ctx, run, request, seed.continues);
        match launched.await {
            Err(err) => {
                let closed_again = match seed.was_closed {
                    Some(close) => self.close_automation_seed_again(request, close).await,
                    None => Ok(()),
                };
                Err(with(err, closed_again.err().into_iter().collect()))
            }
            launched => launched,
        }
    }

    async fn launch_automation_run(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        run: &AutomationRun,
        request: &WorkRequest,
        continues: bool,
    ) -> Result<(DeliveryResult, Option<LaunchWatch>), HandlerError> {
        if continues {
            let noted = self.note_automation_occurrence(request).await;
            noted.map_err(|err| failed("record occurrence", err))?;
        }
        let location = self.prepare_automation_location(ctx, request).await;
        let location = location.map_err(|err| failed("prepare location", err))?;
        let ids = &request.ids;
        let observed = self
            .observe_dispatch(&ids.session_id, &location.directory, &request.launch.agent)
            .await;
        self.record_dispatch(&ids.session_id, &ids.seed_id, "", false, &observed)
            .await
            .map_err(|err| failed("bind seed location", err.into()))?;
        let started = self.ensure_automation_session(run, request, &location.directory);
        let launch = started.await.map_err(|err| failed("ensure session", err))?;
        if run.launched_at.is_none() {
            let verified = self.verify_automation_delivery(request, &location.directory);
            if let Err(err) = verified.await {
                if let Some(launch) = &launch {
                    let watches = self.sessions.launch_watches();
                    watches.forget(&ids.session_id, launch);
                }
                return Err(failed("verify delivery", err));
            }
        }
        let result = DeliveryResult {
            seed_id: ids.seed_id.clone(),
            session_id: ids.session_id.clone(),
            profile_id: ids.profile_id.clone(),
            directory: location.directory,
            revision: location.revision,
            resolved: location.resolved,
            mode: "created".into(),
        };
        Ok((result, launch))
    }
}
