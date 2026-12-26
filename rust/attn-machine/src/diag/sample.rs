use std::time::Duration;

use attn_rt::files;
use serde::Serialize;

use super::read_process;

fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// What the daemon's process holds at one moment.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ProcessSample {
    /// Tasks of the runtime that have not ended.
    pub tasks: usize,
    /// Threads that run them.
    pub workers: usize,
    pub resident_bytes: u64,
    pub cpu_time_ms: u64,
    pub open_fds: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub c_heap_in_use_bytes: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub c_heap_free_bytes: u64,
}

pub async fn sample() -> ProcessSample {
    let runtime = tokio::runtime::Handle::current().metrics();
    let (tasks, workers) = (runtime.num_alive_tasks(), runtime.num_workers());
    files::run(move |fs| {
        let own = i32::try_from(std::process::id()).unwrap_or_default();
        let (c_heap_in_use_bytes, c_heap_free_bytes) = c_heap();
        let open = fs.list("/dev/fd");
        ProcessSample {
            tasks,
            workers,
            resident_bytes: read_process(fs, own).map_or(0, |own| own.resident_bytes),
            cpu_time_ms: cpu_time().as_millis() as u64,
            open_fds: open.map_or(0, |open| open.len().saturating_sub(1)),
            c_heap_in_use_bytes,
            c_heap_free_bytes,
        }
    })
    .await
}

/// User and system time of this process since it started.
pub fn cpu_time() -> Duration {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &raw mut usage) } != 0 {
        return Duration::ZERO;
    }
    let spent = |time: libc::timeval| {
        let micros = u64::try_from(time.tv_usec).unwrap_or_default();
        Duration::from_secs(time.tv_sec.unsigned_abs()) + Duration::from_micros(micros)
    };
    spent(usage.ru_utime) + spent(usage.ru_stime)
}

/// In use and free, in the C library's allocator.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[allow(deprecated)]
fn c_heap() -> (u64, u64) {
    let info = unsafe { libc::mallinfo() };
    let bytes = |count: libc::c_int| u64::from(count.cast_unsigned());
    (
        bytes(info.uordblks) + bytes(info.hblkhd),
        bytes(info.fordblks),
    )
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn c_heap() -> (u64, u64) {
    (0, 0)
}
