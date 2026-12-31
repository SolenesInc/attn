//! The line that says what a session is at, written by a small model while somebody is there to read it.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::command::{ActivityArgs, ActivityClearArgs, Caller, HandlerError, Then};
use attn_foundation::{modeltiers, setting};
use attn_harness::harness::{Bound, Kind, OneShotRequest};
use attn_harness::headless;
use attn_machine::jobs::{EnqueueOptions, Failure, HandlerConfig, Job};
use attn_protocol::{
    ActivityStatusResult, ActivityStatusSession, Session, SessionID, TranscriptActivityMessage,
    TranscriptActivityResult,
};
use attn_rt::bus::Event;
use attn_rt::{CancelCtx, golang};
use attn_store::{NotificationAction, NotificationRecord, SessionActivity};
use attn_transcript::activity;
use attn_transcript::activity::Window;
use serde::{Deserialize, Serialize};

use crate::activity_settings;
use crate::activity_settings::ActivityConfig;
use crate::prelude::*;
use crate::presence::PresenceTier;
use crate::trace::no_session;
use attnd_base::home::notifications::task_failure;
use attnd_base::home::ws_tasks::job_subject;
use attnd_base::monitor::activity::KIND;
use attnd_base::monitor::activity_settings::ActivityIntervals;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};
use attnd_state::monitor::activity::{ActivityRuns, Run};

pub(crate) const TIMEOUT: Duration = Duration::from_mins(1);

pub(crate) const CONCURRENCY: usize = 3;

pub(crate) const SCAN_KIND: &str = "session_activity_scan";

pub(crate) const SCAN_INTERVAL: Duration = Duration::from_secs(30);

pub(crate) const SCAN_TIMEOUT: Duration = Duration::from_secs(30);

pub(super) fn register(f: &mut Features) {
    f.catalog_legacy("activity", Daemon::run_activity);
    f.catalog_legacy("activity clear", Daemon::run_activity_clear);
    let config = HandlerConfig {
        timeout: TIMEOUT,
        max_concurrent: CONCURRENCY,
    };
    f.job(KIND, Runs::AtHome, config, Daemon::write_session_activity);
    f.job_failure(KIND, |d, job| async move {
        d.session_job_failure(
            &job,
            |name| format!("Couldn’t update activity for {name}"),
            |name| format!("New output in {name} triggered a Home activity summary."),
            "Its Home activity summary may be stale. The session itself is still running.",
        )
        .await
    });
    let config = HandlerConfig {
        timeout: SCAN_TIMEOUT,
        ..HandlerConfig::default()
    };
    f.cron(
        SCAN_KIND,
        Runs::AtHome,
        |_| Some(SCAN_INTERVAL),
        config,
        Daemon::scan_session_activity,
    );
    f.setting_check(&setting::ACTIVITY_CONFIG, |d, _, value| async move {
        d.validate_activity_config(&value).await
    });
    f.setting_check(&setting::ACTIVITY_INTERVALS, |_, _, value| async move {
        ActivityIntervals::read(&value).map(drop)
    });
    f.setting_check(
        &setting::ACTIVITY_PRESENCE_IDLE_SECONDS,
        |_, _, value| async move { activity_settings::check_presence_idle(&value) },
    );
    f.setting_changed([&setting::ACTIVITY_ENABLED], |d, change| async move {
        if !setting::parse_bool(&change.value) {
            d.clear_all_session_activity().await;
        }
    });
}

const SESSION_ACTIVITY_CHANGED: &str = "session.activity.changed";

const BUDGET_USD: &str = "0.50";

const MAX_TURNS: i64 = 2;

const START_CURSOR: &str = "start";

fn should_reseed(kind: &attn_protocol::MonitorReadErrorKind) -> bool {
    matches!(
        kind,
        attn_protocol::MonitorReadErrorKind::InvalidCursor
            | attn_protocol::MonitorReadErrorKind::CursorMismatch
            | attn_protocol::MonitorReadErrorKind::CursorPastEnd
            | attn_protocol::MonitorReadErrorKind::DeltaTooLarge
    )
}

#[methods]
impl ActivityRuns {
    pub fn of(&self, session: &str) -> Run {
        self.0.lock().get(session).cloned().unwrap_or_default()
    }

    fn note(&self, session: &str, change: impl FnOnce(&mut Run)) {
        change(self.0.lock().entry(SessionID::new(session)).or_default());
    }

    pub fn forget(&self, session: &str) {
        self.0.lock().remove(session);
    }

    fn keep_only(&self, live: &HashSet<SessionID>) {
        self.0.lock().retain(|session, _| live.contains(session));
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Payload {
    #[serde(
        skip_serializing_if = "String::is_empty",
        deserialize_with = "golang::zero_if_null"
    )]
    resume_id: String,
}

type Handled = Result<String, Failure>;

const NOTHING: fn() -> Handled = || Ok(String::new());

#[methods]
impl Daemon {
    async fn run_activity(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        _: ActivityArgs,
    ) -> Result<Then, HandlerError> {
        let mut result = ActivityStatusResult {
            presence_tier: self.presence_tier().as_str().into(),
            enabled: self.on(&setting::ACTIVITY_ENABLED),
            error: self.activity_configured().await.err(),
            sessions: Vec::new(),
        };
        for session in self.sessions_for_caller(&caller).await {
            if !caller.sees(session.profile_id.as_str()) || !self.generates_activity(&session) {
                continue;
            }
            let failed = self.monitors.activity.of(session.id.as_str()).error;
            let store = self
                .store
                .across_profiles("the session is one that the caller sees");
            let stored = store.session_activity(session.id.as_str()).await;
            let told = Some(stored.line).filter(|line| !line.is_empty());
            result.sessions.push(ActivityStatusSession {
                activity_at: told.as_ref().and(stored.at).map(golang::rfc3339_nano),
                activity: told,
                error: Some(failed).filter(|failed| !failed.is_empty()),
                id: session.id,
                label: session.label,
            });
        }
        Then::answer(&result)
    }

    async fn run_activity_clear(
        self: Arc<Self>,
        _: CancelCtx,
        caller: Caller,
        args: ActivityClearArgs,
    ) -> Result<Then, HandlerError> {
        let session = self.live_session_of_caller(&args.id, &caller).await?;
        let cleared = self
            .store
            .update_session_activity(
                session.id.as_str(),
                "",
                None,
                "",
                activity_changed(session.id.as_str()),
            )
            .await;
        if !cleared {
            return Err(no_session(&args.id));
        }
        self.announce_committed().await;
        Then::answer(&format!("cleared the activity line for {}", session.id))
    }

    /// The words of a job about a session that failed for good.
    pub(super) async fn session_job_failure(
        &self,
        job: &Job,
        title: impl FnOnce(&str) -> String,
        trigger: impl FnOnce(&str) -> String,
        impact: &str,
    ) -> NotificationRecord {
        let id = job_subject(job);
        let session = self
            .store
            .across_profiles("formats a failed session activity job notification by session id")
            .session(&id)
            .await;
        let label = session.as_ref().map(|session| &*session.label);
        let name = match label.filter(|label| !label.trim().is_empty()) {
            Some(label) => golang::quote(label),
            None => format!("session {id}"),
        };
        let action = |kind: &str, label: &str, target_id| NotificationAction {
            kind: kind.into(),
            label: label.into(),
            target_id,
            ..NotificationAction::default()
        };
        let actions = vec![
            action("open_session", "Open session", id),
            action("retry_task", "Retry", job.id.clone()),
        ];
        NotificationRecord {
            actions: Some(actions),
            profile_id: session
                .map(|session| session.profile_id)
                .unwrap_or_default()
                .into_inner(),
            ..task_failure(job, title(&name), &trigger(&name), impact)
        }
    }

    pub(crate) async fn scan_session_activity(self: Arc<Self>, _: CancelCtx, _: Job) -> Handled {
        if !self.on(&setting::ACTIVITY_ENABLED) {
            return NOTHING();
        }
        let Some(interval) = self.activity_interval(self.presence_tier()) else {
            return NOTHING();
        };
        let now = self.clock.wall();
        let (mut live, mut due) = (HashSet::new(), Vec::new());
        let store = self
            .store
            .across_profiles("session activity scanner inspects open sessions across all profiles");
        for session in store.sessions("").await {
            let id = &session.id;
            live.insert(id.clone());
            if self.unreachable_session_host(id.as_str()).await.is_some()
                || !self.generates_activity(&session)
            {
                continue;
            }
            let stored = store.session_activity(id.as_str()).await;
            let run = self.monitors.activity.of(id.as_str());
            let spent = stored.at.max(run.spent_at);
            let since = spent.map(|at| now.duration_since(at).unwrap_or_default());
            if since.is_some_and(|since| since < interval) {
                continue;
            }
            if self
                .transcript_moved_since(id.as_str(), stored.at.max(run.observed_at))
                .await
            {
                due.push(session.id);
            }
        }
        self.monitors.activity.keep_only(&live);
        if due.is_empty() {
            return NOTHING();
        }
        if let Err(err) = self.activity_configured().await {
            self.logf(&format!(
                "session_activity: enabled but not runnable: {err}"
            ));
            return NOTHING();
        }
        for session in due {
            self.enqueue_session_activity(session.as_str()).await;
        }
        NOTHING()
    }

    async fn transcript_moved_since(
        self: &Arc<Self>,
        session: &str,
        since: Option<SystemTime>,
    ) -> bool {
        let Some(since) = since else { return true };
        let ctx = CancelCtx::background();
        let read = self
            .transcript_activity(
                &ctx,
                session,
                attn_protocol::TranscriptActivityKind::Modified,
                "",
            )
            .await;
        let read = read.ok().filter(|read| read.available);
        let modified = read.and_then(|read| golang::parse_rfc3339(&read.modified_at?));
        modified.is_some_and(|modified| modified > since)
    }

    pub(crate) async fn enqueue_session_activity(self: &Arc<Self>, session: &str) {
        let id = session.trim();
        if id.is_empty()
            || !self.on(&setting::ACTIVITY_ENABLED)
            || self.presence_tier() == PresenceTier::Away
        {
            return;
        }
        let session = self
            .store
            .across_profiles("checks whether the session generates activity before enqueueing")
            .session(id)
            .await;
        if !session.is_some_and(|session| self.generates_activity(&session)) {
            return;
        }
        let resume_id = self.store.resume_session_id(id).await.trim().to_string();
        let ctx = CancelCtx::background();
        let read = self
            .transcript_activity(
                &ctx,
                id,
                attn_protocol::TranscriptActivityKind::Modified,
                "",
            )
            .await;
        if !read.is_ok_and(|read| read.available) {
            return;
        }
        let Some(runner) = self.jobs.runner().filter(|runner| !runner.disabled()) else {
            return;
        };
        let options = EnqueueOptions {
            unique_key: id.into(),
            payload: golang::json(&Payload { resume_id }).unwrap_or_default(),
            ..EnqueueOptions::default()
        };
        if let Err(err) = runner.enqueue(KIND, options).await {
            self.logf(&format!("session_activity: enqueue {id}: {err}"));
        }
    }

    pub fn generates_activity(&self, session: &Session) -> bool {
        let parent = session
            .parent_session_id
            .as_ref()
            .map_or("", SessionID::as_str);
        let kind = Kind::from_wire(&session.kind).unwrap_or(Kind::Terminal);
        parent.trim().is_empty() && self.facts_or_none(&session.agent, kind).activity
    }

    pub(crate) async fn write_session_activity(
        self: Arc<Self>,
        ctx: CancelCtx,
        job: Job,
    ) -> Handled {
        if !self.on(&setting::ACTIVITY_ENABLED) || self.presence_tier() == PresenceTier::Away {
            return NOTHING();
        }
        let id = job.unique_key.trim();
        if id.is_empty() {
            return Err("session_activity requires a session id".to_string().into());
        }
        let store = self
            .store
            .across_profiles("session activity job reads the session and its stored cursor by id");
        let Some(session) = store.session(id).await else {
            return NOTHING();
        };
        let payload: Payload = job.decode_payload()?;
        let resume_id = payload.resume_id.trim();
        let observed = Some(self.clock.wall());
        let runs = &self.monitors.activity;
        runs.note(id, |run| run.observed_at = observed);

        let stored = store.session_activity(id).await;
        if stored.cursor.is_empty() {
            return self.reseed_session_activity(&ctx, id, resume_id).await;
        }
        let cursor = Some(&*stored.cursor).filter(|cursor| *cursor != START_CURSOR);
        let read = self
            .transcript_activity(
                &ctx,
                id,
                attn_protocol::TranscriptActivityKind::Events,
                cursor.unwrap_or_default(),
            )
            .await;
        let failed = |err: &dyn std::fmt::Display| -> Failure {
            format!("session_activity: read {id}: {err}").into()
        };
        let read = read.map_err(|err| failed(&err))?;
        if !read.available {
            return NOTHING();
        }
        if read.error_kind.as_ref().is_some_and(should_reseed) {
            return self.reseed_session_activity(&ctx, id, resume_id).await;
        }
        if let Some(err) = &read.error {
            return Err(failed(err));
        }
        let window: Window = serde_json::from_str(read.window.as_deref().unwrap_or_default())
            .map_err(|err| failed(&err))?;
        let advance = || self.advance_activity_cursor(id, resume_id, &stored, &window.next_cursor);
        if window.is_empty() {
            return advance().await;
        }
        let config = self.activity_configured().await?;
        let task = headless::Task::SessionActivity;
        let call = match self.headless(task, &config.agent, id).await {
            Ok(call) => call,
            Err(err) if err.is::<headless::Refused>() => return advance().await,
            Err(err) => return Err(err.to_string().into()),
        };
        let (profile, agent) = (&session.profile_id, &config.agent);
        let model = self
            .resolve_tier_model(
                &ctx,
                profile.as_str(),
                agent,
                modeltiers::LIGHT,
                &config.model,
            )
            .await?;
        let prompt = activity::render(&activity::Input {
            state: session.state.as_str().to_owned(),
            state_reason: session.state_reason.clone().unwrap_or_default(),
            window: window.render(),
            previous: stored.line.clone(),
        });
        let dir = super::headless::scratch_cwd().await;
        let dir = dir.map_err(|err| format!("session_activity: resolve scratch cwd: {err}"))?;
        let spent = Some(self.clock.wall());
        runs.note(id, |run| run.spent_at = spent);
        let request = OneShotRequest {
            model: model.clone(),
            effort: config.effort.clone(),
            input: prompt.user,
            system: prompt.system,
            dir,
            bound: Bound {
                max_turns: MAX_TURNS,
                max_cost_usd: BUDGET_USD.into(),
            },
            ..OneShotRequest::default()
        };
        let result = match call.run(&ctx, request).await {
            Ok(result) => result,
            Err(failure) => {
                runs.note(id, |run| run.error = failure.to_string());
                let said = &failure.result;
                let cause = format!(
                    "session_activity: run agent: {failure} ({})",
                    said.diagnostics
                );
                return Err(Failure::from(cause).with_diagnostic(&said.failure_output));
            }
        };
        let Some(line) = activity::sanitize(&result.text) else {
            let said = &result.diagnostics;
            self.logf(&format!(
                "session_activity: session={id} produced no usable line ({said})"
            ));
            runs.note(id, |run| {
                run.error = "the agent answered with nothing usable".into()
            });
            return advance().await;
        };
        runs.note(id, |run| run.error.clear());
        let note = window.report.to_string();
        if !note.is_empty() {
            self.logf(&format!(
                "session_activity: session={id} window truncated: {note}"
            ));
        }
        if !self.on(&setting::ACTIVITY_ENABLED) {
            return NOTHING();
        }
        let (at, next) = (Some(self.clock.wall()), &window.next_cursor);
        let store = &self.store;
        if store
            .update_session_activity_for_conversation(
                id,
                resume_id,
                &line,
                at,
                next,
                activity_changed(id),
            )
            .await
        {
            self.announce_committed().await;
            let line = golang::quote(&line);
            self.logf(&format!(
                "session_activity: session={id} agent={agent} model={model} line={line}"
            ));
        }
        NOTHING()
    }

    async fn reseed_session_activity(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        resume_id: &str,
    ) -> Handled {
        let read = self
            .transcript_activity(
                ctx,
                session,
                attn_protocol::TranscriptActivityKind::Head,
                "",
            )
            .await;
        let read =
            read.map_err(|err| format!("session_activity: seed cursor for {session}: {err}"))?;
        if read.available {
            let (store, head) = (&self.store, read.head.unwrap_or_default());
            store
                .set_session_activity_cursor_for_conversation(session, resume_id, &head)
                .await;
        }
        NOTHING()
    }

    async fn transcript_activity(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        kind: attn_protocol::TranscriptActivityKind,
        cursor: &str,
    ) -> Result<TranscriptActivityResult, attn_harness::Error> {
        let asked = TranscriptActivityMessage {
            cmd: "transcript_activity".into(),
            session_id: SessionID::new(session),
            kind,
            cursor: Some(cursor.into()),
        };
        self.call(ctx, asked).await
    }

    async fn advance_activity_cursor(
        &self,
        session: &str,
        resume_id: &str,
        stored: &SessionActivity,
        next: &str,
    ) -> Handled {
        if !next.is_empty() && next != stored.cursor {
            let store = &self.store;
            store
                .set_session_activity_cursor_for_conversation(session, resume_id, next)
                .await;
        }
        NOTHING()
    }

    pub(crate) async fn clear_all_session_activity(self: &Arc<Self>) {
        let store = self
            .store
            .across_profiles("clears stored session activity across all open sessions");
        for session in store.sessions("").await {
            let stored = store.session_activity(session.id.as_str()).await;
            if stored.line.is_empty() && stored.cursor.is_empty() {
                continue;
            }
            let facts = match stored.line.is_empty() {
                true => Vec::new(),
                false => activity_changed(session.id.as_str()),
            };
            self.store
                .update_session_activity(session.id.as_str(), "", None, "", facts)
                .await;
        }
        self.announce_committed().await;
    }

    pub(super) async fn activity_configured(&self) -> Result<ActivityConfig, String> {
        self.parse_activity_config(&self.setting(&setting::ACTIVITY_CONFIG))
            .await
    }

    async fn parse_activity_config(&self, raw: &str) -> Result<ActivityConfig, String> {
        let mut config = ActivityConfig::read(raw)?;
        let answering = self.model_call_harnesses().await;
        let choose = answering.join(" or ");
        let agent = &config.agent;
        if agent.is_empty() {
            return Err(format!(
                "session activity has no agent selected: choose {choose}"
            ));
        }
        if !self.knows_harness(agent) {
            return Err(format!("session activity agent is not installed: {agent}"));
        }
        if !answering.contains(agent) {
            return Err(format!(
                "session activity agent {agent} does not answer model calls: choose {choose}"
            ));
        }
        if config.effort.is_empty() {
            config.effort = self.tier_effort(agent, modeltiers::LIGHT);
        }
        Ok(config)
    }

    pub(crate) async fn validate_activity_config(
        self: &Arc<Self>,
        raw: &str,
    ) -> Result<(), String> {
        if raw.trim().is_empty() {
            return Ok(());
        }
        let ActivityConfig { agent, model, .. } = self.parse_activity_config(raw).await?;
        let executable = self.machine_agent_executable(&agent, "").await;
        executable.map_err(|err| {
            format!("session activity executable for {agent} was not found: {err}")
        })?;
        let refused = self
            .one_shot_model_refused(self.life.ctx(), "", &agent, &model)
            .await;
        refused.map_err(|err| format!("session activity model {err}"))
    }

    fn activity_interval(&self, tier: PresenceTier) -> Option<Duration> {
        let intervals = ActivityIntervals::read(&self.setting(&setting::ACTIVITY_INTERVALS));
        let intervals = intervals.unwrap_or_else(|err| {
            self.logf(&format!(
                "activity: intervals setting is invalid ({err}); using defaults"
            ));
            ActivityIntervals::default()
        });
        intervals.at(tier)
    }
}

fn activity_changed(session: &str) -> Vec<Event> {
    vec![Event::new(SESSION_ACTIVITY_CHANGED, session)]
}
