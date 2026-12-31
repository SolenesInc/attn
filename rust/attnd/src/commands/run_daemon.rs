//! The daemon's process: what comes before the daemon starts, and what it exits with.

#[cfg(debug_assertions)]
use attnd_base::outprintln;

use attn_foundation::{config, faultpoint};
use attn_machine::daemonctl;

use crate::prelude::*;
use attnd_base::errprintln;
use attnd_commands::run_daemon::{
    MAX_BLOCKING_THREADS, MAX_WORKER_THREADS, THREAD_KEEP_ALIVE, WORKER_STACK,
    outlive_file_size_limit, preflight,
};
use attnd_daemon::StartError;
use attnd_state::daemon::Daemon;

/// What the process exits with.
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
    #[expect(
        clippy::disallowed_methods,
        reason = "daemon startup runs before the async runtime starts"
    )]
    let checked =
        daemonctl::exit_when_harness_goes().and_then(|()| attn_rt::files::here(|fs| preflight(fs)));
    if let Err(err) = checked {
        signal.fail(&err);
        errprintln!("{err}");
        return 1;
    }
    attn_rt::panics::install(
        config::data_dir().as_ref(),
        attnd_documents::attnsync::catches,
    );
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

#[cfg(debug_assertions)]
pub fn print_registered_features() {
    let question = std::io::read_to_string(std::io::stdin()).expect("read the question");
    let answer =
        crate::daemon::features::registered::answer(&question).expect("answer the question");
    outprintln!("{answer}");
}
