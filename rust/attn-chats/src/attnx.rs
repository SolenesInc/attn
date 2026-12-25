//! The chats of attnx, attn's own coding agent.

mod accounts;
mod compaction;
mod harness;
mod items;
mod keys;
mod mapper;
mod releases;
mod spawn;
mod state;
mod wire;

use std::sync::Arc;

use attn_adapters::chatdef::Definition;
use attn_harness::Error;
use attn_harness::harness::{ChatAdapter, Host, Kind};
use attn_rt::CancelCtx;
use tokio::sync::Mutex;

use crate::chat::{self, Chats, Deps, Program};
use accounts::Account;
use mapper::Mapper;
use releases::newest;

/// The attnx of this machine, and what attn knows of it.
struct Attnx {
    def: Definition,
    host: Arc<dyn Host>,
    program: Program,
    /// The account that attnx named last. Held while it is asked, so that it is asked once at a time.
    known: Mutex<Option<Account>>,
}

impl Attnx {
    async fn executable(&self) -> Result<String, Error> {
        let def = &self.def;
        let host = &self.host;
        host.executable(def.id(), Kind::Chat, &def.executable, "")
            .await
    }

    async fn run(&self, ctx: &CancelCtx, command: &str) -> Result<(String, Vec<u8>), Error> {
        let executable = self.executable().await?;
        let run = self.host.run_binary(ctx, &executable, &[command]).await;
        run.ended?;
        Ok((executable, run.output))
    }

    async fn forget_models(&self) {
        let (id, kind) = (self.def.id(), Some(Kind::Chat));
        self.host.invalidate_models(id, kind, "").await;
    }
}

/// The chats of attnx, and the attnx that they run.
#[derive(Clone)]
pub struct Harness {
    chats: chat::Harness,
    attnx: Arc<Attnx>,
}

pub fn new(def: Definition, host: Arc<dyn Host>, deps: Deps) -> Arc<dyn ChatAdapter> {
    Arc::new(Chats(Harness::new(def, host, deps)))
}

impl Harness {
    pub fn new(def: Definition, host: Arc<dyn Host>, deps: Deps) -> Harness {
        let attnx = Arc::new(Attnx {
            program: Program::new(def.clone(), host.clone(), newest()),
            def: def.clone(),
            host: host.clone(),
            known: Mutex::default(),
        });
        let runs = attnx.clone();
        let mappers: chat::Mappers =
            Arc::new(move |chat| Box::new(Mapper::new(chat.clone(), runs.clone())));
        Harness {
            chats: chat::Harness::new(def, host, deps, mappers),
            attnx,
        }
    }
}
