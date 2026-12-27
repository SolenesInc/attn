//! The one health word that every consumer of a machine reading shows (D8 of s-q3a6rm).

use attn_protocol::{MachineHealth, MachineVitals};

// Receipt (s-m84x4m, 2026-12-05): idle, 1.2-1.9 of 24 cores on oma and p95 4.4 of 10 on the Mac; a cold build of attn, p50
// 11.3 of 12 on attn-linux and 9.4 of 10 on the Mac.
pub const BUSY_SHARE: f64 = 0.8;

// The PSI "some avg10" percentage of memory stalls (Linux). Receipt: 0.00 at idle on oma and through a whole cold build on
// attn-linux; a build starved of memory there reached 5 with 0.06 GB available and 18.5 before the kernel killed the hog.
pub const MEMORY_PRESSURE: f64 = 5.0;

// The PSI "some avg10" percentage of IO stalls (Linux). Receipt: at most 1.44 through a cold build on attn-linux and 1.14
// (avg300) on oma's desktop; the starved build reached 35.8.
pub const IO_PRESSURE: f64 = 20.0;

// Of the memory, on Linux. macOS keeps little available while healthy, so its kernel's pressure level decides instead.
// Receipt: a cold build on attn-linux left at least 7.07 of 11.5 GB (61%); the starved build passed 5% (0.56 GB) 19 s before
// the kernel killed the hog.
pub const AVAILABLE_SHARE: f64 = 0.05;

// Receipt: a cold build of attn writes 2.3 GB on attn-linux and 1.7 GB on the Mac, so this holds four.
pub const DISK_FREE: i64 = 10_000_000_000;

pub const OK: &str = "ok";
pub const BUSY: &str = "busy";
pub const STRAINED: &str = "strained";
pub const UNREACHABLE: &str = "unreachable";

const MEMORY_LEVEL_NORMAL: &str = "normal";

pub fn of(v: &MachineVitals) -> (MachineHealth, String) {
    if let Some(reason) = strained(v) {
        return (STRAINED.into(), reason);
    }
    let cores = v.capacity.cores;
    if cores > 0 && v.cpu_busy_cores >= BUSY_SHARE * cores as f64 {
        let reason = format!("{:.1} of {cores} cores busy", v.cpu_busy_cores);
        return (BUSY.into(), reason);
    }
    (OK.into(), String::new())
}

fn strained(v: &MachineVitals) -> Option<String> {
    let p = &v.pressure;
    if let Some(level) = &p.memory_level
        && level != MEMORY_LEVEL_NORMAL
    {
        return Some(format!("memory pressure {level}"));
    }
    if let Some(memory) = p.memory
        && memory >= MEMORY_PRESSURE
    {
        return Some(format!("memory pressure {memory:.0}"));
    }
    if let Some(io) = p.io
        && io >= IO_PRESSURE
    {
        return Some(format!("disk pressure {io:.0}"));
    }
    if p.memory_level.is_none()
        && v.capacity.memory > 0
        && (v.memory_available as f64) < AVAILABLE_SHARE * v.capacity.memory as f64
    {
        return Some(gigabytes(v.memory_available) + " memory available");
    }
    let full = v.disks.iter().find(|disk| disk.free < DISK_FREE)?;
    Some(format!("{} free on {}", gigabytes(full.free), full.path))
}

fn gigabytes(bytes: i64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}
