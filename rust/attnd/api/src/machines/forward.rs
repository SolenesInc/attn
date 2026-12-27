use attn_links::messages::ForwardRequest;
use attn_protocol::Response;
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;
use serde::Serialize;

use crate::prelude::*;
use attnd_base::machines::forward::Out;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// The last answer of the home to a command of its socket.
    async fn home_reply(
        &self,
        ctx: &CancelCtx,
        caller: &str,
        message: &(impl Serialize + Sync),
        what: &str,
    ) -> Result<Response, PartError> {
        let mut frame = serde_json::to_vec(message)?;
        frame.push(b'\n');
        let request = ForwardRequest {
            caller: caller.into(),
            caller_profile: String::new(),
        };
        let mut lines = Vec::new();
        self.forward_frame(ctx, &frame, &request, Out::Kept(&mut lines))
            .await?;
        let mut reply = Response::default();
        for line in lines {
            reply = serde_json::from_slice(&line)
                .map_err(|err| format!("the home's reply to {what}: {err}"))?;
        }
        Ok(reply)
    }

    /// Has the home answer an ask that belongs there.
    pub async fn ask_home<M: Serialize + Sync>(
        &self,
        ctx: &CancelCtx,
        caller: &str,
        message: &M,
    ) -> Result<Response, PartError> {
        self.home_reply(ctx, caller, message, "the ask").await
    }
}
