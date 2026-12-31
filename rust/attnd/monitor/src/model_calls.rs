//! Every question attn asked a model: who asked, what it used, and how long that is kept.

pub(crate) mod sender;
pub(crate) mod spare;

use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::setting;
use attn_machine::analytics::Stream;
use attn_machine::jobs;
use attn_machine::jobs::{Failure, HandlerConfig, Job};
use attn_protocol::{
    ModelCall, ModelCallLogMessage, ModelCallReportMessage, ModelCosts, ModelCostsMessage,
    ProfileID, SenderModelCallResult, SessionID,
};
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_store::{ModelCallFilter, StoreError};
use attn_transcript::sessioncost;
use serde::Serialize;
use uuid::Uuid;

use crate::prelude::*;
use attnd_base::daemon::route::Nothing;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

pub(crate) const LOG_PRUNE_KIND: &str = "model_call_log_prune";

pub(crate) const LOG_PRUNE_INTERVAL: Duration = Duration::from_hours(1);

pub(crate) const LOG_PRUNE_TIMEOUT: Duration = Duration::from_mins(1);

const RETENTION_DAYS: i64 = 30;

const DAY: Duration = Duration::from_hours(24);

const LOG_RETENTION: Duration = Duration::from_hours(24 * RETENTION_DAYS as u64);

const LOG_NEWEST: i64 = attn_protocol::go_values::MODEL_CALL_LOG_NEWEST;

pub(super) fn register(f: &mut Features) {
    f.commands
        .machine(false, |d: Arc<Daemon>, _, m| async move {
            d.receive_model_call_report(m).await;
            Ok(Nothing {})
        });
    let config = HandlerConfig {
        timeout: LOG_PRUNE_TIMEOUT,
        ..HandlerConfig::default()
    };
    f.cron(
        LOG_PRUNE_KIND,
        Runs::AtHome,
        |_| Some(LOG_PRUNE_INTERVAL),
        config,
        Daemon::prune_model_call_log,
    );
    f.setting_check(&setting::MODEL_CALLS_AGENT, |d, _, value| async move {
        d.validate_model_calls_agent(&value).await
    });
    f.setting_check(&setting::MODEL_CALLS_MODEL, |_, _, _| async { Ok(()) });
    f.setting_check(&setting::SESSION_COST_PRICE, |_, key, value| async move {
        sessioncost::parse_overrides(&[(key, value)].into()).map(drop)
    });
    f.setting_check(
        &setting::SESSION_COST_BILLED_AS,
        |_, key, value| async move { sessioncost::validate_billed_as(&key, &value) },
    );
    f.setting_changed(
        [
            &setting::HEADLESS_TASKS_ENABLED,
            &setting::MODEL_CALLS_AGENT,
            &setting::NEW_SESSION_AGENT,
        ],
        |d, _| async move { d.check_model_call_spare().await },
    );
}

#[derive(Serialize)]
struct ModelCallProps<'a> {
    task: &'a str,
    harness: &'a str,
    model: &'a str,
    tokens_in: i64,
    tokens_out: i64,
    #[serde(
        skip_serializing_if = "Option::is_none",
        serialize_with = "super::write_usd"
    )]
    usd: Option<f64>,
    usd_source: &'a str,
    outcome: &'a str,
    took_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    model_ms: Option<i64>,
    #[serde(skip_serializing_if = "str::is_empty")]
    sender: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    purpose: &'a str,
}

fn text(text: &Option<String>) -> &str {
    text.as_deref().unwrap_or_default()
}

#[methods]
impl Daemon {
    pub(super) async fn keep_model_call(self: &Arc<Self>, profile: &str, call: ModelCall) {
        if self.is_outpost() {
            let report = ModelCallReportMessage {
                cmd: "model_call_report".into(),
                id: Uuid::new_v4().to_string(),
                profile_id: ProfileID::new(profile),
                call,
            };
            self.enqueue_home_report(report, None);
            return;
        }
        self.add_model_call(profile, "", call).await;
    }

    pub(crate) async fn receive_model_call_report(self: Arc<Self>, m: ModelCallReportMessage) {
        self.add_model_call(m.profile_id.as_str(), &m.id, m.call)
            .await;
        pausepoint::at(pausepoints::MODEL_CALL_REPORT_KEPT).await;
    }

    async fn add_model_call(self: &Arc<Self>, profile: &str, report_id: &str, call: ModelCall) {
        match self
            .store
            .add_model_call(profile, report_id, call.clone())
            .await
        {
            Ok(true) => {}
            Ok(false) => return,
            Err(err) => {
                let task = &call.task;
                self.logf(&format!(
                    "model call: record the {task} call in the model call log: {err}"
                ));
                return;
            }
        }
        let Some(at) = golang::parse_rfc3339(&call.at) else {
            return;
        };
        if !self.analytics_captured_since(Some(at)) {
            return;
        }
        let props = ModelCallProps {
            task: &call.task,
            harness: &call.harness,
            model: &call.model,
            tokens_in: call.tokens_in,
            tokens_out: call.tokens_out,
            usd: call.cost_usd,
            usd_source: call.usd_source.as_str(),
            outcome: call.outcome.as_str(),
            took_ms: call.took_ms,
            model_ms: call.model_ms,
            sender: text(&call.sender),
            purpose: text(&call.purpose),
        };
        let session = call.session_id.as_ref().map_or("", SessionID::as_str);
        let appended = self
            .append_analytics_at(Stream::RUN, "model_call", session, at, &props)
            .await;
        if let Err(err) = appended {
            self.logf(&format!("analytics: {err}"));
        }
    }

    pub(crate) async fn model_call_log(
        &self,
        profile: &str,
        m: &ModelCallLogMessage,
    ) -> Result<Vec<ModelCall>, StoreError> {
        let window = m.window_ms.and_then(|window| u64::try_from(window).ok());
        let since = window.filter(|window| *window > 0).map(|window| {
            let window = Duration::from_millis(window);
            self.clock
                .now()
                .checked_sub(window)
                .unwrap_or(SystemTime::UNIX_EPOCH)
        });
        let filter = ModelCallFilter {
            sender: text(&m.sender).trim().into(),
            task: text(&m.task).trim().into(),
            since,
            limit: if since.is_some() { 0 } else { LOG_NEWEST },
        };
        self.store.for_profile(profile).model_calls(filter).await
    }

    pub(crate) async fn model_costs(
        &self,
        profile: &str,
        m: &ModelCostsMessage,
    ) -> Result<ModelCosts, StoreError> {
        let days = m.days;
        if !(1..=RETENTION_DAYS).contains(&days) {
            return Err(StoreError::new(format!(
                "days must be 1 to {RETENTION_DAYS}, the days attn keeps model calls, not {days}"
            )));
        }
        let store = self.store.for_profile(profile);
        let since = self.clock.now() - DAY * u32::try_from(days).unwrap_or_default();
        let tasks = store.task_costs(since).await?;
        let notice_runs = match self.on(&setting::ATTENTION_SUPERVISOR) {
            true => Some(store.notice_run_cost(since).await?),
            false => None,
        };
        Ok(ModelCosts {
            days,
            notice_runs,
            tasks,
        })
    }

    pub(crate) async fn prune_model_call_log(
        self: Arc<Self>,
        _: CancelCtx,
        _: Job,
    ) -> Result<String, Failure> {
        #[derive(Serialize)]
        struct Pruned {
            notice_runs: usize,
            pruned: usize,
        }

        let before = self.clock.now() - LOG_RETENTION;
        let pruned = self.store.prune_model_calls(before).await;
        let pruned = pruned.map_err(|err| format!("pruning the model call log: {err}"))?;
        let notice_runs = self.store.prune_notice_runs(before).await;
        let notice_runs = notice_runs.map_err(|err| format!("pruning the notice runs: {err}"))?;
        jobs::encode(&Pruned {
            notice_runs,
            pruned,
        })
    }

    pub fn new_session_agent(&self) -> String {
        self.setting(&attn_foundation::setting::NEW_SESSION_AGENT)
            .trim()
            .to_lowercase()
    }
}

pub fn refused(why: String) -> serde_json::Value {
    serde_json::json!({"ok": false, "error": why})
}

pub fn answered(answer: SenderModelCallResult) -> serde_json::Value {
    serde_json::json!({"ok": true, "sender_model_call_result": answer})
}
