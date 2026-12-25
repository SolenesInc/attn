//! What a terminal's own machine does for the home.

use std::sync::Arc;

use attn_foundation::setting::{self, Kind, Setting};
use attn_harness::harness::{RunEnd, RunEndReason};
use attn_protocol::{ReadSecretMessage, SecretValue, TerminalKillMessage, TerminalRemoveMessage};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;
use attn_terminals::ptybackend;

use super::terminal_end::parse_signal;
use crate::daemon::{Daemon, Features, Nothing};

pub fn register(f: &mut Features) {
    f.commands.machine(true, Daemon::read_secret);
    f.commands.machine(false, Daemon::kill_terminal);
    f.commands.machine(false, Daemon::remove_terminal);
    f.commands.machine(false, Daemon::terminal_exited);
}

impl Daemon {
    /// The value of a secret setting, from the machine that keeps it.
    pub async fn secret(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        setting: &Setting,
    ) -> Result<String, PartError> {
        let asked = ReadSecretMessage {
            key: setting.key.to_string(),
            ..ReadSecretMessage::default()
        };
        let kept: SecretValue = self.call(ctx, asked).await?;
        Ok(kept.value)
    }

    async fn read_secret(
        self: Arc<Self>,
        _: CancelCtx,
        asked: ReadSecretMessage,
    ) -> Result<SecretValue, PartError> {
        let secret = setting::lookup(&asked.key).is_some_and(|known| known.kind == Kind::Secret);
        if !secret {
            return Err(format!("{} is no secret setting", asked.key).into());
        }
        let value = self.secrets.secret(&asked.key).await?;
        Ok(SecretValue { value })
    }

    async fn kill_terminal(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalKillMessage,
    ) -> Result<Nothing, PartError> {
        let (terminal, stop) = (&*m.terminal_id, m.stop.unwrap_or_default());
        let ending = m.ending_session_id.as_deref().unwrap_or_default();
        let shown = self.terminals.showing(terminal).unwrap_or_default();
        let monitor = self.session_monitor(&shown);
        let driver = monitor.as_ref().map(|monitor| monitor.run_record());
        if stop {
            self.terminals.note_stop(terminal);
        }
        if !ending.is_empty() {
            self.terminals.note_ending(terminal, ending);
        }
        let signal = parse_signal(&m.signal);
        let killed = self.backend.kill(&ctx, terminal, signal).await;
        let Err(err) = killed else {
            return Ok(Nothing {});
        };
        if !ending.is_empty() && err.gone() {
            return Ok(Nothing {});
        }
        if stop {
            self.terminals.take_stop(terminal);
        }
        if !ending.is_empty() {
            self.terminals.forget_ending(terminal);
        }
        if stop
            && err.is(ptybackend::Kind::SessionNotFound)
            && let (Some(monitor), Some(driver)) = (monitor, driver)
            && monitor.retire_run(&driver.id).await
        {
            let adapter = self.session_adapter(&shown).await;
            let end = RunEnd {
                session: shown,
                terminal: terminal.into(),
                owner: driver.owner,
                run: driver.id,
                reason: RunEndReason::Killed,
                exit_code: None,
                signal: m.signal,
            };
            self.run_ended(&*adapter, end).await;
        }
        Err(err.into())
    }

    pub async fn remove_terminal(
        self: Arc<Self>,
        ctx: CancelCtx,
        m: TerminalRemoveMessage,
    ) -> Result<Nothing, PartError> {
        let registry = self.monitor_registry();
        registry.drop_pending_conversations(&m.terminal_id).await;
        match self.backend.remove(&ctx, &m.terminal_id).await {
            Err(err) if !err.gone() => Err(err.into()),
            _ => Ok(Nothing {}),
        }
    }

    pub async fn remove_exited_runtime(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        terminal: &str,
        lifecycle: &str,
    ) -> Result<(), ptybackend::Error> {
        let removed = self.backend.remove_runtime(ctx, terminal, lifecycle).await;
        if self.backend.runtime_lifecycle(terminal).is_none() {
            let registry = self.monitor_registry();
            registry.drop_pending_conversations(terminal).await;
        }
        match removed {
            Err(err) if !err.gone() => Err(err),
            _ => Ok(()),
        }
    }
}
