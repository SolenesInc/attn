use std::sync::Arc;

use attn_links::bridge;
use attn_links::placement::route_of;
use attn_protocol::Command;
use attn_rt::receive::PartError;
use attn_rt::{CancelCtx, pausepoint};
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::sync::oneshot;

use crate::prelude::*;
use attnd_base::daemon::route::{BRIDGE_CALL, Nothing, terminal_bridge_error};
use attnd_base::pausepoints::BRIDGE_SEND_QUEUED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    /// Runs the part of a command that belongs to one machine, there or here.
    pub async fn call<M, R>(self: &Arc<Self>, ctx: &CancelCtx, message: M) -> Result<R, PartError>
    where
        M: Command + Serialize + Send + 'static,
        R: DeserializeOwned + Send + 'static,
    {
        let fields = serde_json::to_value(&message)?;
        match self.bridge(M::CMD, &fields).await? {
            Some(conn) => {
                let route = route_of(M::CMD, &fields);
                let answer = conn.call(ctx, BRIDGE_CALL, &message, &route).await;
                let answer = answer.map_err(terminal_bridge_error)?;
                Ok(serde_json::from_str(answer.text())?)
            }
            None => {
                let parts = &self.features.commands;
                parts.run_part(self, ctx.clone(), message).await
            }
        }
    }

    /// Sends a command to the machine that runs it, behind what was sent there before. It returns once the command is on its
    /// way, and `answered` hears what came of it. A command of this machine has run by then.
    pub async fn send<M, F>(
        self: &Arc<Self>,
        message: M,
        answered: impl FnOnce(Result<(), PartError>) -> F + Send + 'static,
    ) where
        M: Command + Serialize + Send + 'static,
        F: Future<Output = ()> + Send + 'static,
    {
        let bridge = match serde_json::to_value(&message) {
            Ok(fields) => self.terminal_bridge(M::CMD, &fields).await,
            Err(err) => Err(err.into()),
        };
        let conn = match bridge {
            Ok(Some(conn)) => conn,
            Ok(None) => {
                let parts = &self.features.commands;
                let ran = parts.run_part(self, self.life.ctx().clone(), message).await;
                return answered(ran.map(|Nothing {}| ())).await;
            }
            Err(err) => return answered(Err(err)).await,
        };
        let (tell, told) = oneshot::channel();
        let hears = move |answer| {
            let _ = tell.send(answer);
        };
        conn.send(&message, Box::new(hears));
        self.life.go("terminalSend", async move {
            let answer = told
                .await
                .unwrap_or_else(|_| Err(bridge::Error::unanswered()));
            answered(answer.map_err(terminal_bridge_error)).await;
        });
        pausepoint::at(BRIDGE_SEND_QUEUED).await;
    }
}
