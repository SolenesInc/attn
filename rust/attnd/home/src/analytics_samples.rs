//! A look at the daemon's size and the memory of attn's processes, every twenty minutes.

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Duration;

use attn_garden::garden::COLLECTION_SEEDS;
use attn_machine::analytics::Stream;
use attn_machine::diag;
use attn_machine::diag::{
    ProcessSample, ROLE_APP, ROLE_DAEMON, ROLE_PTY_HOST, RoleMemories, RoleMemory, read_process,
};
use attn_machine::jobs::{Failure, HandlerConfig, Job};
use attn_protocol::go_values::CLIENT_KIND_NATIVE_APP;
use attn_protocol::{AppPerformance, AppPerformanceRequestMessage, AppPerformanceResultMessage};
use attn_rt::docstore::DocError;
use attn_rt::receive::From;
use attn_rt::{CancelCtx, files, golang};
use serde::Serialize;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};
use attnd_state::daemon::websocket::{Outbound, WsClient};

const SAMPLE: &str = "analytics_sample";

// Go's own numbers, unmeasured there too.
const SAMPLE_EVERY: Duration = Duration::from_secs(20 * 60);

const SAMPLE_TIMEOUT: Duration = Duration::from_secs(60);

const APP_REPLY_TIMEOUT: Duration = Duration::from_secs(10);

const NATIVE_SHELL: &str = "native";

/// What the job has to say: Go's nil.
const NOTHING: &str = "null";

pub fn register(f: &mut Features) {
    f.cron(
        SAMPLE,
        Runs::Everywhere,
        |_| Some(SAMPLE_EVERY),
        HandlerConfig {
            timeout: SAMPLE_TIMEOUT,
            ..HandlerConfig::default()
        },
        Daemon::sample_analytics,
    );
}

#[derive(Serialize)]
struct Sample {
    #[serde(flatten)]
    process: ProcessSample,
    database_bytes: i64,
    bus_retained_facts: i64,
    connected_clients: usize,
    workload: Workload,
    processes: Vec<RoleMemory>,
}

#[derive(Default, Serialize)]
pub struct Workload {
    sessions: usize,
    agents: usize,
    terminals: usize,
    panes_drawn: usize,
    desktops: i64,
    seeds: i64,
}

#[derive(Default)]
struct ConnectedApps {
    processes: Vec<(i32, Arc<WsClient>)>,
    drawn: HashSet<String>,
}

#[methods]
impl Daemon {
    async fn sample_analytics(self: Arc<Self>, ctx: CancelCtx, _: Job) -> Result<String, Failure> {
        if !self.analytics_enabled() {
            return Ok(NOTHING.into());
        }
        let process = diag::sample().await;
        let connected_clients = self.hub.client_count();
        let database_bytes = self.store.database_bytes().await;
        let database_bytes =
            database_bytes.map_err(|err| format!("sampling the database size: {err}"))?;
        let bounds = self.bus.log().bounds().await;
        let (earliest, head) = bounds.map_err(|err| format!("sampling the bus size: {err}"))?;
        let apps = self.connected_apps();
        let workload = self.sample_workload(&apps).await?;
        let mut processes = self.sample_process_memory(&ctx, &apps).await;
        for process in &mut processes {
            if process.role == ROLE_APP && process.shell == NATIVE_SHELL {
                process.performance = self.native_app_performance(&apps).await;
            }
        }
        let sample = Sample {
            process,
            database_bytes,
            bus_retained_facts: if head > 0 { head - earliest + 1 } else { 0 },
            connected_clients,
            workload,
            processes,
        };
        let run = self.run.get().map(|run| run.this.id.clone());
        let (run, now) = (run.unwrap_or_default(), self.clock.wall());
        self.append_analytics_at(Stream::SAMPLE, "process", &run, now, &sample)
            .await?;
        Ok(NOTHING.into())
    }

    fn connected_apps(&self) -> ConnectedApps {
        let mut apps = ConnectedApps::default();
        #[expect(
            clippy::disallowed_methods,
            reason = "it counts the apps for the home's own measurements"
        )]
        let clients = self.hub.clients();
        for client in clients {
            let pid = {
                let identity = client.identity.lock();
                if identity.kind != CLIENT_KIND_NATIVE_APP {
                    continue;
                }
                identity.pid
            };
            apps.drawn.extend(client.attached.lock().keys().cloned());
            if pid > 0 && apps.processes.iter().all(|(seen, _)| *seen != pid) {
                apps.processes.push((pid, client));
            }
        }
        apps
    }

    async fn native_app_performance(&self, apps: &ConnectedApps) -> Option<AppPerformance> {
        let (_, app) = apps.processes.iter().find(|(_, app)| app.is_trusted())?;
        let send = |request_id: &str| {
            let request = AppPerformanceRequestMessage {
                request_id: request_id.into(),
                ..AppPerformanceRequestMessage::new()
            };
            golang::json(&request)
                .is_ok_and(|request| self.send_outbound(app, Outbound::Text(request)))
        };
        let asked = &self.home.analytics.performance;
        asked.ask(app, APP_REPLY_TIMEOUT, send, None, None).await
    }

    pub(super) async fn app_performance_result(
        self: Arc<Self>,
        from: From<Self>,
        m: AppPerformanceResultMessage,
    ) {
        if !from.client.is_trusted() {
            let refusal = "trusted app required";
            return self.send_command_error(&from.client, "app_performance_result", refusal);
        }
        let asked = &self.home.analytics.performance;
        asked.answer(&from.client, &m.request_id, Some(m.performance));
    }

    async fn sample_workload(&self, apps: &ConnectedApps) -> Result<Workload, String> {
        let sessions = self
            .store
            .across_profiles("workload sampler counts sessions across all profiles")
            .sessions("")
            .await;
        let agents = sessions.iter().filter(|session| session.agent != "shell");
        let desktops = self.store.count_desktops().await;
        let desktops = desktops.map_err(|err| format!("sampling the desktops: {err}"))?;
        let seeds = match self.garden_collection(COLLECTION_SEEDS).await {
            Ok(seeds) => self.store.documents().count(&seeds).await,
            Err(DocError::Undeclared { .. }) => Ok(0),
            Err(err) => return Err(format!("sampling the garden size: {err}")),
        };
        let seeds = seeds.map_err(|err| format!("sampling the garden size: {err}"))?;
        Ok(Workload {
            sessions: sessions.len(),
            agents: agents.count(),
            terminals: self.backend.terminal_ids().len(),
            panes_drawn: apps.drawn.len(),
            desktops,
            seeds,
        })
    }

    async fn sample_process_memory(
        &self,
        ctx: &CancelCtx,
        apps: &ConnectedApps,
    ) -> Vec<RoleMemory> {
        let hosts: BTreeSet<i32> = self.backend.worker_pids().into_values().collect();
        let apps: Vec<i32> = apps.processes.iter().map(|(pid, _)| *pid).collect();
        let mut roles = files::run(move |fs| {
            let mut roles = RoleMemories::default();
            let own = i32::try_from(std::process::id()).unwrap_or_default();
            if let Some(own) = read_process(fs, own) {
                roles.add(ROLE_DAEMON, &own);
            }
            for host in hosts.into_iter().filter_map(|pid| read_process(fs, pid)) {
                roles.add(ROLE_PTY_HOST, &host);
            }
            for app in apps {
                if let Some(process) = read_process(fs, app) {
                    roles.add_app(NATIVE_SHELL, &process);
                }
                roles.add_webkit_processes(fs, app);
                roles.add_chromium_helpers(fs, app);
            }
            roles
        })
        .await;
        if let Err(err) = roles.split_web_content(ctx).await {
            self.logf(&format!("analytics: splitting WebContent memory: {err}"));
        }
        roles.sorted()
    }
}
