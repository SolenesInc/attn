mod connection;
mod declarative;
mod driver;
mod harness_catalog;
#[expect(dead_code, reason = "no harness is there yet to ask for its models")]
pub mod harness_models;
mod host;
mod jsonrpc_peer;
mod registry;
mod rpc;
mod runtime;
mod skill_dirs;
mod unconverted;
#[cfg(test)]
mod values;
pub mod worktree;
mod ws_plugins;

use std::sync::{Arc, Weak};

use attn_foundation::setting;
use attn_machine::supervise::Supervisor;
use attn_rt::Clock;
use attn_rt::golang::quote;
use attn_store::Store;

use crate::daemon::{Daemon, Features, Step};
use declarative::Declared;
pub use harness_catalog::harness_record;
use harness_models::ModelCatalogs;
pub use host::DaemonPlugins;
use jsonrpc_peer::CallError;
use registry::Registry;
use rpc::Connection;

pub struct Plugins {
    registry: Registry,
    supervisor: Supervisor,
    declared: Declared,
    models: ModelCatalogs,
    /// Held for the whole of an install, a restart or another change, which waits for other programs in the middle.
    actions: tokio::sync::Mutex<()>,
}

impl Plugins {
    pub fn new(d: &Weak<Daemon>, clock: Clock, store: &Store) -> Plugins {
        let priorities = store.setting(&setting::PLUGIN_PRIORITIES.key);
        let priorities = ws_plugins::read_priorities(&priorities).unwrap_or_default();
        Plugins {
            registry: Registry::new(priorities.into_iter().collect()),
            supervisor: runtime::supervisor(d, clock),
            declared: Declared::default(),
            models: ModelCatalogs::default(),
            actions: tokio::sync::Mutex::default(),
        }
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    fn supervisor(&self) -> &Supervisor {
        &self.supervisor
    }

    fn declared(&self) -> &Declared {
        &self.declared
    }

    fn models(&self) -> &ModelCatalogs {
        &self.models
    }

    fn actions(&self) -> &tokio::sync::Mutex<()> {
        &self.actions
    }
}

pub fn register(f: &mut Features) {
    ws_plugins::register(f);
    f.step(Step::EnsurePluginSupervisor, |_, _| async { Ok(()) });
    f.step(Step::ReapStrandedPluginRuntimes, |d, _| async move {
        d.reap_stranded_plugin_runtimes().await;
        Ok(())
    });
    f.step(Step::RecoverInterruptedPluginSwaps, |d, _| async move {
        d.recover_interrupted_plugin_swaps().await;
        Ok(())
    });
    f.step(Step::RefreshDeclarativePlugins, |d, _| async move {
        d.refresh_declarative_plugins().await;
        Ok(())
    });
    f.left_out(&unconverted::UNCONVERTED);
}

impl Daemon {
    fn connected_plugin(&self, name: &str) -> Result<Arc<Connection>, CallError> {
        let connection = self.plugins.registry.get(name.trim());
        connection.ok_or_else(|| format!("plugin {} is not connected", quote(name)).into())
    }
}
