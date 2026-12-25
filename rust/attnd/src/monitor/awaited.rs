use std::time::Duration;

use attn_foundation::setting;
use attn_harness::harness::{OneShotFailure, OneShotRequest, OneShotResult};
use attn_harness::headless::Task;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::SystemTime;

use attn_machine::jobs::Job;
use attn_protocol::{
    ModelCosts, MonitorCommandMessage, MonitorCommandResult, Session, SessionPlaceResult,
};
use attn_rt::CancelCtx;
use attn_rt::golang::rfc3339_nano;
use attn_rt::receive::PartError;
use attn_session_monitor::{Attempt, Delivery, Evidence, View};

use crate::daemon::Daemon;
use crate::machines::bridge_session::BridgeSession;

pub const SESSION_ACTIVITY_KIND: &str = "session_activity";
pub const SESSION_TITLE_KIND: &str = "session_title";
pub const MODEL_CALLS_RUNNING_TRIPWIRE: usize = 8;

/// The state of a session that waits for the user to allow what it asked.
pub const PENDING_APPROVAL: &str = "pending_approval";

pub struct AdmittedModelCall;

pub struct HeadlessCall;

impl HeadlessCall {
    /// The answer, and when the call is recorded to have been made.
    pub async fn run(
        &self,
        _: &CancelCtx,
        _: OneShotRequest,
    ) -> (Result<OneShotResult, OneShotFailure>, String) {
        unreachable!("no harness is handed out")
    }
}

#[derive(Default)]
pub struct TierFacts {
    pub model: String,
    pub effort: String,
}

pub const DEFAULT_AUTO_SETTLE_ARM_SECONDS: i64 = 30;
pub const DEFAULT_AUTO_SETTLE_COUNTDOWN_SECONDS: i64 = 15;
pub const AUTO_SETTLE_ARM_SECONDS: (i64, i64) = (5, 3600);
pub const AUTO_SETTLE_COUNTDOWN_SECONDS: (i64, i64) = (3, 600);

const DEFAULT_PRESENCE_IDLE_SECONDS: u64 = 90;
// Input in another app reaches the daemon only at the app's next 30 s heartbeat (measured 30.00 s apart in the daemon log,
// Linux, 2026-12-01), so the limit must outlast one heartbeat with room for a late one.
const PRESENCE_IDLE_MIN_SECONDS: u64 = 60;
const PRESENCE_IDLE_MAX_SECONDS: u64 = 3600;

const INTERVAL_SECONDS: (i64, i64) = (30, 3600);
const DEFAULT_WATCHING_SECONDS: i64 = 120;
const DEFAULT_PRESENT_SECONDS: i64 = 300;

pub fn auto_settle_seconds(stored: &str, fallback: i64) -> i64 {
    let stored = stored.trim().parse().ok();
    stored.filter(|seconds| *seconds > 0).unwrap_or(fallback)
}

/// How often the activity of a session is read, while someone watches it and while they are only present.
#[derive(Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ActivityIntervals {
    pub watching: i64,
    pub present: i64,
}

impl Default for ActivityIntervals {
    fn default() -> Self {
        ActivityIntervals {
            watching: DEFAULT_WATCHING_SECONDS,
            present: DEFAULT_PRESENT_SECONDS,
        }
    }
}

pub fn parse_activity_intervals(raw: &str) -> Result<ActivityIntervals, String> {
    let mut intervals = ActivityIntervals::default();
    if !raw.trim().is_empty() {
        intervals = serde_json::from_str(raw)
            .map_err(|err| format!("invalid session activity intervals: {err}"))?;
    }
    let clamped = |seconds: i64, fallback: i64| match seconds {
        ..=0 => fallback,
        seconds => seconds.clamp(INTERVAL_SECONDS.0, INTERVAL_SECONDS.1),
    };
    Ok(ActivityIntervals {
        watching: clamped(intervals.watching, DEFAULT_WATCHING_SECONDS),
        present: clamped(intervals.present, DEFAULT_PRESENT_SECONDS),
    })
}

impl Daemon {
    /// How long after the last input the user still counts as present.
    pub fn presence_idle_limit(&self) -> Duration {
        let stored = self.setting(&setting::ACTIVITY_PRESENCE_IDLE_SECONDS);
        let seconds = stored.trim().parse().ok();
        let seconds = seconds.filter(|seconds| (1..=PRESENCE_IDLE_MAX_SECONDS).contains(seconds));
        let seconds = seconds.unwrap_or(DEFAULT_PRESENCE_IDLE_SECONDS);
        Duration::from_secs(seconds.max(PRESENCE_IDLE_MIN_SECONDS))
    }

    /// Has the machine of a session type into it. An error means that nobody knows whether it did.
    pub async fn place_delivery(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        delivery: &Delivery,
    ) -> Result<Attempt, PartError> {
        let placed: SessionPlaceResult = self.call(ctx, delivery.message(session)).await?;
        Ok(Attempt::from_result(placed))
    }

    pub async fn monitor_command(
        self: &Arc<Self>,
        session: &str,
        kind: &str,
        until: Option<SystemTime>,
        action: &str,
    ) -> Result<MonitorCommandResult, PartError> {
        let asked = MonitorCommandMessage {
            session_id: session.into(),
            kind: kind.into(),
            until: until.map(rfc3339_nano),
            action: Some(action.to_string()).filter(|action| !action.is_empty()),
            ..MonitorCommandMessage::default()
        };
        self.call(&CancelCtx::background(), asked).await
    }

    pub async fn session_runtime_view(&self, session: &str) -> Option<View> {
        Some(self.monitors.of(session)?.snapshot())
    }

    pub async fn live_state_with_reason(&self, session: &Session) -> (String, String) {
        match self.session_runtime_view(&session.id).await {
            Some(view) => (view.state.state, view.state.reason),
            None => (session.state.clone(), String::new()),
        }
    }

    pub async fn quiet_notifications(&self) -> bool {
        false
    }

    /// The profile of the monitored session that a job is about, when the store no longer has the session. No agent is
    /// monitored yet, and no job is about a shell.
    pub fn monitor_profile_owner(&self, _: &Job, _: &str) -> Option<String> {
        None
    }

    /// Looks at the agents of an outpost that is back. None is monitored yet.
    pub async fn check_outpost_attention(
        &self,
        _: &CancelCtx,
        _host: &str,
        _: &Arc<BridgeSession>,
    ) {
    }

    pub fn admit_model_call(&self) -> Option<AdmittedModelCall> {
        Some(AdmittedModelCall)
    }

    pub async fn model_call_harness(
        &self,
        _profile: &str,
        _named: &str,
        _: Task,
    ) -> Result<(String, HeadlessCall), String> {
        Err("this daemon asks no model yet".to_owned())
    }

    pub fn terminal_tier_facts(&self, _harness: &str, _tier: &str) -> TierFacts {
        TierFacts::default()
    }

    /// Tells the monitors what attn does on its own in each session. A shell has no such policy.
    pub async fn push_monitor_policies(&self) {}

    pub async fn arm_plugin_driver_silence_watch(&self, plugin: &str) {
        for run in self.store.agent_driver_runs(plugin).await {
            if let Some(monitor) = self.monitors.of(&run.session_id) {
                monitor.arm_driver_silence(&run.run_id, plugin);
            }
        }
    }

    pub async fn arm_plugin_driver_silence_watch_for_every_run(&self) {
        for run in self.store.plugin_driver_runs().await {
            if let Some(monitor) = self.monitors.of(&run.session_id) {
                monitor.arm_driver_silence(&run.run_id, &run.plugin_name);
            }
        }
    }

    /// Whether an agent's last words ask something. No model is called yet.
    pub async fn classify_plugin_stop(&self, _: &Session, _text: &str) -> Result<String, String> {
        Err("the classifier of the daemon is not converted".into())
    }
}

/// How many days of model calls attn keeps.
const MODEL_COSTS_MOST_DAYS: i64 = 30;
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

impl Daemon {
    /// Gives the turn back to the agent after the user answered it. No turn is kept yet.
    pub async fn hand_back_turn(&self, _session: &str) {}

    /// Watches the agent of a session from what it was registered with. No agent is watched yet.
    pub async fn start_session_monitor_seeded(&self, _seed: &Session, _fresh: Evidence) {}

    pub async fn model_costs(&self, profile: &str, days: i64) -> Result<ModelCosts, String> {
        let kept = u32::try_from(days)
            .ok()
            .filter(|_| (1..=MODEL_COSTS_MOST_DAYS).contains(&days))
            .ok_or_else(|| {
                format!("days must be 1 to {MODEL_COSTS_MOST_DAYS}, the days attn keeps model calls, not {days}")
            })?;
        let store = self.store.for_profile(profile);
        let since = self.clock.wall() - DAY * kept;
        let tasks = store
            .task_costs(since)
            .await
            .map_err(|err| err.to_string())?;
        let notice_runs = match self.on(&setting::ATTENTION_SUPERVISOR) {
            true => Some(
                store
                    .notice_run_cost(since)
                    .await
                    .map_err(|err| err.to_string())?,
            ),
            false => None,
        };
        Ok(ModelCosts {
            days,
            tasks,
            notice_runs,
        })
    }
}
