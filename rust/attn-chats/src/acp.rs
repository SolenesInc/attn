//! The chats of the harnesses that speak the Agent Client Protocol.

mod accounts;
mod beside;
mod calls;
mod compaction;
mod dropped;
mod going_back;
mod handler;
mod install;
mod model;
mod pi;
mod quota;

use std::sync::Arc;

use attn_adapters::chatdef::Definition;
use attn_harness::Error;
use attn_harness::harness::{Adapter, ChatAdapter, Host, Models};
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;
use tokio::sync::Mutex;

use crate::chat::{self, Chats, Deps, Program, Protocol};
use handler::Handler;
use install::{Agents, pinned};
use model::Probed;

/// The chats of one harness that speaks ACP, and the agent program that they run.
pub struct Harness {
    chats: chat::Harness,
    /// The same harness in a terminal, for one that has both.
    terminal: Option<Arc<dyn Adapter>>,
    program: Program,
    /// What the agent said of itself last. Held while it is asked, so that it is asked once at a time.
    probed: Mutex<Option<Probed>>,
}

pub fn new(
    def: Definition,
    terminal: Option<Arc<dyn Adapter>>,
    host: Arc<dyn Host>,
    deps: Deps,
) -> Arc<dyn ChatAdapter> {
    Arc::new(Chats::new(Harness::new(def, terminal, host, deps)))
}

impl Harness {
    pub fn new(
        def: Definition,
        terminal: Option<Arc<dyn Adapter>>,
        host: Arc<dyn Host>,
        deps: Deps,
    ) -> Harness {
        let program = Program::new(def.clone(), host.clone(), pinned(&def));
        let runs = program.clone();
        let mappers: chat::Mappers =
            Arc::new(move |chat| Box::new(Handler::new(chat.clone(), runs.clone())));
        let transport = Arc::new(chat::HarnessHostTransport::new(deps.hosts.clone()));
        Harness {
            chats: chat::Harness::new(def, host, deps, mappers, transport, None),
            terminal,
            program,
            probed: Mutex::default(),
        }
    }

    fn agents(&self) -> Agents<'_> {
        Agents {
            chats: &self.chats,
            program: &self.program,
        }
    }
}

impl Protocol for Harness {
    fn chats(&self) -> &chat::Harness {
        &self.chats
    }

    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Result<Models, Error>> {
        Box::pin(self.offered_models(ctx))
    }
}
