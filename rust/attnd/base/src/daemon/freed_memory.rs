//! What the daemon freed and glibc still holds goes back to the system, at most once a minute after work.

use std::time::Duration;

// 2026-12-25, attn-linux: idle with 20 quiet terminals the daemon used 52 to 68 ms of CPU in 10 s.
const WORK_CPU: Duration = Duration::from_millis(100);

// 2026-12-26, attn-linux large home, one hour in use: 60 hand-backs of 1.2 to 2.8 ms each returned 20 to 40 MiB.
const READINGS_BETWEEN: u32 = 6;

#[derive(Default)]
pub struct FreedMemory {
    cpu: Duration,
    readings: u32,
    worked: bool,
}

impl FreedMemory {
    /// Told the CPU time used so far, once each reading.
    pub fn hand_back_after_work(&mut self, cpu: Duration) {
        if self.due(cpu) {
            hand_back();
        }
    }

    fn due(&mut self, cpu: Duration) -> bool {
        self.worked |= cpu.saturating_sub(std::mem::replace(&mut self.cpu, cpu)) >= WORK_CPU;
        self.readings = self.readings.saturating_add(1);
        let due = self.worked && self.readings >= READINGS_BETWEEN;
        if due {
            (self.readings, self.worked) = (0, false);
        }
        due
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn hand_back() {
    unsafe { libc::malloc_trim(0) };
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn hand_back() {}
