//! Luau's garbage-collection steps, seen without a change in `rune-luau`: Luau calls the VM's
//! interrupt with a non-negative `gc` as each step starts and again as it ends (`GC_INTERRUPT` in
//! `lgc.cpp`), explicit steps and the assists inside allocations alike. The observer times each
//! pair and hands every other interrupt to the watchdog it replaced.

#![allow(unsafe_code)]

use std::cell::Cell;
use std::os::raw::c_int;
use std::time::Instant;

use rune_luau::mlua::{self, ffi};

type Interrupt = unsafe extern "C-unwind" fn(*mut ffi::lua_State, c_int);

thread_local! {
    static WATCHDOG: Cell<Option<Interrupt>> = const { Cell::new(None) };
    static STEP: Cell<Option<Instant>> = const { Cell::new(None) };
    static SEEN: Cell<Seen> = const { Cell::new(Seen { steps: 0, total_ms: 0.0, worst_ms: 0.0 }) };
}

/// The steps this thread's VMs ran since the last [`take`].
#[derive(Clone, Copy, Debug, Default)]
pub struct Seen {
    pub steps: u64,
    pub total_ms: f64,
    pub worst_ms: f64,
}

pub(crate) fn observe(lua: &mlua::Lua) -> mlua::Result<()> {
    // SAFETY: `lua_callbacks` returns the VM's callback table, which lives as long as the VM.
    unsafe {
        lua.exec_raw::<()>((), |state| {
            let callbacks = ffi::lua_callbacks(state);
            WATCHDOG.set((*callbacks).interrupt);
            (*callbacks).interrupt = Some(seen);
        })
    }
}

pub(crate) fn take() -> Seen {
    SEEN.replace(Seen::default())
}

unsafe extern "C-unwind" fn seen(state: *mut ffi::lua_State, gc: c_int) {
    if gc >= 0 {
        match STEP.take() {
            None => STEP.set(Some(super::clock::now())),
            Some(at) => {
                let ms = at.elapsed().as_secs_f64() * 1e3;
                let mut s = SEEN.get();
                s.steps += 1;
                s.total_ms += ms;
                s.worst_ms = s.worst_ms.max(ms);
                SEEN.set(s);
            }
        }
        return;
    }
    if let Some(watchdog) = WATCHDOG.get() {
        // SAFETY: the interrupt `rune-luau` installed, called as Luau would call it.
        unsafe { watchdog(state, gc) }
    }
}
