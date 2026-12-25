//! The models that decide where no rule does: brout's routing list first, then a small model of a harness.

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
use futures_util::future::BoxFuture;
use serde::Deserialize;

use crate::daemon::Daemon;
use crate::monitor::brout::{Answer, BroutError, Choice, Question, Request, Response};
use crate::monitor::headless::outcome;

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
const BROUT_REQUEST_TIMER: &str = "brout_request";

fn option_text(flag: &str) -> String {
    prompts::render_text("attention", "option", &[(flag, "true")])
}

static QUESTIONS: LazyLock<[Question; 2]> = LazyLock::new(|| {
    let asked = |event| prompts::render_text("attention", event, &[]);
    let choice = |name: &str, flag| Choice {
        name: name.into(),
        description: option_text(flag),
    };
    [
        Question {
            name: "verdict",
            instructions: asked("typesafe-verdict"),
            choices: VERDICTS
                .iter()
                .map(|(name, _, flag)| choice(name, flag))
                .collect(),
        },
        Question {
            name: "label",
            instructions: asked("typesafe-label"),
            choices: LABELS
                .iter()
                .map(|(label, flag)| choice(label.as_str(), flag))
                .collect(),
        },
    ]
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
        if self.unasked_brout_decides().await {
            let (d, session) = (self.clone(), session.to_string());
            supervisor.brout = Some(model(move |ctx, facts| {
                let (d, session) = (d.clone(), session.clone());
                Box::pin(async move { d.ask_brout(ctx, &session, facts).await })
            }));
            return supervisor;
        }
        let unavailable = self.unasked_brout_unavailable_reason().await;
        if !unavailable.is_empty() {
            self.unasked_retry_failed_brout_load().await;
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
        let budget = crate::monitor::brout::BROUT_REQUEST_BUDGET;
        let life = &self.life;
        let timer = life.after_func(&self.clock, BROUT_REQUEST_TIMER, budget, move || {
            Box::pin(async move {
                spends.store(true, Ordering::SeqCst);
                ends.cancel();
            })
        });
        let request = Request {
            state,
            questions: &*QUESTIONS,
        };
        let (answer, attempts, failed) = self.unasked_brout_decide(&ctx, request).await;
        let mut ended = outcome(&ctx, failed.is_none());
        let failed = failed.map(|err| {
            if !spent.load(Ordering::SeqCst) {
                return (err, attempts);
            }
            ended = "limit";
            let budget = golang::duration_string(budget);
            let message = format!("no routing model answered within {budget}");
            (BroutError::unavailable(message), Vec::new())
        });
        drop(timer);
        let result = OneShotResult {
            usage: OneShotUsage {
                tokens_in: answer.tokens_in,
                tokens_out: answer.tokens_out,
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
            let failure = match err.kind() {
                Some("unavailable" | "canceled") | None => Failure::Unavailable,
                Some(_) => Failure::Rejected,
            };
            return Err(undecided(failure, self.brout_error(err, attempts), cost));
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
        let id = self.classifier_harness(agent).await;
        let task = headless::Task::AttentionSupervisor;
        let call = match self.headless(task, &id, session).await {
            Ok(call) => call,
            Err(err) if err.is::<headless::Refused>() => {
                let why = "headless tasks off";
                return Err(undecided(Failure::HeadlessOff, why, Cost::default()));
            }
            Err(err) => return Err(failed(err)),
        };
        let dir = crate::monitor::headless::scratch_cwd()
            .await
            .map_err(&failed)?;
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
