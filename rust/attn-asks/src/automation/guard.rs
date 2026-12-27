use std::pin::pin;
use std::process::Stdio;
use std::time::Duration;

use attn_rt::CancelCtx;
use attn_rt::golang::text::os_error;
use attn_rt::golang::{duration_string, tolerant_text};
use attn_rt::process;
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Child;

const GUARD_TIMEOUT: Duration = Duration::from_secs(60);
const GUARD_OUTPUT_LIMIT: usize = 64 * 1024;
const GUARD_STDERR_TAIL: usize = 2 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuardResult {
    pub output: String,
    pub failure: String,
}

/// Runs the guard's command with that environment alone, as KEY=value, or with this process's own when there is none.
pub async fn run_guard(
    ctx: &CancelCtx,
    dir: &str,
    env: Option<&[String]>,
    command: &str,
) -> GuardResult {
    run_within(ctx, GUARD_TIMEOUT, dir, env, command).await
}

#[expect(clippy::disallowed_methods, reason = "it limits a process")]
async fn run_within(
    ctx: &CancelCtx,
    limit: Duration,
    dir: &str,
    env: Option<&[String]>,
    command: &str,
) -> GuardResult {
    let mut stopped = pin!(async {
        tokio::select! {
            biased;
            why = ctx.done() => format!("guard cancelled: {why}"),
            () = tokio::time::sleep(limit) => format!("guard timed out after {}", in_seconds(limit)),
        }
    });
    let started = tokio::select! {
        biased;
        why = &mut stopped => Err(why),
        started = start(limit, dir, env, command) => started,
    };
    let ended = match started {
        Ok(mut group) => {
            let ended = tokio::select! {
                biased;
                why = &mut stopped => Err(why),
                ended = group.output() => ended,
            };
            group.end().await;
            ended
        }
        Err(failure) => Err(failure),
    };
    match ended {
        Ok(output) => GuardResult {
            output,
            failure: String::new(),
        },
        Err(failure) => GuardResult {
            output: String::new(),
            failure,
        },
    }
}

fn in_seconds(limit: Duration) -> String {
    match limit.subsec_nanos() {
        0 => format!("{}s", limit.as_secs()),
        _ => duration_string(limit),
    }
}

/// The shell of a guard, which leads the group of what it starts.
struct Group(Child);

impl Group {
    async fn output(&mut self) -> Result<String, String> {
        let (stdout, stderr) = (self.0.stdout.take(), self.0.stderr.take());
        let (output, errors) = tokio::try_join!(output(stdout), async { Ok(tail(stderr).await) })?;
        let ended = self.0.wait().await.map_err(|err| os_error(&err))?;
        if ended.success() {
            return Ok(tolerant_text(&output).trim().into());
        }
        let failure = format!("exit {}", ended.code().unwrap_or(-1));
        match tolerant_text(&errors).trim() {
            "" => Err(failure),
            errors => Err(format!("{failure}: {errors}")),
        }
    }

    /// Ends what still runs of a guard that was given up. What a guard that ended left behind goes on.
    async fn end(&mut self) {
        if self.0.id().is_some() {
            process::kill_group(&self.0);
            let _ = process::reap_group(&mut self.0).await;
        }
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        process::kill_group(&self.0);
    }
}

async fn start(
    limit: Duration,
    dir: &str,
    env: Option<&[String]>,
    command: &str,
) -> Result<Group, String> {
    let mut starting = process::command("/bin/sh");
    starting
        .args(["-c", command])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    if let Some(env) = env {
        let entries = env.iter().filter_map(|entry| entry.split_once('='));
        starting.env_clear().envs(entries);
    }
    let shell = process::spawn(limit, starting)
        .await
        .map_err(|err| format!("guard start: fork/exec /bin/sh: {}", os_error(&err)))?;
    Ok(Group(shell))
}

async fn output(pipe: Option<impl AsyncRead + Unpin>) -> Result<Vec<u8>, String> {
    let mut read = Vec::new();
    if let Some(pipe) = pipe {
        let most = GUARD_OUTPUT_LIMIT as u64 + 1;
        let _ = pipe.take(most).read_to_end(&mut read).await;
    }
    match read.len() > GUARD_OUTPUT_LIMIT {
        true => Err(format!(
            "guard printed more than {GUARD_OUTPUT_LIMIT} bytes"
        )),
        false => Ok(read),
    }
}

async fn tail(pipe: Option<impl AsyncRead + Unpin>) -> Vec<u8> {
    let mut kept = Vec::new();
    let Some(mut pipe) = pipe else {
        return kept;
    };
    let mut part = [0; GUARD_STDERR_TAIL];
    while let Ok(read @ 1..) = pipe.read(&mut part).await {
        kept.extend_from_slice(&part[..read]);
        let excess = kept.len().saturating_sub(GUARD_STDERR_TAIL);
        kept.drain(..excess);
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_guard_that_takes_too_long_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path().to_str().unwrap();
        let limit = Duration::from_millis(300);
        let ctx = CancelCtx::background();
        let ended = run_within(&ctx, limit, dir, None, "sleep 1000").await;
        assert_eq!(ended.failure, "guard timed out after 300ms");
    }
}
