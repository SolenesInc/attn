use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

use attn_foundation::setting;
use attn_harness::harness::McpServer;
use attn_modules::modules::{self, PluginModule};
use attn_modules::plugins::{self, Manifest};
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::to_lower;
use attn_rt::{gojson, golang};
use attn_transcript::attnskill::PluginSkill;
use parking_lot::RwLock;

use super::runtime;
use crate::daemon::Daemon;

/// What the enabled plugins declare in their manifests.
#[derive(Default)]
pub struct Declared(RwLock<Contents>);

#[derive(Default)]
struct Contents {
    /// The plugin that provides each module.
    modules: BTreeMap<String, Manifest>,
    skills: Vec<PluginSkill>,
    mcp_servers: Vec<McpServer>,
}

/// The modules that no plugin declares any more, and those that one does.
pub(super) struct Changed {
    removed: Vec<String>,
    active: Vec<String>,
}

/// Reads the plugins in the order given: the first to declare a name has it.
fn contents_of(fs: &Fs, enabled: &[Manifest], logs: &mut Vec<String>) -> Contents {
    let mut contents = Contents::default();
    let (mut skills, mut servers) = (HashSet::new(), HashSet::new());
    for manifest in enabled {
        for module in &manifest.modules {
            if !modules::built_in(&module.name) {
                let provider = contents.modules.entry(module.name.clone());
                provider.or_insert_with(|| manifest.clone());
            }
        }
        match manifest.bundled_skills(fs) {
            Ok(bundled) => {
                for skill in bundled {
                    if skills.insert(skill.name.clone()) {
                        contents.skills.push(PluginSkill {
                            plugin: manifest.name.clone(),
                            name: skill.name,
                            dir: skill.dir,
                        });
                    }
                }
            }
            Err(err) => logs.push(format!("plugin {} skills: {err}", manifest.name)),
        }
        for server in &manifest.mcp_servers {
            let name = to_lower(&server.name);
            if name.is_empty() || name == "attn" || !servers.insert(name) {
                continue;
            }
            contents.mcp_servers.push(McpServer {
                name: server.name.clone(),
                description: server.description.clone(),
                url: server.url.clone(),
                headers: server.headers.clone(),
                command: manifest.resolved_mcp_command(server),
                args: server.args.clone(),
                env: server.env.clone(),
            });
        }
    }
    contents
}

impl Daemon {
    pub(super) fn disabled_plugins(&self) -> BTreeSet<String> {
        let stored = self.setting(&setting::DISABLED_PLUGINS);
        if stored.trim().is_empty() {
            return BTreeSet::new();
        }
        match gojson::parse::<Vec<Option<String>>>(stored.as_bytes()) {
            Ok(names) => {
                let names = names.into_iter().flatten();
                let names = names.map(|name| name.trim().to_string());
                names.filter(|name| !name.is_empty()).collect()
            }
            Err(err) => {
                self.logf(&format!("failed to decode disabled plugins: {err}"));
                BTreeSet::new()
            }
        }
    }

    pub(super) async fn set_plugin_disabled(
        &self,
        name: &str,
        disabled: bool,
    ) -> Result<(), String> {
        let mut names = self.disabled_plugins();
        match disabled {
            true => names.insert(name.trim().into()),
            false => names.remove(name.trim()),
        };
        let stored = match names.is_empty() {
            true => String::new(),
            false => golang::json(&names).map_err(|err| err.to_string())?,
        };
        self.keep_plugin_setting(&setting::DISABLED_PLUGINS, &stored)
            .await;
        Ok(())
    }

    pub(super) async fn keep_plugin_setting(&self, setting: &setting::Setting, value: &str) {
        let kept = self
            .store
            .set_setting(&setting.key, value, Vec::new())
            .await;
        if let Err(err) = kept {
            self.logf(&format!("keeping the setting {}: {err}", setting.key));
        }
    }

    pub(super) async fn refresh_declarative_plugins(&self) -> Changed {
        let (mut enabled, _) = self.discover_plugins().await;
        let priorities = self.plugin_priorities();
        let disabled = self.disabled_plugins();
        enabled.retain(|manifest| !disabled.contains(&manifest.name));
        enabled.sort_by_cached_key(|manifest| {
            let priority = priorities.get(&manifest.name).copied().unwrap_or_default();
            (std::cmp::Reverse(priority), manifest.name.clone())
        });
        let (next, logs) = files::outside(move |fs| {
            let dir = runtime::plugin_dir();
            enabled.retain(|manifest| {
                plugins::check_no_pending_swap(fs, &dir, &manifest.name).is_ok()
            });
            let mut logs = Vec::new();
            (contents_of(fs, &enabled, &mut logs), logs)
        })
        .await;
        for line in logs {
            self.logf(&line);
        }
        let active: Vec<String> = next.modules.keys().cloned().collect();
        let previous = std::mem::replace(&mut *self.plugins.declared().0.write(), next);
        let gone = previous
            .modules
            .into_keys()
            .filter(|name| !active.contains(name));
        let changed = Changed {
            removed: gone.collect(),
            active,
        };
        self.sync_plugin_module_store().await;
        changed
    }

    async fn sync_plugin_module_store(&self) {
        let entries = self.plugins.declared().0.read().modules.clone();
        let (provided, logs) = files::outside(move |fs| {
            let mut logs = Vec::new();
            let mut provided: BTreeMap<String, PluginModule> = BTreeMap::new();
            for (name, manifest) in entries {
                match manifest.module_source(fs, &name) {
                    Ok(source) => drop(provided.insert(name, source)),
                    Err(err) => {
                        logs.push(format!("plugin {} module {name}: {err}", manifest.name));
                    }
                }
            }
            (provided, logs)
        })
        .await;
        self.modules.set_plugin_modules(provided);
        for line in logs {
            self.logf(&line);
        }
    }

    pub async fn reconcile_declarative_plugins(self: &Arc<Self>) {
        let changed = self.refresh_declarative_plugins().await;
        self.reconcile_plugin_modules(&changed).await;
        self.ensure_plugin_skills().await;
    }

    async fn reconcile_plugin_modules(self: &Arc<Self>, changed: &Changed) {
        let Changed { removed, active } = changed;
        if removed.is_empty() && active.is_empty() {
            return;
        }
        match self.store.list_profiles(true).await {
            Ok(profiles) => {
                for profile in profiles {
                    for name in removed {
                        if self.running_module(&profile.id, name).await.is_err() {
                            self.forget_module_data(&profile.id, name).await;
                        }
                        self.sync_module_programs(&profile.id, name).await;
                    }
                    for name in active {
                        if let Ok(source) = self.running_module(&profile.id, name).await {
                            self.reconcile_module_data(&profile.id, &source.manifest)
                                .await;
                        }
                        self.sync_module_programs(&profile.id, name).await;
                    }
                }
            }
            Err(err) => self.logf(&format!("list profiles to reconcile plugin modules: {err}")),
        }
        self.set_up_again(active).await;
        self.every_card_module_changed();
        if !self.on(&setting::MODULES_ENABLED) || !self.on(&setting::SURFACES_ENABLED) {
            return;
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "each client gets the modules that run in the profile it shows"
        )]
        let clients = self.hub.clients();
        for client in clients {
            self.send_modules_of_plugins(&client, removed, active).await;
        }
        self.send_file_openers().await;
    }

    pub fn enabled_plugin_skills(&self) -> Vec<PluginSkill> {
        self.plugins.declared().0.read().skills.clone()
    }

    pub fn enabled_plugin_mcp_servers(&self) -> Vec<McpServer> {
        self.plugins.declared().0.read().mcp_servers.clone()
    }
}
