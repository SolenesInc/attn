use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::io::ErrorKind;
use std::sync::Arc;

use attn_foundation::{crashpoint, setting};
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_machine::supervise::Phase;
use attn_modules::plugins;
use attn_modules::plugins::{Cloned, InstallOptions, Manifest, ReloadOptions, SwapHandle};
use attn_protocol::{
    InstallPluginMessage, ListPluginsMessage, PluginActionResultMessage, PluginInfo, PluginIssue,
    PluginsUpdatedMessage, ReloadPluginMessage, RemovePluginMessage, SetPluginEnabledMessage,
    SetPluginPriorityMessage, UninstallPluginMessage, UpdatePluginMessage,
};
use attn_rt::golang::{filepath, quote};
use attn_rt::receive::{Beside, From, Holds, Recovery, Rules, everyone};
use attn_rt::{CancelCtx, files, gojson, golang};

use crate::prelude::*;
use crate::runtime;
use attnd_base::daemon::facts::{
    PLUGIN_CONNECTED, PLUGIN_DISCONNECTED, PLUGIN_HEALTH_CHANGED, PLUGIN_INSTALLED,
    PLUGIN_PRIORITY_CHANGED, PLUGIN_UNINSTALLED,
};
use attnd_base::daemon::fields_of;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

const PLUGINS_UPDATED: &str = "plugins_updated";

const PRIORITIES: std::ops::RangeInclusive<i64> = -1_000_000..=1_000_000;

/// What an action did, for the app: the plugin it was about, which may be unknown, and why it failed.
type Outcome = (String, Result<(), String>);

fn unnamed() -> Outcome {
    (String::new(), Err("plugin name is required".into()))
}

pub fn read_priorities(stored: &str) -> Result<BTreeMap<String, i64>, String> {
    if stored.trim().is_empty() {
        return Ok(BTreeMap::new());
    }
    let read = gojson::parse::<BTreeMap<String, Option<i64>>>(stored.as_bytes());
    let read = read.map_err(|err| err.to_string())?;
    let read = read.into_iter();
    Ok(read
        .map(|(name, priority)| (name, priority.unwrap_or_default()))
        .collect())
}

pub fn register(f: &mut Features) {
    const INSTALLED: &str = "installed plugins are machine-wide";
    let r = &mut f.commands;
    const SERVED: Recovery = Recovery::Served;
    r.app(
        Daemon::list_plugins,
        Holds,
        everyone(INSTALLED),
        SERVED,
        Rules::default(),
    );
    r.app(
        Daemon::install_plugin,
        Beside,
        everyone(INSTALLED),
        SERVED,
        Rules::default(),
    );
    r.app(
        Daemon::reload_plugin,
        Beside,
        everyone(INSTALLED),
        SERVED,
        Rules::default(),
    );
    r.app(
        Daemon::update_plugin,
        Beside,
        everyone(INSTALLED),
        SERVED,
        Rules::default(),
    );
    r.app(
        Daemon::uninstall_plugin,
        Beside,
        everyone(INSTALLED),
        SERVED,
        Rules::default(),
    );
    r.app(
        Daemon::remove_plugin,
        Beside,
        everyone(INSTALLED),
        SERVED,
        Rules::default(),
    );
    let priorities = everyone("plugin priorities are machine-wide");
    r.app(
        Daemon::set_plugin_priority,
        Beside,
        priorities,
        SERVED,
        Rules::default(),
    );
    let enabled = everyone("plugin enabled state is machine-wide");
    r.app(
        Daemon::set_plugin_enabled,
        Beside,
        enabled,
        SERVED,
        Rules::default(),
    );
    f.snapshot_for_all(PLUGINS_UPDATED, |d| async move {
        fields_of(&d.plugins_updated_message().await)
    });
    f.projections.on(
        [
            PLUGIN_INSTALLED,
            PLUGIN_UNINSTALLED,
            PLUGIN_PRIORITY_CHANGED,
            PLUGIN_CONNECTED,
            PLUGIN_DISCONNECTED,
            PLUGIN_HEALTH_CHANGED,
        ],
        |d, _| async move { d.project_snapshot(PLUGINS_UPDATED).await },
    );
}

#[methods]
impl Daemon {
    pub async fn list_plugins(self: Arc<Self>, from: From<Self>, _: ListPluginsMessage) {
        let listed = self.plugins_updated_message().await;
        self.send_to_client(&from.client, &listed);
    }

    pub async fn install_plugin(self: Arc<Self>, from: From<Self>, m: InstallPluginMessage) {
        let _alone = self.plugins.actions().lock().await;
        let link = m.link.unwrap_or_default();
        let action = if link { "link" } else { "install" };
        let source = m.source.trim();
        let outcome = if source.is_empty() {
            (String::new(), Err("plugin source is required".into()))
        } else {
            let (dir, options) = (runtime::plugin_dir(), self.plugin_install_options().await);
            let replaced = match link {
                true => plugins::replace_link_path(source, &dir, &options).await,
                false => plugins::replace_source(self.life.ctx(), source, &dir, &options).await,
            };
            match replaced {
                Ok((manifest, swap)) => {
                    return self.finish_plugin_swap(&from, action, manifest, swap).await;
                }
                Err(err) => (String::new(), Err(err.to_string())),
            }
        };
        self.send_plugin_action_result(&from, action, outcome);
    }

    pub async fn update_plugin(self: Arc<Self>, from: From<Self>, m: UpdatePluginMessage) {
        let _alone = self.plugins.actions().lock().await;
        let name = m.name.trim();
        let outcome = if name.is_empty() {
            unnamed()
        } else {
            let options = self.plugin_install_options().await;
            let updated =
                plugins::update(self.life.ctx(), name, &runtime::plugin_dir(), &options).await;
            match updated {
                Ok((manifest, swap)) => {
                    return self
                        .finish_plugin_swap(&from, "update", manifest, swap)
                        .await;
                }
                Err(err) => (name.into(), Err(err.to_string())),
            }
        };
        self.send_plugin_action_result(&from, "update", outcome);
    }

    pub async fn reload_plugin(self: Arc<Self>, from: From<Self>, m: ReloadPluginMessage) {
        let _alone = self.plugins.actions().lock().await;
        let name = m.name.trim();
        let outcome = match name {
            "" => unnamed(),
            name => {
                let skip_install = m.skip_install.unwrap_or_default();
                (
                    name.into(),
                    self.reload_installed_plugin(name, skip_install).await,
                )
            }
        };
        self.send_plugin_action_result(&from, "reload", outcome);
    }

    async fn reload_installed_plugin(
        self: &Arc<Self>,
        name: &str,
        skip_install: bool,
    ) -> Result<(), String> {
        let options = ReloadOptions {
            env: Some(self.plugin_command_env(&[]).await),
            skip_install,
        };
        let manifest = plugins::prepare_reload(name, &runtime::plugin_dir(), &options).await;
        let manifest = manifest.map_err(|err| err.to_string())?;
        let mut restarted = Ok(());
        if !self.disabled_plugins().contains(name) {
            if manifest.has_process() {
                restarted = self.restart_installed_plugin(&manifest).await;
            } else {
                self.refuse_busy_plugin(name).await?;
                let why = format!("plugin {} reloaded without process", quote(name));
                self.stop_and_disconnect_plugin(name, &why).await;
            }
        }
        self.reconcile_declarative_plugins().await;
        #[expect(
            clippy::disallowed_methods,
            reason = "the app is told once the plugin runs as it was changed"
        )]
        self.publish_fact(PLUGIN_INSTALLED, name).await;
        restarted
    }

    async fn plugin_install_options(self: &Arc<Self>) -> InstallOptions {
        let d = self.clone();
        InstallOptions {
            env: Some(self.plugin_command_env(&[]).await),
            clone_git: Some(Arc::new(move |ctx, source, target, env| {
                let d = d.clone();
                let env = env.unwrap_or_default();
                let env = env.iter().filter_map(|entry| entry.split_once('='));
                let env = env.map(|(name, value)| (OsString::from(name), OsString::from(value)));
                let env = env.collect();
                Box::pin(async move { d.clone_plugin(&ctx, &source, &target, env).await })
            })),
        }
    }

    async fn clone_plugin(
        &self,
        ctx: &CancelCtx,
        source: &str,
        target: &str,
        env: Vec<(OsString, OsString)>,
    ) -> Cloned {
        let task = GitTask::interactive(GitTaskKind::PluginInstall);
        let mut printed = Vec::new();
        let output = &mut printed;
        let git = &self.repositories.git;
        let cloned = git.run(ctx, task, |ctx, client| async move {
            match client.clone_depth_one(&ctx, source, target, env).await {
                Ok(all) => *output = all,
                Err(failed) => {
                    *output = failed.output;
                    return Err(failed.error);
                }
            }
            Ok(())
        });
        let cloned = cloned.await.map_err(|err| err.to_string());
        (printed, cloned)
    }

    /// The app has the result before the fact, which sends it the plugins.
    async fn finish_plugin_swap(
        self: &Arc<Self>,
        from: &From<Self>,
        action: &str,
        manifest: Manifest,
        swap: SwapHandle,
    ) {
        let done = self.replace_running_plugin(&manifest, swap).await;
        self.send_plugin_action_result(from, action, (manifest.name.clone(), done));
        #[expect(
            clippy::disallowed_methods,
            reason = "the app is told once the plugin runs as it was changed"
        )]
        self.publish_fact(PLUGIN_INSTALLED, &manifest.name).await;
    }

    async fn replace_running_plugin(
        self: &Arc<Self>,
        manifest: &Manifest,
        swap: SwapHandle,
    ) -> Result<(), String> {
        let name = &manifest.name;
        if !swap.replaced() {
            self.set_plugin_disabled(name, false).await?;
            self.reconcile_declarative_plugins().await;
            if let Err(err) = self.start_installed_plugin(manifest).await {
                self.logf(&format!(
                    "plugin {name} installed but failed to start: {err}"
                ));
            }
            return Ok(());
        }
        let swap = Arc::new(swap);
        let swapped = self.run_swapped_plugin(manifest, &swap).await;
        if let Err(cause) = swapped {
            return Err(self.restore_previous_plugin(name, &swap, &cause).await);
        }
        let discarded = files::run(move |fs| swap.discard_previous(fs)).await;
        if let Err(err) = discarded {
            self.logf(&format!(
                "plugin {name} replaced but its previous copy stayed behind: {err}"
            ));
        }
        self.reconcile_declarative_plugins().await;
        Ok(())
    }

    /// Puts the new copy to work and gives up the way back to the previous one.
    async fn run_swapped_plugin(
        self: &Arc<Self>,
        manifest: &Manifest,
        swap: &Arc<SwapHandle>,
    ) -> Result<(), String> {
        let name = &manifest.name;
        if !self.disabled_plugins().contains(name) {
            if manifest.has_process() {
                self.restart_installed_plugin(manifest).await?;
            } else {
                self.refuse_busy_plugin(name).await?;
                let why = format!("plugin {} was replaced", quote(name));
                self.stop_and_disconnect_plugin(name, &why).await;
            }
        }
        let swap = swap.clone();
        let committed = files::run(move |fs| swap.commit(fs)).await;
        committed.map_err(|err| err.to_string())
    }

    async fn restore_previous_plugin(
        self: &Arc<Self>,
        name: &str,
        swap: &Arc<SwapHandle>,
        cause: &str,
    ) -> String {
        self.plugins.supervisor().stop(name).await;
        let swap = swap.clone();
        if let Err(err) = files::run(move |fs| swap.rollback(fs)).await {
            return format!("{cause}; restoring the previous copy failed: {err}");
        }
        let options = ReloadOptions {
            skip_install: true,
            ..ReloadOptions::default()
        };
        let previous = plugins::prepare_reload(name, &runtime::plugin_dir(), &options).await;
        let started = match previous {
            Err(err) => Err(err.to_string()),
            Ok(_) if self.disabled_plugins().contains(name) => Ok(()),
            Ok(previous) if previous.has_process() => {
                self.restart_installed_plugin(&previous).await
            }
            Ok(_) => Ok(()),
        };
        self.reconcile_declarative_plugins().await;
        match started {
            Ok(()) => format!("{cause}; restored the previous copy"),
            Err(err) => {
                format!("{cause}; restored the previous copy, which did not start again: {err}")
            }
        }
    }

    async fn refuse_busy_plugin(&self, name: &str) -> Result<(), String> {
        match self.store.agent_driver_runs(name).await.len() {
            0 => Ok(()),
            runs => Err(format!(
                "plugin {} owns {runs} active delegated run(s)",
                quote(name)
            )),
        }
    }

    pub async fn remove_plugin(self: Arc<Self>, from: From<Self>, m: RemovePluginMessage) {
        let outcome = self.uninstall_installed_plugin(m.name.trim()).await;
        self.send_plugin_action_result(&from, "remove", outcome);
    }

    pub async fn uninstall_plugin(self: Arc<Self>, from: From<Self>, m: UninstallPluginMessage) {
        let outcome = self.uninstall_installed_plugin(m.name.trim()).await;
        self.send_plugin_action_result(&from, "uninstall", outcome);
    }

    async fn uninstall_installed_plugin(self: &Arc<Self>, name: &str) -> Outcome {
        let _alone = self.plugins.actions().lock().await;
        if name.is_empty() {
            return unnamed();
        }
        (name.into(), self.remove_installed_plugin(name).await)
    }

    async fn remove_installed_plugin(self: &Arc<Self>, name: &str) -> Result<(), String> {
        self.refuse_busy_plugin(name).await?;
        let named = name.to_string();
        let removed = files::run(move |fs| plugins::remove(fs, &runtime::plugin_dir(), &named));
        removed.await.map_err(|err| err.to_string())?;
        crashpoint::at("plugin-files-removed").await;
        let why = format!("plugin {} was uninstalled", quote(name));
        self.stop_and_disconnect_plugin(name, &why).await;
        let _ = self.set_plugin_disabled(name, false).await;
        self.reconcile_declarative_plugins().await;
        #[expect(
            clippy::disallowed_methods,
            reason = "the app is told once the plugin is gone from the registry"
        )]
        self.publish_fact(PLUGIN_UNINSTALLED, name).await;
        Ok(())
    }

    async fn stop_and_disconnect_plugin(&self, name: &str, why: &str) {
        self.plugins.supervisor().stop(name).await;
        self.disconnect_plugin(name, why).await;
    }

    pub(super) async fn disconnect_plugin(&self, name: &str, why: &str) {
        let registry = self.plugins.registry();
        if let Some(connection) = registry.get(name) {
            registry.unregister(&connection);
            connection.peer.close_pending(why);
            connection.peer.close().await;
        }
    }

    pub async fn set_plugin_priority(
        self: Arc<Self>,
        from: From<Self>,
        m: SetPluginPriorityMessage,
    ) {
        let _alone = self.plugins.actions().lock().await;
        let outcome = match m.name.trim() {
            "" => unnamed(),
            name => (name.into(), self.prioritize_plugin(name, m.priority).await),
        };
        self.send_plugin_action_result(&from, "set_priority", outcome);
    }

    async fn prioritize_plugin(self: &Arc<Self>, name: &str, priority: i64) -> Result<(), String> {
        if !PRIORITIES.contains(&priority) {
            return Err("plugin priority must be between -1000000 and 1000000".into());
        }
        let mut priorities = self.plugin_priorities();
        priorities.insert(name.into(), priority);
        let stored = golang::json(&priorities);
        let stored = stored.map_err(|err| format!("encode plugin priorities: {err}"))?;
        self.keep_plugin_setting(&setting::PLUGIN_PRIORITIES, &stored)
            .await;
        self.plugins
            .registry()
            .set_priorities(HashMap::from_iter(priorities));
        self.reconcile_declarative_plugins().await;
        #[expect(
            clippy::disallowed_methods,
            reason = "the app is told once the registry has the priority"
        )]
        self.publish_fact(PLUGIN_PRIORITY_CHANGED, name).await;
        Ok(())
    }

    pub(super) fn plugin_priorities(&self) -> BTreeMap<String, i64> {
        let stored = self.setting(&setting::PLUGIN_PRIORITIES);
        read_priorities(&stored).unwrap_or_else(|err| {
            self.logf(&format!("failed to decode plugin priorities: {err}"));
            BTreeMap::new()
        })
    }

    pub async fn set_plugin_enabled(self: Arc<Self>, from: From<Self>, m: SetPluginEnabledMessage) {
        let action = if m.enabled { "enable" } else { "disable" };
        let name = m.name.trim();
        let done = self.enable_plugin(name, m.enabled).await;
        self.send_plugin_action_result(&from, action, (name.into(), done));
    }

    pub async fn enable_plugin(self: &Arc<Self>, name: &str, enabled: bool) -> Result<(), String> {
        let _alone = self.plugins.actions().lock().await;
        if name.is_empty() {
            return Err("plugin name is required".into());
        }
        let quoted = quote(name);
        if !plugins::valid_install_name(name) {
            return Err(format!("invalid plugin name {quoted}"));
        }
        let named = name.to_string();
        let installed = files::outside(move |fs| {
            let dir = runtime::plugin_dir();
            plugins::check_no_pending_swap(fs, &dir, &named).map_err(|err| err.to_string())?;
            let root = filepath::join(&[&dir, &named]);
            let manifest =
                plugins::load_manifest(fs, &filepath::join(&[&root, plugins::MANIFEST_NAME]));
            let gone = manifest.is_err()
                && fs
                    .symlink_metadata(&root)
                    .is_err_and(|err| err.kind() == ErrorKind::NotFound);
            match gone {
                true => Err(format!("plugin {} is not installed", quote(&named))),
                false => Ok(manifest.map_err(|err| err.to_string())),
            }
        });
        let manifest = installed.await?;
        if let Ok(manifest) = &manifest
            && manifest.name != name
        {
            let holds = quote(&manifest.name);
            return Err(format!("plugin directory {quoted} holds plugin {holds}"));
        }
        if !enabled {
            self.refuse_busy_plugin(name).await?;
            self.set_plugin_disabled(name, true).await?;
            self.stop_and_disconnect_plugin(name, &format!("plugin {quoted} was disabled"))
                .await;
            self.reconcile_declarative_plugins().await;
            #[expect(
                clippy::disallowed_methods,
                reason = "the app is told once the plugin runs as it was changed"
            )]
            self.publish_fact(PLUGIN_HEALTH_CHANGED, name).await;
            return Ok(());
        }
        let manifest = manifest?;
        self.set_plugin_disabled(name, false).await?;
        self.reconcile_declarative_plugins().await;
        if let Err(err) = self.start_installed_plugin(&manifest).await {
            self.logf(&format!("plugin {name} enabled but failed to start: {err}"));
        }
        #[expect(
            clippy::disallowed_methods,
            reason = "the app is told once the plugin runs as it was changed"
        )]
        self.publish_fact(PLUGIN_HEALTH_CHANGED, name).await;
        Ok(())
    }

    pub async fn plugins_updated_message(&self) -> PluginsUpdatedMessage {
        let (catalog, issues) = self.discover_plugins().await;
        let priorities = self.plugin_priorities();
        let disabled = self.disabled_plugins();
        let mut listed = Vec::new();
        for manifest in &catalog {
            let priority = priorities.get(&manifest.name).copied().unwrap_or_default();
            let mut info = PluginInfo {
                priority,
                can_uninstall: self.refuse_busy_plugin(&manifest.name).await.is_ok(),
                ..declared_info(manifest)
            };
            if disabled.contains(&manifest.name) {
                info.disabled = Some(true);
                info.runtime_phase = Some(Phase::Stopped.as_str().into());
                info.runtime_state = "stopped".into();
                info.health_status = Some("disabled".into());
            } else if !manifest.has_process() {
                info.runtime_phase = Some("loaded".into());
                info.runtime_state = "loaded".into();
                info.health_status = Some("healthy".into());
            } else {
                self.add_plugin_runtime(&mut info).await;
            }
            listed.push(info);
        }
        listed.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.name.cmp(&b.name))
        });
        let issues: Vec<PluginIssue> = issues
            .into_iter()
            .map(|issue| PluginIssue {
                path: issue.path,
                error: issue.err.to_string(),
            })
            .collect();
        PluginsUpdatedMessage {
            plugins: listed,
            issues: Some(issues).filter(|issues| !issues.is_empty()),
            ..PluginsUpdatedMessage::new()
        }
    }

    async fn add_plugin_runtime(&self, info: &mut PluginInfo) {
        let connection = self.plugins.registry().get(&info.name);
        let runtime = self.plugins.supervisor().snapshot(&info.name).await;
        let connected = connection.is_some();
        info.connected = connected;
        let mut status = String::from("unknown");
        if let Some(connection) = connection {
            let health = connection.health();
            status = health.status;
            info.health_message = Some(health.message).filter(|message| !message.is_empty());
            info.last_health_at = health.checked_at.map(golang::rfc3339_nano);
        }
        let phase = match (&runtime, connected) {
            (Some(runtime), _) => runtime.phase,
            (None, true) => Phase::Connected,
            (None, false) => Phase::Stopped,
        };
        info.running = runtime.as_ref().is_some_and(|runtime| runtime.running);
        info.runtime_phase = Some(phase.as_str().into());
        info.runtime_state = match phase {
            Phase::Parked => "parked",
            Phase::Backoff => "degraded",
            _ if status == "unhealthy" => "degraded",
            _ if connected => "connected",
            _ if info.running => "starting",
            _ => "degraded",
        }
        .into();
        info.health_status = Some(status);
        if let Some(runtime) = runtime {
            let attempt = i64::try_from(runtime.restart_attempt).unwrap_or(i64::MAX);
            info.restart_attempt = Some(attempt).filter(|attempt| *attempt > 0);
            info.next_restart_at = runtime.next_restart_at.map(golang::rfc3339_nano_local);
            info.last_exit = runtime.last_exit.map(|exit| exit.to_string());
        }
    }

    fn send_plugin_action_result(&self, from: &From<Self>, action: &str, outcome: Outcome) {
        let (name, done) = outcome;
        let result = PluginActionResultMessage {
            action: action.into(),
            name: Some(name).filter(|name| !name.is_empty()),
            success: done.is_ok(),
            error: done.err().filter(|err| !err.is_empty()),
            ..PluginActionResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }
}

fn declared_info(manifest: &Manifest) -> PluginInfo {
    let given = |text: &str| Some(text.to_string()).filter(|text| !text.is_empty());
    let surfaces: Vec<String> = manifest
        .declared_surfaces()
        .into_iter()
        .map(String::from)
        .collect();
    let source = given(&manifest.source);
    PluginInfo {
        name: manifest.name.clone(),
        version: manifest.version.clone(),
        dir: manifest.dir.clone(),
        description: given(&manifest.description),
        link_target: given(&manifest.link_target),
        source_kind: source.is_some().then(|| manifest.source_kind.clone()),
        source,
        surfaces: Some(surfaces).filter(|surfaces| !surfaces.is_empty()),
        ..PluginInfo::default()
    }
}
