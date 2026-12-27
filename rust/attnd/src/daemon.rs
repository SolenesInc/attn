pub(crate) mod features;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use attn_foundation::config;
use attn_foundation::logging::Logger;
use attn_machine::daemonctl::{HarnessListeners, StartupSignal};
use attn_rt::bus::Logf;
use attn_rt::golang::filepath;
use attn_rt::snapshots::Snapshots;
use attn_rt::{Lifetime, clock, files};
use attn_store::Secrets;
use attn_terminals::ptybackend::{WorkerBackend, WorkerBackendConfig};
use parking_lot::Mutex;

use crate::prelude::*;
use attnd_agents::AgentsMethods as _;
use attnd_agents::chat_agents::ChatAgentsMethods as _;
use attnd_api::sessions::app_server_host::HostParts;
use attnd_daemon::features::FeaturesMethods as _;
use attnd_daemon::login_env::LoginEnvMethods as _;
use attnd_daemon::recovery::{DaemonMethods as _, RecoveryMethods as _};
use attnd_daemon::steps::DaemonMethods as _;
use attnd_daemon::{
    DaemonMethods as _, Opened, StartError, acquire_pid_lock, bus, open_log, steps,
};
use attnd_desktops_files::DesktopsFilesMethods as _;
use attnd_machines::MachinesMethods as _;
use attnd_macros::methods;
use attnd_modules::ModulesMethods as _;
use attnd_plugins::PluginsMethods as _;
use attnd_sessions::SessionsMethods as _;
use attnd_sessions::launch::spawn_routing_env;
use attnd_state::agents::Agents;
use attnd_state::agents::chat_agents::ChatAgents;
use attnd_state::asks::Asks;
use attnd_state::conversations::Conversations;
use attnd_state::crew::Crew;
use attnd_state::daemon::{Daemon, login_env, recovery, websocket};
use attnd_state::delegation::Delegation;
use attnd_state::desktops_files::DesktopsFiles;
use attnd_state::machines::Machines;
use attnd_state::modules::Modules;
use attnd_state::monitor::Monitors;
use attnd_state::phones::pairing::Phones;
use attnd_state::plugins::Plugins;
use attnd_state::repositories::Repositories;
use attnd_state::sessions::Sessions;

#[methods]
impl Daemon {
    /// `by_home_unit` when the systemd unit of the home started this process.
    pub async fn start(
        signal: &mut StartupSignal,
        by_home_unit: bool,
        harness_listeners: HarnessListeners,
    ) -> Result<Arc<Daemon>, StartError> {
        let root = PathBuf::from(config::data_dir());
        let log = files::run(move |fs| open_log(fs, &root)).await?;
        let started = Daemon::start_logging_to(log.clone(), by_home_unit, harness_listeners).await;
        match &started {
            Ok(d) => {
                d.started.store(true, Ordering::Release);
                if let Err(err) = signal.ready() {
                    #[expect(
                        clippy::print_stderr,
                        reason = "whoever started it waits for the signal that failed"
                    )]
                    {
                        eprintln!("daemon readiness signal error: {err}");
                    }
                }
                d.logf(&format!("daemon started: {}", d.home_build()));
            }
            Err(err) => {
                log.error(&format!("daemon start failed: {err}"));
                log.flush().await;
            }
        }
        started
    }

    async fn start_logging_to(
        log: Arc<Logger>,
        by_home_unit: bool,
        harness_listeners: HarnessListeners,
    ) -> Result<Arc<Daemon>, StartError> {
        let data_root = PathBuf::from(filepath::dir(&config::socket_path()));
        let (pid_file, pid_path) = acquire_pid_lock(by_home_unit, &log).await?;
        log.info(&format!(
            "Acquired PID lock (PID {}, file {})",
            std::process::id(),
            pid_path.display()
        ));
        let logs = log.clone();
        let logf: Logf = Arc::new(move |message| logs.info(&message));
        let (root, store_logf, run_logf) = (data_root.clone(), logf.clone(), logf.clone());
        let Opened {
            client_token,
            daemon_instance_id,
            store,
            home_name,
            enrollment,
        } = files::run(move |fs| Opened::open(fs, &root, store_logf)).await?;
        log.info(&format!(
            "enrollment: {} (daemon {daemon_instance_id})",
            enrollment.describe()
        ));
        let bus = bus::open(&store, logf.clone()).await;
        let documents = store.documents();
        let hosts = WorkerBackendConfig {
            data_root: data_root.to_string_lossy().into_owned(),
            daemon_instance_id: daemon_instance_id.clone(),
            binary_path: String::new(),
            logf,
            known_agent: |_| false,
        };
        let backend = WorkerBackend::new_shared_host(hosts)
            .await
            .map_err(|err| format!("start the shared PTY host: {err}"))?;
        if let Some(err) = backend.shared_candidate_error()
            && !backend.shared_artifact_ready()
        {
            log.info(&format!(
                "shared PTY host unavailable: {err}; new terminals cannot start"
            ));
        }
        log.info("using PTY backend: shared");
        let life = Lifetime::near(store.database());
        let transports = Lifetime::near(store.database());
        let ws_port = files::run(config::ws_port).await;
        let root = data_root.to_string_lossy().into_owned();
        let data_dir = root.clone();
        let routing_env = files::run(move |fs| spawn_routing_env(fs, &root)).await;
        let mut features = features::all();
        let d = Arc::new_cyclic(|d| Daemon {
            desktops_files: DesktopsFiles::new(
                d.clone(),
                &data_root,
                clock::process(),
                store.clone(),
            ),
            modules: Modules::new(d, &data_root, clock::process()),
            plugins: Plugins::new(d, clock::process(), &store),
            catalog: features
                .layer(d)
                .unwrap_or_else(|problems| panic!("{problems}")),
            features,
            home: Default::default(),
            role: Default::default(),
            enrollment: Mutex::new(enrollment),
            jobs: Default::default(),
            pin_episodes: Default::default(),
            warnings: Default::default(),
            data_root,
            data_dir: config::data_dir().into(),
            clock: clock::process(),
            life: life.clone(),
            secrets: Secrets::new(store.clone(), &daemon_instance_id),
            store,
            home_name,
            bus,
            documents,
            open_documents: Default::default(),
            listeners: Default::default(),
            backend,
            client_token,
            daemon_instance_id,
            started_at: clock::process().wall(),
            ws_port,
            http_address: OnceLock::new(),
            harness_listeners,
            debug_logging: log.debug_enabled(),
            hub: websocket::WsHub::default(),
            terminals: Default::default(),
            sessions: Sessions::new(HostParts {
                daemon: d.clone(),
                life: life.clone(),
                clock: clock::process(),
                log: log.clone(),
                data_dir: data_dir.clone(),
                socket: config::socket_path(),
                routing_env,
                registered: Arc::default(),
            }),
            monitors: Monitors::default(),
            asks: Asks::default(),
            conversations: Conversations::default(),
            phones: Phones::default(),
            crew: Crew::default(),
            chats: ChatAgents::new(life.clone(), clock::process()),
            repositories: Repositories::default(),
            delegation: Delegation::default(),
            login_env: login_env::LoginEnv::new(life.clone(), run_logf),
            run: OnceLock::new(),
            last_backup_at: Mutex::default(),
            agents: Agents::new(d.clone()),
            machines: Machines::new(&clock::process()),
            garden: Default::default(),
            snapshots: Snapshots::new(life),
            recovery: Mutex::new(recovery::Recovery::pending()),
            transports,
            unserved_socket: Mutex::default(),
            started: AtomicBool::new(false),
            log,
            pid_file,
        });
        let home = match d.run_start_steps().await {
            Ok(home) => home,
            Err(err) => {
                d.remove_unserved_socket().await;
                d.release_pid_lock();
                return Err(err.into());
            }
        };
        let (recovering, recovered) = (d.clone(), home.clone());
        d.go_held("startupRecovery", |_| async move {
            recovering.startup_recovery(recovered).await
        });
        if let Err(err) = d.run_steps(steps::AFTER_START, home.as_ref()).await {
            d.release_pid_lock();
            return Err(err.into());
        }
        Ok(d)
    }
}
