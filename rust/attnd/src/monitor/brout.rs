//! The two calls of brout that the attention supervisor makes. Only Go has brout, so it is never available here.

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use attn_rt::CancelCtx;

use crate::daemon::Daemon;

// The slowest of 1,076 TypeSafe calls in the stop-classifier eval took 1.10 s (F4 on s-8jexwq).
pub const BROUT_REQUEST_BUDGET: Duration = Duration::from_secs(5);

pub struct Choice {
    pub name: String,
    pub description: String,
}

pub struct Question {
    pub name: &'static str,
    pub instructions: String,
    pub choices: Vec<Choice>,
}

pub struct Request<'a> {
    pub state: String,
    pub questions: &'a [Question],
}

#[derive(Default)]
pub struct Answer {
    pub choice: Option<String>,
    pub probabilities: BTreeMap<String, f64>,
}

#[derive(Default)]
pub struct Response {
    pub model: String,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub answers: HashMap<String, Answer>,
}

pub struct BroutError {
    kind: Option<&'static str>,
    message: String,
}

impl BroutError {
    pub fn unavailable(message: String) -> BroutError {
        BroutError {
            kind: Some("unavailable"),
            message,
        }
    }

    pub fn kind(&self) -> Option<&'static str> {
        self.kind
    }
}

impl Daemon {
    pub async fn unasked_brout_decides(&self) -> bool {
        false
    }

    pub async fn unasked_brout_unavailable_reason(&self) -> String {
        String::new()
    }

    pub async fn unasked_retry_failed_brout_load(&self) {}

    pub async fn unasked_brout_decide(
        &self,
        _: &CancelCtx,
        _: Request<'_>,
    ) -> (Response, Vec<String>, Option<BroutError>) {
        let refused = BroutError::unavailable("brout is not converted".into());
        (Response::default(), Vec::new(), Some(refused))
    }

    pub fn brout_error(&self, err: BroutError, attempts: Vec<String>) -> String {
        std::iter::once(err.message)
            .chain(attempts)
            .collect::<Vec<_>>()
            .join("; ")
    }
}
