pub mod db;
pub mod debug_attention;
pub mod instance;
pub mod outpost_install;
pub mod output;
pub mod pr;
pub mod update_apply;

use std::process::Stdio;

use attn_machine::run::{Ran, combined_output, start_error};
use attn_machine::supervise::exit_of;
use attn_rt::files::Outside;
use attn_rt::process::std_command;
use attn_rt::{CancelCtx, files};

/// Files on the calling thread, which is this program's first and may wait for a disk. Work inside a runtime that also has
/// something else to do calls attn_rt::files::run.
pub fn disk<T>(work: impl FnOnce(&Outside) -> T) -> T {
    #[expect(
        clippy::disallowed_methods,
        reason = "CLI command runs synchronously outside the daemon runtime"
    )]
    files::here(work)
}

/// Starts a runtime of one thread for a command that calls something async. Most commands need none.
pub fn block_on<T>(work: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap_or_else(|err| panic!("start the runtime: {err}"))
        .block_on(work)
}

/// Go's exec.Command(...).Run(), with nothing connected.
pub fn run_tool(name: &str, args: &[&str]) -> Result<(), String> {
    let mut tool = std_command(name);
    tool.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = tool.spawn().map_err(|err| start_error(name, &err))?;
    match exit_of(&child.wait()).error {
        ended if ended.is_empty() => Ok(()),
        ended => Err(ended),
    }
}

/// Go's exec.Command(...).CombinedOutput().
pub fn tool_output(name: &str, args: &[&str]) -> Ran {
    block_on(combined_output(&CancelCtx::background(), name, args))
}
