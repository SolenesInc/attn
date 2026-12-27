use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::time::Duration;

use attn_adapters::builtinfacts;
use attn_foundation::protocol::AGENT_SHELL;
use attn_harness::harness::{Logo, PluginDriver};
use attn_rt::gojson;
use attn_rt::golang::quote;
use parking_lot::RwLock;
use tokio::sync::watch;

use attn_adapters::plugin::registration::{
    lookup_name, normalize_agent, surfaces_with_timeouts, valid_capabilities,
};
use attn_adapters::plugin::rpc::Connection;
use attn_adapters::plugin::skill_dirs::{self, SkillDir};

gojson::from_json! {
    pub struct DriverRegistration {
        pub agent: String,
        pub display_name: String,
        pub capabilities: BTreeMap<String, Option<bool>>,
        pub skill_dirs: Vec<SkillDir>,
        pub logo: Option<DrawnLogo>,
    }

    pub struct DrawnLogo {
        pub view: f64,
        pub body: String,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SurfaceHandler {
    pub plugin: String,
    pub timeout: Duration,
}

/// The plugins that are connected, and what each one handles.
pub struct Registry {
    connected: RwLock<Connected>,
    changed: watch::Sender<()>,
}

#[derive(Default)]
struct Connected {
    plugins: HashMap<String, Arc<Connection>>,
    surfaces: HashMap<String, Vec<SurfaceHandler>>,
    drivers: BTreeMap<String, PluginDriver>,
    priorities: HashMap<String, i64>,
}

impl Connected {
    fn is_current(&self, plugin: &Arc<Connection>) -> bool {
        let current = self.plugins.get(&plugin.name);
        current.is_some_and(|current| Arc::ptr_eq(current, plugin))
    }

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

impl Registry {
    pub fn new(priorities: HashMap<String, i64>) -> Registry {
        let registry = Registry {
            connected: RwLock::default(),
            changed: watch::Sender::new(()),
        };
        registry.set_priorities(priorities);
        registry
    }

    pub fn register(&self, plugin: &Arc<Connection>) -> Result<(), String> {
        let mut connected = self.connected.write();
        if connected.plugins.contains_key(&plugin.name) {
            return Err(format!(
                "plugin {} is already connected",
                quote(&plugin.name)
            ));
        }
        connected
            .plugins
            .insert(plugin.name.clone(), plugin.clone());
        Ok(())
    }

    /// Does nothing once another connection of the plugin has taken its place.
    pub fn unregister(&self, plugin: &Arc<Connection>) {
        let mut connected = self.connected.write();
        if !connected.is_current(plugin) {
            return;
        }
        let name = &plugin.name;
        connected.plugins.remove(name);
        connected.drivers.retain(|_, driver| driver.plugin != *name);
        connected.surfaces.retain(|_, handlers| {
            handlers.retain(|handler| handler.plugin != *name);
            !handlers.is_empty()
        });
        self.changed.send_replace(());
    }

    pub fn get(&self, name: &str) -> Option<Arc<Connection>> {
        self.connected.read().plugins.get(name).cloned()
    }

    pub fn is_current(&self, plugin: &Arc<Connection>) -> bool {
        self.connected.read().is_current(plugin)
    }

    pub fn register_surfaces(
        &self,
        plugin: &Arc<Connection>,
        surfaces: &[String],
        timeouts_ms: &BTreeMap<String, Option<i64>>,
    ) -> Result<(), String> {
        let surfaces = surfaces_with_timeouts(surfaces, timeouts_ms)?;
        if surfaces.is_empty() {
            return Ok(());
        }
        let mut connected = self.connected.write();
        if !connected.is_current(plugin) {
            return Err(format!("plugin {} is not connected", quote(&plugin.name)));
        }
        for (surface, timeout) in surfaces {
            let handlers = connected.surfaces.entry(surface).or_default();
            handlers.push(SurfaceHandler {
                plugin: plugin.name.clone(),
                timeout,
            });
        }
        connected.sort();
        self.changed.send_replace(());
        Ok(())
    }

    /// The receiver sees every registration after this look, so a caller that finds none can wait for the next.
    pub fn surface_handler(
        &self,
        plugin: &str,
        surface: &str,
    ) -> (Option<SurfaceHandler>, watch::Receiver<()>) {
        let connected = self.connected.read();
        let handlers = connected.surfaces.get(surface);
        let mut of_plugin = handlers
            .into_iter()
            .flatten()
            .filter(|handler| handler.plugin == plugin);
        (of_plugin.next().cloned(), self.changed.subscribe())
    }

    pub fn handlers_for_surface(&self, surface: &str) -> Vec<SurfaceHandler> {
        let connected = self.connected.read();
        connected
            .surfaces
            .get(surface.trim())
            .cloned()
            .unwrap_or_default()
    }

    pub fn set_priorities(&self, values: HashMap<String, i64>) {
        let named = values
            .into_iter()
            .map(|(name, priority)| (name.trim().to_string(), priority));
        let mut connected = self.connected.write();
        connected.priorities = named.filter(|(name, _)| !name.is_empty()).collect();
        connected.sort();
    }

    pub fn register_driver(
        &self,
        plugin: &Arc<Connection>,
        registration: &DriverRegistration,
    ) -> Result<(), String> {
        let agent = normalize_agent(&registration.agent);
        if agent.is_empty() {
            return Err("driver.register params.agent must contain lowercase letters, numbers, hyphens, or underscores".into());
        }
        if agent == AGENT_SHELL || builtinfacts::has(&agent) {
            return Err(format!("agent {} is reserved by attn", quote(&agent)));
        }
        let capabilities = valid_capabilities(&registration.capabilities)?;
        let logo = match &registration.logo {
            Some(logo) => Logo::new(logo.view, logo.body.as_str())
                .map_err(|err| format!("driver.register params.logo: {err}"))?,
            None => Logo::default(),
        };
        let skill_dirs = registration.skill_dirs.clone();
        let driver = PluginDriver {
            plugin: plugin.name.clone(),
            agent: agent.clone(),
            display_name: registration.display_name.trim().into(),
            logo,
            capabilities,
            skill_dirs: Some(Arc::new(move |lookup_env, home_dir| {
                Ok(skill_dirs::resolve(&skill_dirs, lookup_env, home_dir))
            })),
        };
        let mut connected = self.connected.write();
        if !connected.is_current(plugin) {
            return Err(format!("plugin {} is not connected", quote(&plugin.name)));
        }
        if let Some(existing) = connected.drivers.get(&agent)
            && existing.plugin != plugin.name
        {
            return Err(format!(
                "agent {} is already registered by plugin {}",
                quote(&agent),
                quote(&existing.plugin)
            ));
        }
        connected.drivers.insert(agent, driver);
        self.changed.send_replace(());
        Ok(())
    }

    pub fn has_driver(&self, agent: &str) -> bool {
        let connected = self.connected.read();
        connected.drivers.contains_key(&lookup_name(agent))
    }

    /// The first of the agents that the plugin has not registered as its harness.
    pub fn unregistered_agent<'a>(&self, plugin: &str, agents: &'a [String]) -> Option<&'a String> {
        let connected = self.connected.read();
        agents.iter().find(|agent| {
            let driver = connected.drivers.get(*agent);
            driver.is_none_or(|driver| driver.plugin != plugin)
        })
    }

    /// Ends when a plugin registers something or goes away after the call.
    pub fn next_change(&self) -> impl Future<Output = ()> + use<> {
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
