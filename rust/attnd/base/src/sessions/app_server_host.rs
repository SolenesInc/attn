use std::io;
use std::io::ErrorKind;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use attn_harness::Error;
use attn_harness::harness::BinaryRun;
use attn_machine::jobs;
use attn_machine::supervise::describe;
use attn_rt::{CancelCtx, process};
use attn_terminals::ptybackend;
use attn_terminals::ptybackend::Kind as PtyError;

use attnd_macros::methods;
use attnd_state::sessions::app_server_host::HarnessCron;

#[methods]
impl HarnessCron {
    pub fn handler(&self) -> jobs::Handler {
        let run = self.run.clone();
        Arc::new(move |ctx, _| {
            let run = run(ctx);
            Box::pin(async move {
                match run.await {
                    Ok(()) => Ok(String::new()),
                    Err(err) => Err(err.to_string().into()),
                }
            })
        })
    }
}

fn not_found() -> Error {
    io::Error::from(ErrorKind::NotFound).into()
}

/// The error of the terminal host, or that the terminal is not there.
pub fn of_terminal(err: ptybackend::Error) -> Error {
    match err.is(PtyError::SessionNotFound) {
        true => not_found(),
        false => err.into(),
    }
}

/// A start still needs a limit of its own. A year is past every start that ends.
const LONGEST_START: Duration = Duration::from_secs(365 * 24 * 60 * 60);

pub async fn run_binary(
    ctx: &CancelCtx,
    binary: &str,
    args: &[&str],
    env: Vec<String>,
) -> BinaryRun {
    let mut command = process::command(binary);
    let env = env.iter().filter_map(|entry| entry.split_once('='));
    command.args(args).env_clear().envs(env).kill_on_drop(true);
    command.stdin(Stdio::null());
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let refused = |output, why: String, stderr: &[u8]| {
        let (args, stderr) = (args.join(" "), String::from_utf8_lossy(stderr));
        let words = format!("{binary} {args}: {why}: {}", stderr.trim());
        BinaryRun {
            output,
            ended: Err(words.into()),
        }
    };
    let run = async {
        let child = process::spawn(LONGEST_START, command).await?;
        child.wait_with_output().await
    };
    match ctx.wait(run).await {
        Err(err) => BinaryRun {
            output: Vec::new(),
            ended: Err(err.into()),
        },
        Ok(Err(err)) => refused(Vec::new(), attn_rt::golang::text::os_error(&err), b""),
        Ok(Ok(done)) if done.status.success() => BinaryRun {
            output: done.stdout,
            ended: Ok(()),
        },
        Ok(Ok(done)) => {
            let why = describe(done.status);
            refused(done.stdout, why, &done.stderr)
        }
    }
}
