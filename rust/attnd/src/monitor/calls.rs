use std::env;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::modeltiers::LIGHT;
use attn_foundation::setting::{self, Setting};
use attn_harness::attention;
use attn_harness::harness::{Bound, ModelChoice, OneShotRequest};
use attn_harness::headless::{self, Task};
use attn_harness::{Error, RawJson};
use attn_protocol::go_values::{STATE_IDLE, STATE_UNKNOWN};
use attn_protocol::{Session, SessionState};
use attn_rt::{CancelCtx, golang};
use attn_session_monitor::{
    AutoSettleSettings, ClassifyRequest, ConversationObservation, Evidence, RESOLVER_OWNED_STATES,
    View, classify_from_marker,
};
use attn_store::{AgentDriverReportCursor, apply_turn_stamps};
use attn_transcript::classifier;

use super::SHELL;
use super::saver::store_turn_stamps;
use crate::daemon::Daemon;

pub const DEFAULT_AUTO_SETTLE_ARM_SECONDS: i64 = 30;
pub const DEFAULT_AUTO_SETTLE_COUNTDOWN_SECONDS: i64 = 15;
pub const AUTO_SETTLE_ARM_SECONDS: (i64, i64) = (5, 3600);
pub const AUTO_SETTLE_COUNTDOWN_SECONDS: (i64, i64) = (3, 600);

const CLASSIFY_PLUGIN_STOP: Duration = Duration::from_secs(30);

pub fn auto_settle_seconds(stored: &str, fallback: i64) -> i64 {
    let stored = stored.trim().parse().ok();
    stored.filter(|seconds| *seconds > 0).unwrap_or(fallback)
}

fn env_text(name: &str) -> String {
    env::var(name).unwrap_or_default()
}

/// The countdown that closes an agent's finished turn.
impl Daemon {
    pub(crate) fn auto_settle_settings(&self) -> AutoSettleSettings {
        let of = |setting: &Setting, fallback| {
            let seconds = auto_settle_seconds(&self.setting(setting), fallback);
            Duration::from_secs(seconds.unsigned_abs())
        };
        AutoSettleSettings {
            enabled: self.on(&setting::AUTO_SETTLE_ENABLED),
            arm: of(
                &setting::AUTO_SETTLE_ARM_SECONDS,
                DEFAULT_AUTO_SETTLE_ARM_SECONDS,
            ),
            countdown: of(
                &setting::AUTO_SETTLE_COUNTDOWN_SECONDS,
                DEFAULT_AUTO_SETTLE_COUNTDOWN_SECONDS,
            ),
        }
    }

    pub(crate) async fn answer_auto_settle_by_user(
        self: &Arc<Self>,
        session: &str,
    ) -> Result<bool, Error> {
        let row = self.store.session(session).await;
        if !self.auto_settle_applies_to(row.as_ref()) {
            return Ok(false);
        }
        let answered = self.monitor_command(session, "cancel_countdown", None, "");
        Ok(answered.await?.applied)
    }

    pub(crate) fn auto_settle_applies_to(&self, session: Option<&Session>) -> bool {
        session.is_some_and(|session| {
            self.auto_settle_settings().enabled && !attention::excluded(session.agent == SHELL)
        })
    }

    pub(crate) async fn cancel_all_auto_settle(&self) {
        for (_, monitor) in self.monitors.index.each() {
            monitor.clear_auto_settle().await;
        }
    }

    pub(crate) fn arm_auto_settle_for_running_sessions(&self) {
        for (_, monitor) in self.monitors.index.each() {
            monitor.arm_auto_settle();
        }
    }
}

/// What the home shows of a monitor's view.
impl Daemon {
    pub(crate) async fn live_state_with_reason(
        self: &Arc<Self>,
        session: &Session,
    ) -> (SessionState, String) {
        let monitor = self.session_monitor(&session.id);
        let live = monitor.map(|monitor| monitor.live_view(&session.id));
        let view = match live {
            Some((view, true)) => Some(view),
            _ => self.session_runtime_view(&session.id).await,
        };
        match view {
            Some(view) => (view.state.state, view.state.reason),
            None => (session.state.clone(), String::new()),
        }
    }

    pub(crate) fn committed_session_view(&self, session: &str) -> Option<View> {
        self.monitors.index.snapshot(session)
    }

    pub(crate) fn decorate_session_with_monitor_state(&self, session: &mut Session) {
        match self.committed_session_view(&session.id) {
            Some(view) => apply_committed_view(session, &view),
            None => {
                session.state_reason = None;
                session.auto_settle_dismiss_armed = None;
                session.auto_settle_held = None;
                session.auto_settle_fires_at = None;
            }
        }
    }
}

pub(crate) fn apply_committed_view(session: &mut Session, view: &View) {
    let stamp = |at| golang::rfc3339_nano(at);
    let state = &view.state;
    session.state.clone_from(&state.state);
    session.state_since = state.since.map(stamp).unwrap_or_default();
    session.state_updated_at = state.updated.map(stamp).unwrap_or_default();
    let owned = RESOLVER_OWNED_STATES.contains(&&*state.state);
    let reason = Some(state.reason.clone());
    session.state_reason = reason.filter(|reason| owned && !reason.is_empty());
    apply_turn_stamps(session, &store_turn_stamps(view));
    if let Some(at) = view.last_model_request_at {
        session.last_model_request_at = Some(stamp(at));
    }
    let auto = &view.auto_settle;
    session.auto_settle_dismiss_armed = auto.dismiss_armed.then_some(true);
    session.auto_settle_held = auto.held.then_some(true);
    session.auto_settle_fires_at = auto.fires_at.map(stamp);
}

/// The model that judges what an agent's last message leaves the user to do.
impl Daemon {
    pub(crate) async fn run_classifier(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        request: ClassifyRequest,
    ) -> Result<String, Error> {
        let ClassifyRequest {
            session,
            profile,
            agent,
            directory,
            text,
            timeout,
        } = request;
        let own = self.answers_one_shot(&agent);
        let id = if own { &*agent } else { "claude" };
        let directory = if own { directory } else { String::new() };
        let call = match session.is_empty() {
            true => {
                self.headless_for_profile(Task::Classifier, id, &profile)
                    .await?
            }
            false => self.headless(Task::Classifier, id, &session).await?,
        };
        if text.trim().is_empty() {
            self.logf("classifier: empty text, returning idle");
            return Ok(STATE_IDLE.into());
        }
        self.logf(&format!(
            "classifier: input text ({} chars): {}",
            text.len(),
            golang::quote(&text)
        ));
        let choice = self.classifier_choice(ctx, call.profile(), id).await;
        let model = choice.model.clone();
        self.logf(&format!(
            "classifier: calling {id} model={model} effort={} timeout={} seconds work_dir={}",
            choice.effort,
            timeout.as_secs(),
            golang::quote(&directory)
        ));
        let (ctx, _limit) = ctx.with_timeout(timeout);
        let asked = OneShotRequest {
            model: choice.model,
            effort: choice.effort,
            input: classifier::build_prompt(&text),
            schema: RawJson::new(classifier::VERDICT_SCHEMA),
            dir: directory,
            bound: Bound {
                max_turns: classifier::MAX_TURNS as i64,
                ..Bound::default()
            },
            ..OneShotRequest::default()
        };
        let shown = classifier::truncate_for_log;
        let result = match call.run(&ctx, asked).await {
            Ok(result) => result,
            Err(failure) => {
                let output = shown(&failure.result.failure_output);
                self.logf(&format!(
                    "classifier: {id} failed model={model} err={failure} output={output}"
                ));
                return Err(format!("{id} classifier: {failure}").into());
            }
        };
        let (usage, structured) = (&result.usage, result.structured.text());
        self.logf(&format!(
            "classifier: {id} answered num_turns={} cost_usd={:.4} structured_output={} text={}",
            usage.turns,
            usage.cost_usd,
            shown(structured),
            shown(&result.text)
        ));
        let verdict = match structured.is_empty() {
            true => classifier::parse_verdict_text(&result.text),
            false => {
                let verdict = classifier::parse_verdict(structured);
                if let Some(verdict) = verdict {
                    self.logf(&format!(
                        "classifier: parsed result from structured output: {verdict}"
                    ));
                }
                verdict
            }
        };
        let Some(verdict) = verdict else {
            self.logf(&format!(
                "classifier: {id} response missing explicit WAITING/DONE verdict, returning unknown"
            ));
            return Ok(STATE_UNKNOWN.into());
        };
        Ok(verdict.into())
    }

    async fn classifier_choice(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        id: &str,
    ) -> ModelChoice {
        let env = format!("ATTN_{}_CLASSIFIER_", id.to_uppercase());
        let light = self.tier_of(id, LIGHT);
        let effort = env_text(&format!("{env}REASONING_EFFORT"));
        let effort = match effort.to_lowercase().trim() {
            "" => light.effort,
            effort => effort.into(),
        };
        let named = env_text(&format!("{env}MODEL"));
        let model = self
            .resolve_tier_model(ctx, profile, id, LIGHT, &named, &light.model)
            .await;
        ModelChoice { model, effort }
    }

    pub(crate) async fn classify_plugin_stop(
        self: &Arc<Self>,
        session: Option<&Session>,
        text: &str,
    ) -> Result<String, Error> {
        let session = session.cloned().unwrap_or_default();
        if !headless::enabled() {
            self.logf("headless task refused (classifier)");
            return classify_from_marker(|line| self.logf(&line), &session.id, text);
        }
        let request = ClassifyRequest {
            session: session.id,
            profile: session.profile_id,
            agent: session.agent,
            directory: session.directory,
            text: text.into(),
            timeout: CLASSIFY_PLUGIN_STOP,
        };
        let (ctx, _limit) = CancelCtx::background().with_timeout(CLASSIFY_PLUGIN_STOP);
        self.run_classifier(&ctx, request).await
    }
}

/// What the daemon tells the monitors.
impl Daemon {
    pub(crate) async fn update_evidence(
        &self,
        session: &str,
        unchanged: impl FnOnce(&Evidence) -> bool,
        mutate: impl FnOnce(&mut Evidence),
    ) -> bool {
        if self.store.session(session).await.is_none() {
            return false;
        }
        match self.session_monitor(session) {
            Some(monitor) => monitor.update_evidence(unchanged, mutate).await,
            None => false,
        }
    }

    pub(crate) async fn restore_transcript_watchers(&self) {
        let live = self.live_sessions().await;
        for session in self.store.sessions("").await {
            if session.agent == SHELL || !live.contains(&session.id) {
                continue;
            }
            let bound = self.store.session_conversation(&session.id).await;
            if bound.native_id.is_empty() {
                continue;
            }
            if let Some(monitor) = self.session_monitor(&session.id) {
                monitor.start_transcript_watcher(&bound.transcript_path);
            }
        }
    }

    pub(crate) async fn arm_plugin_driver_silence_watch(&self, plugin: &str) {
        for run in self.store.agent_driver_runs(plugin).await {
            if let Some(monitor) = self.session_monitor(&run.session_id) {
                monitor.arm_driver_silence(&run.run_id, plugin);
            }
        }
    }

    pub(crate) async fn arm_plugin_driver_silence_watch_for_every_run(&self) {
        for run in self.store.plugin_driver_runs().await {
            if let Some(monitor) = self.session_monitor(&run.session_id) {
                monitor.arm_driver_silence(&run.run_id, &run.plugin_name);
            }
        }
    }

    pub(crate) fn note_plugin_driver_report(&self, session: &str) {
        let monitor = self.session_monitor(session);
        if monitor.is_some_and(|monitor| monitor.note_driver_report()) {
            self.logf(&format!("plugin driver silence cleared: session={session}"));
        }
    }

    pub(crate) async fn write_terminal_pty(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        data: &[u8],
        source: &str,
    ) -> Result<(), Error> {
        let Some(session) = self.terminals.showing(terminal) else {
            return Ok(self.backend.input(ctx, terminal, data).await?);
        };
        match self.monitor_in_terminal(terminal, &session).await {
            Some(monitor) => {
                let written = monitor.write_input(ctx, terminal, data, source.trim());
                written.await
            }
            None => Err(attn_session_monitor::InputError::LaneClosed.into()),
        }
    }

    pub(crate) async fn end_agent_driver_run(&self, session: &str) -> AgentDriverReportCursor {
        let Some(monitor) = self.session_monitor(session) else {
            return AgentDriverReportCursor::default();
        };
        let ended = monitor.end_run().await;
        AgentDriverReportCursor {
            plugin_name: ended.owner,
            run_id: ended.id,
            seq: ended.sequence,
            route: ended.route,
            ..AgentDriverReportCursor::default()
        }
    }

    pub(crate) fn quiet_notifications(&self) -> bool {
        self.on(&setting::QUEUE_QUIET_NOTIFICATIONS) && self.queue_flow_on()
    }

    pub(crate) fn queue_flow_on(&self) -> bool {
        self.on(&setting::QUEUE_MODE_ENABLED)
    }

    pub(crate) async fn touch_session(&self, session: &str) {
        if let Some(monitor) = self.session_monitor(session) {
            monitor.touch(self.clock.wall()).await;
        }
    }

    pub(crate) async fn sync_monitor_conversation(&self, session: &str) {
        let bound = self.store.session_conversation(session).await;
        if let Some(monitor) = self.session_monitor(session) {
            monitor.set_conversation(ConversationObservation {
                native_id: bound.native_id,
                transcript_path: bound.transcript_path,
                forked: false,
            });
        }
    }
}
