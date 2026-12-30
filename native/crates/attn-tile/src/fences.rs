use std::time::Duration;

use crate::doors::SharedDoors;

// Receipts: `cargo run --release -p attn-tile --example measure` on an i9-12900F (oma),
// 2026-12-05, load 8 to 11, and the prototype's report on ai-sandbox (software GPU, load 6 to 19).

/// Past every healthy entry: the bot page with its routine form open took 37.5 ms at worst in
/// 154,560 renders, and 0.8 ms at the median, in a debug build at load 116 on 22 cores
/// (ai-sandbox, 2026-12-25).
pub(crate) const ENTRY: Duration = Duration::from_millis(100);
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
/// How long the answers to changes a screen saved still earn it turns once it is hidden, so that
/// it saves the rest. Nothing else gives a hidden screen a turn.
pub(crate) const FINISH_HIDDEN_S: f64 = 10.0;
/// The drawing thread's time a turn spends placing a screen's waiting items, the rest of the
/// slice left to the rows it moves and a collector step: a turn of the Sessions module's first load
/// of 1,000 agents takes 6.0 ms at p99 and 6.5 ms at worst on an M5 (`measure shipped`, 2026-12-23).
pub(crate) const PLACE_MS: f64 = 4.0;
/// Honest tiles build at most 383 nodes a frame (Board); 4,000 boxes a frame cost 12 ms of update
/// in the prototype. Building 20,000 took 7.4 ms; at 4,000 the cut lands at 1.4 ms.
pub(crate) const NODES: usize = 4_000;
/// 48,000 moving circles cost 7.9 ms of update a frame; a canvas held at 200,000 cost 26.6 ms.
pub(crate) const OPS: usize = 50_000;
/// The most a tile is charged for one frame, so one slow entry costs it a few turns and no more: an
/// entry past [`OVERRUN_MS`] is stopped by its strikes, not by what it is charged.
pub(crate) const CHARGE_MS: f64 = 16.0;
/// Reference tiles draw on at most two canvases (Paint).
pub(crate) const CANVASES: usize = 16;
/// 36 playing 720p videos keep time on a headless Mac VM at 0.7 of a core and 2.0 GB, and four at
/// 0.25 and 0.3 GB. 64 take 1.5 cores and 3.0 GB, and the window answers late (2026-12-26).
pub(crate) const VIDEOS: usize = 36;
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
/// An entry that returns past it keeps what it did and strikes, so a rare slow one costs nothing and
/// a screen that is slow each time stops: 4 renders passed it, in 4 windows, by the receipt of [`ENTRY`].
pub(crate) const OVERRUN_MS: f64 = 12.0;
/// Past every honest screen: the Workers tab of a bot holds 2.2 MB with 600 finished workers and
/// peaks at 3.5 MB over 100 changes of the garden, as garbage counts until it is collected, and at
/// 4.6 MB with 1,000. Other tiles peak at 831 to 920 KB, 48,000 moving circles at 1,452 KB, and an
/// empty VM holds about 650 KB. A small heap also keeps a cut short: a screen that fills it with
/// strings is cut after 26 ms, and at 16 MB after 100 ms, which is [`ENTRY`] (oma, 2026-12-29,
/// load 46 to 70 on 24 threads).
pub(crate) const MEMORY: usize = 8 << 20;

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

/// Whether the strikes that wait to be counted stop the screen by themselves. A frame builds many
/// rows, so the rest of a list whose rows are slow stays empty instead of taking its time too.
pub(crate) fn stops(doors: &SharedDoors) -> bool {
    (doors.try_borrow()).is_ok_and(|doors| doors.fence_hits.len() >= STRIKES)
}

/// Runs `what` of a screen's script, adds the drawing thread's time it took to what the screen
/// spent, and strikes when that is past [`OVERRUN_MS`] and no fence struck it already.
pub(crate) fn entered<T>(doors: &SharedDoors, what: &str, f: impl FnOnce() -> T) -> (T, f64) {
    let hits = doors.try_borrow().map(|doors| doors.fence_hits.len());
    let (out, ms) = cpu_ms(f);
    if let Ok(mut doors) = doors.try_borrow_mut() {
        doors.spent_ms += ms;
        if ms > OVERRUN_MS && hits.is_ok_and(|hits| hits == doors.fence_hits.len()) {
            doors
                .fence_hits
                .push(format!("{what} took {ms:.0} ms (limit {OVERRUN_MS:.0} ms)"));
        }
    }
    (out, ms)
}

pub(crate) fn cpu_ms<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let mark = rune_luau::clock::mark();
    let out = f();
    let ms = mark
        .and_then(rune_luau::clock::since)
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
