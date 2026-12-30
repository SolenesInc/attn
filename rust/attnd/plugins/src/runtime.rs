use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Weak};

use attn_foundation::config;
use attn_foundation::launchenv::merge_environment;
use attn_harness::harness::environ;
use attn_machine::procreap;
use attn_machine::procreap::{Entry, ReapOutcome};
use attn_machine::supervise::{
    Exit, Options, Process, START_DEADLINE, Snapshot, StartFunc, StartRequest, Supervisor,
    start_command,
};
use attn_modules::plugins;
use attn_modules::plugins::{ENTRYPOINT_BUN, ENTRYPOINT_EXECUTABLE, Manifest, ManifestIssue};
use attn_rt::golang::{duration_string, filepath, quote};
use attn_rt::{BoxFuture, Clock, files, process};
use attn_store::{NotificationRecord, NotificationSeverity};

use crate::prelude::*;
use attnd_base::daemon::facts::{NOTIFICATION_CREATED, PLUGIN_HEALTH_CHANGED};
use attnd_base::plugins::runtime::variables;
use attnd_macros::methods;
use attnd_state::daemon::{Daemon, STOPPING};

const PLUGIN_PARKED: &str = "plugin_parked";

const HARNESS_RETURN_TIMER: &str = "plugin-harness-return";

/// Go's folder for what belongs to plugins, which is the socket's and not the data's where the two differ.
fn beside_socket(name: &str) -> String {
    filepath::join(&[&filepath::dir(&config::socket_path()), name])
}

pub fn plugin_dir() -> String {
    match std::env::var("ATTN_PLUGIN_DIR").unwrap_or_default().trim() {
        "" => beside_socket("plugins"),
        named => named.into(),
    }
}

pub fn supervisor(d: &Weak<Daemon>, clock: Clock) -> Supervisor {
    let (changed, parked, logs) = (d.clone(), d.clone(), d.clone());
    Supervisor::new(Options {
        clock,
        log_dir: Some(beside_socket("plugin-log")),
        on_change: Some(Arc::new(move |plugin| {
            let d = changed.upgrade();
            Box::pin(async move {
                if let Some(d) = d {
                    #[expect(
                        clippy::disallowed_methods,
                        reason = "the health of a plugin is kept in memory"
                    )]
                    d.publish_fact(PLUGIN_HEALTH_CHANGED, &plugin).await;
                }
            })
        })),
        on_give_up: Some(Arc::new(move |plugin, snapshot| {
            let d = parked.upgrade();
            Box::pin(async move {
                if let Some(d) = d {
                    d.notify_plugin_parked(&plugin, &snapshot).await;
                }
            })
        })),
        logf: Arc::new(move |line| {
            if let Some(d) = logs.upgrade() {
                d.logf(&line);
            }
        }),
        connected_on_start: false,
    })
}

struct RegisteredProcess {
    process: Arc<dyn Process>,
    entry: String,
}

impl Process for RegisteredProcess {
    fn wait(&self) -> BoxFuture<Exit> {
        let (ended, entry) = (self.process.wait(), self.entry.clone());
        Box::pin(async move {
            let exit = ended.await;
            files::run(move |fs| {
                let _ = procreap::remove_entry(fs, &entry);
            })
            .await;
            exit
        })
    }

    fn kill(&self) -> Result<(), String> {
        self.process.kill()
    }
}

async fn start_process(
    manifest: &Manifest,
    env: BTreeMap<String, String>,
    request: StartRequest,
) -> Result<Arc<dyn Process>, String> {
    let (name, dir, path) = (&manifest.name, &manifest.dir, &manifest.plugin.path);
    let kind = manifest.plugin.kind.as_str();
    let args: Vec<String> = match kind {
        ENTRYPOINT_EXECUTABLE => vec![filepath::join(&[dir, path])],
        ENTRYPOINT_BUN => ["/usr/bin/env", "bun", "run", path]
            .map(String::from)
            .into(),
        _ => {
            let (name, kind) = (quote(name), quote(kind));
            return Err(format!(
                "start plugin {name}: unsupported entrypoint kind {kind}"
            ));
        }
    };
    let mut command = process::command(&args[0]);
    command.args(&args[1..]).current_dir(dir);
    command.env_clear().envs(env);
    let started = start_command(command, request.log).await;
    let process = started.map_err(|err| format!("start {kind} plugin process: {err}"))?;
    let pid = process.pid();
    let registry = plugins::runtime_registry_dir(&beside_socket(""));
    let entry = filepath::join(&[&registry, &format!("{name}-{pid}.json")]);
    let (name, path) = (name.clone(), entry.clone());
    let kept = files::run(move |fs| Entry::new(fs, &name, pid, pid, &args).write(fs, &path)).await;
    Ok(match kept {
        Ok(()) => Arc::new(RegisteredProcess { process, entry }),
        Err(_) => process,
    })
}

#[methods]
impl Daemon {
    pub async fn discover_plugins(&self) -> (Vec<Manifest>, Vec<ManifestIssue>) {
        files::outside(|fs| plugins::discover(fs, &plugin_dir())).await
    }

    fn plugin_starter(self: &Arc<Self>, manifest: &Manifest) -> StartFunc {
        let (d, manifest) = (Arc::downgrade(self), Arc::new(manifest.clone()));
        Arc::new(move |request| {
            let (d, manifest) = (d.upgrade(), manifest.clone());
            Box::pin(async move {
                let d = d.ok_or(STOPPING)?;
                let plugin_data = beside_socket(&format!("plugin-data/{}", manifest.name));
                let mut env = variables(&d.plugin_command_env(&[]).await);
                let own = [
                    ("ATTN_SOCKET_PATH", config::socket_path()),
                    ("ATTN_PLUGIN_NAME", manifest.name.clone()),
                    ("ATTN_PLUGIN_GENERATION", request.generation.to_string()),
                    ("ATTN_PLUGIN_ENTRYPOINT_KIND", manifest.plugin.kind.clone()),
                    ("ATTN_PLUGIN_ROOT", manifest.dir.clone()),
                    ("ATTN_PLUGIN_DATA_ROOT", plugin_data),
                ];
                env.extend(own.map(|(name, value)| (name.to_string(), value)));
                start_process(&manifest, env, request).await
            })
        })
    }

    async fn notify_plugin_parked(&self, name: &str, snapshot: &Snapshot) {
        let detail = snapshot.last_exit.as_ref().map(Exit::to_string);
        let detail = detail.unwrap_or_default();
        let restarts = snapshot.restart_attempt;
        self.logf(&format!(
            "plugin {name} parked after {restarts} restarts without a stable connection: {detail}"
        ));
        let notification = NotificationRecord {
            kind: PLUGIN_PARKED.into(),
            severity: NotificationSeverity::Critical,
            title: format!("Plugin stopped: {name}"),
            body: format!(
                "attn restarted it {restarts} times without it ever staying up, and has stopped trying. Reinstall the plugin, or restart attn, to try again."
            ),
            detail,
            source_kind: "plugin".into(),
            source_id: name.into(),
            ..NotificationRecord::default()
        };
        let now = self.clock.wall();
        let added = self
            .store
            .add_notification(notification, now, NOTIFICATION_CREATED)
            .await;
        match added {
            Ok(_) => self.announce_committed().await,
            Err(err) => self.logf(&format!(
                "notifications: add plugin-parked notification for {name}: {err}"
            )),
        }
    }

    pub async fn reap_stranded_plugin_runtimes(&self) {
        let results = plugins::reap_runtime_processes(&Clock::default(), &beside_socket("")).await;
        if results.is_empty() {
            return;
        }
        let mut counts: HashMap<ReapOutcome, usize> = HashMap::new();
        for result in &results {
            *counts.entry(result.outcome).or_default() += 1;
            if result.outcome == ReapOutcome::Survived || result.path.is_empty() {
                continue;
            }
            let path = result.path.clone();
            let removed = files::run(move |fs| procreap::remove_entry(fs, &path)).await;
            if let Err(err) = removed {
                self.logf(&format!(
                    "plugin runtime reap: retire {}: {err}",
                    result.path
                ));
            }
        }
        let count = |outcome| counts.get(&outcome).copied().unwrap_or_default();
        self.logf(&format!(
            "plugin runtime reap: entries={} terminated={} killed={} already_gone={} unidentified={} survived={} unreadable={}",
            results.len(),
            count(ReapOutcome::Terminated),
            count(ReapOutcome::Killed),
            count(ReapOutcome::AlreadyGone),
            count(ReapOutcome::Unidentified),
            count(ReapOutcome::Survived),
            count(ReapOutcome::Unreadable),
        ));
    }

    /// Gives how many plugins were started.
    pub async fn start_discovered_plugins(self: &Arc<Self>) -> usize {
        self.refresh_declarative_plugins().await;
        let (catalog, issues) = self.discover_plugins().await;
        let disabled = self.disabled_plugins();
        self.logf(&format!(
            "plugin discovery user_dir={} catalog={} issues={}",
            plugin_dir(),
            catalog.len(),
            issues.len()
        ));
        for issue in issues {
            self.logf(&format!("plugin manifest skipped: {issue}"));
        }
        self.arm_plugin_driver_silence_watch_for_every_run().await;
        let mut started = 0;
        for manifest in catalog {
            let name = &manifest.name;
            if disabled.contains(name) || !manifest.has_process() {
                continue;
            }
            let swapped = name.clone();
            let settled =
                files::run(move |fs| plugins::check_no_pending_swap(fs, &plugin_dir(), &swapped));
            if let Err(err) = settled.await {
                self.logf(&format!("plugin {name} could not start: {err}"));
                continue;
            }
            match self.start_installed_plugin(&manifest).await {
                Ok(()) => started += 1,
                Err(err) => self.logf(&format!("plugin {name} failed to start: {err}")),
            }
        }
        started
    }

    pub async fn recover_interrupted_plugin_swaps(&self) {
        let recover = |fs: &files::Fs| plugins::recover_interrupted_swaps(fs, &plugin_dir());
        for issue in files::run(recover).await {
            self.logf(&format!("plugin replacement recovery: {issue}"));
        }
    }

    pub(super) async fn start_installed_plugin(
        self: &Arc<Self>,
        manifest: &Manifest,
    ) -> Result<(), String> {
        if !manifest.has_process() || self.disabled_plugins().contains(&manifest.name) {
            return Ok(());
        }
        let starter = self.plugin_starter(manifest);
        let started = self
            .plugins
            .supervisor()
            .ensure(&manifest.name, starter)
            .await;
        started.map_err(|err| err.to_string())
    }

    pub(super) async fn restart_installed_plugin(
        self: &Arc<Self>,
        manifest: &Manifest,
    ) -> Result<(), String> {
        let name = &manifest.name;
        self.arm_plugin_driver_silence_watch(name).await;
        self.disconnect_plugin(name, &format!("plugin {} is restarting", quote(name)))
            .await;
        let supervisor = self.plugins.supervisor();
        let restarted = supervisor
            .restart(name, self.plugin_starter(manifest))
            .await;
        let generation = restarted.map_err(|err| format!("restart plugin: {err}"))?;
        let connected = supervisor
            .await_connected(self.life.ctx(), name, generation)
            .await;
        connected.map_err(|err| format!("plugin {err}"))?;
        self.await_harnesses_of_active_runs(name).await
    }

    /// Waits until the plugin that just connected drives its running sessions again.
    async fn await_harnesses_of_active_runs(&self, plugin: &str) -> Result<(), String> {
        let agents = self.agents_of_active_runs(plugin).await;
        if agents.is_empty() {
            return Ok(());
        }
        let registry = self.plugins.registry();
        let mut limit = self.clock.new_timer(HARNESS_RETURN_TIMER, START_DEADLINE);
        loop {
            let next = registry.next_change();
            let Some(agent) = registry.unregistered_agent(plugin, &agents) else {
                return Ok(());
            };
            let (named, harness) = (quote(plugin), quote(agent));
            if registry.get(plugin).is_none() {
                return Err(format!(
                    "plugin {named} disconnected before it registered harness {harness}, which has running sessions"
                ));
            }
            tokio::select! {
                () = next => {}
                _ = limit.fired() => {
                    let waited = duration_string(START_DEADLINE);
                    return Err(format!(
                        "plugin {named} connected but did not register harness {harness}, which has running sessions, within {waited}"
                    ));
                }
                () = self.life.done().cancelled() => return Err(STOPPING.into()),
            }
        }
    }

    async fn agents_of_active_runs(&self, plugin: &str) -> Vec<String> {
        let mut agents = BTreeSet::new();
        for run in self.store.agent_driver_runs(plugin).await {
            if let Some(session) = self
                .store
                .across_profiles("plugin driver runs span all profiles")
                .session(&run.session_id)
                .await
            {
                agents.insert(session.agent);
            }
        }
        agents.into_iter().collect()
    }

    /// The environment of a command that runs for a plugin or a module: attn's own, the login shell's over it, and the
    /// extra names over both.
    pub async fn plugin_command_env(&self, extra: &[String]) -> Vec<String> {
        let env = merge_environment(&environ(), &self.latest_login_env().await);
        merge_environment(&env, extra)
    }
}
