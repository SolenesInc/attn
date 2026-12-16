#[cfg(target_os = "macos")]
fn main() {
    let args = cef::args::Args::new();
    let loader = cef::library_loader::LibraryLoader::new(&std::env::current_exe().unwrap(), true);
    assert!(loader.load(), "attn-cef-helper: cannot load the framework");
    let _ = cef::api_hash(cef::sys::CEF_API_VERSION_LAST, 0);
    let code = cef::execute_process(
        Some(args.as_main_args()),
        None::<&mut cef::App>,
        std::ptr::null_mut(),
    );
    std::process::exit(code);
}

#[cfg(not(target_os = "macos"))]
fn main() {}
