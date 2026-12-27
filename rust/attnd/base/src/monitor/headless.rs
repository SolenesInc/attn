use attn_rt::{CancelCtx, CtxError};

pub const ANSWERED: &str = "answered";

pub const FAILED: &str = "failed";

pub const LIMIT: &str = "limit";

pub const STOPPED: &str = "stopped";

/// How a call ended, by what ended its context.
pub fn outcome(ctx: &CancelCtx, answered: bool) -> &'static str {
    match ctx.err() {
        _ if answered => ANSWERED,
        Some(CtxError::DeadlineExceeded) => LIMIT,
        Some(CtxError::Canceled | CtxError::Cause(_)) => STOPPED,
        None => FAILED,
    }
}
