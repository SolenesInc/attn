//! What the person does with one call of a chat while the run goes on.

use std::fmt;
use std::sync::Arc;

use attn_harness::Error;
use attn_harness::chatlog::{CallAct, CallStatus, Data, RequestCommand};
use attn_rt::CancelCtx;

use super::Chat;

/// What the agent did with the call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Acted {
    Done,
    /// It runs in the background already.
    InBackground,
    /// The agent runs nothing for the call that it can do this with.
    Nothing,
}

/// Why the call stays as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NoAct {
    Over,
    InBackground,
    NotAlone,
}

impl fmt::Display for NoAct {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(match self {
            NoAct::Over => "This call is no longer running.",
            NoAct::InBackground => "This call is already running in the background.",
            NoAct::NotAlone => "This call cannot be stopped or moved to the background on its own.",
        })
    }
}

impl std::error::Error for NoAct {}

impl Chat {
    pub(super) async fn act_on_call(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        request: &str,
        call: &str,
        act: CallAct,
    ) -> Result<(), Error> {
        let command = match act == CallAct::STOP {
            true => RequestCommand::Stop,
            false => RequestCommand::Background,
        };
        if let Some(existing) = self.log.request(request).await? {
            return existing.into_result();
        }
        let acted = self.mapper().act_on_call(ctx, request, call, act).await;
        let why = match acted {
            Ok(Acted::Done) => return self.done_request(request, command).await,
            Ok(Acted::InBackground) => NoAct::InBackground,
            Ok(Acted::Nothing) => self.why_nothing(call).await?.unwrap_or(NoAct::Over),
            Err(err) => self.why_nothing(call).await?.ok_or(err)?,
        };
        self.refuse_request(request, command, why.into()).await
    }

    /// Nothing when the call's row says that something can be done with it.
    async fn why_nothing(&self, call: &str) -> Result<Option<NoAct>, Error> {
        let entry = self.log.entry(call).await?;
        Ok(match entry.as_ref().map(|entry| &*entry.data) {
            Some(Data::Call(call)) if !call.can.is_empty() => None,
            Some(Data::Call(call)) if call.status == CallStatus::RUNNING => Some(NoAct::NotAlone),
            _ => Some(NoAct::Over),
        })
    }
}
