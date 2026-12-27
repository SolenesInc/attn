#![recursion_limit = "256"]

mod commands;
mod daemon;
mod prelude;

#[cfg(debug_assertions)]
use crate::commands::run_daemon;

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
    connect_features();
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
        run_daemon::print_registered_features();
        return;
    }
    commands::run(&args)
}

/// A feature calls another through its interface. This is where each interface gets the feature that implements it.
fn connect_features() {
    attnd_state::interfaces::connect(attnd_state::interfaces::Interfaces {
        socket: attnd_daemon::SOCKET,
    });
    attnd_api::interfaces::connect(attnd_api::interfaces::Interfaces {
        agents: attnd_agents::INTERFACE,
        asks: attnd_asks::INTERFACE,
        conversations: attnd_conversations::INTERFACE,
        crew: attnd_crew::INTERFACE,
        daemon: attnd_daemon::INTERFACE,
        delegation: attnd_delegation::INTERFACE,
        desktops_files: attnd_desktops_files::INTERFACE,
        documents: attnd_documents::INTERFACE,
        garden: attnd_garden::INTERFACE,
        home: attnd_home::INTERFACE,
        machines: attnd_machines::INTERFACE,
        modules: attnd_modules::INTERFACE,
        monitor: attnd_monitor::INTERFACE,
        phones: attnd_phones::INTERFACE,
        plugins: attnd_plugins::INTERFACE,
        repositories: attnd_repositories::INTERFACE,
        sessions: attnd_sessions::INTERFACE,
        terminals: attnd_terminals::INTERFACE,
    });
}
