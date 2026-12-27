//! The daemon's process: what comes before the daemon starts, and what it exits with.

use std::time::Duration;

use attn_foundation::{config, faultpoint};
use attn_machine::daemonctl;
use attn_rt::files::Fs;
use tokio::signal::unix::{SignalKind, signal};

use super::errprintln;
#[cfg(debug_assertions)]
use super::outprintln;
use crate::daemon::{Daemon, StartError};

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
pub fn run_daemon() -> i32 {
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
        let d = match Daemon::start(&mut signal, by_home_unit, listeners).await {
            Ok(d) => d,
            Err(err) => {
                match err {
                    StartError::AlreadyRunning(_) => signal.already_running(),
                    StartError::Failed(_) => signal.fail(&err.to_string()),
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

#[cfg(debug_assertions)]
pub fn print_registered_features() {
    let question = std::io::read_to_string(std::io::stdin()).expect("read the question");
    let answer =
        crate::daemon::features::registered::answer(&question).expect("answer the question");
    outprintln!("{answer}");
}
