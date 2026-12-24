use std::ffi::CStr;
use std::io::Error;
use std::process::Stdio;
use std::time::Duration;

use attn_foundation::config;
use attn_machine::run::start_error;
use attn_machine::supervise::exit_of;
use attn_rt::files::Fs;
use attn_rt::golang::{duration_string, tolerant_text};
use attn_rt::{CancelCtx, CtxError, process};
use tokio::io::AsyncReadExt;

// Go's receipt: fish, zsh and bash took at most 0.59 s over 10,330 captures at load up to 61 on a Mac and a 16-core Linux
// box (2026-11-07). Full test suites have stalled a capture past 2 s.
pub const SHELL_ENV_TIMEOUT: Duration = Duration::from_secs(10);
// Go's receipt: killing fish, zsh or bash closed its stdout within 3.6 ms over 50 kills each at load 22.
const STDOUT_CLOSE_LIMIT: Duration = Duration::from_millis(500);

/// The shell of the account. A Mac asks the account first, because an app from the Dock has the SHELL of launchd.
pub fn user_login_shell(_: &Fs) -> String {
    let named = config::env("SHELL").trim().to_string();
    let account = account_shell().trim().to_string();
    let asked = if cfg!(target_os = "macos") {
        [account, named]
    } else {
        [named, account]
    };
    let mut asked = asked.into_iter();
    asked
        .find(|shell| !shell.is_empty())
        .unwrap_or_else(|| "/bin/bash".into())
}

/// It can read files and ask a directory service, so only a function that has an Fs calls it.
fn account_shell() -> String {
    let mut account: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found = std::ptr::null_mut();
    // sysconf(_SC_GETPW_R_SIZE_MAX) says 1,024 on Linux and 4,096 on a Mac.
    let mut text = vec![0; 64 << 10];
    unsafe {
        let (account, found) = (&raw mut account, &raw mut found);
        libc::getpwuid_r(
            libc::getuid(),
            account,
            text.as_mut_ptr(),
            text.len(),
            found,
        );
    }
    if found.is_null() || account.pw_shell.is_null() {
        return String::new();
    }
    let shell = unsafe { CStr::from_ptr(account.pw_shell) };
    shell.to_string_lossy().into_owned()
}

pub fn preferred_shell_candidates(primary: &str) -> Vec<String> {
    let system: &[&str] = if cfg!(target_os = "macos") {
        &["/bin/zsh", "/bin/bash", "/bin/sh"]
    } else {
        &["/bin/bash", "/bin/sh"]
    };
    let mut candidates: Vec<String> = Vec::new();
    for shell in [primary.trim()].iter().chain(system) {
        if !shell.is_empty() && !candidates.iter().any(|seen| seen == shell) {
            candidates.push(shell.to_string());
        }
    }
    candidates
}

/// What the login shell exports once its startup files have run.
pub async fn read_login_shell_env(ctx: &CancelCtx, shell: &str) -> Result<Vec<String>, String> {
    let (ctx, _done) = ctx.with_timeout(SHELL_ENV_TIMEOUT);
    let mut command = process::command(shell);
    command.arg("-l");
    if shell.ends_with("zsh") {
        command.arg("-i");
    }
    command
        .args(["-c", "env -0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let ended = |why: CtxError| match why {
        CtxError::DeadlineExceeded => {
            format!("timeout after {}", duration_string(SHELL_ENV_TIMEOUT))
        }
        why => why.to_string(),
    };
    if let Some(why) = ctx.err() {
        return Err(ended(why));
    }
    let started = process::spawn(SHELL_ENV_TIMEOUT, command).await;
    let mut child = started.map_err(|err| start_error(shell, &err))?;
    let Some(mut from) = child.stdout.take() else {
        return Err(start_error(shell, &Error::other("no stdout")));
    };
    let mut output = Vec::new();
    let ending = async {
        tokio::select! {
            biased;
            exit = child.wait() => Ok(exit),
            why = ctx.done() => {
                let _ = child.start_kill();
                let _ = child.wait().await;
                Err(why)
            }
        }
    };
    let (exit, _) =
        process::drained(STDOUT_CLOSE_LIMIT, ending, from.read_to_end(&mut output)).await;
    let failed = exit_of(&exit.map_err(ended)?).error;
    if !failed.is_empty() {
        return Err(failed);
    }
    let env = parse_null_separated_env(&output);
    if env.is_empty() {
        return Err("it printed no environment".into());
    }
    Ok(env)
}

fn parse_null_separated_env(output: &[u8]) -> Vec<String> {
    let entries = output.split(|byte| *byte == 0);
    entries
        .filter(|entry| entry.contains(&b'='))
        .map(|entry| tolerant_text(entry).into_owned())
        .collect()
}
