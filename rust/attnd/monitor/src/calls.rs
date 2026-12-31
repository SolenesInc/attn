use std::env;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::modeltiers::LIGHT;
use attn_foundation::setting;
use attn_foundation::setting::Setting;
use attn_git::checkout::LocalPath;
use attn_harness::harness::{Bound, OneShotRequest};
use attn_harness::headless::Task;
use attn_harness::{Error, RawJson, attention, headless};
use attn_protocol::{Session, SessionState};
use attn_rt::{CancelCtx, golang};
use attn_session_monitor::{
    AutoSettleSettings, ClassifyRequest, ConversationObservation, View, classify_from_marker,
};
use attn_store::AgentDriverReportCursor;
use attn_transcript::classifier;

use crate::SHELL;
use crate::prelude::*;
use attnd_base::monitor::calls::{
    DEFAULT_AUTO_SETTLE_ARM_SECONDS, DEFAULT_AUTO_SETTLE_COUNTDOWN_SECONDS, apply_committed_view,
    auto_settle_seconds,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

const CLASSIFY_PLUGIN_STOP: Duration = Duration::from_secs(30);

fn env_text(name: &str) -> String {
    env::var(name).unwrap_or_default()
}

/// The countdown that closes an agent's finished turn.
#[methods]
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
        let row = self
            .store
            .across_profiles("auto-settle checks the target session by id")
            .session(session)
            .await;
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

    // What the home shows of a monitor's view.

    pub(crate) async fn live_state_with_reason(
        self: &Arc<Self>,
        session: &Session,
    ) -> (SessionState, String) {
        let monitor = self.session_monitor(session.id.as_str());
        let live = monitor.map(|monitor| monitor.live_view(session.id.as_str()));
        let view = match live {
            Some((view, true)) => Some(view),
            _ => self.session_runtime_view(session.id.as_str()).await,
        };
        match view {
            Some(view) => (view.record.core.state, view.record.core.state_reason),
            None => (session.state.clone(), String::new()),
        }
    }

    pub(crate) fn committed_session_view(&self, session: &str) -> Option<View> {
        self.monitors.index.snapshot(session)
    }

    pub(crate) fn decorate_session_with_monitor_state(&self, session: &mut Session) {
        match self.committed_session_view(session.id.as_str()) {
            Some(view) => apply_committed_view(session, &view),
            None => {
                session.state_reason = None;
                session.auto_settle_dismiss_armed = None;
                session.auto_settle_held = None;
                session.auto_settle_fires_at = None;
            }
        }
    }

    // The model that judges what an agent's last message leaves the user to do.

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
        let id = &*self.answers_for(&agent)?;
        let directory = if id == agent {
            LocalPath::saved_here(&directory, "classifier runs on the session's machine")
                .into_string()
        } else {
            String::new()
        };
        let call = match session.is_empty() {
            true => {
                self.headless_for_profile(Task::Classifier, id, &profile)
                    .await?
            }
            false => {
                self.headless(Task::Classifier, id, session.as_str())
                    .await?
            }
        };
        if text.trim().is_empty() {
            self.logf("classifier: empty text, returning idle");
            return Ok(SessionState::Idle.as_str().to_owned());
        }
        self.logf(&format!(
            "classifier: input text ({} chars): {}",
            text.len(),
            golang::quote(&text)
        ));
        let (model, effort) = self.classifier_choice(ctx, call.profile(), id).await?;
        self.logf(&format!(
            "classifier: calling {id} model={model} effort={} timeout={} seconds work_dir={}",
            effort,
            timeout.as_secs(),
            golang::quote(&directory)
        ));
        let (ctx, _limit) = ctx.with_timeout(timeout);
        let asked = OneShotRequest {
            model: model.clone(),
            effort,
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
            return Ok(SessionState::Unknown.as_str().to_owned());
        };
        Ok(verdict.into())
    }

    async fn classifier_choice(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        id: &str,
    ) -> Result<(String, String), Error> {
        let env = format!("ATTN_{}_CLASSIFIER_", id.to_uppercase());
        let effort = env_text(&format!("{env}REASONING_EFFORT"));
        let effort = match effort.to_lowercase().trim() {
            "" => self.tier_effort(id, LIGHT),
            effort => effort.into(),
        };
        let named = env_text(&format!("{env}MODEL"));
        let model = self
            .resolve_tier_model(ctx, profile, id, LIGHT, &named)
            .await?;
        Ok((model, effort))
    }

    pub(crate) async fn classify_plugin_stop(
        self: &Arc<Self>,
        session: Option<&Session>,
        text: &str,
    ) -> Result<String, Error> {
        let session = session.cloned().unwrap_or_default();
        if !headless::enabled() {
            self.logf("headless task refused (classifier)");
            return classify_from_marker(|line| self.logf(&line), session.id.as_str(), text);
        }
        let request = ClassifyRequest {
            session: session.id,
            profile: session.profile_id.into_inner(),
            agent: session.agent,
            directory: session.directory,
            text: text.into(),
            timeout: CLASSIFY_PLUGIN_STOP,
        };
        let (ctx, _limit) = CancelCtx::background().with_timeout(CLASSIFY_PLUGIN_STOP);
        self.run_classifier(&ctx, request).await
    }

    // What the daemon tells the monitors.

    pub(crate) async fn restore_transcript_watchers(&self) {
        let live = self.live_sessions().await;
        let store = self
            .store
            .across_profiles("restores transcript watchers across all live sessions");
        for session in store.sessions("").await {
            if session.agent == SHELL || !live.contains(&session.id) {
                continue;
            }
            let bound = store.session_conversation(session.id.as_str()).await;
            if bound.native_id.is_empty() {
                continue;
            }
            if let Some(monitor) = self.session_monitor(session.id.as_str()) {
                let path = LocalPath::saved_here(
                    &bound.transcript_path,
                    "monitor runs on the session's machine",
                );
                monitor.start_transcript_watcher(path.as_str());
            }
        }
    }

    pub(crate) async fn arm_plugin_driver_silence_watch(&self, plugin: &str) {
        for run in self.store.agent_driver_runs(plugin).await {
            if let Some(monitor) = self.session_monitor(run.session_id.as_str()) {
                monitor.arm_driver_silence(&run.run_id, plugin);
            }
        }
    }

    pub(crate) async fn arm_plugin_driver_silence_watch_for_every_run(&self) {
        for run in self.store.plugin_driver_runs().await {
            if let Some(monitor) = self.session_monitor(run.session_id.as_str()) {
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
        if source.trim() == "response" {
            return Ok(self.backend.view_reply(ctx, terminal, data).await?);
        }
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
        let bound = self
            .store
            .across_profiles("syncs a session monitor with its bound conversation")
            .session_conversation(session)
            .await;
        if let Some(monitor) = self.session_monitor(session) {
            monitor.set_conversation(ConversationObservation {
                native_id: bound.native_id,
                transcript_path: bound.transcript_path,
                forked: false,
            });
        }
    }
}
