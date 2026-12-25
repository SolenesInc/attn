use std::process::Stdio;

use attn_rt::golang::text::os_error;
use attn_rt::{CancelCtx, golang, process};
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;

use crate::supervise::{START_DEADLINE, exit_of};

pub struct Ran {
    /// What it wrote to its output and its errors, in the order it wrote.
    pub output: String,
    pub ended: Result<(), String>,
    /// False for a command that never started.
    pub started: bool,
}

impl Ran {
    pub fn failed(why: String) -> Ran {
        Ran {
            output: String::new(),
            ended: Err(why),
            started: false,
        }
    }
}

/// Runs a program to its end, or kills it when the context ends.
pub async fn combined_output(ctx: &CancelCtx, name: &str, args: &[&str]) -> Ran {
    let mut command = process::command(name);
    command.args(args);
    combined_output_of(ctx, name, command).await
}

/// `combined_output` of a command that its caller made for the program of that name.
pub async fn combined_output_of(ctx: &CancelCtx, name: &str, mut command: process::Command) -> Ran {
    if let Some(ended) = ctx.err() {
        return Ran::failed(ended.to_string());
    }
    command.stdin(Stdio::null()).kill_on_drop(true);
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
        started: true,
    }
}

/// Why a command did not start, in Go's words.
pub fn start_error(name: &str, err: &std::io::Error) -> String {
    if !name.contains('/') && err.kind() == std::io::ErrorKind::NotFound {
        let name = golang::quote(name);
        return format!("exec: {name}: executable file not found in $PATH");
    }
    format!("fork/exec {name}: {}", os_error(err))
}
