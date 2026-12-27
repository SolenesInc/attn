//! Runs one question on a harness's model for a task of attn's own, and keeps what the call used.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::config;
use attn_harness::Error;
use attn_harness::harness::{
    Kind, OneShot, OneShotFailure, OneShotRequest, OneShotResult, OneShotUsage,
};
use attn_harness::headless::{self, Task};
use attn_protocol::{ModelCall, SessionID};
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, CtxError, files};
use attn_store::{StoreError, model_call_time};
use attn_transcript::sessioncost::{self, Ledger, LedgerKey, Price, Usage};

use super::model_calls::ReadySpare;
use crate::daemon::Daemon;

pub(super) const ANSWERED: &str = "answered";
pub(super) const FAILED: &str = "failed";
pub(super) const LIMIT: &str = "limit";
pub(super) const STOPPED: &str = "stopped";

/// A task's leave to ask one harness, for one profile.
pub(crate) struct HeadlessCall {
    d: Arc<Daemon>,
    task: Task,
    harness: String,
    session: SessionID,
    profile: String,
    one_shot: Arc<dyn OneShot>,
}

/// The folder that a question to a model runs in, so that no project's instructions reach it.
pub(super) async fn scratch_cwd() -> Result<String, Error> {
    let dir = Path::new(&config::data_dir()).join("headless-cwd");
    files::run(move |fs| {
        fs.create_dir_all(&dir, 0o755)
            .map(|()| dir.to_string_lossy().into())
    })
    .await
    .map_err(Error::from)
}

/// How a call ended, by what ended its context.
pub(super) fn outcome(ctx: &CancelCtx, answered: bool) -> &'static str {
    match ctx.err() {
        _ if answered => ANSWERED,
        Some(CtxError::DeadlineExceeded) => LIMIT,
        Some(CtxError::Canceled | CtxError::Cause(_)) => STOPPED,
        None => FAILED,
    }
}

impl Daemon {
    pub(crate) async fn headless(
        self: &Arc<Self>,
        task: Task,
        harness: &str,
        session: &str,
    ) -> Result<HeadlessCall, Error> {
        if session.is_empty() {
            return Err("headless session call requires a session id".into());
        }
        let profile = self.session_profile_owner(session).await;
        self.new_headless_call(task, harness, session, &profile)
            .await
    }

    pub(crate) async fn headless_for_profile(
        self: &Arc<Self>,
        task: Task,
        harness: &str,
        profile: &str,
    ) -> Result<HeadlessCall, Error> {
        if profile.is_empty() {
            let required = "profile_id is required";
            return Err(StoreError::of(attn_store::Kind::ProfileRequired, required).into());
        }
        self.new_headless_call(task, harness, "", profile).await
    }

    async fn new_headless_call(
        self: &Arc<Self>,
        task: Task,
        harness: &str,
        session: &str,
        profile: &str,
    ) -> Result<HeadlessCall, Error> {
        if !headless::enabled() {
            self.logf(&format!("headless task refused ({task})"));
            return Err(headless::refusal(task.to_string()).into());
        }
        Ok(HeadlessCall {
            d: self.clone(),
            task,
            harness: harness.into(),
            session: session.into(),
            profile: profile.into(),
            one_shot: self.one_shot(harness)?,
        })
    }

    #[expect(clippy::too_many_arguments)]
    pub(super) async fn model_call(
        &self,
        task: Task,
        harness: &str,
        session: &str,
        at: SystemTime,
        took: Duration,
        model: &str,
        result: &OneShotResult,
        outcome: &str,
    ) -> ModelCall {
        let model = if result.model.is_empty() {
            model
        } else {
            &result.model
        };
        let usage = &result.usage;
        let (cost_usd, source) = self.model_call_cost(model, usage).await;
        ModelCall {
            at: model_call_time(at),
            task: task.to_string(),
            harness: harness.into(),
            model: model.into(),
            took_ms: millis(took),
            tokens_in: usage.tokens_in,
            tokens_out: usage.tokens_out,
            outcome: outcome.into(),
            session_id: Some(session.to_string()).filter(|session| !session.is_empty()),
            model_ms: model_ms(usage),
            cost_usd,
            usd_source: source.into(),
            purpose: None,
            sender: None,
        }
    }

    async fn model_call_cost(
        &self,
        model: &str,
        usage: &OneShotUsage,
    ) -> (Option<f64>, &'static str) {
        if usage.cost_usd > 0.0 {
            return (Some(usage.cost_usd), "reported");
        }
        let used = Usage {
            input_tokens: (usage.tokens_in - usage.cache_read - usage.cache_write).max(0),
            output_tokens: usage.tokens_out,
            cache_read_input_tokens: usage.cache_read,
            cache_write_5m_input_tokens: usage.cache_write,
            ..Usage::default()
        };
        let mut ledger = Ledger::default();
        ledger.insert(LedgerKey::agent(model), used);
        match sessioncost::price(&ledger, &self.setting_values()) {
            Price::Known(usd) => (Some(usd), "priced"),
            Price::NoUsage | Price::Unknown => (None, "unpriced"),
        }
    }

    /// The harness that answers attn's questions about a session of `agent`: its own when that one
    /// takes questions, or else the first that does.
    pub(crate) fn answers_for(&self, agent: &str) -> Result<String, Error> {
        let all = self.harnesses().all();
        let others = all.iter().map(|harness| harness.id.as_str());
        let answers = |id: &&str| self.one_shot(id).is_ok();
        let found = std::iter::once(agent).chain(others).find(answers);
        let none = || format!("no agent answers for {}", quote(agent));
        Ok(found.map(str::to_owned).ok_or_else(none)?)
    }

    fn one_shot(&self, harness: &str) -> Result<Arc<dyn OneShot>, Error> {
        let adapter = self.adapter(harness, Kind::Terminal)?;
        let refused = || format!("agent {harness} does not support headless tasks");
        Ok(adapter.one_shot().ok_or_else(refused)?)
    }
}

pub(super) fn millis(took: Duration) -> i64 {
    i64::try_from(took.as_millis()).unwrap_or(i64::MAX)
}

pub(super) fn model_ms(usage: &OneShotUsage) -> Option<i64> {
    (!usage.model_time.is_zero()).then(|| millis(usage.model_time))
}

impl HeadlessCall {
    pub fn profile(&self) -> &str {
        &self.profile
    }

    pub async fn run(
        &self,
        ctx: &CancelCtx,
        req: OneShotRequest,
    ) -> Result<OneShotResult, OneShotFailure> {
        self.run_counted(ctx, req).await.0
    }

    pub async fn run_counted(
        &self,
        ctx: &CancelCtx,
        req: OneShotRequest,
    ) -> (Result<OneShotResult, OneShotFailure>, ModelCall) {
        let (d, model) = (&self.d, req.model.clone());
        let (started, began) = (d.clock.now(), d.clock.monotonic());
        let answered = self.answer(ctx, req).await;
        let took = d.clock.monotonic().saturating_sub(began);
        let result = match &answered {
            Ok(result) => result,
            Err(failure) => &failure.result,
        };
        let ended = outcome(ctx, answered.is_ok());
        let (harness, session) = (&self.harness, &self.session);
        let call = d
            .model_call(
                self.task, harness, session, started, took, &model, result, ended,
            )
            .await;
        d.keep_model_call(&self.profile, call.clone()).await;
        (answered, call)
    }

    fn asked(&self, req: OneShotRequest) -> OneShotRequest {
        OneShotRequest {
            profile: self.profile.clone(),
            ..req
        }
    }

    pub(super) async fn answer(
        &self,
        ctx: &CancelCtx,
        req: OneShotRequest,
    ) -> Result<OneShotResult, OneShotFailure> {
        self.one_shot.run(ctx, self.asked(req)).await
    }

    pub(super) async fn answer_on_spare(
        &self,
        ctx: &CancelCtx,
        spare: ReadySpare,
        req: OneShotRequest,
    ) -> Result<OneShotResult, OneShotFailure> {
        spare.answer(ctx, self.asked(req)).await
    }
}
