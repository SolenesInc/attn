use futures_util::future::BoxFuture;

use super::{SessionID, TerminalID};
use crate::{Error, RawJson};

/// Who calls attn's tools through a harness's server.
pub trait CallerResolver: Send + Sync {
    fn owns_credential(&self, subject: &str) -> bool;

    fn authenticate(&self, subject: &str) -> Result<Authenticated, Error>;

    fn identify_call<'a>(
        &'a self,
        subject: &'a str,
        meta: &'a RawJson,
    ) -> BoxFuture<'a, Identified>;

    /// None for a caller that is not this harness's.
    fn resolve_caller<'a>(&'a self, caller: &'a str) -> BoxFuture<'a, Option<ResolvedCaller>>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Authenticated {
    pub session: SessionID,
    pub who: String,
    /// Each call says for itself whom it is from.
    pub per_call: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Identified {
    pub session: SessionID,
    /// Also named when the call is refused, for the log.
    pub who: String,
    pub refusal: Option<Refusal>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedCaller {
    pub session: SessionID,
    pub view: TerminalID,
    pub profile: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Refusal {
    pub code: String,
    pub message: String,
    pub fix: String,
}
