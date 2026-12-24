use std::fmt;
use std::time::Duration;

use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;

use crate::error::errors;
use crate::{Error, RawJson};

/// One question to a harness's model, with no tools and no conversation.
pub trait OneShot: Send + Sync {
    fn run<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: OneShotRequest,
    ) -> BoxFuture<'a, Result<OneShotResult, OneShotFailure>>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OneShotRequest {
    pub profile: String,
    pub model: String,
    pub effort: String,
    pub system: String,
    pub input: String,
    pub schema: RawJson,
    pub dir: String,
    pub bound: Bound,
}

/// Zero turns and an empty cost set no bound.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bound {
    pub max_turns: i64,
    pub max_cost_usd: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OneShotResult {
    pub model: String,
    pub text: String,
    pub structured: RawJson,
    pub diagnostics: String,
    pub failure_output: String,
    pub usage: OneShotUsage,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OneShotUsage {
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub cost_usd: f64,
    pub model_time: Duration,
    pub turns: i64,
}

/// Why a question got no answer, with what the harness said and used until then.
#[derive(Debug)]
pub struct OneShotFailure {
    pub result: Box<OneShotResult>,
    pub error: Error,
}

impl From<Error> for OneShotFailure {
    fn from(error: Error) -> OneShotFailure {
        OneShotFailure {
            result: Box::default(),
            error,
        }
    }
}

impl fmt::Display for OneShotFailure {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.error.fmt(to)
    }
}

impl std::error::Error for OneShotFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.error)
    }
}

pub trait SpareStarter: Send + Sync {
    fn start_spare<'a>(
        &'a self,
        ctx: &'a CancelCtx,
    ) -> BoxFuture<'a, Result<Box<dyn Spare>, Error>>;
}

/// A harness that was started ahead of its question. Dropping it ends it too, without waiting.
pub trait Spare: Send + Sync {
    fn answer<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: OneShotRequest,
    ) -> BoxFuture<'a, Result<OneShotResult, OneShotFailure>>;

    fn close(&self) -> BoxFuture<'_, ()>;
}

errors! {
    SpareUnusable = "spare unusable";
}
