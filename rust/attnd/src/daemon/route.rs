//! Whether a command runs on this machine, at the home or on an outpost.

use std::sync::Arc;

use attn_foundation::command::{self, as_refusal};
use attn_foundation::setting::Class;
use attn_links::bridge;
use attn_protocol::{Command, Locator, PLACEMENTS, UpdateStatusMessage};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;
use attn_rt::socket::Conn;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::Daemon;
use super::settings_registry::writable_setting;

/// The name of the bridge channel that carries a call.
pub const BRIDGE_CALL: &str = "call";

/// The answer of a part that only says that it is done, as Go's empty struct.
#[derive(Default, Serialize, serde::Deserialize)]
pub struct Nothing {}

/// The place that a message names: the field that says it, and what the field holds. None for a command without one.
pub fn placement(cmd: &str, message: &Value) -> Option<(Locator, String)> {
    let places = PLACEMENTS
        .binary_search_by_key(&cmd, |(cmd, _)| cmd)
        .map(|at| PLACEMENTS[at].1)
        .ok()?;
    let (last, first) = places.split_last()?;
    let carried = |field: &str| message.get(field).filter(|value| !value.is_null());
    let (locator, field) = first
        .iter()
        .find(|(_, field)| carried(field).is_some())
        .unwrap_or(last);
    let named = carried(field).and_then(Value::as_str).unwrap_or_default();
    match locator {
        Locator::Command => {
            let here = command::runs_here(named).unwrap_or(false);
            Some((
                if here { Locator::Here } else { Locator::Home },
                String::new(),
            ))
        }
        locator => Some((*locator, named.to_string())),
    }
}

impl Daemon {
    /// The bridge to the machine that the message names. None when that is this one.
    async fn bridge(&self, cmd: &str, message: &Value) -> Result<Option<bridge::Conn>, PartError> {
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

    /// Runs the part of a command that belongs to one machine, there or here.
    pub async fn call<M, R>(self: &Arc<Self>, ctx: &CancelCtx, message: M) -> Result<R, PartError>
    where
        M: Command + Serialize + Send + 'static,
        R: DeserializeOwned + Send + 'static,
    {
        let fields = serde_json::to_value(&message)?;
        match self.bridge(M::CMD, &fields).await? {
            Some(conn) => {
                let answer = conn
                    .call(ctx, BRIDGE_CALL, &message, &bridge::Route::new())
                    .await?;
                Ok(serde_json::from_str(answer.text())?)
            }
            None => {
                let parts = &self.features.commands;
                parts.run_part(self, ctx.clone(), message).await
            }
        }
    }

    /// The same for a message whose answer nobody reads, whatever its type.
    pub async fn tell(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        cmd: &str,
        message: &Value,
    ) -> Result<(), PartError> {
        match self.bridge(cmd, message).await? {
            Some(conn) => {
                let route = bridge::Route::new();
                conn.call(ctx, BRIDGE_CALL, message, &route).await?;
            }
            None => {
                let (parts, frame) = (&self.features.commands, message.to_string());
                parts
                    .receive_part(self, ctx.clone(), frame.as_bytes())
                    .await?;
            }
        }
        Ok(())
    }

    /// Answers a socket command whose place is the home when this daemon is not it.
    pub async fn forward_to_home(&self, cmd: &str, frame: &[u8], conn: &mut Conn) -> bool {
        if self.enrollment_status().is_home() {
            return false;
        }
        let message = serde_json::from_slice(frame).unwrap_or_default();
        if !matches!(placement(cmd, &message), Some((Locator::Home, _))) {
            return false;
        }
        if cmd == UpdateStatusMessage::CMD
            && let Ok(asked) = serde_json::from_value(message)
            && let Some(answer) = self.update_status_away_from_home(&asked).await
        {
            let _ = conn.send(&answer).await;
            return true;
        }
        if let Err(err) = self.forward(cmd, frame, conn).await {
            let answer = match cmd {
                "run_command" => json!(command::response(Err(as_refusal(&*err)))),
                _ => json!({"ok": false, "error": err.to_string()}),
            };
            let _ = conn.send(&answer).await;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use attn_protocol::Locator;
    use serde_json::json;

    use super::placement;

    #[test]
    fn a_message_names_its_place() {
        let cases = [
            (
                "agent_catalog",
                json!({"host": "m-1"}),
                Locator::Machine,
                "m-1",
            ),
            (
                "agent_launch_close",
                json!({"session_id": "s"}),
                Locator::Session,
                "s",
            ),
            (
                "set_setting",
                json!({"key": "theme"}),
                Locator::Setting,
                "theme",
            ),
            (
                "run_command",
                json!({"command": "module guide"}),
                Locator::Here,
                "",
            ),
            (
                "run_command",
                json!({"command": "agent list"}),
                Locator::Home,
                "",
            ),
            (
                "run_command",
                json!({"command": "no such command"}),
                Locator::Home,
                "",
            ),
        ];
        for (cmd, message, locator, named) in cases {
            let place = placement(cmd, &message);
            assert_eq!(place, Some((locator, named.to_string())), "{cmd} {message}");
        }
        assert_eq!(placement("no_such_command", &json!({})), None);
    }
}
