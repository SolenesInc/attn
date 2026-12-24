use std::process::Stdio;
use std::sync::Arc;

use attn_machine::supervise::{START_DEADLINE, exit_of};
use attn_rt::golang::text::os_error;
use attn_rt::golang::tolerant_text;
use attn_rt::golang::url::{Url, UserInfo};
use attn_rt::{BoxFuture, CancelCtx, process};
use tokio::io::AsyncReadExt;
use tokio::net::unix::pipe::Receiver;
use tokio::process::Command;

use super::Error;

/// What a clone printed, and why it failed.
pub type Cloned = (Vec<u8>, Result<(), String>);

/// Clones a source into a folder, with an environment of `KEY=VALUE` entries or, for None, the process's own.
pub type CloneGit =
    Arc<dyn Fn(CancelCtx, String, String, Option<Vec<String>>) -> BoxFuture<Cloned> + Send + Sync>;

pub(super) const REDACTED_SECRET: &str = "REDACTED";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Keep {
    Output,
    OutputAndErrors,
}

/// Runs a program that `/usr/bin/env` finds, to its end, or kills it when the context ends.
pub(super) async fn env_command(
    ctx: &CancelCtx,
    args: &[&str],
    dir: Option<&str>,
    env: Option<&[String]>,
    keep: Keep,
) -> Cloned {
    const ENV: &str = "/usr/bin/env";
    if let Some(ended) = ctx.err() {
        return (Vec::new(), Err(ended.to_string()));
    }
    let mut command = Command::new(ENV);
    command.args(args).stdin(Stdio::null()).kill_on_drop(true);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    if let Some(env) = env {
        command.env_clear();
        command.envs(env.iter().filter_map(|entry| entry.split_once('=')));
    }
    let piped = std::io::pipe().and_then(|(reader, writer)| {
        match keep {
            Keep::OutputAndErrors => command.stderr(writer.try_clone()?),
            Keep::Output => command.stderr(Stdio::null()),
        };
        command.stdout(writer);
        Receiver::from_owned_fd(reader.into())
    });
    let mut reader = match piped {
        Ok(reader) => reader,
        Err(err) => return (Vec::new(), Err(os_error(&err))),
    };
    let mut child = match process::spawn(START_DEADLINE, command).await {
        Ok(child) => child,
        Err(err) => {
            let why = format!("fork/exec {ENV}: {}", os_error(&err));
            return (Vec::new(), Err(why));
        }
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
    let ended = if error.is_empty() { Ok(()) } else { Err(error) };
    (output, ended)
}

pub(super) async fn git_head(
    ctx: &CancelCtx,
    checkout_dir: &str,
    env: Option<&[String]>,
) -> Result<String, Error> {
    let args = ["git", "-C", checkout_dir, "rev-parse", "HEAD"];
    let (output, ended) = env_command(ctx, &args, None, env, Keep::Output).await;
    ended.map_err(|err| Error::new(format!("read cloned plugin commit: {err}")))?;
    Ok(tolerant_text(&output).trim().to_owned())
}

pub fn is_git_source(source: &str) -> bool {
    if source.starts_with("git@") {
        return source.contains(':');
    }
    Url::parse(source).is_ok_and(|url| {
        !url.host.is_empty() && matches!(url.scheme.as_str(), "git" | "http" | "https" | "ssh")
    })
}

pub(super) async fn clone_git_source(
    ctx: &CancelCtx,
    source: &str,
    target_dir: &str,
    env: Option<&[String]>,
    clone: Option<&CloneGit>,
) -> Result<(), Error> {
    let (output, ended) = match clone {
        Some(clone) => {
            let env = env.map(<[String]>::to_vec);
            clone(ctx.clone(), source.to_owned(), target_dir.to_owned(), env).await
        }
        None => direct_git_clone(ctx, source, target_dir, env).await,
    };
    let Err(err) = ended else {
        return Ok(());
    };
    let details = redact_git_output(&tolerant_text(&output), source);
    Err(Error::new(match details.trim() {
        "" => format!("clone plugin repository: {err}"),
        details => format!("clone plugin repository: {err}: {details}"),
    }))
}

async fn direct_git_clone(
    ctx: &CancelCtx,
    source: &str,
    target_dir: &str,
    env: Option<&[String]>,
) -> Cloned {
    let args = ["git", "clone", "--depth", "1", source, target_dir];
    env_command(ctx, &args, None, env, Keep::OutputAndErrors).await
}

fn absolute_url(source: &str) -> Option<Url> {
    let url = Url::parse(source).ok()?;
    (!url.scheme.is_empty() && !url.host.is_empty()).then_some(url)
}

pub(super) fn redact_git_output(output: &str, source: &str) -> String {
    let mut output = output.replace(source, &redact_git_source(source));
    let Some(url) = absolute_url(source) else {
        return output;
    };
    let fragment = String::from_utf8_lossy(&url.fragment).into_owned();
    let mut secrets = vec![url.raw_query.clone(), fragment];
    if git_user_is_secret(&url) {
        secrets.extend(url.user.clone().map(user_text));
    }
    for secret in secrets.iter().filter(|secret| !secret.is_empty()) {
        output = output.replace(secret.as_str(), REDACTED_SECRET);
    }
    output
}

pub(super) fn redact_git_source(source: &str) -> String {
    let Some(mut url) = absolute_url(source) else {
        return source.to_owned();
    };
    if git_user_is_secret(&url) {
        url.user = Some(UserInfo::named(REDACTED_SECRET));
    }
    if !url.raw_query.is_empty() {
        url.raw_query = REDACTED_SECRET.to_owned();
    }
    if !url.fragment.is_empty() {
        url.set_fragment(REDACTED_SECRET);
    }
    url.to_string()
}

fn user_text(user: UserInfo) -> String {
    let mut only_user = Url::default();
    only_user.user = Some(user);
    let text = only_user.to_string();
    let text = text.strip_prefix("//").unwrap_or(&text);
    text.strip_suffix('@').unwrap_or(text).to_owned()
}

fn git_user_is_secret(url: &Url) -> bool {
    url.user.as_ref().is_some_and(|user| {
        let has_password = user_text(user.clone()).contains(':');
        has_password || url.scheme != "ssh"
    })
}
