//! The time scripts are charged for: the CPU time of their thread, or in a test a count that no
//! machine changes.

use std::cell::Cell;
use std::time::Duration;

thread_local! {
    static COUNTED: Cell<Option<Counted>> = const { Cell::new(None) };
}

#[derive(Clone, Copy)]
struct Counted {
    step_ns: f64,
    now_ns: f64,
}

/// A reading of the script clock, which [`since`] measures from.
#[derive(Clone, Copy)]
pub struct Mark(Reading);

#[derive(Clone, Copy)]
enum Reading {
    Cpu(rune::ThreadCpuMark),
    Counted(f64),
}

/// Makes the script clock of this thread go on by `step` each time it is read, and by nothing else,
/// so a test's script reaches its limits at the same place on every machine. The watchdog reads it
/// every 256 loop turns or calls, and about every 10 µs inside a long built-in.
pub fn count_time(step: Duration) {
    COUNTED.set(Some(Counted {
        step_ns: step.as_nanos() as f64,
        now_ns: 0.0,
    }));
}

pub(crate) fn counts_time() -> bool {
    COUNTED.get().is_some()
}

fn counted() -> Option<f64> {
    let counted = COUNTED.get()?;
    let now_ns = counted.now_ns + counted.step_ns;
    COUNTED.set(Some(Counted { now_ns, ..counted }));
    Some(now_ns)
}

/// Reads the script clock; `None` where the thread has no CPU clock.
pub fn mark() -> Option<Mark> {
    match counted() {
        Some(now_ns) => Some(Mark(Reading::Counted(now_ns))),
        None => rune::thread_cpu_mark().map(|mark| Mark(Reading::Cpu(mark))),
    }
}

/// Nanoseconds on the script clock since `mark`, taken on this thread; `None` when the clock can't
/// be read.
pub fn since(mark: Mark) -> Option<f64> {
    match mark.0 {
        Reading::Cpu(mark) => rune::thread_cpu_since(mark),
        Reading::Counted(from_ns) => counted().map(|now_ns| now_ns - from_ns),
    }
}
