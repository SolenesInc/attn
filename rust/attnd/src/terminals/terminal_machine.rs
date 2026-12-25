//! What a terminal's own machine does for the home.

use std::sync::Arc;

use attn_foundation::setting::{self, Kind, Setting};
use attn_protocol::{ReadSecretMessage, SecretValue};
use attn_rt::CancelCtx;
use attn_rt::receive::PartError;
use attn_terminals::ptybackend;

use crate::daemon::{Daemon, Features};

pub fn register(f: &mut Features) {
    f.commands.machine(true, Daemon::read_secret);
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

    pub async fn remove_exited_runtime(
        &self,
        ctx: &CancelCtx,
        terminal: &str,
        lifecycle: &str,
    ) -> Result<(), ptybackend::Error> {
        let removed = self.backend.remove_runtime(ctx, terminal, lifecycle).await;
        if self.backend.runtime_lifecycle(terminal).is_none() {
            let registry = self.monitors.registry();
            registry.drop_pending_conversations(terminal).await;
        }
        match removed {
            Err(err) if !err.gone() => Err(err),
            _ => Ok(()),
        }
    }
}
