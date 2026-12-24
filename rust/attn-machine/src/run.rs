use std::process::Stdio;

use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, golang, process};
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;
use tokio::process::Command;

use crate::supervise::{START_DEADLINE, exit_of};

pub(crate) struct Ran {
    /// What it wrote to its output and its errors, in the order it wrote.
    pub output: String,
    pub ended: Result<(), String>,
}

impl Ran {
    fn failed(why: String) -> Ran {
        Ran {
            output: String::new(),
            ended: Err(why),
        }
    }
}

/// Runs a command to its end, or kills it when the context ends.
pub(crate) async fn combined_output(ctx: &CancelCtx, name: &str, args: &[&str]) -> Ran {
    if let Some(ended) = ctx.err() {
        return Ran::failed(ended.to_string());
    }
    let mut command = Command::new(name);
    command.args(args).stdin(Stdio::null()).kill_on_drop(true);
    let piped = std::io::pipe().and_then(|(reader, writer)| {
        command.stdout(writer.try_clone()?).stderr(writer);
        Receiver::from_owned_fd(reader.into())
    });
    let mut reader = match piped {
        Ok(reader) => reader,
        Err(err) => return Ran::failed(os_error(&err)),
    };
    let mut child = match process::spawn(START_DEADLINE, command).await {
        Ok(child) => child,
        Err(err) => return Ran::failed(start_error(name, &err)),
    };
    let mut output = Vec::new();
    let ended = async {
        tokio::select! {
            biased;
            _ = ctx.done() => {
                let _ = child.start_kill();
            }
            ended = child.wait() => return ended,
        }
        child.wait().await
    };
    let (_, ended) = tokio::join!(reader.read_to_end(&mut output), ended);
    let error = exit_of(&ended).error;
    Ran {
        output: golang::tolerant_text(&output).into_owned(),
        ended: if error.is_empty() { Ok(()) } else { Err(error) },
    }
}

/// Why a command did not start, in Go's words.
pub(crate) fn start_error(name: &str, err: &std::io::Error) -> String {
    if !name.contains('/') && err.kind() == std::io::ErrorKind::NotFound {
        let name = golang::quote(name);
        return format!("exec: {name}: executable file not found in $PATH");
    }
    format!("fork/exec {name}: {}", os_error(err))
}
