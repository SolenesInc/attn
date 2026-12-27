//! Whether a command runs on this machine, at the home or on an outpost.

use std::sync::Arc;

use attn_foundation::command;
use attn_foundation::setting::Class;
use attn_links::bridge;
use attn_links::placement::{is_placed, placement, route_of};
use attn_protocol::{Command, Locator, UpdateStatusMessage};
use attn_rt::receive::PartError;
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, pausepoint};
use attn_terminals::ptybackend::{self, Kind};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::oneshot;

use super::Daemon;
use super::settings_registry::writable_setting;
use crate::machines::forward::home_forward_refusal;
use crate::pausepoints::{BRIDGE_SEND_QUEUED, HOME_FORWARD_FAILED};

/// The name of the bridge channel that carries a call.
pub const BRIDGE_CALL: &str = "call";

/// The answer of a part that only says that it is done, as Go's empty struct.
#[derive(Default, Serialize, serde::Deserialize)]
pub struct Nothing {}

/// What an outpost says of a terminal it no longer has is the same error as for one that is gone here.
fn terminal_bridge_error(err: bridge::Error) -> PartError {
    match err.kind() {
        bridge::Kind::Rejected(call) if call.reason.contains("session not found") => {
            ptybackend::Error::says(Kind::SessionNotFound, &err.to_string()).into()
        }
        _ => err.into(),
    }
}

impl Daemon {
    /// The bridge to the machine that the message names. None when that is this one.
    pub async fn bridge(
        &self,
        cmd: &str,
        message: &Value,
    ) -> Result<Option<bridge::Conn>, PartError> {
        let (locator, named) =
            placement(cmd, message).ok_or_else(|| format!("{cmd} declares no placement"))?;
        let (mut home, mut host) = (false, String::new());
        match locator {
            Locator::Here | Locator::Command => {}
            Locator::Home => home = true,
            Locator::Setting => {
                let class = writable_setting(&named)?.class;
                home = class == Class::Home;
                let machine = message["machine"].as_str().unwrap_or_default();
                if !machine.is_empty() {
                    if home {
                        return Err(format!("{named} is a setting of the home, not of one machine; set it without a machine").into());
                    }
                    host = self.machine_for(machine).outpost().into();
                }
            }
            Locator::Machine => host = self.machine_for(&named).outpost().into(),
            Locator::Session | Locator::Terminal => {
                let session = match locator {
                    Locator::Terminal => self.terminals.owner(&named).unwrap_or_default(),
                    _ => named,
                };
                let place = self.session_place(&session).await;
                (home, host) = (!place.known(), place.outpost().into());
            }
        }
        if home && !self.enrollment_status().is_home() {
            return self.home_conn().await.map(Some);
        }
        if host.is_empty() {
            return Ok(None);
        }
        self.outpost_conn(&host).await.map(Some)
    }

    /// The way to the outpost that runs the message's terminal. A terminal that no machine is known to run is this machine's,
    /// which answers that there is none.
    async fn terminal_bridge(
        &self,
        cmd: &str,
        message: &Value,
    ) -> Result<Option<bridge::Conn>, PartError> {
        let (_, terminal) =
            placement(cmd, message).ok_or_else(|| format!("{cmd} declares no placement"))?;
        let session = self.terminals.owner(&terminal).unwrap_or_default();
        let host = self.session_host(&session).await;
        if host.is_empty() {
            return Ok(None);
        }
        self.outpost_conn(&host).await.map(Some)
    }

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

    /// `call` for the message of another machine, whose type only the part that runs it knows.
    pub async fn call_frame(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        cmd: &str,
        message: &Value,
    ) -> Result<Value, PartError> {
        match self.bridge(cmd, message).await? {
            Some(conn) => {
                let answer = conn
                    .call(ctx, BRIDGE_CALL, message, &route_of(cmd, message))
                    .await?;
                Ok(serde_json::from_str(answer.text())?)
            }
            None => {
                let (parts, frame) = (&self.features.commands, serde_json::to_vec(message)?);
                parts.receive_part(self, ctx.clone(), &frame).await
            }
        }
    }

    /// Answers a socket command that this daemon does not run itself: its place is the home, or its caller may not make it.
    pub async fn answer_elsewhere(
        &self,
        ctx: &CancelCtx,
        cmd: &str,
        frame: &[u8],
        conn: &mut Conn,
    ) -> bool {
        if let Some(refusal) = self.refuse_origin(ctx, cmd, frame) {
            let _ = conn.send(&json!({"ok": false, "error": refusal})).await;
            return true;
        }
        if !is_placed(cmd) && self.features.commands.takes_from_app(cmd) {
            let refusal = format!("{cmd} declares no placement");
            let _ = conn.send(&json!({"ok": false, "error": refusal})).await;
            return true;
        }
        if self.enrollment_status().is_home() {
            return false;
        }
        let message = serde_json::from_slice(frame).unwrap_or_default();
        if !matches!(placement(cmd, &message), Some((Locator::Home, _))) {
            return false;
        }
        let asks_status = cmd == UpdateStatusMessage::CMD;
        if asks_status
            && let Ok(asked) = serde_json::from_value(message)
            && let Some(answer) = self.update_status_away_from_home(&asked).await
        {
            let _ = conn.send(&answer).await;
            return true;
        }
        let mut heard = asks_status.then(Vec::new);
        let forwarded = self.forward(ctx, frame, conn, heard.as_mut()).await;
        if let (Ok(()), Some(heard)) = (&forwarded, &heard) {
            self.record_heard_fleet(heard).await;
        }
        if let Err(err) = forwarded {
            pausepoint::at(HOME_FORWARD_FAILED).await;
            let answer = match cmd {
                "run_command" => json!(command::refused(home_forward_refusal(&*err))),
                _ => json!({"ok": false, "error": err.to_string()}),
            };
            let _ = conn.send(&answer).await;
        }
        true
    }

    /// Why a command of another machine does not run here.
    fn refuse_origin(&self, ctx: &CancelCtx, cmd: &str, frame: &[u8]) -> Option<String> {
        let origin = self.origin_of(ctx)?;
        if !origin.session.active() || ctx.err().is_some() {
            return Some("bridge session ended".into());
        }
        let message: Value = serde_json::from_slice(frame).unwrap_or_default();
        (cmd == "open_sent_files" && message["terminal_id"].is_null())
            .then(|| format!("open_sent_files is not supported from {}", origin.name))
    }
}
