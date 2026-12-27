mod connection;
mod declarative;
mod driver;
mod harness_catalog;
mod harness_models;
mod prelude;
mod registry;
mod runtime;
mod worktree;
mod ws_plugins;

use std::sync::{Arc, Weak};

use attn_adapters::plugin::jsonrpc_peer::CallError;
use attn_adapters::plugin::rpc::Connection;
use attn_foundation::setting;
use attn_machine::supervise::Supervisor;
use attn_rt::Clock;
use attn_rt::golang::quote;
use attn_store::Store;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;
use attnd_state::plugins::Plugins;
use attnd_state::plugins::declarative::Declared;
use attnd_state::plugins::harness_models::ModelCatalogs;
use attnd_state::plugins::registry::Registry;

#[methods]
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

    fn supervisor(&self) -> &Supervisor {
        &self.supervisor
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
    harness_catalog::register(f);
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
}

#[methods]
impl Daemon {
    fn connected_plugin(&self, name: &str) -> Result<Arc<Connection>, CallError> {
        let connection = self.plugins.registry.get(name.trim());
        connection.ok_or_else(|| format!("plugin {} is not connected", quote(name)).into())
    }
}

/// What this feature offers to the others.
pub const INTERFACE: attnd_api::interfaces::plugins::PluginsInterfaceTable =
    attnd_api::provide_plugins!();
