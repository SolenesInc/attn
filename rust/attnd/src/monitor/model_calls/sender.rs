//! A question that a paired sender asks a model through attn, within the time the sender waits.

use std::sync::Arc;
use std::time::Duration;

use attn_foundation::modeltiers::{DEEP, LIGHT, STANDARD};
use attn_foundation::setting;
use attn_harness::harness::{OneShotFailure, OneShotRequest, OneShotResult, SpareUnusable};
use attn_harness::headless::Task;
use attn_harness::{Error, cause, headless};
use attn_protocol::{SenderModelCallMessage, SenderModelCallResult};
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, golang};
use attn_store::PairedSender;
use parking_lot::Mutex;
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

use crate::daemon::Daemon;
use crate::monitor::headless::{ANSWERED, FAILED, HeadlessCall, LIMIT, STOPPED, millis, model_ms};

const LIMIT_TIMER: &str = "model-call-limit";

// Each running call holds a harness process of 200 to 300 MB; healthy use is one dictation at a time, and six ran in
// parallel in the probes (plot s-jhntry, D6).
pub(crate) const RUNNING_TRIPWIRE: usize = 8;

/// The model calls that people and senders asked for and that run now.
pub(crate) struct Running(Arc<Semaphore>);

impl Default for Running {
    fn default() -> Running {
        Running(Arc::new(Semaphore::new(RUNNING_TRIPWIRE)))
    }
}

#[derive(Clone, Default)]
struct Named {
    harness: String,
    model: String,
}

/// What a call was resolved to and answered by, told as it goes to whoever stops waiting for it.
#[derive(Clone, Default)]
struct Progress {
    named: Named,
    by_spare: bool,
}

enum Answered {
    Refused(Error),
    Ended(Result<OneShotResult, Error>),
}

enum Choice {
    Tier(&'static str),
    Model(String),
}

fn tier_named(name: &str) -> Option<&'static str> {
    [LIGHT, STANDARD, DEEP]
        .into_iter()
        .find(|tier| *tier == name)
}

fn default_choice(raw: &str) -> Choice {
    let value = raw.trim();
    if value.is_empty() {
        return Choice::Tier(STANDARD);
    }
    match tier_named(&value.to_lowercase()) {
        Some(tier) => Choice::Tier(tier),
        None => Choice::Model(value.into()),
    }
}

fn text(text: &Option<String>) -> &str {
    text.as_deref().unwrap_or_default()
}

fn used(answered: Result<OneShotResult, OneShotFailure>) -> Result<OneShotResult, Error> {
    let mut result = answered.map_err(|failure| match failure.result.diagnostics {
        diagnostics if !diagnostics.is_empty() => diagnostics.into(),
        _ => failure.error,
    })?;
    result.text = result.text.trim().into();
    if result.text.is_empty() {
        return Err("the model returned no text".into());
    }
    Ok(result)
}

impl Daemon {
    pub(crate) async fn model_call_harnesses(&self) -> Vec<String> {
        let mut names = Vec::new();
        for harness in self.harnesses().all() {
            let Some(terminal) = harness.terminal else {
                continue;
            };
            let answers = terminal.one_shot().is_some();
            if answers && terminal.health(self.life.ctx()).await.offered {
                names.push(harness.id);
            }
        }
        names.sort();
        names
    }

    pub(crate) async fn validate_model_calls_agent(&self, value: &str) -> Result<(), String> {
        let name = value.trim().to_lowercase();
        if name.is_empty() {
            return Ok(());
        }
        let answering = self.model_call_harnesses().await;
        if answering.contains(&name) {
            return Ok(());
        }
        let (answering, value) = (answering.join(" or "), golang::quote(value));
        Err(format!(
            "model calls are answered by {answering}, not {value}"
        ))
    }

    pub(super) fn model_call_default_harness(&self) -> String {
        match self
            .setting(&setting::MODEL_CALLS_AGENT)
            .trim()
            .to_lowercase()
        {
            name if !name.is_empty() => name,
            _ => self.new_session_agent(),
        }
    }

    /// Holds a place among the model calls that run at once. None when each is taken.
    pub(crate) fn admit_model_call(&self) -> Option<OwnedSemaphorePermit> {
        self.monitors.running.0.clone().try_acquire_owned().ok()
    }

    pub(crate) async fn model_call_harness(
        self: &Arc<Self>,
        profile: &str,
        named: &str,
        task: Task,
    ) -> Result<(String, HeadlessCall), Error> {
        let name = match named.trim().to_lowercase() {
            name if !name.is_empty() => name,
            _ => self.model_call_default_harness(),
        };
        let answering = self.model_call_harnesses().await;
        if !answering.contains(&name) {
            return Err(self
                .no_model_calls(named, &name, &answering.join(" or "))
                .into());
        }
        let call = self.headless_for_profile(task, &name, profile).await?;
        Ok((name, call))
    }

    fn no_model_calls(&self, named: &str, name: &str, answering: &str) -> String {
        let quoted = golang::quote(name);
        let chosen = !named.trim().is_empty()
            || !self.setting(&setting::MODEL_CALLS_AGENT).trim().is_empty();
        match name {
            _ if chosen => {
                format!(
                    "{quoted} does not answer model calls; model calls are answered by {answering}"
                )
            }
            "" => {
                format!("model calls name no harness; set model_calls.agent to {answering}")
            }
            _ => format!(
                "model calls default to the new-session agent {quoted}, which does not answer model calls; set model_calls.agent to {answering}"
            ),
        }
    }

    async fn model_call_target(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        m: &SenderModelCallMessage,
    ) -> Result<(Named, HeadlessCall), Error> {
        let model = text(&m.model).trim();
        let choice = match &m.tier {
            Some(_) if !model.is_empty() => {
                return Err("name a tier or a model, not both".into());
            }
            Some(tier) => {
                let unknown = || {
                    let tier = golang::quote(tier);
                    format!("tier must be light, standard or deep, not {tier}")
                };
                Choice::Tier(tier_named(tier).ok_or_else(unknown)?)
            }
            None if !model.is_empty() => Choice::Model(model.into()),
            None => default_choice(&self.setting(&setting::MODEL_CALLS_MODEL)),
        };
        let (harness, call) = self
            .model_call_harness(profile, text(&m.harness), Task::PairedSender)
            .await?;
        if let Err(err) = self.machine_agent_executable(&harness, "").await {
            return Err(format!("{harness} executable was not found: {err}").into());
        }
        let model = match choice {
            Choice::Model(model) => model,
            Choice::Tier(tier) => {
                let fallback = self.tier_of(&harness, tier).model;
                self.resolve_tier_model(ctx, profile, &harness, tier, "", &fallback)
                    .await
            }
        };
        Ok((Named { harness, model }, call))
    }

    pub(crate) async fn sender_model_call(
        self: Arc<Self>,
        m: SenderModelCallMessage,
        mut conn: Conn,
    ) {
        let (arrived, began) = (self.clock.now(), self.clock.monotonic());
        let refusal = async |conn: &mut Conn, why: String| {
            let _ = conn.send(&super::refused(why)).await;
        };
        let sender = match self.require_paired_sender(&m.sender_token).await {
            Ok(sender) => sender,
            Err(err) => return refusal(&mut conn, err.to_string()).await,
        };
        let limit_ms = m.limit_ms;
        let limit = match u64::try_from(limit_ms) {
            Ok(limit) if limit > 0 => Duration::from_millis(limit),
            _ => {
                let why =
                    format!("limit_ms must be a positive number of milliseconds, not {limit_ms}");
                return refusal(&mut conn, why).await;
            }
        };
        if m.input.trim().is_empty() {
            let why = "input must not be empty; send the text the model answers";
            return refusal(&mut conn, why.into()).await;
        }
        let Some(_running) = self.admit_model_call() else {
            let why = format!(
                "{RUNNING_TRIPWIRE} model calls are already running, attn's limit; retry when one answers"
            );
            return refusal(&mut conn, why).await;
        };
        let _held = self.clock.hold();
        let mut deadline = self.clock.new_timer(LIMIT_TIMER, limit);
        let (ctx, stop) = self.life.ctx().with_cancel();
        let progress = Arc::new(Mutex::new(Progress::default()));
        let (answers, answered) = oneshot::channel();
        let (d, told, purpose) = (self.clone(), progress.clone(), m.purpose.clone());
        let (asking, profile) = (ctx.clone(), sender.profile_id.clone());
        let started = self.life.go("modelCallAnswer", async move {
            let _ = answers.send(d.answer_model_call(&asking, &profile, m, &told).await);
        });
        if !started {
            return;
        }
        let mut passed_limit = false;
        let answered = tokio::select! {
            biased;
            Ok(answered) = answered => answered,
            _ = deadline.fired() => {
                passed_limit = true;
                let limit = golang::duration_string(limit);
                Answered::Ended(Err(format!("the model did not answer within {limit}").into()))
            }
            () = conn.hung_up() => {
                stop.cancel();
                Answered::Ended(Err("the caller closed the connection".into()))
            }
            _ = ctx.done() => Answered::Ended(Err("the caller closed the connection".into())),
        };
        let stopped = ctx.err().is_some();
        stop.cancel();
        let answered = match answered {
            Answered::Refused(err) => return refusal(&mut conn, err.to_string()).await,
            Answered::Ended(answered) => answered,
        };
        let progress = progress.lock().clone();
        let took = self.clock.monotonic().saturating_sub(began);
        self.log_model_call(&sender.sender.name, &purpose, &progress, took, &answered);
        let Named { harness, model } = &progress.named;
        let mut answer = SenderModelCallResult {
            harness: harness.clone(),
            model: model.clone(),
            error: None,
            limit_ms: None,
            model_ms: None,
            text: None,
        };
        let ended = match &answered {
            Ok(result) => {
                answer.text = Some(result.text.clone());
                answer.model_ms = model_ms(&result.usage);
                ANSWERED
            }
            Err(err) if passed_limit => {
                answer.error = Some(err.to_string());
                answer.limit_ms = Some(limit_ms);
                LIMIT
            }
            Err(_) if stopped => STOPPED,
            Err(err) => {
                answer.error = Some(err.to_string());
                FAILED
            }
        };
        let result = answered.unwrap_or_default();
        self.record_sender_call(
            &sender,
            purpose,
            &progress.named,
            (arrived, took),
            &result,
            ended,
        )
        .await;
        if ended != STOPPED {
            let _ = conn.send(&super::answered(answer)).await;
        }
    }

    async fn answer_model_call(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        profile: &str,
        m: SenderModelCallMessage,
        told: &Mutex<Progress>,
    ) -> Answered {
        self.model_call_spare_used().await;
        let (named, call) = match self.model_call_target(ctx, profile, &m).await {
            Ok(target) => target,
            Err(err) => return Answered::Refused(err),
        };
        told.lock().named = named.clone();
        let Named { harness, model } = named;
        let request = OneShotRequest {
            model,
            system: m.system,
            input: m.input,
            ..OneShotRequest::default()
        };
        let learned = |answered: &Result<OneShotResult, Error>| {
            let mut told = told.lock();
            if let Ok(result) = answered
                && told.named.model.is_empty()
            {
                told.named.model = result.model.clone();
            }
        };
        if let Some(spare) = self.take_model_call_spare(&harness).await {
            told.lock().by_spare = true;
            match call.answer_on_spare(ctx, spare, request.clone()).await {
                Err(failure) if cause::<SpareUnusable>(&failure).is_some() => {
                    told.lock().by_spare = false;
                    self.logf(&format!(
                        "model call: the {harness} spare could not answer, so the call runs cold: {failure}"
                    ));
                }
                answered => {
                    let answered = used(answered);
                    learned(&answered);
                    return Answered::Ended(answered);
                }
            }
        }
        let answered = used(call.answer(ctx, request).await);
        let answered = answered.map_err(|err| format!("{harness}: {err}").into());
        learned(&answered);
        Answered::Ended(answered)
    }

    fn log_model_call(
        &self,
        sender: &str,
        purpose: &str,
        progress: &Progress,
        took: Duration,
        answered: &Result<OneShotResult, Error>,
    ) {
        let (outcome, usage) = match answered {
            Ok(result) => ("answered".into(), result.usage.clone()),
            Err(err) => (format!("failed: {err}"), Default::default()),
        };
        let Named { harness, model } = &progress.named;
        let (sender, purpose) = (golang::quote(sender), golang::quote(purpose));
        let took = golang::duration_string(golang::round(took, Duration::from_millis(1)));
        self.logf(&format!(
            "model call: sender={sender} purpose={purpose} harness={harness} model={model} spare={} took={took} model_ms={} tokens_in={} tokens_out={} cost_usd={:.4} outcome={outcome}",
            progress.by_spare,
            millis(usage.model_time),
            usage.tokens_in,
            usage.tokens_out,
            usage.cost_usd,
        ));
    }

    async fn record_sender_call(
        self: &Arc<Self>,
        sender: &PairedSender,
        purpose: String,
        named: &Named,
        (arrived, took): (std::time::SystemTime, Duration),
        result: &OneShotResult,
        ended: &str,
    ) {
        let task = headless::Task::PairedSender;
        let Named { harness, model } = named;
        let mut call = self
            .model_call(task, harness, "", arrived, took, model, result, ended)
            .await;
        call.sender = Some(sender.sender.name.clone());
        call.purpose = Some(purpose);
        self.keep_model_call(&sender.profile_id, call).await;
    }
}
