use std::ffi::OsString;

use attn_rt::CancelCtx;

use super::identity::parse_remote;
use crate::error::Cause;
use crate::process::{self, Answer, Process};

pub fn last_line(text: &str) -> &str {
    text.trim().rsplit('\n').next().unwrap_or_default().trim()
}

fn process<'a>(program: &'a str, args: &[&str], answer: Answer<'a>) -> Process<'a> {
    Process {
        program,
        args: args.iter().map(|arg| (*arg).into()).collect(),
        dir: None,
        env: None,
        stdin: None,
        answer,
    }
}

/// How this machine is signed in to the host of a clone's address, in words for the user.
pub async fn forge_sign_in(ctx: &CancelCtx, clone_url: &str) -> String {
    let forge = parse_remote(clone_url).map_or_else(String::new, |id| id.host);
    let mut facts = Vec::new();
    let status = ["auth", "status", "--hostname", &forge];
    match process::run(ctx, &|| {}, process("gh", &status, Answer::Stdout))
        .await
        .1
    {
        None => facts.push("gh is signed in".to_string()),
        Some(err) if *err.cause() == Cause::ProgramMissing => {}
        Some(_) => facts.push("gh is not signed in".to_string()),
    }
    facts.push(if !clone_url.starts_with("https://") {
        ssh_sign_in(ctx, clone_url, &forge).await
    } else if has_credential(ctx, &forge).await {
        format!("git has a credential for https://{forge}")
    } else {
        format!("git has no credential for https://{forge}")
    });
    format!("{forge} sign-in on this machine: {}", facts.join(" · "))
}

async fn has_credential(ctx: &CancelCtx, forge: &str) -> bool {
    let mut env: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    env.extend([
        ("GIT_TERMINAL_PROMPT".into(), "0".into()),
        ("GIT_ASKPASS".into(), OsString::new()),
        ("SSH_ASKPASS".into(), OsString::new()),
    ]);
    let fill = Process {
        env: Some(env),
        stdin: Some(format!("protocol=https\nhost={forge}\n\n").into_bytes()),
        ..process("git", &["credential", "fill"], Answer::Stdout)
    };
    let (out, failed) = process::run(ctx, &|| {}, fill).await;
    failed.is_none() && String::from_utf8_lossy(&out).contains("password=")
}

async fn ssh_sign_in(ctx: &CancelCtx, clone_url: &str, forge: &str) -> String {
    let address = clone_url.strip_prefix("ssh://").unwrap_or(clone_url);
    let user = match address.split_once('@') {
        Some((user, _)) if !user.is_empty() => user,
        _ => "git",
    };
    let login = format!("{user}@{forge}");
    let args = [
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "ConnectTimeout=10",
        &login,
    ];
    let ssh = process("ssh", &args, Answer::Combined);
    let (out, _) = process::run(ctx, &|| {}, ssh).await;
    match last_line(&String::from_utf8_lossy(&out)) {
        "" => format!("ssh to {login} answered nothing"),
        reply => format!("ssh to {login}: {reply}"),
    }
}
