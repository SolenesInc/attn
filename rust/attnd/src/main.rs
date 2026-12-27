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

use std::time::Duration;

use attn_foundation::{config, faultpoint};
use attn_machine::daemonctl;
use attn_rt::files::Fs;
use commands::output::errprintln;
use tokio::signal::unix::{SignalKind, signal};

// The rule's numbers, not measured yet: the results file records what they cost.
const MAX_WORKER_THREADS: usize = 4;
const MAX_BLOCKING_THREADS: usize = 16;
// The deepest that a debug build used was 2.2 MB, to close the last tile of a shared Codex session. Memory is taken when used.
const WORKER_STACK: usize = 16 << 20;
const THREAD_KEEP_ALIVE: Duration = Duration::from_secs(15);

/// Makes a write past the file size limit fail like one on a full disk, where the signal would end the daemon. The programs
/// it starts keep the system's default.
fn outlive_file_size_limit() -> std::io::Result<()> {
    signal(SignalKind::from_raw(libc::SIGXFSZ)).map(drop)
}

/// What the process exits with.
#[allow(clippy::disallowed_methods)]
fn run_daemon() -> i32 {
    let mut signal = match daemonctl::take_startup_signal() {
        Ok(signal) => signal,
        Err(err) => {
            errprintln!("{err}");
            return 1;
        }
    };
    let by_home_unit = daemonctl::take_home_unit_start();
    let listeners = daemonctl::take_harness_listeners();
    if let Err(err) = unsafe { faultpoint::connect() } {
        signal.fail(&err);
        errprintln!("{err}");
        return 1;
    }
    let checked =
        daemonctl::exit_when_harness_goes().and_then(|()| attn_rt::files::here(|fs| preflight(fs)));
    if let Err(err) = checked {
        signal.fail(&err);
        errprintln!("{err}");
        return 1;
    }
    attn_rt::panics::install(config::data_dir().as_ref());
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cores.min(MAX_WORKER_THREADS))
        .max_blocking_threads(MAX_BLOCKING_THREADS)
        .thread_keep_alive(THREAD_KEEP_ALIVE)
        .thread_stack_size(WORKER_STACK)
        .enable_all()
        .build();
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(err) => {
            signal.fail(&err.to_string());
            return 1;
        }
    };
    let code = runtime.block_on(async {
        if let Err(err) = outlive_file_size_limit() {
            signal.fail(&err.to_string());
            return 1;
        }
        let d = match daemon::Daemon::start(&mut signal, by_home_unit, listeners).await {
            Ok(d) => d,
            Err(err) => {
                match err {
                    daemon::StartError::AlreadyRunning(_) => signal.already_running(),
                    daemon::StartError::Failed(_) => signal.fail(&err.to_string()),
                }
                errprintln!("daemon error: {err}");
                return 1;
            }
        };
        let _daemon = d;
        std::future::pending().await
    });
    runtime.shutdown_background();
    code
}

fn preflight(fs: &Fs) -> Result<(), String> {
    config::validate_instance()?;
    attn_foundation::pathutil::ensure_gui_path(fs);
    config::validate_instance_routing(fs)?;
    config::validate_daemon_isolation(fs, &config::socket_path())
}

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
        print_registered_features();
        return;
    }
    commands::run(&args)
}

#[cfg(debug_assertions)]
fn print_registered_features() {
    let question = std::io::read_to_string(std::io::stdin()).expect("read the question");
    let answer = daemon::features::registered::answer(&question).expect("answer the question");
    commands::output::outprintln!("{answer}");
}
