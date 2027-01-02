//! The chats of attnx, attn's own coding agent.

mod accounts;
mod agents;
mod beside;
mod caller;
mod catalog;
mod check;
mod compaction;
mod harness;
mod items;
mod keys;
mod link;
mod mapper;
mod registry;
mod releases;
mod server;
mod spawn;
mod state;
mod stream;
mod transport;
mod wire;
mod wire_v2;

use std::sync::{Arc, OnceLock, Weak};

use attn_adapters::chatdef::Definition;
use attn_harness::Error;
use attn_harness::harness::{ChatAdapter, EnqueueNow, Host, Kind};
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;
use tokio::sync::Mutex;

use crate::chat::{self, Chats, Deps, Program, doing};
use accounts::Account;
use mapper::Mapper;
use releases::newest;
use server::{ProfileServers, fingerprint};
use transport::Routed;

/// The attnx of this machine, and what attn knows of it.
struct Attnx {
    def: Definition,
    host: Arc<dyn Host>,
    program: Program,
    /// The account that attnx named last. Held while it is asked, so that it is asked once at a time.
    known: Mutex<Option<Account>>,
    connections: chat::Connections,
    limits: Arc<chat::PlanLimits>,
    standing: parking_lot::Mutex<keys::Standing>,
    refresh: Mutex<()>,
    renew_catalog: OnceLock<EnqueueNow>,
    checked: parking_lot::Mutex<Option<check::CheckedPlan>>,
    reading: Mutex<()>,
    servers: OnceLock<Weak<ProfileServers>>,
    has_server: Mutex<Option<HasServer>>,
}

/// Whether the program of that fingerprint can run all chats of a profile.
struct HasServer {
    program: String,
    answer: bool,
}

impl Attnx {
    async fn executable(&self) -> Result<String, Error> {
        let def = &self.def;
        let host = &self.host;
        host.executable(def.id(), Kind::Chat, &def.executable, "")
            .await
    }

    async fn run(&self, ctx: &CancelCtx, args: &[&str]) -> Result<(String, Vec<u8>), Error> {
        let executable = self.executable().await?;
        let env = self.environment()?;
        let run = self.host.run_binary(ctx, &executable, args, &env).await;
        run.ended?;
        Ok((executable, run.output))
    }

    /// Whether the program can run all chats of a profile on one server, as an attnx of protocol 2 does.
    async fn has_server(&self, ctx: &CancelCtx) -> Result<bool, Error> {
        let program = fingerprint(&self.executable().await?).await?;
        let mut known = self.has_server.lock().await;
        if let Some(known) = known.as_ref().filter(|known| known.program == program) {
            return Ok(known.answer);
        }
        let unknown = "check whether this Attnx can run a profile's chats on one server";
        let said = self.run(ctx, &["serve", "--help"]).await;
        let (_, said) = said.map_err(|err| doing(unknown, err))?;
        let said = String::from_utf8_lossy(&said);
        let answer = said.contains("--socket");
        if !answer && !said.contains("--stdio") {
            return Err(doing(
                unknown,
                "serve --help lists neither --socket nor --stdio",
            ));
        }
        *known = Some(HasServer { program, answer });
        Ok(answer)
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
        self.tell_servers().await;
    }

    fn servers(&self) -> Option<Arc<ProfileServers>> {
        self.servers.get().and_then(Weak::upgrade)
    }

    fn tell_servers_soon(self: &Arc<Self>) {
        let attnx = self.clone();
        self.host.life().go("attnxServerTools", async move {
            attnx.tell_servers().await;
        });
    }

    /// Hands the servers of the profiles the keys, models and tools as they are now.
    fn tell_servers(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            if let Some(servers) = self.servers() {
                servers.config_changed(self.host.life().ctx()).await;
            }
        })
    }
}

/// The chats of attnx, and the attnx that they run.
#[derive(Clone)]
pub struct Harness {
    chats: chat::Harness,
    attnx: Arc<Attnx>,
    servers: Arc<ProfileServers>,
}

pub fn new(def: Definition, host: Arc<dyn Host>, deps: Deps) -> Arc<dyn ChatAdapter> {
    Arc::new(Chats::new(Harness::new(def, host, deps)))
}

impl Harness {
    pub fn new(def: Definition, host: Arc<dyn Host>, deps: Deps) -> Harness {
        let attnx = Arc::new(Attnx {
            program: Program::new(def.clone(), host.clone(), newest(host.clone())),
            def: def.clone(),
            host: host.clone(),
            known: Mutex::default(),
            connections: chat::Connections::default(),
            limits: deps.plan_limits.clone(),
            standing: parking_lot::Mutex::default(),
            refresh: Mutex::default(),
            renew_catalog: OnceLock::new(),
            checked: parking_lot::Mutex::default(),
            reading: Mutex::default(),
            servers: OnceLock::new(),
            has_server: Mutex::default(),
        });
        let runs = attnx.clone();
        let mappers: chat::Mappers =
            Arc::new(move |chat| Box::new(Mapper::new(chat.clone(), runs.clone())));
        let servers = ProfileServers::new(attnx.clone());
        let _ = attnx.servers.set(Arc::downgrade(&servers));
        let transport = Arc::new(Routed {
            own: chat::HarnessHostTransport::new(deps.hosts.clone()),
            servers: servers.clone(),
        });
        let connections = Some(attnx.connections.clone());
        let chats = chat::Harness::new(def, host, deps, mappers, transport, connections);
        servers.serve(chats.clone());
        Harness {
            chats,
            attnx,
            servers,
        }
    }
}
