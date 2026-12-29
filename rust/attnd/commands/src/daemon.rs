//! `attnd daemon`: runs the daemon, starts one in the background, or stops the one that runs.

use attn_foundation::config;
use attn_machine::daemonctl;
use attn_rt::{CancelCtx, clock};

use crate::analytics::{UNKNOWN_FLAG, exit, record_usage_error};
use crate::instance::clean::{refuse_copy, running_terminal_runtimes, stop_terminals};
use crate::{is_help_arg, print_json};
use attnd_base::commands::block_on;
use attnd_base::commands::output::{write_stderr, write_stdout};
use attnd_base::{errprint, errprintln, outprintln};

pub const STOP_TERMINALS_FLAG: &str = "--terminals";

pub const HELP: &str = "usage: attn daemon [ensure|stop]

With no command, runs the daemon in the foreground.

commands:
  ensure    start the daemon in the background, or restart one that does not
            match this binary, and print the outcome as JSON: status is
            started, already_running or restarted (with a reason)
  stop      stop the running daemon. Terminals keep running in their PTY
            host or workers, so they come back when the daemon starts again
  stop --terminals
            stop the daemon and end every terminal and agent of the instance

Both act on the active instance's daemon; attn instance status names it.
";

pub fn refuse_args(command: &str, args: &[String]) {
    let Some(unknown) = args.first() else {
        return;
    };
    if args.iter().any(|arg| is_help_arg(arg)) {
        write_stdout(HELP.as_bytes());
        exit(0);
    }
    record_usage_error(&format!("daemon {command}"), UNKNOWN_FLAG);
    errprint!(
        "daemon {command}: unknown argument {}; it takes no arguments\n\n",
        attn_rt::golang::quote(unknown)
    );
    write_stderr(HELP.as_bytes());
    exit(2);
}

pub fn ensure() {
    let binary = config::executable().unwrap_or_default();
    let background = CancelCtx::background();
    match block_on(daemonctl::ensure(
        &clock::process(),
        &background,
        binary,
        daemonctl::STARTUP_TIMEOUT,
    )) {
        Ok(result) => print_json(&result),
        Err(err) => {
            errprintln!("daemon ensure error: {err}");
            exit(1);
        }
    }
}

pub fn stop(end_terminals: bool) {
    if end_terminals && let Err(err) = refuse_copy(&config::data_dir()) {
        errprintln!("daemon stop: {err}");
        exit(1);
    }
    let result = match block_on(daemonctl::stop(&config::pid_path(), "stop")) {
        Ok(result) => result,
        Err(err) => {
            errprintln!("daemon stop error: {err}");
            exit(1);
        }
    };
    if let Some(err) = result.stop_note_err {
        errprintln!(
            "daemon stop: {err}; the next daemon start will record this stop as an unexpected exit"
        );
    }
    match (result.stopped, result.forced) {
        (true, true) => outprintln!("stopped daemon (pid {}) (force-killed)", result.pid),
        (true, false) => outprintln!("stopped daemon (pid {})", result.pid),
        (false, _) => outprintln!("daemon {}", result.note),
    }
    if end_terminals {
        if let Err(err) = stop_terminals(&config::data_dir()) {
            errprintln!("daemon stop: {err}");
            exit(1);
        }
        return;
    }
    let pids = running_terminal_runtimes(&config::data_dir());
    if !pids.is_empty() {
        let pids: Vec<String> = pids.iter().map(ToString::to_string).collect();
        outprintln!(
            "terminals keep running in pids [{}] so they come back with the daemon; `attn daemon stop {STOP_TERMINALS_FLAG}` ends them",
            pids.join(" ")
        );
    }
}
