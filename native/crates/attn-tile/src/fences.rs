use std::time::Duration;

// Receipts: `cargo run --release -p attn-tile --example measure` on an i9-12900F (oma),
// 2026-12-05, load 8 to 11, and the prototype's report on ai-sandbox (software GPU, load 6 to 19).

/// Honest entries: at most 1.2 ms here (Board while dragging), 4.6 ms in the prototype under
/// load. A cut lands at 8.0 to 8.3 ms, and an animated neighbor's worst update beside it was 9.1 ms.
pub(crate) const ENTRY: Duration = Duration::from_millis(8);
/// Reference tiles start in 0.1 ms here, and in 31 to 37 ms in the prototype's browser build.
pub(crate) const START: Duration = Duration::from_millis(150);
/// The drawing thread's update time a frame that all shown tiles together may cause, shared by
/// the tiles that take turns. 20 tiles of 4,000 moving circles cause 12.9 ms uncharged and 8.1 ms
/// charged, at 22 turns a second each. Board while dragging causes 1.4 ms (8.8 ms in the prototype).
pub(crate) const TILE_SLICE_MS: f64 = 8.0;
/// The least time between two turns that answers earn a screen in debt. A table that pages 150,000
/// rows drew no blank row at 0, 100 or 300 ms, and blanks of up to 5 s with no such turn
/// (module-rows-branch.md, s-berm8f). At 0, a costly screen that asks again on every answer
/// earned a turn on every frame, 120 in 2 s.
pub(crate) const ANSWER_EVERY_S: f64 = 0.1;
/// The drawing thread's time a turn spends placing a screen's waiting items, the rest of the
/// slice left to the rows it moves and a collector step: 40 rows in view cost 0.7 ms and the worst
/// collector step after first load 2.9 ms on an M5 (the timing child's report, s-4bszvg).
pub(crate) const PLACE_MS: f64 = 4.0;
/// Honest tiles build at most 383 nodes a frame (Board); 4,000 boxes a frame cost 12 ms of update
/// in the prototype. Building 20,000 took 7.4 of an entry's 8 ms; at 4,000 the cut lands at 1.4 ms.
pub(crate) const NODES: usize = 4_000;
/// 48,000 moving circles cost 7.9 ms of update a frame; a canvas held at 200,000 cost 26.6 ms.
pub(crate) const OPS: usize = 50_000;
/// The worst frame beside a cut entry was 9.1 ms. A frame past this was late for more than the
/// tiles' doing, such as a first layout, a resize or waking from sleep, so no tile pays the rest.
pub(crate) const CHARGE_MS: f64 = 16.0;
/// Board keeps its column order and Game its best score: a few hundred bytes.
pub(crate) const STATE_BYTES: usize = 64 << 10;
/// The least time between two saves of what screens keep on the machine. A save rewrites the
/// preferences file: 6 ms median and 60 ms p99 on an M5 Mac under load (2026-12-22), so a timer
/// that writes every frame costs the window under 1% of its time.
pub(crate) const SAVE_EVERY_S: f64 = 1.0;
/// Reference tiles draw on at most two canvases (Paint).
pub(crate) const CANVASES: usize = 16;
/// A tripwire for fill on the GPU, which the update time does not see: no reference tile covers
/// more than a quarter of its canvas a frame.
pub(crate) const OVERDRAW: f64 = 64.0;
/// The distinct warnings kept for a script, past which one that words each anew, such as with the
/// time, adds none. All of the Sessions module's scripts together name 374 distinct fields
/// (2026-12-22), so this holds a warning for each.
pub(crate) const WARNINGS: usize = 400;
/// A looping script costs three cut entries, then nothing.
pub(crate) const STRIKES: usize = 3;
pub(crate) const STRIKE_WINDOW_S: f64 = 10.0;
/// Above where the watchdog's own cuts land (8.0 to 8.3 ms) and far above an honest entry: an
/// entry that returns past it without an error spent its time inside one built-in call.
pub(crate) const OVERRUN_MS: f64 = 12.0;
/// Honest tiles peak at 831 to 920 KB, 48,000 moving circles at 1,452 KB, and an empty VM holds
/// about 650 KB. A small heap also keeps a cut short: unwinding a 2M-element table took 20 ms.
pub(crate) const MEMORY: usize = 4 << 20;

pub(crate) fn is_fence(message: &str) -> bool {
    [
        "(watchdog)",
        "(node limit)",
        "(draw limit)",
        "(state limit)",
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
    pub(crate) spent_seen_ms: f64,
    pub(crate) calls_seen: u64,
    pub(crate) last_cost_ms: f64,
    pub(crate) strikes: Vec<f64>,
    pub(crate) turn: bool,
    pub(crate) answered_at: Option<f64>,
    pub(crate) turns: u64,
    pub(crate) skipped: u64,
    pub(crate) worst_entry_ms: f64,
}

impl Account {
    pub(crate) fn script_ms_since_last(&mut self, spent_ms: f64, vm_calls: u64) -> f64 {
        let spent = (spent_ms - self.spent_seen_ms).max(0.0);
        let ran_script = vm_calls != self.calls_seen;
        self.spent_seen_ms = spent_ms;
        self.calls_seen = vm_calls;
        if ran_script { spent } else { 0.0 }
    }

    pub(crate) fn settle(&mut self, charged_ms: f64, earn_ms: f64) {
        if charged_ms > 0.0 {
            self.last_cost_ms = charged_ms;
        }
        self.balance_ms = (self.balance_ms - charged_ms + earn_ms).min(2.0 * earn_ms);
    }

    pub(crate) fn in_debt(&self) -> bool {
        self.balance_ms < 0.0
    }

    pub(crate) fn answer_due(&self, now: f64) -> bool {
        self.answered_at.is_none_or(|at| now - at >= ANSWER_EVERY_S)
    }

    pub(crate) fn strike(&mut self, now: f64) -> bool {
        self.strikes.retain(|at| now - at <= STRIKE_WINDOW_S);
        self.strikes.push(now);
        self.strikes.len() >= STRIKES
    }
}
