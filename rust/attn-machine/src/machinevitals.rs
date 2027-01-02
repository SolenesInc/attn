//! How loaded this machine is, what runs on it, and which files its processes hold.

#[cfg(target_os = "macos")]
mod darwin;
#[cfg(target_os = "linux")]
mod linux;
mod paths;
mod processes;

#[cfg(target_os = "macos")]
use darwin as system;
#[cfg(target_os = "linux")]
use linux as system;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::config;
use attn_rt::files;
use attn_rt::golang::{filepath, zero_if_null};
use attn_rt::{CancelCtx, Clock, CtxError, pausepoint};
use parking_lot::Mutex;
use serde::{Deserialize, Deserializer};
use tokio::sync::{Semaphore, oneshot};

#[cfg(target_os = "linux")]
pub(crate) use linux::{is_running, parents};
pub use paths::{ProcessPaths, read_process_command, read_process_paths};
pub use processes::{PROCESS_WINDOW_TIMER, Process, ProcessTable, Processes, signal, user_name};
pub(crate) use system::unshared_memory;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Capacity {
    pub cores: i64,
    pub memory: u64,
    #[serde(rename = "OS")]
    pub os: String,
    pub arch: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Pressure {
    #[serde(rename = "CPU")]
    pub cpu: Option<f64>,
    pub memory: Option<f64>,
    #[serde(rename = "IO")]
    pub io: Option<f64>,
    #[serde(deserialize_with = "none_if_empty")]
    pub memory_level: Option<MemoryLevel>,
}

fn none_if_empty<'de, D: Deserializer<'de>>(from: D) -> Result<Option<MemoryLevel>, D::Error> {
    Ok(match String::deserialize(from)?.as_str() {
        "" => None,
        "warn" => Some(MemoryLevel::Warn),
        "critical" => Some(MemoryLevel::Critical),
        _ => Some(MemoryLevel::Normal),
    })
}

/// What macOS says of its memory. Linux tells how long work waited for it instead.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryLevel {
    Normal,
    Warn,
    Critical,
}

impl MemoryLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            MemoryLevel::Normal => "normal",
            MemoryLevel::Warn => "warn",
            MemoryLevel::Critical => "critical",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Disk {
    pub path: String,
    #[serde(deserialize_with = "zero_if_null")]
    pub folders: Vec<String>,
    pub free: u64,
    pub total: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct Vitals {
    pub capacity: Capacity,
    pub busy_cores: f64,
    #[serde(deserialize_with = "nanoseconds")]
    pub window: Duration,
    pub load1: f64,
    pub memory_available: u64,
    pub pressure: Pressure,
    #[serde(deserialize_with = "zero_if_null")]
    pub disks: Vec<Disk>,
}

fn nanoseconds<'de, D: Deserializer<'de>>(from: D) -> Result<Duration, D::Error> {
    u64::deserialize(from).map(Duration::from_nanos)
}

#[derive(Clone, Copy, Default)]
struct CpuTicks {
    busy: u64,
    total: u64,
}

/// Holds, as JSON, the vitals of a machine that a daemon reads in place of the one it runs on, so a test decides the
/// health of its machines whatever the load of the computer running it.
pub const ENV_VITALS: &str = "ATTN_TEST_MACHINE_VITALS";

#[derive(Clone)]
enum Machine {
    This,
    Described(Arc<Vitals>),
}

impl Machine {
    fn here() -> Machine {
        let given = config::env(ENV_VITALS);
        if given.is_empty() {
            return Machine::This;
        }
        let described =
            serde_json::from_str(&given).unwrap_or_else(|err| panic!("{ENV_VITALS}: {err}"));
        Machine::Described(Arc::new(described))
    }

    async fn cpu(&self) -> Result<CpuTicks, String> {
        match self {
            Machine::This => files::run(system::cpu).await,
            Machine::Described(_) => Ok(CpuTicks::default()),
        }
    }

    async fn system(&self) -> Result<Vitals, String> {
        match self {
            Machine::This => files::run(system::vitals).await,
            Machine::Described(vitals) => Ok(Vitals::clone(vitals)),
        }
    }

    fn disks(&self, folders: &[String]) -> Vec<Disk> {
        match self {
            Machine::This => mounted(folders),
            Machine::Described(vitals) => described_disks(&vitals.disks, folders),
        }
    }
}

/// Puts each folder on the described disk whose path holds it most closely, as the filesystem would, and leaves out a
/// folder that no described disk holds.
fn described_disks(disks: &[Disk], folders: &[String]) -> Vec<Disk> {
    let mut out = disks.to_vec();
    for folder in folders {
        let holds = |disk: &Disk| {
            let within = filepath::rel(&disk.path, folder);
            within.is_ok_and(|within| within != ".." && !within.starts_with("../"))
        };
        let mut closest: Option<&mut Disk> = None;
        for disk in out.iter_mut().filter(|disk| holds(disk)) {
            if closest
                .as_ref()
                .is_none_or(|held| disk.path.len() > held.path.len())
            {
                closest = Some(disk);
            }
        }
        if let Some(disk) = closest
            && !disk.folders.contains(folder)
        {
            disk.folders.push(folder.clone());
        }
    }
    out
}

/// The volume of each folder, once. A volume that does not answer holds the thread that asks.
fn mounted(folders: &[String]) -> Vec<Disk> {
    let mut out: Vec<Disk> = Vec::new();
    let mut seen: HashMap<[i32; 2], usize> = HashMap::new();
    for folder in folders.iter().filter(|folder| !folder.is_empty()) {
        let Ok(path) = std::ffi::CString::new(folder.as_str()) else {
            continue;
        };
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statfs(path.as_ptr(), &raw mut st) } != 0 {
            continue;
        }
        let volume = unsafe { std::mem::transmute::<libc::fsid_t, [i32; 2]>(st.f_fsid) };
        if let Some(at) = seen.get(&volume) {
            out[*at].folders.push(folder.clone());
            continue;
        }
        seen.insert(volume, out.len());
        let size = st.f_bsize as u64;
        out.push(Disk {
            path: folder.clone(),
            folders: vec![folder.clone()],
            free: st.f_bavail * size,
            total: st.f_blocks * size,
        });
    }
    out
}

#[derive(Clone, Copy)]
struct Counters {
    ticks: CpuTicks,
    /// On the monotonic clock.
    at: Duration,
}

/// How long a request with no recent CPU counters measures busy cores before it answers.
// Receipt (s-m84x4m, 2026-12-05): under one steady busy core on oma, 20 reads per window gave p10-p90 of 0.80-1.18 cores
// at 50 ms, 0.92-1.08 at 250 ms and 0.97-1.12 at 1 s; past 250 ms only the wait grows.
pub const COLD_WINDOW: Duration = Duration::from_millis(250);

// The Machines button asks every 10 s (D10 of s-q3a6rm), so a watched machine's counters are at most about 10 s old; older
// ones cover a span nobody watched.
const STALEST_COUNTERS: Duration = Duration::from_secs(20);

pub const WINDOW_TIMER: &str = "machine-vitals-window";

const DISKS_READING: &str = "machine-vitals-disks-reading";

fn usable_age(since: Option<Duration>, now: Duration) -> Option<Duration> {
    let age = now.checked_sub(since?)?;
    (age <= STALEST_COUNTERS).then_some(age)
}

pub struct Sampler {
    clock: Clock,
    machine: Machine,
    last: Mutex<Option<Counters>>,
    disk_slot: Arc<Semaphore>,
}

impl Sampler {
    pub fn new(clock: Clock) -> Sampler {
        Sampler {
            clock,
            machine: Machine::here(),
            last: Mutex::default(),
            disk_slot: Arc::new(Semaphore::new(1)),
        }
    }

    pub async fn memory(&self) -> Result<u64, String> {
        Ok(self.machine.system().await?.capacity.memory)
    }

    /// Asked for at once, the busy cores cover only the time since the last request.
    pub async fn read(
        &self,
        ctx: &CancelCtx,
        folders: &[String],
        at_once: bool,
    ) -> Result<Vitals, String> {
        if let Some(ended) = ctx.err() {
            return Err(ended.to_string());
        }
        let (start, wait) = self.start().await?;
        if !wait.is_zero() && !at_once {
            let mut window = self.clock.new_timer(WINDOW_TIMER, wait);
            ctx.wait(window.fired())
                .await
                .map_err(|ended| ended.to_string())?;
        }
        let end = Counters {
            ticks: self.machine.cpu().await?,
            at: self.clock.monotonic(),
        };
        self.keep(end);
        let mut v = self.machine.system().await?;
        v.capacity.os = crate::GO_OS.into();
        v.capacity.arch = crate::GO_ARCH.into();
        v.window = end.at.saturating_sub(start.at);
        if end.ticks.total > start.ticks.total {
            let total = end.ticks.total - start.ticks.total;
            let busy = end.ticks.busy.wrapping_sub(start.ticks.busy);
            v.busy_cores = v.capacity.cores as f64 * busy as f64 / total as f64;
        }
        v.disks = self
            .read_disks(ctx, folders)
            .await
            .map_err(|ended| ended.to_string())?;
        Ok(v)
    }

    async fn start(&self) -> Result<(Counters, Duration), String> {
        let last = *self.last.lock();
        let now = self.clock.monotonic();
        if let Some(last) = last
            && let Some(age) = usable_age(Some(last.at), now)
        {
            return Ok((last, COLD_WINDOW.saturating_sub(age)));
        }
        let ticks = self.machine.cpu().await?;
        Ok((Counters { ticks, at: now }, COLD_WINDOW))
    }

    fn keep(&self, counters: Counters) {
        let mut last = self.last.lock();
        if last.is_none_or(|last| counters.at > last.at) {
            *last = Some(counters);
        }
    }

    /// A volume that hangs keeps one thread and the slot. Requests after it wait for the slot until they are given up.
    async fn read_disks(&self, ctx: &CancelCtx, folders: &[String]) -> Result<Vec<Disk>, CtxError> {
        if folders.is_empty() {
            return Ok(Vec::new());
        }
        let slot = ctx.wait(self.disk_slot.clone().acquire_owned()).await?;
        if let Some(ended) = ctx.err() {
            return Err(ended);
        }
        let (machine, folders) = (self.machine.clone(), folders.to_vec());
        let (answer, reading) = oneshot::channel();
        #[expect(
            clippy::disallowed_methods,
            reason = "statvfs runs on a bounded thread so a hung mount cannot stall the runtime"
        )]
        std::thread::Builder::new()
            .name("machine-disks".into())
            .spawn(move || {
                pausepoint::at_blocking(DISKS_READING);
                let disks = machine.disks(&folders);
                drop(slot);
                let _ = answer.send(disks);
            })
            .unwrap_or_else(|err| panic!("start the thread that reads the disks: {err}"));
        let disks = ctx.wait(reading).await?;
        Ok(disks.unwrap_or_default())
    }
}
