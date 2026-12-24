use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;

use super::SessionFacts;

pub trait Channel: Send + Sync {
    fn reach<'a>(&'a self, ctx: &'a CancelCtx, session: &'a SessionFacts) -> BoxFuture<'a, Reach>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reach {
    pub up: bool,
    pub reason: String,
}
