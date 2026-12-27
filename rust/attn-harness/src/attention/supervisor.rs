use std::time::Instant;

use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;

use super::{Cost, DECIDER_NONE, Facts, Kind, Verdict, rules};
use crate::Error;
use crate::names::names;

names! {
    pub enum Failure {
        HeadlessOff = "headless_tasks_off",
        SupervisorOff = "supervisor_off",
        Harness = "harness",
        UnusableAnswer = "unusable_answer",
        Unavailable = "unavailable",
        Rejected = "rejected",
    }
}

/// A model that was asked and gave no verdict, with what the call cost.
#[derive(Debug)]
pub struct Undecided {
    pub failure: Option<Failure>,
    pub why: Error,
    pub cost: Cost,
}

pub type Model = Box<
    dyn for<'a> Fn(&'a CancelCtx, &'a Facts) -> BoxFuture<'a, Result<Verdict, Undecided>>
        + Send
        + Sync,
>;

pub struct Supervisor {
    pub rules_only: bool,
    pub brout: Option<Model>,
    pub headless: Model,
}

impl Supervisor {
    pub async fn judge(&self, ctx: &CancelCtx, facts: &Facts) -> Verdict {
        let verdict = rules(facts);
        if verdict.kind != Kind::Unsure {
            return verdict;
        }
        if self.rules_only {
            let off = "the attention supervisor is off, so no model decides";
            return Verdict {
                failure: Some(Failure::SupervisorOff),
                ..Verdict::new(Kind::Quiet, DECIDER_NONE, off)
            };
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "it times a call to a model, for its record"
        )]
        let started = Instant::now();
        let mut fallback = None;
        if let Some(brout) = &self.brout {
            match brout(ctx, facts).await {
                Ok(verdict) => {
                    return Verdict {
                        latency: started.elapsed(),
                        ..verdict
                    };
                }
                Err(undecided) => fallback = Some(undecided),
            }
        }
        let headless = (self.headless)(ctx, facts).await;
        let mut verdict = headless.unwrap_or_else(|undecided| Verdict {
            failure: undecided.failure,
            cost: undecided.cost,
            ..Verdict::new(Kind::Quiet, DECIDER_NONE, undecided.why.to_string())
        });
        (verdict.fallback, verdict.fallback_reason) = (None, String::new());
        if let Some(undecided) = fallback {
            verdict.fallback = undecided.failure;
            verdict.fallback_reason = undecided.why.to_string();
            verdict.cost = undecided.cost.plus(&verdict.cost);
        }
        verdict.latency = started.elapsed();
        verdict
    }
}
