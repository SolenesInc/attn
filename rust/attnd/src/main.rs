#![recursion_limit = "256"]

mod agents;
mod asks;
mod client;
mod commands;
mod conversations;
mod crew;
mod daemon;
mod delegation;
mod desktops_files;
mod documents;
mod garden;
mod home;
mod machines;
mod modules;
mod monitor;
mod pausepoints;
mod phones;
mod plugins;
mod repositories;
mod sessions;
mod terminals;

// With glibc's defaults a large home's daemon held 207 MiB of
// anonymous memory after 1,400 actions and still grew; with these it stayed at 76 MiB (Linux, 12 threads, 2026-12-25).
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn tune_c_allocator() {
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 << 10);
    }
}

fn main() {
    if let Some(format) = option_env!("ATTN_PTY_HOST_SNAPSHOT_FORMAT") {
        attn_foundation::buildinfo::set_snapshot_format(format);
    }
    attn_rt::process::launch_if_asked();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    tune_c_allocator();
    attn_rt::process::raise_open_files();
    let args = std::env::args_os().skip(1);
    let args: Vec<String> = args.map(|arg| arg.to_string_lossy().into_owned()).collect();
    #[cfg(debug_assertions)]
    if args == ["registered-features"] {
        commands::print_registered_features();
        return;
    }
    commands::run(&args)
}
