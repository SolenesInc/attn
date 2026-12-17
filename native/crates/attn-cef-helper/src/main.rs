#[cfg(target_os = "macos")]
fn main() {
    std::process::exit(mac::run());
}

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::os::unix::ffi::OsStringExt;

    include!(concat!(env!("OUT_DIR"), "/api_version.rs"));

    const FRAMEWORK: &str = "Chromium Embedded Framework.framework";
    const LIBRARY: &str = "Chromium Embedded Framework";
    const SANDBOX: &str = "Libraries/libcef_sandbox.dylib";

    #[repr(C)]
    struct MainArgs {
        argc: c_int,
        argv: *mut *mut c_char,
    }

    type SandboxInitialize = unsafe extern "C" fn(c_int, *mut *mut c_char) -> *mut c_void;
    type ApiHash = unsafe extern "C" fn(c_int, c_int) -> *const c_char;
    type ExecuteProcess = unsafe extern "C" fn(*const MainArgs, *mut c_void, *mut c_void) -> c_int;

    pub fn run() -> i32 {
        let args: Vec<CString> = std::env::args_os()
            .map(|arg| CString::new(arg.into_vec()).expect("an argument holds no NUL"))
            .collect();
        let Some(frameworks) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.ancestors().nth(4)?.to_owned()))
        else {
            eprintln!("attn-cef-helper: not in an app bundle's Contents/Frameworks");
            return 1;
        };
        let framework = frameworks.join(FRAMEWORK).display().to_string();
        let mut argv: Vec<*mut c_char> = args.iter().map(|arg| arg.as_ptr().cast_mut()).collect();
        let Some(sandbox) = open(&format!("{framework}/{SANDBOX}")) else {
            return 1;
        };
        // SAFETY: cef_sandbox_initialize is CEF's exported C function with this signature in
        // include/cef_sandbox_mac.h of the pinned engine.
        let Some(sandbox_initialize) =
            (unsafe { symbol::<SandboxInitialize>(sandbox, c"cef_sandbox_initialize") })
        else {
            eprintln!("attn-cef-helper: {framework} lacks cef_sandbox_initialize");
            return 1;
        };
        // SAFETY: argv's strings outlive the call, and CEF takes no ownership of them.
        if unsafe { sandbox_initialize(argv.len() as c_int, argv.as_mut_ptr()) }.is_null() {
            eprintln!("attn-cef-helper: the sandbox did not start");
            return 1;
        }
        let Some(handle) = open(&format!("{framework}/{LIBRARY}")) else {
            return 1;
        };
        // SAFETY: both names are CEF's exported C functions with these signatures in cef_api_hash.h and
        // capi/cef_app_capi.h of the pinned engine.
        let (Some(api_hash), Some(execute_process)) = (unsafe {
            (
                symbol::<ApiHash>(handle, c"cef_api_hash"),
                symbol::<ExecuteProcess>(handle, c"cef_execute_process"),
            )
        }) else {
            eprintln!("attn-cef-helper: {framework} lacks cef_api_hash or cef_execute_process");
            return 1;
        };
        let main_args = MainArgs {
            argc: argv.len() as c_int,
            argv: argv.as_mut_ptr(),
        };
        // SAFETY: argv's strings outlive the call, and CEF takes no ownership of them.
        unsafe {
            api_hash(API_VERSION, 0);
            execute_process(&main_args, std::ptr::null_mut(), std::ptr::null_mut())
        }
    }

    fn open(path: &str) -> Option<*mut c_void> {
        let path = CString::new(path).expect("a path holds no NUL");
        // SAFETY: path is a NUL-terminated path.
        let handle = unsafe {
            libc::dlopen(
                path.as_ptr(),
                libc::RTLD_LAZY | libc::RTLD_LOCAL | libc::RTLD_FIRST,
            )
        };
        if handle.is_null() {
            // SAFETY: dlopen failed, so dlerror holds its reason.
            let why = unsafe { CStr::from_ptr(libc::dlerror()) };
            eprintln!("attn-cef-helper: {}", why.to_string_lossy());
            return None;
        }
        Some(handle)
    }

    /// # Safety
    ///
    /// `T` must be the function pointer type of the C function `name` names.
    unsafe fn symbol<T: Copy>(handle: *mut c_void, name: &CStr) -> Option<T> {
        // SAFETY: handle came from dlopen and name is NUL-terminated.
        let found = unsafe { libc::dlsym(handle, name.as_ptr()) };
        // SAFETY: the caller promises T is the symbol's function pointer type, which is pointer-sized.
        (!found.is_null()).then(|| unsafe { std::mem::transmute_copy::<*mut c_void, T>(&found) })
    }
}
