use std::time::Duration;

/// Worst honest entry of the reference tiles: RECEIPT_ENTRY. An 8 ms cut plus a normal frame stays
/// under 16.7 ms.
pub(crate) const ENTRY: Duration = Duration::from_millis(8);
/// Reference tiles start in RECEIPT_START.
pub(crate) const START: Duration = Duration::from_millis(150);
/// The drawing thread's update time a frame that all shown tiles together may cause, shared by
/// the tiles that take turns. Board while dragging, the heaviest honest tile, causes RECEIPT_SLICE.
pub(crate) const TILE_SLICE_MS: f64 = 8.0;
/// RECEIPT_NODES
pub(crate) const NODES: usize = 20_000;
/// RECEIPT_OPS
pub(crate) const OPS: usize = 200_000;
/// A tripwire, not measured against a tile: no reference tile covers its canvas more than
/// RECEIPT_OVERDRAW times.
pub(crate) const OVERDRAW: f64 = 64.0;
/// A looping script costs three cut entries, then nothing.
pub(crate) const STRIKES: usize = 3;
pub(crate) const STRIKE_WINDOW_S: f64 = 10.0;
/// Above where the watchdog's own cuts land (RECEIPT_CUTS) and far above an honest entry: an
/// entry that returns past it without an error spent its time inside one built-in call.
pub(crate) const OVERRUN_MS: f64 = 12.0;
/// RECEIPT_MEMORY
pub(crate) const MEMORY: usize = 4 << 20;

pub(crate) fn is_fence(message: &str) -> bool {
    [
        "(watchdog)",
        "(node limit)",
        "(draw limit)",
        "not enough memory",
    ]
    .iter()
    .any(|fence| message.contains(fence))
}

pub(crate) fn cpu_ms<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let mark = rune::thread_cpu_mark();
    let out = f();
    let ms = mark
        .and_then(rune::thread_cpu_since)
        .map_or(0.0, |ns| ns / 1e6);
    (out, ms)
}

/// What one tile may still cause of the frame's update time, and its strikes.
#[derive(Default)]
pub(crate) struct Account {
    pub(crate) balance_ms: f64,
    pub(crate) vm_seen: Duration,
    pub(crate) last_cost_ms: f64,
    pub(crate) earned_ms: f64,
    pub(crate) strikes: Vec<f64>,
    pub(crate) turn: bool,
    pub(crate) turns: u64,
    pub(crate) skipped: u64,
    pub(crate) script_ms: f64,
    pub(crate) worst_entry_ms: f64,
}

impl Account {
    pub(crate) fn spent_since_last(&mut self, vm_time: Duration) -> f64 {
        let spent = vm_time.saturating_sub(self.vm_seen).as_secs_f64() * 1000.0;
        self.vm_seen = vm_time;
        self.script_ms += spent;
        spent
    }

    pub(crate) fn settle(&mut self, charged_ms: f64, earn_ms: f64) {
        if charged_ms > 0.0 {
            self.last_cost_ms = charged_ms;
        }
        self.earned_ms = earn_ms;
        self.balance_ms = (self.balance_ms - charged_ms + earn_ms).min(2.0 * earn_ms);
    }

    pub(crate) fn in_debt(&self) -> bool {
        self.balance_ms < 0.0
    }

    pub(crate) fn strike(&mut self, now: f64) -> bool {
        self.strikes.retain(|at| now - at <= STRIKE_WINDOW_S);
        self.strikes.push(now);
        self.strikes.len() >= STRIKES
    }
}
