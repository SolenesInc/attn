use std::sync::Arc;

use attn_adapters::plugin::registration::lookup_name;
use attn_adapters::plugin::rpc::Connection;
use attn_harness::harness::PluginDriver;

use attnd_macros::methods;
use attnd_state::plugins::registry::{Connected, Registry, SurfaceHandler};

#[methods]
impl Connected {
    fn sort(&mut self) {
        let priorities = &self.priorities;
        let rank = |handler: &SurfaceHandler| {
            let priority = priorities.get(&handler.plugin).copied().unwrap_or_default();
            (std::cmp::Reverse(priority), handler.plugin.clone())
        };
        for handlers in self.surfaces.values_mut() {
            handlers.sort_by_cached_key(rank);
        }
    }
}

#[methods]
impl Registry {
    pub fn get(&self, name: &str) -> Option<Arc<Connection>> {
        self.connected.read().plugins.get(name).cloned()
    }

    pub fn handlers_for_surface(&self, surface: &str) -> Vec<SurfaceHandler> {
        let connected = self.connected.read();
        connected
            .surfaces
            .get(surface.trim())
            .cloned()
            .unwrap_or_default()
    }

    /// Ends when a plugin registers something or goes away after the call.
    pub fn next_change(&self) -> impl Future<Output = ()> + 'static {
        let mut changed = self.changed.subscribe();
        async move {
            let _ = changed.changed().await;
        }
    }

    pub fn driver(&self, agent: &str) -> Option<PluginDriver> {
        self.connected
            .read()
            .drivers
            .get(&lookup_name(agent))
            .cloned()
    }

    /// In the order of their agents.
    pub fn drivers(&self) -> Vec<PluginDriver> {
        self.connected.read().drivers.values().cloned().collect()
    }
}
