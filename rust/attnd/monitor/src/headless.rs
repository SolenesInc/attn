//! Runs one question on a harness's model for a task of attn's own, and keeps what the call used.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::config;
use attn_harness::harness::{
    Kind, OneShot, OneShotFailure, OneShotRequest, OneShotResult, OneShotUsage,
};
use attn_harness::headless::Task;
use attn_harness::{Error, headless};
use attn_protocol::{ModelCall, SessionID};
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, files};
use attn_store::{StoreError, model_call_time};
use attn_transcript::sessioncost;
use attn_transcript::sessioncost::{Ledger, LedgerKey, Price, Usage};

use crate::prelude::*;
use attnd_api::monitor::headless::HeadlessCall;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::monitor::model_calls::spare::ReadySpare;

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

#[methods]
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
            session: SessionID::new(session),
            profile: profile.into(),
            one_shot: self.one_shot(harness)?,
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "signature carries all fields of the domain operation"
    )]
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
            outcome: attn_protocol::ModelCallOutcome::from_wire(outcome),
            session_id: (!session.is_empty()).then(|| SessionID::new(session)),
            model_ms: model_ms(usage),
            cost_usd,
            usd_source: source,
            purpose: None,
            sender: None,
        }
    }

    async fn model_call_cost(
        &self,
        model: &str,
        usage: &OneShotUsage,
    ) -> (Option<f64>, attn_protocol::ModelCallUsdSource) {
        if usage.cost_usd > 0.0 {
            return (
                Some(usage.cost_usd),
                attn_protocol::ModelCallUsdSource::Reported,
            );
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
            Price::Known(usd) => (Some(usd), attn_protocol::ModelCallUsdSource::Priced),
            Price::NoUsage | Price::Unknown => (None, attn_protocol::ModelCallUsdSource::Unpriced),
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

#[methods]
impl HeadlessCall {
    pub fn profile(&self) -> &str {
        &self.profile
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
