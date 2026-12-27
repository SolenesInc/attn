//! The models that decide where no rule does: brout's routing list first, then a small model of a harness.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use attn_foundation::{modeltiers, setting};
use attn_harness::attention::{
    Cost, Facts, Failure, Kind, Label, Model, Supervisor, Undecided, Verdict, cost_of,
};
use attn_harness::harness::{Bound, OneShotRequest, OneShotResult, OneShotUsage};
use attn_harness::{Named, RawJson, headless};
use attn_rt::{CancelCtx, golang};
use attn_transcript::{classifier, prompts};
use brout::decision;
use brout::decision::{Answer, Choice, Question, RawMessage, Request, Response, Type};
use futures_util::future::BoxFuture;
use serde::Deserialize;
use tokio_util::sync::CancellationToken;

use crate::prelude::*;
use attnd_base::home::brout::{BROUT_REQUEST, BROUT_REQUEST_BUDGET, brout_error};
use attnd_base::monitor::headless::outcome;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

// The Standard tier answered the supervisor's eval (seed s-56bgcw, C54) in at most 5.9 s on Claude sonnet (108 calls, median 4.1 s) and 10.1 s on Codex gpt-5.6-terra (78 calls, median 4.9 s).
const HEADLESS_TIMEOUT: Duration = Duration::from_secs(30);

const VERDICT_SCHEMA: &str = r#"{"type":"object","properties":{"verdict":{"type":"string","enum":["OPEN","QUIET","FINISHED"]},"label":{"type":["string","null"],"enum":["unread report","asks you","nothing wakes it","stuck wait","finished",null]},"reason":{"type":"string"}},"required":["verdict","label","reason"],"additionalProperties":false}"#;

const VERDICTS: [(&str, Kind, &str); 3] = [
    ("OPEN", Kind::Open, "open"),
    ("QUIET", Kind::Quiet, "quiet"),
    ("FINISHED", Kind::Finished, "finished"),
];

const LABELS: [(Label, &str); 4] = [
    (Label::UnreadReport, "unread_report"),
    (Label::AsksYou, "asks_you"),
    (Label::NothingWakesIt, "nothing_wakes_it"),
    (Label::StuckWait, "stuck_wait"),
];

const BROUT: &str = "brout";

fn option_text(flag: &str) -> String {
    prompts::render_text("attention", "option", &[(flag, "true")])
}

fn json_text(text: &str) -> RawMessage {
    golang::json(&text).unwrap_or_default().into()
}

static QUESTIONS: LazyLock<BTreeMap<String, Question>> = LazyLock::new(|| {
    let asked = |event, choices| Question {
        kind: Type::Choice,
        instructions: json_text(&prompts::render_text("attention", event, &[])),
        choices,
        ..Question::default()
    };
    let choice = |name: &str, flag| Choice {
        name: name.into(),
        description: json_text(&option_text(flag)),
    };
    let verdicts = VERDICTS.iter().map(|(name, _, flag)| choice(name, flag));
    let labels = LABELS
        .iter()
        .map(|(label, flag)| choice(label.as_str(), flag));
    BTreeMap::from([
        (
            "verdict".into(),
            asked("typesafe-verdict", verdicts.collect()),
        ),
        ("label".into(), asked("typesafe-label", labels.collect())),
    ])
});

fn model<F>(ask: F) -> Model
where
    F: for<'a> Fn(&'a CancelCtx, &'a Facts) -> BoxFuture<'a, Result<Verdict, Undecided>>
        + Send
        + Sync
        + 'static,
{
    Box::new(ask)
}

fn undecided(failure: Failure, why: impl Into<attn_harness::Error>, cost: Cost) -> Undecided {
    Undecided {
        failure: Some(failure),
        why: why.into(),
        cost,
    }
}

#[methods]
impl Daemon {
    pub(super) async fn attention_supervisor(
        self: &Arc<Self>,
        session: &str,
        agent: &str,
    ) -> Supervisor {
        let (d, asked, agent) = (self.clone(), session.to_string(), agent.to_string());
        let headless = model(move |ctx, facts| {
            let (d, session, agent) = (d.clone(), asked.clone(), agent.clone());
            Box::pin(async move { d.ask_headless(ctx, &session, &agent, facts).await })
        });
        let mut supervisor = Supervisor {
            rules_only: !self.on(&setting::ATTENTION_SUPERVISOR),
            brout: None,
            headless,
        };
        if self.brout_decides() {
            let (d, session) = (self.clone(), session.to_string());
            supervisor.brout = Some(model(move |ctx, facts| {
                let (d, session) = (d.clone(), session.clone());
                Box::pin(async move { d.ask_brout(ctx, &session, facts).await })
            }));
            return supervisor;
        }
        if let Some(unavailable) = self.brout_unavailable_reason() {
            self.retry_failed_brout_load().await;
            supervisor.brout = Some(model(move |_, _| {
                let refused = undecided(Failure::Unavailable, unavailable.clone(), Cost::default());
                Box::pin(std::future::ready(Err(refused)))
            }));
        }
        supervisor
    }

    async fn ask_brout(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        facts: &Facts,
    ) -> Result<Verdict, Undecided> {
        let state = golang::json(facts).unwrap_or_default();
        let (started, began) = (self.clock.now(), self.clock.monotonic());
        let (ctx, limit) = ctx.with_cancel();
        let limit = Arc::new(limit);
        let spent = Arc::new(AtomicBool::new(false));
        let (ends, spends) = (limit.clone(), spent.clone());
        let budget = BROUT_REQUEST_BUDGET;
        let life = &self.life;
        let timer = life.after_func(&self.clock, BROUT_REQUEST, budget, move || {
            Box::pin(async move {
                spends.store(true, Ordering::SeqCst);
                ends.cancel();
            })
        });
        let request = Request {
            state: state.into(),
            questions: QUESTIONS.clone(),
            ..Request::default()
        };
        let caller = CancellationToken::new();
        let deciding = self.brout_decide(&caller, &request);
        tokio::pin!(deciding);
        let (decided, attempts) = tokio::select! {
            biased;
            decided = &mut deciding => decided,
            _ = ctx.done() => {
                caller.cancel();
                deciding.await
            }
        };
        let (answer, failed) = match decided {
            Ok(answer) => (answer, None),
            Err(err) => (Response::default(), Some(err)),
        };
        let mut ended = outcome(&ctx, failed.is_none());
        let failed = failed.map(|err| {
            if !spent.load(Ordering::SeqCst) {
                return (err, attempts);
            }
            ended = "limit";
            let budget = golang::duration_string(budget);
            let message = format!("no routing model answered within {budget}");
            (decision::Error::new(0, "unavailable", message), Vec::new())
        });
        drop(timer);
        let result = OneShotResult {
            usage: OneShotUsage {
                tokens_in: answer.usage.input_tokens,
                tokens_out: answer.usage.output_tokens,
                ..OneShotUsage::default()
            },
            ..OneShotResult::default()
        };
        let took = self.clock.monotonic().saturating_sub(began);
        let task = headless::Task::AttentionSupervisor;
        let call = self
            .model_call(
                task,
                BROUT,
                session,
                started,
                took,
                &answer.model,
                &result,
                ended,
            )
            .await;
        let profile = self.session_profile_owner(session).await;
        self.keep_model_call(&profile, call.clone()).await;
        let cost = cost_of(&call);
        if let Some((err, attempts)) = failed {
            let failure = match err.kind.as_ref() {
                "unavailable" | "canceled" => Failure::Unavailable,
                _ => Failure::Rejected,
            };
            return Err(undecided(failure, brout_error(&err, &attempts), cost));
        }
        match verdict_from(&answer) {
            Some(verdict) => Ok(Verdict { cost, ..verdict }),
            None => {
                let why = format!(
                    "{} answered verdict {} and label {}, not a choice attn offered",
                    answer.model,
                    choice_of(&answer, "verdict"),
                    choice_of(&answer, "label")
                );
                Err(undecided(Failure::UnusableAnswer, why, cost))
            }
        }
    }

    async fn ask_headless(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        session: &str,
        agent: &str,
        facts: &Facts,
    ) -> Result<Verdict, Undecided> {
        let failed = |why| undecided(Failure::Harness, why, Cost::default());
        let id = self.answers_for(agent).map_err(&failed)?;
        let task = headless::Task::AttentionSupervisor;
        let call = match self.headless(task, &id, session).await {
            Ok(call) => call,
            Err(err) if err.is::<headless::Refused>() => {
                let why = "headless tasks off";
                return Err(undecided(Failure::HeadlessOff, why, Cost::default()));
            }
            Err(err) => return Err(failed(err)),
        };
        let dir = crate::headless::scratch_cwd().await.map_err(&failed)?;
        let facts = golang::json_indent(facts).map_err(|err| failed(err.into()))?;
        let (ctx, _limit) = ctx.with_timeout(HEADLESS_TIMEOUT);
        let tier = self.tier_of(&id, modeltiers::STANDARD);
        let model = self
            .resolve_tier_model(
                &ctx,
                call.profile(),
                &id,
                modeltiers::STANDARD,
                "",
                &tier.model,
            )
            .await;
        let request = OneShotRequest {
            model: model.clone(),
            effort: tier.effort,
            input: prompts::render_text("attention", "supervisor", &[("facts", &facts)]),
            dir,
            bound: Bound {
                max_turns: classifier::MAX_TURNS as i64,
                ..Bound::default()
            },
            schema: RawJson::new(VERDICT_SCHEMA),
            ..OneShotRequest::default()
        };
        let (answered, made) = call.run_counted(&ctx, request).await;
        let cost = cost_of(&made);
        let result = answered.map_err(|failure| {
            let why = match failure.result.failure_output.trim() {
                "" => failure.error,
                output => format!("{}\n{output}", failure.error).into(),
            };
            undecided(Failure::Harness, why, cost.clone())
        })?;
        let model = if model.is_empty() { id } else { model };
        match parse_verdict(result.structured.text(), &result.text) {
            Some(verdict) => Ok(Verdict {
                decider: format!("headless/{model}"),
                cost,
                ..verdict
            }),
            None => {
                let why = format!("unusable answer from headless/{model}");
                Err(undecided(Failure::UnusableAnswer, why, cost))
            }
        }
    }
}

fn chosen<'a>(answer: &'a Response, question: &str) -> Option<&'a Answer> {
    answer.answers.get(question)
}

fn choice_of(answer: &Response, question: &str) -> String {
    let choice = chosen(answer, question).and_then(|answer| answer.choice.as_deref());
    choice.map_or_else(|| "none".into(), golang::quote)
}

fn verdict_from(answer: &Response) -> Option<Verdict> {
    let given = chosen(answer, "verdict")?;
    let choice = given.choice.as_deref()?;
    let (_, kind, flag) = VERDICTS.iter().find(|(name, ..)| *name == choice)?;
    let decider = format!("brout/{}", answer.model);
    let mut verdict = Verdict {
        probabilities: given.probabilities.clone(),
        ..Verdict::new(*kind, decider, option_text(flag))
    };
    match kind {
        Kind::Finished => verdict.label = Some(Label::Finished),
        Kind::Open => {
            let choice = chosen(answer, "label")?.choice.as_deref()?;
            let (label, flag) = LABELS.iter().find(|(label, _)| label.as_str() == choice)?;
            verdict.label = Some(*label);
            verdict.reason = option_text(flag);
        }
        Kind::Quiet | Kind::Unsure => {}
    }
    Some(verdict)
}

fn parse_verdict(structured: &str, text: &str) -> Option<Verdict> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Parsed {
        #[serde(deserialize_with = "golang::zero_if_null")]
        verdict: String,
        #[serde(deserialize_with = "golang::zero_if_null")]
        label: String,
        #[serde(deserialize_with = "golang::zero_if_null")]
        reason: String,
    }

    let answer = if structured.is_empty() {
        text.trim()
    } else {
        structured
    };
    let parsed: Parsed = serde_json::from_str(answer).ok()?;
    let (_, kind, _) = VERDICTS.iter().find(|(name, ..)| *name == parsed.verdict)?;
    let label = Label::read(&parsed.label).filter(|_| *kind != Kind::Quiet);
    Some(Verdict {
        label,
        ..Verdict::new(*kind, "", parsed.reason.trim())
    })
}
