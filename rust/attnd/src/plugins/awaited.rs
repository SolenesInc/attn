use std::sync::Arc;

use attn_foundation::launchenv::merge_environment;
use attn_harness::harness::{Kind, McpServer, PluginDriver, PluginHealth, PluginHost, environ};
use attn_harness::{Error, RawJson};
use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_store::{PluginSetup, SavedCheckout, SetupPlugins, Worktree};
use attn_transcript::attnskill::{PluginSkill, SkillsDirs};
use futures_util::future::BoxFuture;
use serde::Serialize;
use serde_json::Value;

use crate::daemon::Daemon;
use crate::daemon::websocket::{Outbound, WsClient};
use crate::repositories::worktree_saved::{Removal, kept};

pub const BEFORE_CREATE: &str = "worktree.before_create";
pub const CREATE_PROVIDER: &str = "worktree.create";
pub const AFTER_CREATE: &str = "worktree.after_create";

/// What a plugin hears before a worktree is made, and what one that makes it is asked for.
#[derive(Debug, Clone, Default, Serialize)]
pub struct BeforeCreate {
    pub main_repo: String,
    pub branch: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub starting_from: String,
    pub requested_path: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct AfterCreate {
    pub main_repo: String,
    pub path: String,
    pub branch: String,
}

/// A worktree that a plugin made.
pub struct ProvidedWorktree {
    pub path: String,
    pub branch: String,
    pub plugin: String,
}

pub fn plugin_not_connected(plugin: &str, surface: &str) -> attn_git::Error {
    let plugin = quote(plugin);
    attn_git::Error::new(format!(
        "plugin {plugin} is not connected, so its {surface} did not run"
    ))
}

/// The plugins that set a worktree up: those that its record names, or all that could have when it names none.
#[derive(Debug, Clone, Default)]
pub struct SetupBy {
    pub known: bool,
    pub plugins: Vec<String>,
}

impl SetupBy {
    pub fn stored(&self) -> SetupPlugins {
        self.known.then(|| self.plugins.clone())
    }
}

impl Daemon {
    /// Starts the plugins that are installed, and returns how many. None can start yet.
    pub async fn start_discovered_plugins(&self) -> usize {
        0
    }

    /// Whether a connected plugin has registered the harness.
    #[expect(dead_code, reason = "no launch of an agent is converted")]
    pub fn has_driver(&self, _: &str) -> bool {
        false
    }

    /// Ends when the next plugin registers a harness after the call. None does yet.
    #[expect(dead_code, reason = "no launch of an agent is converted")]
    pub fn next_driver_registration(&self) -> impl Future<Output = ()> + use<> {
        std::future::pending()
    }

    /// Sends the harnesses to the clients. Their installation is not looked up yet, so what the clients have stays true.
    pub async fn project_harness_catalog(&self) {}

    /// The harnesses that Go names for a machine where none is installed.
    pub fn send_harness_catalog(&self, client: &Arc<WsClient>) {
        self.send_outbound(
            client,
            Outbound::Text(include_str!("harness_catalog.json").to_string()),
        );
    }

    /// The plugins that set the worktree up. No plugin is connected yet, so only recorded ones are known.
    pub fn setup_plugins_of(&self, wt: &Worktree) -> SetupBy {
        SetupBy {
            known: wt.setup.is_some(),
            plugins: wt.setup.clone().unwrap_or_default(),
        }
    }

    /// What the plugins need to set the worktree up again.
    pub async fn capture_worktree_setup(
        &self,
        _: &CancelCtx,
        wt: &Worktree,
        by: &SetupBy,
        _tip: &str,
    ) -> Removal<Vec<PluginSetup>> {
        match by.plugins.first() {
            None => Ok(Vec::new()),
            Some(plugin) => Err(kept(
                &wt.path,
                format!(
                    "plugin {plugin} set it up and is not connected, so its setup could not be saved; try again once it is"
                ),
            )),
        }
    }

    pub async fn restore_worktree_setup(
        &self,
        _: &CancelCtx,
        row: &SavedCheckout,
    ) -> attn_git::Result<()> {
        match row.setup.first() {
            None => Ok(()),
            Some(setup) => {
                let plugin = &setup.plugin;
                let why = format!("plugin {plugin} is not connected");
                Err(attn_git::Error::new(why))
            }
        }
    }

    /// The connected plugins that take part in something, in their order.
    pub fn surface_plugins(&self, _surface: &str) -> Vec<String> {
        Vec::new()
    }

    pub async fn dispatch_worktree_hooks<P: Serialize + Sync>(
        &self,
        _: &CancelCtx,
        _surface: &str,
        _params: &P,
    ) -> attn_git::Result<()> {
        Ok(())
    }

    pub async fn run_worktree_hook<P: Serialize + Sync>(
        &self,
        _: &CancelCtx,
        plugin: &str,
        surface: &str,
        _params: &P,
    ) -> attn_git::Result<()> {
        Err(plugin_not_connected(plugin, surface))
    }

    /// Waits for a plugin that is still starting. None can start yet.
    pub async fn await_surface_handler(
        &self,
        ctx: &CancelCtx,
        plugin: &str,
        surface: &str,
    ) -> attn_git::Result<()> {
        ctx.err()
            .map_or(Ok(()), |err| Err(attn_git::Error::ended(err)))?;
        Err(plugin_not_connected(plugin, surface))
    }

    /// None when no plugin makes worktrees.
    pub async fn dispatch_worktree_create_provider(
        &self,
        _: &CancelCtx,
        _asked: &BeforeCreate,
        _accepts_earlier_worktree: bool,
    ) -> attn_git::Result<Option<ProvidedWorktree>> {
        Ok(None)
    }

    pub fn setup_of_new_worktree(&self, provider: &str) -> Vec<String> {
        let provider = Some(provider).filter(|provider| !provider.is_empty());
        let mut setup: Vec<String> = provider.map(str::to_string).into_iter().collect();
        for hook in self.surface_plugins(AFTER_CREATE) {
            if !setup.contains(&hook) {
                setup.push(hook);
            }
        }
        setup
    }

    /// Whether a plugin removed the worktree instead of git.
    pub async fn dispatch_worktree_delete_provider(
        &self,
        _main_repo: &str,
        _path: &str,
        _branch: &str,
    ) -> attn_git::Result<bool> {
        Ok(false)
    }
}

/// The agents that plugins register. No plugin is connected yet.
pub struct NoPlugins;

impl PluginHost for NoPlugins {
    fn drivers(&self) -> Vec<PluginDriver> {
        Vec::new()
    }

    fn driver(&self, _: &str) -> Option<PluginDriver> {
        None
    }

    fn health(&self, _: &str) -> PluginHealth {
        PluginHealth::default()
    }

    fn call<'a>(
        &'a self,
        _: &'a CancelCtx,
        plugin: &'a str,
        _method: &'a str,
        _params: Value,
    ) -> BoxFuture<'a, Result<RawJson, Error>> {
        let refusal = format!("plugin {} is not connected", quote(plugin));
        Box::pin(async move { Err(refusal.into()) })
    }
}

impl Daemon {
    pub fn enabled_plugin_mcp_servers(&self) -> Vec<McpServer> {
        Vec::new()
    }

    /// Forgets the models of one kind of a harness, or of every kind. The catalog keeps none yet.
    pub async fn invalidate_harness_models_for(&self, _id: &str, _: Option<Kind>, _profile: &str) {}
}

/// The models of the harnesses, none of which is connected yet.
impl Daemon {
    pub async fn resolve_tier_model(
        &self,
        _: &CancelCtx,
        _: &str,
        _: &str,
        _: &str,
        explicit: &str,
        fallback: &str,
    ) -> String {
        match explicit.trim() {
            "" => fallback.into(),
            explicit => explicit.into(),
        }
    }

    pub async fn one_shot_model_refused(
        &self,
        _: &CancelCtx,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<(), Error> {
        Ok(())
    }
}

/// The skills of plugins, and where the harnesses read skills.
impl Daemon {
    /// The skills that the enabled plugins bring. None is installed yet.
    pub fn enabled_plugin_skills(&self) -> Vec<PluginSkill> {
        Vec::new()
    }

    pub async fn workflow_skills_dirs(
        &self,
        harnesses: Vec<String>,
    ) -> impl FnOnce(&str) -> SkillsDirs + Send + 'static {
        let env = merge_environment(&environ(), &self.latest_login_env().await);
        let folders = harnesses.into_iter();
        let folders = folders.filter_map(|id| self.harnesses().harness_of(&id).skill_dirs);
        let folders: Vec<_> = folders.collect();
        move |home| {
            let lookup = |key: &str| {
                let mut entries = env.iter().rev().filter_map(|entry| entry.split_once('='));
                let found = entries.find(|(name, _)| *name == key);
                found
                    .map(|(_, value)| value.to_string())
                    .unwrap_or_default()
            };
            let (mut dirs, mut refusals) = (Vec::new(), Vec::new());
            for resolve in folders {
                match resolve(&lookup, home) {
                    Ok(resolved) => dirs.extend(resolved),
                    Err(err) => refusals.push(err.to_string()),
                }
            }
            let resolved = match refusals.is_empty() {
                true => Ok(()),
                false => Err(refusals.join("\n")),
            };
            (dirs, resolved)
        }
    }
}
