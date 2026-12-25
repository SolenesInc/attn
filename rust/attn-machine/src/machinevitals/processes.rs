use std::collections::HashMap;
use std::ffi::CStr;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, Clock, files, golang};
use parking_lot::Mutex;

use super::{COLD_WINDOW, system, usable_age};

#[derive(Clone, Debug, PartialEq)]
pub struct Process {
    pub pid: i32,
    pub parent: i32,
    pub started: SystemTime,
    pub name: String,
    pub command: String,
    pub user: String,
    pub cpu_cores: f64,
    pub memory: u64,
    /// The system tells no CPU or memory of it.
    pub unreadable: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ProcessTable {
    pub processes: Vec<Process>,
    pub window: Duration,
}

pub const PROCESS_WINDOW_TIMER: &str = "machine-processes-window";

/// A process id that is used again has another start.
type ProcessKey = (i32, SystemTime);

pub(super) struct Sample {
    pub process: Process,
    pub cpu: Duration,
}

impl Sample {
    fn key(&self) -> ProcessKey {
        (self.process.pid, self.process.started)
    }
}

struct Pass {
    /// On the monotonic clock.
    at: Duration,
    cpu: HashMap<ProcessKey, Duration>,
}

#[derive(Default)]
struct Measured {
    base: Option<Pass>,
    busy: HashMap<ProcessKey, f64>,
    window: Duration,
}

/// Reads the process table. Between requests it keeps each process's CPU time from the pass that began the current window,
/// and the busy cores the last window measured. It has no task and no timer of its own, so it samples only inside read.
// Receipt (s-zgpzmf, 2026-12-05): one request costs Go's daemon 8 ms of CPU on oma (589 /proc entries) and 18 ms on the MacBook
// Air (736 processes), so a request every 2 s uses under 1% of a core.
pub struct Processes {
    clock: Clock,
    users: Arc<Mutex<UserNames>>,
    measured: tokio::sync::Mutex<Measured>,
}

impl Processes {
    pub fn new(clock: Clock) -> Processes {
        Processes {
            clock,
            users: Arc::default(),
            measured: tokio::sync::Mutex::default(),
        }
    }

    /// Requests take turns, so one that comes while another measures a window uses what that one measured.
    pub async fn read(&self, ctx: &CancelCtx) -> Result<ProcessTable, String> {
        let mut measured = self.measured.lock().await;
        let (mut samples, mut pass) = self.pass().await?;
        let since = measured.base.as_ref().map(|base| base.at);
        match usable_age(since, pass.at) {
            None => {
                measured.base = Some(pass);
                let mut window = self.clock.new_timer(PROCESS_WINDOW_TIMER, COLD_WINDOW);
                ctx.wait(window.fired())
                    .await
                    .map_err(|ended| ended.to_string())?;
                (samples, pass) = self.pass().await?;
                measured.close(pass);
            }
            Some(age) if age >= COLD_WINDOW => measured.close(pass),
            Some(_) => {}
        }
        let busy = |sample: &Sample| measured.busy.get(&sample.key()).copied();
        let processes = samples
            .into_iter()
            .map(|sample| Process {
                cpu_cores: busy(&sample).unwrap_or_default(),
                ..sample.process
            })
            .collect();
        Ok(ProcessTable {
            processes,
            window: measured.window,
        })
    }

    async fn pass(&self) -> Result<(Vec<Sample>, Pass), String> {
        let users = self.users.clone();
        let samples = files::run(move |fs| system::processes(fs, &mut users.lock())).await?;
        let cpu = samples.iter().map(|s| (s.key(), s.cpu)).collect();
        let at = self.clock.monotonic();
        Ok((samples, Pass { at, cpu }))
    }
}

impl Measured {
    fn close(&mut self, pass: Pass) {
        let base = self.base.take();
        let since = base.as_ref().map(|base| pass.at.saturating_sub(base.at));
        self.window = since.unwrap_or_default();
        self.busy.clear();
        if let Some(base) = base
            && !self.window.is_zero()
        {
            for (key, cpu) in &pass.cpu {
                let before = base.cpu.get(key).copied().unwrap_or_default();
                let used = cpu.saturating_sub(before).as_nanos() as f64;
                self.busy.insert(*key, used / self.window.as_nanos() as f64);
            }
        }
        self.base = Some(pass);
    }
}

/// Signals the process only while it is the one that started then, because its number may belong to another by now.
pub async fn signal(pid: i32, started: SystemTime, signal: i32) -> Result<(), String> {
    files::run(move |fs| {
        let now = system::started_at(fs, pid).map_err(|err| format!("no process {pid}: {err}"))?;
        if now != started {
            return Err(format!(
                "process {pid} started at {}, not {}; it is another process",
                golang::rfc3339_nano(now),
                golang::rfc3339_nano(started)
            ));
        }
        crate::procreap::kill(pid, signal).map_err(|err| os_error(&err))
    })
    .await
}

/// Keeps each user id's name for the sampler's life.
// On macOS each lookup asks opendirectoryd, which cost a pass of 729 processes run by 40 users 6 ms (s-zgpzmf, MacBook Air,
// 2026-12-05).
#[derive(Default)]
pub(super) struct UserNames(HashMap<u32, String>);

impl UserNames {
    pub fn of(&mut self, uid: u32) -> String {
        let named = || user_name(uid).unwrap_or_else(|| uid.to_string());
        self.0.entry(uid).or_insert_with(named).clone()
    }
}

pub fn user_name(uid: u32) -> Option<String> {
    let mut words = vec![0; 1 << 10];
    loop {
        let mut user: libc::passwd = unsafe { std::mem::zeroed() };
        let mut found = std::ptr::null_mut();
        let failed = unsafe {
            libc::getpwuid_r(
                uid,
                &raw mut user,
                words.as_mut_ptr(),
                words.len(),
                &raw mut found,
            )
        };
        match failed {
            libc::ERANGE => words.resize(words.len() * 2, 0),
            0 if !found.is_null() => {
                let name = unsafe { CStr::from_ptr(user.pw_name) };
                return Some(name.to_string_lossy().into_owned());
            }
            _ => return None,
        }
    }
}
