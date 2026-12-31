//! The chats of Claude Code, which attn drives through claudesdk's contract core.

mod accounts;
mod beside;
mod calls;
mod compaction;
mod effects;
mod ends;
mod limits;
mod mapper;
mod notices;
mod spawn;
mod state;
mod tasks;
mod text;
mod usage;

use std::sync::Arc;

use attn_adapters::chatdef::Definition;
use attn_adapters::claude::Cli;
use attn_claude_sdk::claudesdk::{CLOSE_GRACE, KILL_AFTER};
use attn_harness::Error;
use attn_harness::harness::{ChatAdapter, Health, Host, Installation, Kind, Models};
use attn_ptyhost::harnesshost::Finish;
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;

use crate::chat::{self, Chats, Deps, Protocol};
use mapper::Mapper;

/// The Claude Code chats that attn runs, and the claude that they run.
pub struct Harness {
    chats: chat::Harness,
    cli: Cli,
}

pub fn new(def: Definition, host: Arc<dyn Host>, deps: Deps) -> Arc<dyn ChatAdapter> {
    Arc::new(Chats::new(Harness::new(def, host, deps)))
}

impl Harness {
    pub fn new(mut def: Definition, host: Arc<dyn Host>, deps: Deps) -> Harness {
        def.close = Some(Finish {
            grace: CLOSE_GRACE,
            kill: KILL_AFTER,
        });
        let cli = Cli::new(host.clone());
        let mappers: chat::Mappers = Arc::new(|chat| Box::new(Mapper::new(chat.clone())));
        let transport = Arc::new(chat::HarnessHostTransport::new(deps.hosts.clone()));
        Harness {
            chats: chat::Harness::new(def, host, deps, mappers, transport, None),
            cli,
        }
    }

    async fn executable(&self) -> Result<String, Error> {
        let def = self.chats.def();
        let host = self.chats.host();
        host.executable(def.id(), Kind::Chat, &def.executable, "")
            .await
    }
}

impl Protocol for Harness {
    fn chats(&self) -> &chat::Harness {
        &self.chats
    }

    fn health<'a>(&'a self, _: &'a CancelCtx) -> BoxFuture<'a, Health> {
        Box::pin(async move {
            let mut health = self.chats.health().await;
            if health.installation == Installation::Installed
                && let Some(found) = self.cli.found(&health.executable).await
            {
                health.reason = found.health();
            }
            health
        })
    }

    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        Box::pin(async move { self.cli.models(ctx, &self.executable().await?).await })
    }
}
