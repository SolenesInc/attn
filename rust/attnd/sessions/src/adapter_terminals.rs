//! The terminals that a harness's adapter keeps for itself, such as that of its server.

use std::sync::Arc;

use attn_git::checkout::Ready;
use attn_harness::Error;
use attn_rt::{CancelCtx, pausepoint};
use attn_terminals::ptybackend::SpawnOptions;

use crate::prelude::*;
use attnd_base::pausepoints::ADAPTER_TERMINAL_STARTING;
use attnd_base::sessions::adapter_terminals::AdapterTerminal;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn adapter_terminal(&self, terminal: &str) -> bool {
        self.adapter_terminal_owner(terminal).await != AdapterTerminal::No
    }

    pub async fn adapter_terminal_owner(&self, terminal: &str) -> AdapterTerminal {
        match self.store.machine().adapter_terminal_owner(terminal).await {
            Ok(None) => AdapterTerminal::No,
            Ok(Some(owner)) => AdapterTerminal::Of(owner),
            Err(err) => {
                self.logf(&format!(
                    "read the owner of terminal {terminal}: {err}; keeping it as an adapter's"
                ));
                AdapterTerminal::Unread
            }
        }
    }

    pub async fn start_adapter_terminal(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        owner: &str,
        dir: &Ready,
        options: SpawnOptions,
    ) -> Result<(), Error> {
        pausepoint::at(ADAPTER_TERMINAL_STARTING).await;
        let terminal = options.id.clone();
        let kept = self.store.machine();
        kept.save_adapter_terminal(&terminal, owner).await?;
        let started = self.spawn_terminal(ctx, dir, options).await;
        if started.is_err() {
            self.forget_adapter_terminal(&terminal).await;
        }
        started
    }

    pub async fn adopt_adapter_terminal(&self, owner: &str, terminal: &str) {
        if !self.live_terminals().await.contains(terminal) {
            return;
        }
        let kept = self.store.machine();
        if let Err(err) = kept.save_adapter_terminal(terminal, owner).await {
            self.logf(&format!("record adapter terminal {terminal}: {err}"));
        }
    }

    pub async fn forget_adapter_terminal(&self, terminal: &str) {
        if let Err(err) = self.store.machine().delete_adapter_terminal(terminal).await {
            self.logf(&format!("forget adapter terminal {terminal}: {err}"));
        }
    }

    pub async fn sweep_adapter_terminals(&self) {
        let owned = match self.store.machine().adapter_terminals().await {
            Ok(owned) => owned,
            Err(err) => return self.logf(&format!("sweep adapter terminals: {err}")),
        };
        let live = self.local_live_terminals();
        for terminal in owned
            .keys()
            .filter(|terminal| !live.contains(terminal.as_str()))
        {
            self.forget_adapter_terminal(terminal).await;
        }
    }
}
