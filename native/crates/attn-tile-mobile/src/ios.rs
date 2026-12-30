use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::Arc;

use rune::AppSpec;
use rune::embed::LayerHost;

use crate::{Contact, Phone, View, log, spec};

static EMOJI: &[u8] = include_bytes!("../fonts/NotoColorEmoji.ttf");

const FONTS: &[&[u8]] = &{
    let mut fonts = [EMOJI; attn_ui::INTERFACE_FONTS.len() + 1];
    let mut at = 0;
    while at < attn_ui::INTERFACE_FONTS.len() {
        fonts[at] = attn_ui::INTERFACE_FONTS[at];
        at += 1;
    }
    fonts
};

/// The app carries its own emoji, because iOS gives no app the outlines of its emoji font.
fn ios_spec() -> AppSpec<Phone> {
    AppSpec {
        fonts: FONTS,
        ..spec()
    }
}

#[repr(C)]
pub struct AttnTileFrame {
    pub drew: bool,
    pub animating: bool,
    pub asked: bool,
    pub edited: bool,
    pub height: f32,
    pub wake_after: f64,
}

struct Context(*mut c_void);
// SAFETY: the view's context is a token the Swift side resolves on its main queue only.
unsafe impl Send for Context {}
// SAFETY: as above; the wake callback itself may run on any thread.
unsafe impl Sync for Context {}

unsafe fn text<'a>(p: *const c_char) -> &'a str {
    if p.is_null() {
        return "";
    }
    // SAFETY: the caller passes a NUL-terminated string that outlives the call.
    unsafe { CStr::from_ptr(p) }.to_str().unwrap_or_default()
}

macro_rules! view {
    ($v:expr) => {{
        // SAFETY: a pointer `attn_tile_view_new` returned, used on the main thread until freed.
        match unsafe { $v.as_mut() } {
            Some(view) => view,
            None => return Default::default(),
        }
    }};
}

/// # Safety
/// `layer` is a `CAMetalLayer` that outlives the view; every call but `wake` is on the main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_new(
    layer: *mut c_void,
    w: f32,
    h: f32,
    scale: f32,
    dark: bool,
    wake: extern "C" fn(*mut c_void),
    context: *mut c_void,
) -> *mut View {
    let context = Context(context);
    let waker: rune::Waker = Arc::new(move || {
        let context = &context;
        wake(context.0)
    });
    // SAFETY: the caller keeps `layer` alive and calls on the main thread, as above.
    match unsafe {
        LayerHost::from_core_animation_layer(
            layer,
            &ios_spec(),
            Phone::new(dark, scale),
            (w, h),
            scale,
            dark,
            waker,
        )
    } {
        Ok(mut host) => {
            host.runtime_mut()
                .set_emoji_family(Some("Noto Color Emoji"));
            Box::into_raw(Box::new(View::new(host)))
        }
        Err(e) => {
            log(&format!("no host: {e}"));
            std::ptr::null_mut()
        }
    }
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_resize(v: *mut View, w: f32, h: f32, scale: f32) {
    view!(v).resize(w, h, scale);
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_frame(v: *mut View) -> AttnTileFrame {
    let Some(view) = (unsafe { v.as_mut() }) else {
        return AttnTileFrame {
            drew: false,
            animating: false,
            asked: false,
            edited: false,
            height: 0.0,
            wake_after: -1.0,
        };
    };
    let f = view.frame();
    AttnTileFrame {
        drew: f.drew,
        animating: f.animating,
        asked: f.asked,
        edited: f.edited,
        height: f.height,
        wake_after: f.wake_after.unwrap_or(-1.0),
    }
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_touch(
    v: *mut View,
    id: u64,
    phase: i32,
    x: f32,
    y: f32,
    time: f64,
    pen: bool,
    size: f32,
) {
    view!(v).contact(Contact {
        id,
        phase,
        x,
        y,
        time,
        pen,
        size,
    });
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`; `name` is NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_key(
    v: *mut View,
    name: *const c_char,
    down: bool,
    shift: bool,
) {
    // SAFETY: as the function's contract says.
    view!(v).key(unsafe { text(name) }, down, shift);
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_drags(v: *mut View, x: f32, y: f32) -> bool {
    view!(v).drags(x, y)
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_set_fits(v: *mut View, fits: bool, view_only: bool) {
    view!(v).set_fits(fits, view_only);
}

/// The field that has the keyboard, as JSON the caller frees with `attn_tile_string_free`, or null.
///
/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_editor(v: *mut View) -> *mut c_char {
    let Some(view) = (unsafe { v.as_mut() }) else {
        return std::ptr::null_mut();
    };
    view.editor()
        .and_then(|editor| CString::new(editor).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`; `now` is NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_typed(
    v: *mut View,
    now: *const c_char,
    start: u32,
    end: u32,
) {
    // SAFETY: as the function's contract says.
    view!(v).typed(unsafe { text(now) }, start as usize, end as usize);
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_leave_field(v: *mut View) {
    view!(v).leave_field();
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`; `caret` has room for x, y, width and height.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_caret(v: *mut View, caret: *mut [f32; 4]) -> bool {
    let Some(at) = view!(v).caret() else {
        return false;
    };
    // SAFETY: as the function's contract says.
    unsafe { *caret = at };
    true
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_shown(v: *mut View, shown: bool) {
    view!(v).shown(shown);
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_set_dark(v: *mut View, dark: bool) {
    view!(v).set_dark(dark);
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`; `name` and `entry` are NUL-terminated,
/// `files` is a NUL-terminated JSON object of each file's path and text, and `subject` is
/// NUL-terminated JSON or empty.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_set_module(
    v: *mut View,
    name: *const c_char,
    entry: *const c_char,
    files: *const c_char,
    subject: *const c_char,
) {
    // SAFETY: as the function's contract says.
    let [name, entry, files, subject] =
        [name, entry, files, subject].map(|given| unsafe { text(given) });
    if let Err(e) = view!(v).set_module(name, entry, files, subject) {
        log(&format!("module files or subject are not JSON: {e}"));
    }
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`; `fed` is NUL-terminated JSON.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_feed(v: *mut View, fed: *const c_char) {
    // SAFETY: as the function's contract says.
    if let Err(e) = view!(v).feed(unsafe { text(fed) }) {
        log(&format!("fed data is not JSON: {e}"));
    }
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`; `answer` is NUL-terminated JSON.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_answer(v: *mut View, answer: *const c_char) {
    // SAFETY: as the function's contract says.
    if let Err(e) = view!(v).answer(unsafe { text(answer) }) {
        log(&format!("an answer is not JSON: {e}"));
    }
}

/// # Safety
/// `v` is a live view from `attn_tile_view_new`; `action` is NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_act(v: *mut View, action: *const c_char) {
    // SAFETY: as the function's contract says.
    view!(v).act(unsafe { text(action) });
}

/// Module code's time per change as markdown headed by `machine`, which the caller frees with
/// `attn_tile_string_free`, or null.
///
/// # Safety
/// `v` is a live view from `attn_tile_view_new`; `machine` is NUL-terminated.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_change_times(
    v: *mut View,
    machine: *const c_char,
) -> *mut c_char {
    let Some(view) = (unsafe { v.as_mut() }) else {
        return std::ptr::null_mut();
    };
    // SAFETY: as the function's contract says.
    let table = view.change_times(unsafe { text(machine) });
    CString::new(table.replace('\0', " ")).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// What the script asked, as a JSON array the caller frees with `attn_tile_string_free`, or null.
///
/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_take_asks(v: *mut View) -> *mut c_char {
    let Some(view) = (unsafe { v.as_mut() }) else {
        return std::ptr::null_mut();
    };
    view.take_asks()
        .and_then(|asks| CString::new(asks).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

/// What a hidden view's script saves, as a JSON array the caller frees with
/// `attn_tile_string_free`, or null.
///
/// # Safety
/// `v` is a live view from `attn_tile_view_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_take_writes(v: *mut View) -> *mut c_char {
    let Some(view) = (unsafe { v.as_mut() }) else {
        return std::ptr::null_mut();
    };
    view.take_writes()
        .and_then(|writes| CString::new(writes).ok())
        .map_or(std::ptr::null_mut(), CString::into_raw)
}

/// The timing table of cases 1 to 5 at `reps` repetitions each, as markdown headed by `machine`,
/// which the caller frees with `attn_tile_string_free`. When the run panics, the panic's message
/// instead, and `*stopped` is set.
///
/// # Safety
/// `machine` is a NUL-terminated string and `stopped` a valid pointer. The run takes minutes, so
/// call it off the main thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_timing(
    reps: u32,
    machine: *const c_char,
    stopped: *mut bool,
) -> *mut c_char {
    let machine = unsafe { text(machine) }.to_owned();
    let out = std::panic::catch_unwind(|| {
        attn_tile::timing::run(&attn_tile::timing::Case::ALL, reps as usize, &mut |_| {})
            .markdown(&machine)
    })
    .unwrap_or_else(|panic| {
        // SAFETY: as the function's contract says.
        unsafe { *stopped = true };
        panic
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no message".to_owned())
    });
    CString::new(out.replace('\0', " ")).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// # Safety
/// `s` is null or a string this library returned, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_string_free(s: *mut c_char) {
    if !s.is_null() {
        // SAFETY: as the function's contract says.
        drop(unsafe { CString::from_raw(s) });
    }
}

/// # Safety
/// `v` is null or a view from `attn_tile_view_new`, freed once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn attn_tile_view_free(v: *mut View) {
    if !v.is_null() {
        // SAFETY: as the function's contract says.
        drop(unsafe { Box::from_raw(v) });
    }
}
