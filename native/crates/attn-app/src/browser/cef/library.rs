use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::sync::OnceLock;

use cef::sys::*;

macro_rules! engine_functions {
    ($( fn $name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?; )*) => {
        struct Functions {
            $( $name: unsafe extern "C" fn($($ty),*) $(-> $ret)?, )*
        }

        fn resolve(handle: *mut c_void) -> Result<Functions, String> {
            Ok(Functions {
                // SAFETY: each name is the engine's C function of this signature in the pinned
                // version's capi headers, which the `cef` crate's bindings were made from.
                $( $name: unsafe { symbol(handle, concat!(stringify!($name), "\0"))? }, )*
            })
        }

        $(
            /// # Safety
            ///
            /// The engine's own contract for this function.
            #[unsafe(no_mangle)]
            pub unsafe extern "C" fn $name($($arg: $ty),*) $(-> $ret)? {
                let forward = FUNCTIONS
                    .get()
                    .expect("the Chromium engine is loaded before CEF is called")
                    .$name;
                // SAFETY: the caller keeps the engine's contract.
                unsafe { forward($($arg),*) }
            }
        )*
    };
}

engine_functions! {
    fn cef_api_hash(version: c_int, entry: c_int) -> *const c_char;
    fn cef_initialize(
        args: *const cef_main_args_t,
        settings: *const _cef_settings_t,
        application: *mut cef_app_t,
        windows_sandbox_info: *mut c_void
    ) -> c_int;
    fn cef_run_message_loop();
    fn cef_quit_message_loop();
    fn cef_shutdown();
    fn cef_browser_host_create_browser(
        window_info: *const cef_window_info_t,
        client: *mut _cef_client_t,
        url: *const cef_string_t,
        settings: *const _cef_browser_settings_t,
        extra_info: *mut _cef_dictionary_value_t,
        request_context: *mut _cef_request_context_t
    ) -> c_int;
    fn cef_browser_host_create_browser_sync(
        window_info: *const cef_window_info_t,
        client: *mut _cef_client_t,
        url: *const cef_string_t,
        settings: *const _cef_browser_settings_t,
        extra_info: *mut _cef_dictionary_value_t,
        request_context: *mut _cef_request_context_t
    ) -> *mut cef_browser_t;
    fn cef_request_context_create_context(
        settings: *const _cef_request_context_settings_t,
        handler: *mut _cef_request_context_handler_t
    ) -> *mut cef_request_context_t;
    fn cef_preference_manager_get_global() -> *mut cef_preference_manager_t;
    fn cef_browser_view_create(
        client: *mut cef_client_t,
        url: *const cef_string_t,
        settings: *const cef_browser_settings_t,
        extra_info: *mut cef_dictionary_value_t,
        request_context: *mut cef_request_context_t,
        delegate: *mut cef_browser_view_delegate_t
    ) -> *mut cef_browser_view_t;
    fn cef_browser_view_get_for_browser(browser: *mut cef_browser_t) -> *mut cef_browser_view_t;
    fn cef_panel_create(delegate: *mut cef_panel_delegate_t) -> *mut cef_panel_t;
    fn cef_window_create_top_level(delegate: *mut cef_window_delegate_t) -> *mut cef_window_t;
    fn cef_id_for_command_id_name(name: *const c_char) -> c_int;
    fn cef_string_utf8_clear(text: *mut cef_string_utf8_t);
    fn cef_string_utf16_clear(text: *mut cef_string_utf16_t);
    fn cef_string_utf8_to_utf16(src: *const c_char, len: usize, out: *mut cef_string_utf16_t) -> c_int;
    fn cef_string_utf16_to_utf8(src: *const char16_t, len: usize, out: *mut cef_string_utf8_t) -> c_int;
    fn cef_string_userfree_utf16_free(text: cef_string_userfree_utf16_t);
    fn cef_string_utf16_set(src: *const char16_t, len: usize, out: *mut cef_string_utf16_t, copy: c_int) -> c_int;
    fn cef_string_list_free(list: cef_string_list_t);
    fn cef_parse_json(json_string: *const cef_string_t, options: cef_json_parser_options_t) -> *mut _cef_value_t;
    fn cef_write_json(node: *mut _cef_value_t, options: cef_json_writer_options_t) -> cef_string_userfree_t;
}

static FUNCTIONS: OnceLock<Functions> = OnceLock::new();

pub(super) fn load(framework: &Path, api_version: c_int) -> Result<(), String> {
    if FUNCTIONS.get().is_some() {
        return Ok(());
    }
    let library = framework.join("Chromium Embedded Framework");
    let path = CString::new(library.as_os_str().as_bytes())
        .map_err(|_| format!("{} holds a NUL", library.display()))?;
    // SAFETY: path is a NUL-terminated file path.
    let handle = unsafe {
        libc::dlopen(
            path.as_ptr(),
            libc::RTLD_LAZY | libc::RTLD_LOCAL | libc::RTLD_FIRST,
        )
    };
    if handle.is_null() {
        // SAFETY: dlopen failed, so dlerror holds its reason.
        let why = unsafe { CStr::from_ptr(libc::dlerror()) };
        return Err(why.to_string_lossy().into_owned());
    }
    let _ = FUNCTIONS.set(resolve(handle)?);
    // SAFETY: the engine is loaded and its functions resolved.
    let hash = unsafe { cef_api_hash(api_version, 0) };
    if hash.is_null() {
        return Err(format!("the engine has no API version {api_version}"));
    }
    Ok(())
}

/// # Safety
///
/// `T` must be the function pointer type of the C function `name` names.
unsafe fn symbol<T: Copy>(handle: *mut c_void, name: &str) -> Result<T, String> {
    // SAFETY: handle came from dlopen and name ends in NUL.
    let found = unsafe { libc::dlsym(handle, name.as_ptr().cast()) };
    if found.is_null() {
        return Err(format!("the engine lacks {}", name.trim_end_matches('\0')));
    }
    // SAFETY: the caller promises T is the symbol's function pointer type, which is pointer-sized.
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&found) })
}
