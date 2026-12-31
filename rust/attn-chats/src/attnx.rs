//! The chats of attnx, attn's own coding agent.

mod accounts;
mod beside;
mod catalog;
mod check;
mod compaction;
mod harness;
mod items;
mod keys;
mod mapper;
mod releases;
mod spawn;
mod state;
mod stream;
mod wire;

use std::sync::{Arc, OnceLock};

use attn_adapters::chatdef::Definition;
use attn_harness::Error;
use attn_harness::harness::{ChatAdapter, EnqueueNow, Host, Kind};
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
    connections: chat::Connections,
    standing: parking_lot::Mutex<keys::Standing>,
    refresh: Mutex<()>,
    renew_catalog: OnceLock<EnqueueNow>,
    checked: parking_lot::Mutex<Option<check::CheckedPlan>>,
    reading: Mutex<()>,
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
        let args = match command {
            "models" => vec![command, "--all"],
            _ => vec![command],
        };
        let env: Vec<_> = keys::only_from_attn()
            .into_iter()
            .map(String::from)
            .collect();
        let run = self.host.run_binary(ctx, &executable, &args, &env).await;
        run.ended?;
        Ok((executable, run.output))
    }

    async fn forget_models(&self) {
        {
            let _reading = self.reading.lock().await;
            self.connections.clear();
        }
        self.models_changed().await;
    }

    async fn models_changed(&self) {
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
    Arc::new(Chats::new(Harness::new(def, host, deps)))
}

impl Harness {
    pub fn new(def: Definition, host: Arc<dyn Host>, deps: Deps) -> Harness {
        let attnx = Arc::new(Attnx {
            program: Program::new(def.clone(), host.clone(), newest()),
            def: def.clone(),
            host: host.clone(),
            known: Mutex::default(),
            connections: chat::Connections::default(),
            standing: parking_lot::Mutex::default(),
            refresh: Mutex::default(),
            renew_catalog: OnceLock::new(),
            checked: parking_lot::Mutex::default(),
            reading: Mutex::default(),
        });
        let runs = attnx.clone();
        let mappers: chat::Mappers =
            Arc::new(move |chat| Box::new(Mapper::new(chat.clone(), runs.clone())));
        let transport = Arc::new(chat::HarnessHostTransport::new(deps.hosts.clone()));
        Harness {
            chats: chat::Harness::new(
                def,
                host,
                deps,
                mappers,
                transport,
                Some(attnx.connections.clone()),
            ),
            attnx,
        }
    }
}
