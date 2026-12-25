//! The watchdog: every entry into a VM gets a budget (250 ms by default) of the thread's own CPU
//! time, and Luau's interrupt safepoints (loop back edges, calls) raise an error once it is spent,
//! so `while true do end` stops that script without touching the rest of the app. The check reads
//! the clocks every 256 safepoints, which keeps it off the profile of ordinary code, and at each
//! interrupt a long built-in such as `table.sort` raises from inside its loop.
//!
//! CPU time, not the wall clock: on a loaded machine the thread may wait for a CPU, and a host call
//! may wait on the disk or another thread, for longer than the budget, and neither is the script's
//! doing. A wall-clock deadline charged that time to the script and stopped plugins that ran fine
//! (a plugin's start-up dying while a build ran, 22 Nov), and so did a wall-clock bound of 20
//! budgets behind this one (screens given 1.5 ms of CPU in 176 ms, 25 Dec). A script that loops
//! spends CPU time, so its budget stops it on a busy machine too. Where the thread has no CPU clock
//! (Windows on ARM, the first 20 ms of a Windows process while the clock's rate is measured), or the
//! clock can't be read mid-entry, the budget is wall time, as before.

#![allow(unsafe_code)]

use std::cell::Cell;
use std::os::raw::c_int;
use std::time::Duration;

use mlua::{Lua, ffi};
use rune::time::Instant;

use crate::clock;
use crate::error::WATCHDOG;

#[derive(Clone, Copy)]
struct Deadline {
    /// The thread's CPU clock when the entry was armed; `None` without one. Converted at each
    /// check, so an entry armed before Windows knows the cycles' rate is charged from its start
    /// once it does (the first plugin's start-up included).
    mark: Option<clock::Mark>,
    /// The budget in nanoseconds of CPU time.
    limit_ns: f64,
    /// The budget in wall time: the deadline while there's no CPU reading.
    budget: Option<Instant>,
}

thread_local! {
    static DEADLINE: Cell<Option<Deadline>> = const { Cell::new(None) };
    static TICKS: Cell<u32> = const { Cell::new(0) };
}

/// Installs the interrupt on `lua`. It never yields and never calls back into Rust code that
/// could hold the VM, so it is safe at every safepoint.
pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    // SAFETY: `lua_callbacks` returns the VM's callback table, which lives as long as the VM; the
    // interrupt slot is a plain function pointer mlua leaves unset.
    unsafe {
        lua.exec_raw::<()>((), |state| {
            (*ffi::lua_callbacks(state)).interrupt = Some(interrupt)
        })
    }
}
/// Arms the budget for one entry into a VM, unless an outer entry already did; dropping the
/// guard disarms what it armed.
pub(crate) fn arm(limit: Duration) -> Armed {
    let outer = DEADLINE.get().is_some();
    if !outer {
        DEADLINE.set(Some(Deadline {
            mark: clock::mark(),
            limit_ns: limit.as_nanos() as f64,
            // A limit too large to add is no wall-clock limit (`None`), never a panic.
            budget: rune::time::now().checked_add(limit),
        }));
    }
    Armed(!outer)
}

pub(crate) struct Armed(bool);

impl Drop for Armed {
    fn drop(&mut self) {
        if self.0 {
            DEADLINE.set(None);
        }
    }
}

/// Whether deadline `d`'s entry has spent its CPU budget, or without a CPU reading its budget in
/// wall time. Never panics: it runs inside Luau's interrupt.
fn past(d: Deadline) -> bool {
    match d.mark.and_then(clock::since) {
        Some(used) => used >= d.limit_ns,
        None => d.budget.is_some_and(|at| rune::time::now() >= at),
    }
}

/// Whether the running entry has used up its time, so whatever it runs next would be stopped.
pub(crate) fn spent() -> bool {
    DEADLINE.get().is_some_and(past)
}

unsafe extern "C-unwind" fn interrupt(state: *mut ffi::lua_State, gc: c_int) {
    if gc >= 0 {
        return;
    }
    if gc != BUILTIN {
        let ticks = TICKS.get().wrapping_add(1);
        TICKS.set(ticks);
        if ticks & 255 != 0 {
            return;
        }
    }
    // The deadline stays set past the first error, and the next safepoint checks it, so a script
    // that catches it with `pcall` gets it again at once, until control is back in the host.
    if !spent() {
        return;
    }
    TICKS.set(255);
    // SAFETY: raised at a safepoint inside a protected call that this crate made; no Rust
    // frame with destructors lies between here and that call.
    unsafe { ffi::luaL_error(state, c"%s".as_ptr(), WATCHDOG_C.as_ptr()) }
}

/// The `gc` argument of an interrupt from inside a long built-in's loop (`LUAI_INTERRUPTBUILTIN` in
/// the luau0-src that native/Cargo.toml patches in). It comes about every 10 µs of work, not every
/// few instructions as a safepoint does, so each one reads the clock.
const BUILTIN: c_int = -2;

const WATCHDOG_C: &std::ffi::CStr = c"script ran longer than its time limit (watchdog)";

const _: () = assert!(WATCHDOG_C.to_bytes().len() == WATCHDOG.len());
