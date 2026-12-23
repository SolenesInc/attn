mod buildinfo;
mod config;
mod daemon;
mod daemonctl;
mod launchenv;
mod layouttree;
mod logging;
mod pausepoints;
mod pty;
mod pty_launch;
mod ptybackend;
mod ptyhost;
mod ptyworker;
mod random;
mod sessionmonitor;
mod store;
mod unconverted;

use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use serde_json::json;

// The rule's numbers, not measured yet: the results file records what they cost.
const MAX_WORKER_THREADS: usize = 4;
const MAX_BLOCKING_THREADS: usize = 16;
const THREAD_KEEP_ALIVE: Duration = Duration::from_secs(15);
const DRAIN_REPORT_DIR: Option<&str> = option_env!("ATTND_DRAIN_REPORT");

#[allow(clippy::disallowed_methods)]
fn run() -> ExitCode {
    let mut signal = match daemonctl::take_startup_signal() {
        Ok(signal) => signal,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::from(1);
        }
    };
    let checked = attn_rt::files::here(config::check_isolated)
        .and_then(|()| daemonctl::exit_when_harness_goes());
    if let Err(err) = checked {
        signal.fail(&err);
        eprintln!("{err}");
        return ExitCode::from(1);
    }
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
        let d = match daemon::Daemon::start(&mut signal).await {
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
        match DRAIN_REPORT_DIR {
            Some(dir) => stop_on_sigterm(d, dir).await,
            None => std::future::pending().await,
        }
    });
    runtime.shutdown_background();
    code
}

fn alive_tasks() -> usize {
    tokio::runtime::Handle::current()
        .metrics()
        .num_alive_tasks()
}

/// How long tokio took to stop counting the last task. A task lets go of its lifetime in its last statement, and tokio
/// takes it off its list a moment later. None when a task is still alive after a second, which is one left behind.
fn settle() -> Option<std::time::Duration> {
    let since = std::time::Instant::now();
    while alive_tasks() > 0 {
        if since.elapsed() > std::time::Duration::from_secs(1) {
            return None;
        }
        std::thread::yield_now();
    }
    Some(since.elapsed())
}

/// Only in a build that asks for the report. Go's attnd ends at once on SIGTERM and never runs its Daemon.Stop, and so does
/// every other build.
async fn stop_on_sigterm(d: Arc<daemon::Daemon>, dir: &str) -> ExitCode {
    let Ok(mut terminated) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    else {
        return ExitCode::from(1);
    };
    terminated.recv().await;
    let stopping = std::time::Instant::now();
    d.stop().await;
    let (stop_ms, tasks_left) = (stopping.elapsed().as_millis() as u64, alive_tasks());
    let settled_us = settle().map(|took| took.as_micros() as u64);
    let report = json!({
        "pid": std::process::id(), "data_dir": d.data_root, "stop_ms": stop_ms,
        "tracked_left": d.life.stragglers(), "tasks_left": tasks_left, "settled_us": settled_us,
    });
    let path = format!("{dir}/{}.json", std::process::id());
    let _ = attn_rt::files::run(move |fs| fs.write(path, report.to_string())).await;
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let identity = |name: &str| args.iter().any(|arg| arg == name);
    if identity("--build-info-json") {
        println!(
            "{}",
            json!({"version": buildinfo::VERSION, "sourceFingerprint": buildinfo::SOURCE_FINGERPRINT, "protocolVersion": attn_protocol::PROTOCOL_VERSION})
        );
        return ExitCode::SUCCESS;
    }
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words[..] {
        [] | ["daemon"] => run(),
        ["version", ..] => {
            println!(
                "{}",
                json!({"version": buildinfo::VERSION, "sourceFingerprint": buildinfo::SOURCE_FINGERPRINT, "protocolVersion": attn_protocol::PROTOCOL_VERSION, "snapshotFormat": buildinfo::SNAPSHOT_FORMAT})
            );
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("attnd: {} is not converted", words.join(" "));
            ExitCode::from(2)
        }
    }
}
