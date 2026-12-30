use std::ffi::{CString, c_char, c_int, c_void};
use std::sync::Arc;

use jni::objects::{JClass, JObject, JString};
use jni::sys::{jboolean, jfloat, jint, jlong, jstring};
use jni::{JNIEnv, JavaVM};
use rune::embed::LayerHost;

use crate::{Phone, View, log, spec};

#[link(name = "android")]
unsafe extern "C" {
    fn ANativeWindow_fromSurface(
        env: *mut jni::sys::JNIEnv,
        surface: jni::sys::jobject,
    ) -> *mut c_void;
    fn ANativeWindow_release(window: *mut c_void);
}

#[link(name = "log")]
unsafe extern "C" {
    fn __android_log_write(prio: c_int, tag: *const c_char, text: *const c_char) -> c_int;
}

const ANDROID_LOG_INFO: c_int = 4;

pub(crate) fn logcat(line: &str) {
    if let Ok(text) = CString::new(line) {
        // SAFETY: both strings are NUL-terminated and outlive the call.
        unsafe { __android_log_write(ANDROID_LOG_INFO, c"attn-tile".as_ptr(), text.as_ptr()) };
    }
}

struct Handle {
    view: View,
    window: *mut c_void,
}

impl Handle {
    fn release_window(&mut self) {
        self.view.host_mut().detach_surface();
        if !self.window.is_null() {
            // SAFETY: a window `ANativeWindow_fromSurface` returned, released once, after the host let go of it.
            unsafe { ANativeWindow_release(self.window) };
            self.window = std::ptr::null_mut();
        }
    }
}

fn handle<'a>(h: jlong) -> Option<&'a mut Handle> {
    // SAFETY: a pointer `create` returned, used on the UI thread until `free`.
    (h != 0).then(|| unsafe { &mut *(h as *mut Handle) })
}

fn window_of(env: &JNIEnv, surface: &JObject) -> *mut c_void {
    // SAFETY: a live `android.view.Surface` reference on this thread's env.
    unsafe { ANativeWindow_fromSurface(env.get_raw(), surface.as_raw()) }
}

fn guard<R>(fallback: R, body: impl FnOnce() -> R) -> R {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)).unwrap_or_else(|panic| {
        let text = panic
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        log(&format!("panic: {text}"));
        fallback
    })
}

fn string(env: &mut JNIEnv, s: &JString) -> String {
    env.get_string(s).map(Into::into).unwrap_or_default()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_create(
    env: JNIEnv,
    _: JClass,
    surface: JObject,
    w: jfloat,
    h: jfloat,
    scale: jfloat,
    dark: jboolean,
    waker: JObject,
) -> jlong {
    let (Ok(vm), Ok(target)) = (env.get_java_vm(), env.new_global_ref(&waker)) else {
        return 0;
    };
    let window = window_of(&env, &surface);
    if window.is_null() {
        log("create: the Surface gave no ANativeWindow");
        return 0;
    }
    guard(0, || {
        let vm: Arc<JavaVM> = Arc::new(vm);
        let wake: rune::Waker = Arc::new(move || match vm.attach_current_thread() {
            Ok(mut env) => {
                if let Err(e) = env.call_method(&target, "wake", "()V", &[]) {
                    let _ = env.exception_clear();
                    log(&format!("wake failed: {e}"));
                }
            }
            Err(e) => log(&format!("wake: no JNI env: {e}")),
        });
        // SAFETY: `window` is a live ANativeWindow, kept until `detach` or `free` releases it.
        match unsafe {
            LayerHost::from_native_window(
                window,
                &spec(),
                Phone::new(dark != 0, scale),
                (w, h),
                scale,
                dark != 0,
                wake,
            )
        } {
            Ok(host) => Box::into_raw(Box::new(Handle {
                view: View::new(host),
                window,
            })) as jlong,
            Err(e) => {
                log(&format!("no host: {e}"));
                // SAFETY: the window from above, given to no host.
                unsafe { ANativeWindow_release(window) };
                0
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_attach(
    env: JNIEnv,
    _: JClass,
    h: jlong,
    surface: JObject,
    w: jfloat,
    ht: jfloat,
    scale: jfloat,
) -> jboolean {
    let Some(handle) = handle(h) else { return 0 };
    let window = window_of(&env, &surface);
    if window.is_null() {
        return 0;
    }
    guard(0, || {
        handle.release_window();
        // SAFETY: `window` is a live ANativeWindow, kept until `detach` or `free` releases it.
        match unsafe {
            handle
                .view
                .host_mut()
                .attach_native_window(window, (w, ht), scale)
        } {
            Ok(()) => {
                handle.window = window;
                1
            }
            Err(e) => {
                log(&format!("attach failed: {e}"));
                // SAFETY: the window from above, which the host refused.
                unsafe { ANativeWindow_release(window) };
                0
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_detach(_: JNIEnv, _: JClass, h: jlong) {
    if let Some(handle) = handle(h) {
        guard((), || handle.release_window());
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_resize(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    w: jfloat,
    ht: jfloat,
    scale: jfloat,
) {
    if let Some(handle) = handle(h) {
        guard((), || handle.view.resize(w, ht, scale));
    }
}

/// Bit 0: drew. Bit 1: animating. Bit 2: the script asked something. Bit 3: the field that has the
/// keyboard changed. The rest: milliseconds to the next timer plus one, or 0 for none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_frame(
    _: JNIEnv,
    _: JClass,
    h: jlong,
) -> jlong {
    let Some(handle) = handle(h) else { return 0 };
    guard(0, || {
        let f = handle.view.frame();
        let wake = f
            .wake_after
            .map_or(0, |secs| (secs * 1000.0).ceil() as jlong + 1);
        (wake << 4)
            | (jlong::from(f.edited) << 3)
            | (jlong::from(f.asked) << 2)
            | (jlong::from(f.animating) << 1)
            | jlong::from(f.drew)
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_touch(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    id: jint,
    phase: jint,
    x: jfloat,
    y: jfloat,
    time_ms: jlong,
    pen: jboolean,
    size: jfloat,
) {
    if let Some(handle) = handle(h) {
        guard((), || {
            handle.view.contact(crate::Contact {
                id: id as u64,
                phase,
                x,
                y,
                time: time_ms as f64 / 1000.0,
                pen: pen != 0,
                size,
            })
        });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_key(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    name: JString,
    down: jboolean,
    shift: jboolean,
) {
    let name = string(&mut env, &name);
    if let Some(handle) = handle(h) {
        guard((), || handle.view.key(&name, down != 0, shift != 0));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_drags(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    x: jfloat,
    y: jfloat,
) -> jboolean {
    handle(h)
        .is_some_and(|handle| guard(false, || handle.view.drags(x, y)))
        .into()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_setFits(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    fits: jboolean,
    view_only: jboolean,
) {
    if let Some(handle) = handle(h) {
        guard((), || handle.view.set_fits(fits != 0, view_only != 0));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_height(
    _: JNIEnv,
    _: JClass,
    h: jlong,
) -> jfloat {
    handle(h).map_or(0.0, |handle| guard(0.0, || handle.view.height()))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_editor(
    env: JNIEnv,
    _: JClass,
    h: jlong,
) -> jstring {
    let editor = handle(h).and_then(|handle| guard(None, || handle.view.editor()));
    editor
        .and_then(|editor| env.new_string(editor).ok())
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_typed(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    now: JString,
    start: jint,
    end: jint,
) {
    let now = string(&mut env, &now);
    if let Some(handle) = handle(h) {
        guard((), || handle.view.typed(&now, start as usize, end as usize));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_leaveField(
    _: JNIEnv,
    _: JClass,
    h: jlong,
) {
    if let Some(handle) = handle(h) {
        guard((), || handle.view.leave_field());
    }
}

/// The top and bottom of the caret, in points, packed as two 32-bit floats, or -1 with no field.
#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_caret(
    _: JNIEnv,
    _: JClass,
    h: jlong,
) -> jlong {
    let caret = handle(h).and_then(|handle| guard(None, || handle.view.caret()));
    caret.map_or(-1, |[_, y, _, height]| {
        (jlong::from(y.to_bits()) << 32) | jlong::from((y + height).to_bits())
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_shown(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    shown: jboolean,
) {
    if let Some(handle) = handle(h) {
        guard((), || handle.view.shown(shown != 0));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_setDark(
    _: JNIEnv,
    _: JClass,
    h: jlong,
    dark: jboolean,
) {
    if let Some(handle) = handle(h) {
        guard((), || handle.view.set_dark(dark != 0));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_setModule(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    name: JString,
    entry: JString,
    files: JString,
    subject: JString,
) {
    let [name, entry, files, subject] =
        [name, entry, files, subject].map(|given| string(&mut env, &given));
    if let Some(handle) = handle(h) {
        guard((), || {
            if let Err(e) = handle.view.set_module(&name, &entry, &files, &subject) {
                log(&format!("module files or subject are not JSON: {e}"));
            }
        });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_feed(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    fed: JString,
) {
    let fed = string(&mut env, &fed);
    if let Some(handle) = handle(h) {
        guard((), || {
            if let Err(e) = handle.view.feed(&fed) {
                log(&format!("fed data is not JSON: {e}"));
            }
        });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_answer(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    answer: JString,
) {
    let answer = string(&mut env, &answer);
    if let Some(handle) = handle(h) {
        guard((), || {
            if let Err(e) = handle.view.answer(&answer) {
                log(&format!("an answer is not JSON: {e}"));
            }
        });
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_act(
    mut env: JNIEnv,
    _: JClass,
    h: jlong,
    action: JString,
) {
    let action = string(&mut env, &action);
    if let Some(handle) = handle(h) {
        guard((), || handle.view.act(&action));
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_takeAsks(
    env: JNIEnv,
    _: JClass,
    h: jlong,
) -> jstring {
    let asks = handle(h).and_then(|handle| guard(None, || handle.view.take_asks()));
    asks.and_then(|asks| env.new_string(asks).ok())
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_takeWrites(
    env: JNIEnv,
    _: JClass,
    h: jlong,
) -> jstring {
    let writes = handle(h).and_then(|handle| guard(None, || handle.view.take_writes()));
    writes
        .and_then(|writes| env.new_string(writes).ok())
        .map_or(std::ptr::null_mut(), |s| s.into_raw())
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_codes_attn_tileview_TileNative_free(_: JNIEnv, _: JClass, h: jlong) {
    if h != 0 {
        guard((), || {
            // SAFETY: a pointer `create` returned, freed once.
            let mut handle = unsafe { Box::from_raw(h as *mut Handle) };
            handle.release_window();
        });
    }
}
