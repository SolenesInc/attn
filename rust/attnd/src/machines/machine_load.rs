//! The last hour of a machine's load, whole and per owner.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_foundation::setting::MACHINES_ENABLED;
use attn_machine::diag::cpu_time;
use attn_machine::machine_processes::{arrange, attn_owner, is_attn};
use attn_machine::machinevitals::{Processes, Sampler, Vitals};
use attn_protocol::{
    MachineLoad, MachineLoadMessage, MachineLoadResultMessage, MachineOwnerLoad,
    MachineProcessOwner, MachineProcesses, MachineProcessesMessage,
};
use attn_rt::receive::{Beside, From, PartError, Recovery, Rules, everyone};
use attn_rt::{CancelCtx, Clock};
use parking_lot::Mutex;

use crate::daemon::{Daemon, Features, FreedMemory};

const LOAD_TIMER: &str = "machine-load";

// Victor's choice on ask a-1y42sr. A reading costs its daemon 19 ms of CPU on the MacBook Air (1,273 processes), 23 ms on
// oma (422) and 26 ms on ai-sandbox (399), about 0.2% of one core (s-6gfarz, 2026-12-25, measured on the Go daemon).
const LOAD_EVERY: Duration = Duration::from_secs(10);

// An hour of readings, the last hour Victor chose on ask a-34ptar.
const LOAD_KEPT: usize = 360;

const MEGABYTE: u64 = 1_000_000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
struct LoadOwner {
    kind: String,
    id: String,
}

struct OwnedLoad {
    owner: LoadOwner,
    cores: f32,
    memory_mb: i32,
}

struct Reading {
    at: i64,
    cores: f32,
    memory_mb: i32,
    owners: Vec<OwnedLoad>,
}

struct NamedOwner {
    name: String,
    last: i64,
}

#[derive(Default)]
struct Kept {
    readings: Vec<Reading>,
    names: HashMap<LoadOwner, NamedOwner>,
}

pub struct Load {
    vitals: Sampler,
    processes: Processes,
    kept: Mutex<Kept>,
}

impl Load {
    pub fn new(clock: &Clock) -> Load {
        Load {
            vitals: Sampler::new(clock.clone()),
            processes: Processes::new(clock.clone()),
            kept: Mutex::default(),
        }
    }
}

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::machine_load,
        Beside,
        everyone("the handler hides what belongs to other profiles"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
    f.commands.machine(true, Daemon::load_here);
}

impl Daemon {
    pub async fn run_machine_load_loop(&self) {
        let freed = &Mutex::new(FreedMemory::default());
        self.record_machine_load().await;
        self.every(LOAD_TIMER, LOAD_EVERY, || async move {
            self.record_machine_load().await;
            freed.lock().hand_back_after_work(cpu_time());
        })
        .await;
    }

    async fn record_machine_load(&self) {
        let load = &self.machines.load;
        if !self.on(&MACHINES_ENABLED) {
            *load.kept.lock() = Kept::default();
            return;
        }
        let ctx = self.life.ctx();
        let vitals = match load.vitals.read(ctx, &[], false).await {
            Ok(vitals) => vitals,
            Err(err) => return self.logf(&format!("machine load: vitals: {err}")),
        };
        let table = match load.processes.read(ctx).await {
            Ok(table) => table,
            Err(err) => return self.logf(&format!("machine load: processes: {err}")),
        };
        let all = MachineProcessesMessage {
            limit: table.processes.len() as i64,
            ..MachineProcessesMessage::new()
        };
        let processes = arrange(&table, &self.process_roots(ctx, "").await, &all);
        load.kept
            .lock()
            .add(unix_millis(self.clock.now()), &vitals, processes);
    }

    async fn load_here(
        self: Arc<Self>,
        _: CancelCtx,
        m: MachineLoadMessage,
    ) -> Result<MachineLoad, PartError> {
        let load = self
            .machines
            .load
            .kept
            .lock()
            .since(m.since_ms.unwrap_or_default());
        Ok(MachineLoad {
            now_ms: unix_millis(self.clock.now()),
            ..load
        })
    }

    async fn machine_load(self: Arc<Self>, from: From<Self>, m: MachineLoadMessage) {
        let mut answer = MachineLoadResultMessage {
            request_id: m.request_id.clone().unwrap_or_default(),
            ..MachineLoadResultMessage::new()
        };
        match self.read_load(m, &from.client.selected_profile()).await {
            Ok(load) => (answer.success, answer.load) = (true, Some(load)),
            Err(err) => answer.error = Some(err.to_string()),
        }
        self.send_to_client(&from.client, &answer);
    }

    async fn read_load(
        self: &Arc<Self>,
        m: MachineLoadMessage,
        profile: &str,
    ) -> Result<MachineLoad, PartError> {
        if !self.on(&MACHINES_ENABLED) {
            return Err(MACHINES_ENABLED.refusal().into());
        }
        let load: MachineLoad = self.call_machine(self.life.ctx(), m).await?;
        let mut foreign = Vec::with_capacity(load.owners.len());
        for owned in &load.owners {
            foreign.push(self.is_foreign(owned.owner.as_ref(), profile).await);
        }
        Ok(redact(load, &foreign))
    }
}

impl Kept {
    fn add(&mut self, at: i64, vitals: &Vitals, processes: MachineProcesses) {
        let memory = vitals.capacity.memory;
        let used = memory - vitals.memory_available.min(memory);
        let mut owners = Vec::with_capacity(processes.groups.len());
        for group in processes.groups {
            let owner = group.owner.as_ref().map(LoadOwner::of).unwrap_or_default();
            owners.push(OwnedLoad {
                owner: owner.clone(),
                cores: group.cpu_cores as f32,
                memory_mb: (group.memory / MEGABYTE as i64) as i32,
            });
            if let Some(MachineProcessOwner { name, .. }) = group.owner {
                self.names.insert(owner, NamedOwner { name, last: at });
            }
        }
        if self.readings.len() == LOAD_KEPT {
            self.readings.remove(0);
        }
        self.readings.push(Reading {
            at,
            cores: vitals.busy_cores as f32,
            memory_mb: (used / MEGABYTE) as i32,
            owners,
        });
        let oldest = self.readings[0].at;
        self.names.retain(|_, named| named.last >= oldest);
    }

    fn since(&self, after: i64) -> MachineLoad {
        let from = self.readings.partition_point(|reading| reading.at <= after);
        let readings = &self.readings[from..];
        let mut out = MachineLoad::default();
        let mut at: HashMap<&LoadOwner, usize> = HashMap::new();
        for (i, reading) in readings.iter().enumerate() {
            out.at_ms.push(reading.at);
            out.cpu_cores.push(hundredths(reading.cores.into()));
            out.memory_mb.push(reading.memory_mb.into());
            for owned in &reading.owners {
                let index = *at.entry(&owned.owner).or_insert_with(|| {
                    out.owners.push(MachineOwnerLoad {
                        owner: self.wire_owner(&owned.owner),
                        cpu_cores: vec![0.0; readings.len()],
                        memory_mb: vec![0; readings.len()],
                    });
                    out.owners.len() - 1
                });
                let load = &mut out.owners[index];
                load.cpu_cores[i] = hundredths(load.cpu_cores[i] + f64::from(owned.cores));
                load.memory_mb[i] += i64::from(owned.memory_mb);
            }
        }
        out
    }

    fn wire_owner(&self, owner: &LoadOwner) -> Option<MachineProcessOwner> {
        if owner.kind.is_empty() {
            return None;
        }
        Some(MachineProcessOwner {
            kind: owner.kind.clone(),
            id: Some(owner.id.clone()).filter(|id| !id.is_empty()),
            name: self
                .names
                .get(owner)
                .map(|named| named.name.clone())
                .unwrap_or_default(),
        })
    }
}

impl LoadOwner {
    fn of(owner: &MachineProcessOwner) -> LoadOwner {
        LoadOwner {
            kind: owner.kind.clone(),
            id: owner.id.clone().unwrap_or_default(),
        }
    }
}

/// What a profile may see of a machine's load. `foreign` says of each owner whether it belongs to another profile.
fn redact(load: MachineLoad, foreign: &[bool]) -> MachineLoad {
    let mut owners: Vec<MachineOwnerLoad> = Vec::with_capacity(load.owners.len());
    let mut attn: Option<usize> = None;
    for (mut owned, &foreign) in load.owners.into_iter().zip(foreign) {
        if foreign || is_attn(owned.owner.as_ref()) {
            if let Some(at) = attn {
                let into = &mut owners[at];
                for (i, cores) in owned.cpu_cores.iter().enumerate() {
                    into.cpu_cores[i] = hundredths(into.cpu_cores[i] + cores);
                    into.memory_mb[i] += owned.memory_mb[i];
                }
                continue;
            }
            attn = Some(owners.len());
            owned.owner = Some((*attn_owner()).clone());
        }
        owners.push(owned);
    }
    let total = |owned: &MachineOwnerLoad| owned.cpu_cores.iter().sum::<f64>();
    owners.sort_by(|a, b| total(b).partial_cmp(&total(a)).unwrap_or(Ordering::Equal));
    MachineLoad { owners, ..load }
}

fn hundredths(cores: f64) -> f64 {
    (cores * 100.0).round() / 100.0
}

fn unix_millis(at: SystemTime) -> i64 {
    let since = at.duration_since(UNIX_EPOCH).unwrap_or_default();
    since.as_millis() as i64
}
