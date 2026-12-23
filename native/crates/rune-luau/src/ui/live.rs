//! `ui.live(n)` and `ui.live(x, y)`: a value the script sets, often on every frame, that moves
//! what binds it (`offset`, `scale`, `rotate`, `opacity`) at the next paint, with no render and
//! no commit. A Luau userdata of its own tag holds Rune's `Live` values.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::os::raw::c_int;

use mlua::ffi;
use rune::El;

use super::guard;
use super::props::{Atom, Value, read};

const TAG: c_int = 1;

enum Live {
    Number {
        value: rune::Live<f32>,
        radians: rune::Live<f32>,
    },
    Point(rune::Live<[f32; 2]>),
}

impl Live {
    fn set(&self, a: f32, b: Option<f32>) -> Result<(), String> {
        match (self, b) {
            (Live::Number { value, radians }, None) => {
                value.set(a);
                radians.set(a.to_radians());
            }
            (Live::Point(point), Some(b)) => _ = point.set([a, b]),
            (Live::Number { .. }, Some(_)) => {
                return Err("live:set takes one number for a ui.live(n)".into());
            }
            (Live::Point(_), None) => {
                return Err("live:set takes x and y for a ui.live(x, y)".into());
            }
        }
        Ok(())
    }
}

/// Gives this VM's live values their methods and frees what they hold when Luau collects them.
pub(crate) fn install(lua: &mlua::Lua) -> mlua::Result<()> {
    // SAFETY: builds a metatable on the stack and hands it to the tag, which takes and pops it.
    unsafe {
        lua.exec_raw::<()>((), |state| {
            ffi::lua_setuserdatadtor(state, TAG, Some(free));
            ffi::lua_createtable(state, 0, 2);
            ffi::lua_createtable(state, 0, 2);
            ffi::lua_pushcfunction(state, live_set);
            ffi::lua_setfield(state, -2, c"set".as_ptr());
            ffi::lua_pushcfunction(state, live_get);
            ffi::lua_setfield(state, -2, c"get".as_ptr());
            ffi::lua_setfield(state, -2, c"__index".as_ptr());
            ffi::lua_pushstring(state, c"live".as_ptr());
            ffi::lua_setfield(state, -2, c"__type".as_ptr());
            ffi::lua_setuserdatametatable(state, TAG);
        })
    }
}

unsafe extern "C" fn free(_: *mut ffi::lua_State, data: *mut c_void) {
    // SAFETY: Luau calls this once, for a userdata of TAG, which `ui_live` wrote a `Live` into.
    unsafe { data.cast::<Live>().drop_in_place() }
}

fn number(v: Value<'_>) -> Option<f32> {
    match v {
        Value::Num(n) if n.is_finite() => Some(n as f32),
        _ => None,
    }
}

/// `ui.live(n)` or `ui.live(x, y)`.
pub(crate) unsafe extern "C-unwind" fn ui_live(state: *mut ffi::lua_State) -> c_int {
    // SAFETY: reads arguments 1 and 2, then writes a `Live` into a new userdata sized for it.
    unsafe {
        let live = match (
            ffi::lua_gettop(state),
            number(read(state, 1)),
            number(read(state, 2)),
        ) {
            (1, Some(n), _) => Live::Number {
                value: rune::Live::new(n),
                radians: rune::Live::new(n.to_radians()),
            },
            (2, Some(x), Some(y)) => Live::Point(rune::Live::new([x, y])),
            _ => {
                return guard(state, || {
                    Err("ui.live needs a number, or two numbers x and y".into())
                });
            }
        };
        let data = ffi::lua_newuserdatataggedwithmetatable(state, std::mem::size_of::<Live>(), TAG);
        data.cast::<Live>().write(live);
        1
    }
}

unsafe fn at<'a>(state: *mut ffi::lua_State, idx: c_int) -> Option<&'a Live> {
    // SAFETY: a non-null pointer for TAG is a `Live` that lives while the value is on the stack.
    unsafe {
        ffi::lua_touserdatatagged(state, idx, TAG)
            .cast::<Live>()
            .as_ref()
    }
}

unsafe extern "C-unwind" fn live_set(state: *mut ffi::lua_State) -> c_int {
    // SAFETY: reads the arguments of a method call.
    unsafe {
        let Some(live) = at(state, 1) else {
            return guard(state, || {
                Err("live:set: call it with a colon, on a ui.live".into())
            });
        };
        let (a, b) = match (
            ffi::lua_gettop(state),
            number(read(state, 2)),
            number(read(state, 3)),
        ) {
            (2, Some(a), _) => (a, None),
            (3, Some(a), Some(b)) => (a, Some(b)),
            _ => {
                return guard(state, || {
                    Err("live:set needs one or two finite numbers".into())
                });
            }
        };
        match live.set(a, b) {
            Ok(()) => 0,
            Err(message) => guard(state, || Err(message)),
        }
    }
}

unsafe extern "C-unwind" fn live_get(state: *mut ffi::lua_State) -> c_int {
    // SAFETY: reads argument 1 and pushes its numbers.
    unsafe {
        match at(state, 1) {
            Some(Live::Number { value, .. }) => {
                ffi::lua_pushnumber(state, f64::from(value.get()));
                1
            }
            Some(Live::Point(point)) => {
                let [x, y] = point.get();
                ffi::lua_pushnumber(state, f64::from(x));
                ffi::lua_pushnumber(state, f64::from(y));
                2
            }
            None => guard(state, || {
                Err("live:get: call it with a colon, on a ui.live".into())
            }),
        }
    }
}

/// Binds the live value at stack slot `idx` to `atom`'s property of `e`.
pub(crate) unsafe fn bind(
    e: &mut El,
    state: *mut ffi::lua_State,
    idx: c_int,
    atom: Atom,
    name: &str,
) -> Result<(), String> {
    // SAFETY: the caller passes a valid slot.
    let Some(live) = (unsafe { at(state, idx) }) else {
        return Err(format!(
            "{name} must be a number or a ui.live, got userdata"
        ));
    };
    let taken = std::mem::replace(e, rune::el());
    *e = match (atom, live) {
        (Atom::Offset, Live::Point(point)) => taken.live_offset(point),
        (Atom::Scale, Live::Number { value, .. }) => taken.live_scale(value),
        (Atom::Opacity, Live::Number { value, .. }) => taken.live_opacity(value),
        (Atom::Rotate, Live::Number { radians, .. }) => taken.live_rotation(radians),
        (Atom::Offset, _) => {
            *e = taken;
            return Err("offset takes a ui.live(x, y)".into());
        }
        _ => {
            *e = taken;
            return Err(format!("{name} takes a ui.live(n)"));
        }
    };
    Ok(())
}
