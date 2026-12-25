mod agents;
mod asks;
mod conversations;
mod crew;
mod daemon;
mod delegation;
mod desktops_files;
mod documents;
mod garden;
mod home;
mod isolation;
mod machines;
mod modules;
mod monitor;
mod pausepoints;
mod phones;
mod plugins;
#[expect(dead_code)]
mod repositories;
mod sessions;
mod terminals;

use std::process::ExitCode;
use std::time::Duration;

use attn_foundation::{buildinfo, config, faultpoint};
use attn_machine::daemonctl;
use serde_json::json;

// The rule's numbers, not measured yet: the results file records what they cost.
const MAX_WORKER_THREADS: usize = 4;
const MAX_BLOCKING_THREADS: usize = 16;
const THREAD_KEEP_ALIVE: Duration = Duration::from_secs(15);

#[allow(clippy::disallowed_methods)]
fn run() -> ExitCode {
    let mut signal = match daemonctl::take_startup_signal() {
        Ok(signal) => signal,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(1);
        }
    };
    let by_home_unit = daemonctl::take_home_unit_start();
    if let Err(err) = unsafe { faultpoint::connect() } {
        signal.fail(&err);
        eprintln!("{err}");
        return ExitCode::from(1);
    }
    let checked = attn_rt::files::here(|fs| {
        isolation::check(fs)?;
        attn_foundation::pathutil::ensure_gui_path(fs);
        Ok(())
    });
    let checked = checked.and_then(|()| daemonctl::exit_when_harness_goes());
    if let Err(err) = checked {
        signal.fail(&err);
        eprintln!("{err}");
        return ExitCode::from(1);
    }
    attn_rt::panics::install(config::data_dir().as_ref());
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(cores.min(MAX_WORKER_THREADS))
        .max_blocking_threads(MAX_BLOCKING_THREADS)
        .thread_keep_alive(THREAD_KEEP_ALIVE)
        .enable_all()
        .build();
    let runtime = match runtime {
        Ok(runtime) => runtime,
        Err(err) => {
            signal.fail(&err.to_string());
            return ExitCode::from(1);
        }
    };
    let code = runtime.block_on(async {
        let d = match daemon::Daemon::start(&mut signal, by_home_unit).await {
            Ok(d) => d,
            Err(err) => {
                match err {
                    daemon::StartError::AlreadyRunning(_) => signal.already_running(),
                    daemon::StartError::Failed(_) => signal.fail(&err.to_string()),
                }
                eprintln!("daemon error: {err}");
                return ExitCode::from(1);
            }
        };
        let _daemon = d;
        std::future::pending().await
    });
    runtime.shutdown_background();
    code
}

fn main() -> ExitCode {
    attn_rt::process::launch_if_asked();
    attn_rt::process::raise_open_files();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let identity = |name: &str| args.iter().any(|arg| arg == name);
    if identity("--build-info-json") {
        println!(
            "{}",
            json!({"version": buildinfo::get().version, "sourceFingerprint": buildinfo::get().source_fingerprint, "protocolVersion": attn_protocol::PROTOCOL_VERSION})
        );
        return ExitCode::SUCCESS;
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        [] | ["daemon"] => run(),
        ["version", ..] => {
            println!(
                "{}",
                json!({"version": buildinfo::get().version, "sourceFingerprint": buildinfo::get().source_fingerprint, "protocolVersion": attn_protocol::PROTOCOL_VERSION, "snapshotFormat": buildinfo::get().snapshot_format})
            );
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("attnd: {} is not converted", words.join(" "));
            ExitCode::from(2)
        }
    }
}
