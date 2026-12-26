use std::process::Stdio;
use std::time::Duration;

use attn_foundation::config;
use attn_rt::files::{self, Fs};
use attn_rt::golang::{duration_string, filepath, parse_duration, tolerant_text};
use attn_rt::{CancelCtx, CtxError, gojson};
use tokio::io::AsyncReadExt;

use super::{BUNDLE_NAME, Install, Kind, Log};
use crate::disk;
use crate::process::{Tool, combined, finish, output, start, start_combined};

pub const BUILD_TIMEOUT_ENV: &str = "ATTN_UPDATE_BUILD_TIMEOUT";
/// 59m51s cold with this daemon on a 3-core macOS runner (run 51936272832).
const DEFAULT_BUILD_TIMEOUT: Duration = Duration::from_hours(3);
pub const STEP_TIMEOUT_ENV: &str = "ATTN_UPDATE_STEP_TIMEOUT";
/// For the steps that take seconds on a healthy install: the git fetch (0.5s measured) and make install-staged, which copies
/// the staged files.
const DEFAULT_STEP_TIMEOUT: Duration = Duration::from_mins(5);
/// How long a step's output may stay open after its process.
const OUTPUT_ENDS_WITHIN: Duration = Duration::from_secs(10);
/// How much of the end of a step's output is looked at for the reason of its failure.
const TAIL: usize = 4096;

pub fn build_timeout_from_env() -> Duration {
    duration_from_env(BUILD_TIMEOUT_ENV, DEFAULT_BUILD_TIMEOUT)
}

pub fn step_timeout_from_env() -> Duration {
    duration_from_env(STEP_TIMEOUT_ENV, DEFAULT_STEP_TIMEOUT)
}

fn duration_from_env(name: &str, fallback: Duration) -> Duration {
    let limit = parse_duration(&config::env(name));
    limit.filter(|limit| !limit.is_zero()).unwrap_or(fallback)
}

pub async fn limited_step(
    ctx: &CancelCtx,
    what: &str,
    step: impl AsyncFnOnce(&CancelCtx) -> Result<(), String>,
) -> Result<(), String> {
    let limit = step_timeout_from_env();
    let (limited, _cancel) = ctx.with_timeout(limit);
    let done = step(&limited).await;
    if done.is_err() && limited.err() == Some(CtxError::DeadlineExceeded) {
        let limit = duration_string(limit);
        return Err(format!(
            "{what} did not finish within its {limit} limit ({STEP_TIMEOUT_ENV})"
        ));
    }
    done
}

/// How this install gets its next version, and into which folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub kind: Kind,
    pub repository: String,
    pub dir: String,
    pub instance: String,
    /// What the new version takes the place of.
    pub root: String,
    pub staged: bool,
}

pub fn install_root(fs: &Fs, executable: &str, instance: &str) -> Result<String, String> {
    let root = config::app_path_for_instance(instance);
    if is_inside(&resolved(fs, executable), &resolved(fs, &root)) {
        return Ok(root);
    }
    let command = match instance {
        "" => "make install".into(),
        instance => format!("make install INSTANCE={instance}"),
    };
    Err(format!(
        "attn cannot update itself here: {executable} is not inside this install's app, {root}. Run {command}"
    ))
}

fn resolved(fs: &Fs, path: &str) -> String {
    filepath::eval_symlinks(fs, path).unwrap_or_else(|_| filepath::clean(path))
}

fn is_inside(path: &str, dir: &str) -> bool {
    let relative = filepath::rel(dir, path);
    relative.is_ok_and(|way| way != "." && way != ".." && !way.starts_with("../"))
}

impl Plan {
    /// `origin_worktree` is where a named instance was installed from.
    pub async fn new(
        install: &Install,
        data_dir: &str,
        origin_worktree: &str,
    ) -> Result<Plan, String> {
        match install.kind {
            Kind::Unknown => return Err(install.refusal_naming_channel()),
            Kind::Outpost => {
                let why = "an outpost updates from its home; update attn from the home's app";
                return Err(why.into());
            }
            Kind::ReleaseApp | Kind::ReleaseBinary => return Plan::of_release(install, data_dir),
            Kind::Source | Kind::NamedInstance => {}
        }
        let (facts, origin) = (install.facts.clone(), origin_worktree.to_string());
        let mut plan = Plan {
            kind: install.kind,
            instance: facts.instance.clone(),
            ..Plan::default()
        };
        if plan.kind == Kind::NamedInstance {
            let there = move |fs: &Fs| -> Result<Plan, String> {
                plan.root = install_root(fs, &facts.executable, &facts.instance)?;
                let instance = &plan.instance;
                if origin.is_empty() {
                    return Err(format!(
                        "instance {instance} has no recorded origin worktree. Run make install INSTANCE={instance} from its worktree"
                    ));
                }
                disk::stat(fs, &origin).map_err(|err| {
                    format!("instance {instance}'s origin worktree {origin} is gone: {err}")
                })?;
                plan.repository.clone_from(&origin);
                plan.dir = origin;
                Ok(plan)
            };
            return files::outside(|fs| there(fs)).await;
        }
        let there = move |fs: &Fs| -> Result<Plan, String> {
            plan.root = install_root(fs, &facts.executable, &facts.instance)?;
            plan.repository = facts.repository;
            let repository = &plan.repository;
            if repository.is_empty() {
                let why =
                    "this build records no repository path. Run make install from your checkout";
                return Err(why.into());
            }
            disk::stat(fs, repository).map_err(|err| {
                format!("the repository this build came from, {repository}, is gone: {err}")
            })?;
            Ok(plan)
        };
        let mut plan = files::outside(|fs| there(fs)).await?;
        let repository = &plan.repository;
        let remote = Tool::new("git", ["-C", repository, "remote", "get-url", "origin"]);
        let (printed, ended) = combined(&CancelCtx::background(), &remote).await;
        ended.map_err(|failure| {
            let why = last_line(&printed, &failure.text);
            format!("the repository {repository} has no origin remote: {why}")
        })?;
        plan.dir = filepath::join(&[data_dir, "update-source"]);
        Ok(plan)
    }

    /// For a tree that somebody else built already.
    pub fn of_staged(fs: &Fs, install: &Install, staged_dir: &str) -> Result<Plan, String> {
        if !matches!(install.kind, Kind::Source | Kind::NamedInstance) {
            let label = install.kind.label();
            return Err(format!("a {label} install does not install a staged tree"));
        }
        let instance = &install.facts.instance;
        Ok(Plan {
            kind: install.kind,
            repository: staged_dir.into(),
            dir: staged_dir.into(),
            instance: instance.clone(),
            root: install_root(fs, &install.facts.executable, instance)?,
            staged: true,
        })
    }

    /// Puts the newest commit of main into the plan's folder, and says which it is. A plan that builds where it is does
    /// nothing, and names none.
    pub async fn checkout(
        &self,
        ctx: &CancelCtx,
        env: &[String],
        log: &Log,
    ) -> Result<String, String> {
        if self.kind != Kind::Source || self.staged {
            return Ok(String::new());
        }
        let (repository, dir) = (&self.repository[..], &self.dir[..]);
        let git = async |ctx: &CancelCtx, dir: &str, args: &[&str]| {
            run_in(
                ctx,
                dir,
                env,
                log,
                "git",
                args.iter().map(|arg| (*arg).into()).collect(),
            )
            .await
        };
        let fetched = limited_step(ctx, "git fetch", async |ctx| {
            git(ctx, repository, &["fetch", "--no-tags", "origin", "main"]).await
        });
        fetched
            .await
            .map_err(|err| format!("could not fetch main from origin in {repository}: {err}"))?;
        let head = Tool::new("git", ["-C", repository, "rev-parse", "FETCH_HEAD"]);
        let head = output(ctx, &head).await;
        head.ended.map_err(|failure| {
            format!("read the fetched commit in {repository}: {}", failure.text)
        })?;
        let commit = tolerant_text(&head.stdout).trim().to_string();
        let kept = filepath::join(&[dir, ".git"]);
        if files::run(move |fs| fs.metadata(kept).is_ok()).await {
            let moved = git(ctx, dir, &["checkout", "--force", "--detach", &commit]).await;
            moved.map_err(|err| format!("move {dir} to {commit}: {err}"))?;
            let cleaned = git(ctx, dir, &["clean", "-fd"]).await;
            cleaned.map_err(|err| format!("clean {dir}: {err}"))?;
            return Ok(commit);
        }
        let pruned = git(ctx, repository, &["worktree", "prune"]).await;
        pruned.map_err(|err| format!("prune worktrees in {repository}: {err}"))?;
        let add = ["worktree", "add", "--force", "--detach", dir, &commit];
        let added = git(ctx, repository, &add).await;
        added.map_err(|err| format!("create the build worktree {dir}: {err}"))?;
        Ok(commit)
    }

    pub async fn build(&self, ctx: &CancelCtx, env: &[String], log: &Log) -> Result<(), String> {
        if self.staged {
            return Ok(());
        }
        let mut env = env.to_vec();
        env.push(format!("REPOSITORY_PATH={}", self.repository));
        let args = make_args("build-app", &self.instance);
        run_in(ctx, &self.dir, &env, log, "make", args).await
    }

    pub fn staged_daemon(&self) -> String {
        match self.kind {
            Kind::ReleaseApp => {
                filepath::join(&[&self.dir, BUNDLE_NAME, "Contents", "MacOS", "attnd"])
            }
            _ => filepath::join(&[&self.dir, "attnd"]),
        }
    }
}

pub fn make_args(target: &str, instance: &str) -> Vec<String> {
    let mut args = vec![target.to_string()];
    if !instance.is_empty() {
        args.push(format!("INSTANCE={instance}"));
    }
    args
}

/// Puts the staged tree in `dir` in the place of the instance's installed app. What make prints goes to this process's own
/// output.
pub async fn install_staged(ctx: &CancelCtx, dir: &str, instance: &str) -> Result<(), String> {
    let done = limited_step(ctx, "make install-staged", async |ctx| {
        let tool = Tool {
            dir: Some(dir).filter(|dir| !dir.is_empty()),
            group: true,
            ..Tool::new("make", make_args("install-staged", instance))
        };
        let pipes = [Stdio::null(), Stdio::inherit(), Stdio::inherit()];
        let child = start(ctx, &tool, pipes).await.map_err(|err| err.text)?;
        let (ended, _) = finish(ctx, child, true, None, async {}).await;
        ended.map_err(|err| err.text)
    });
    done.await
        .map_err(|err| format!("make install-staged: {err}"))
}

gojson::from_json! {
    /// What a build says it is.
    #[derive(Clone, PartialEq)]
    #[serde(rename_all = "camelCase")]
    pub struct StagedBuild {
        pub version: String,
        pub protocol_version: String,
        pub source_fingerprint: String,
    }
}

pub async fn read_staged_build(ctx: &CancelCtx, daemon: &str) -> Result<StagedBuild, String> {
    let failed = |why: String| format!("read the build's identity from {daemon}: {why}");
    let printed = output(ctx, &Tool::new(daemon, ["--build-info-json"])).await;
    printed.ended.map_err(|failure| failed(failure.text))?;
    gojson::parse(&printed.stdout).map_err(|err| failed(err.to_string()))
}

/// Asks the new build whether it can open the database.
pub async fn check_database(
    ctx: &CancelCtx,
    daemon: &str,
    db_path: &str,
    build: &(impl std::fmt::Display + Sync),
) -> Result<(), String> {
    let (printed, ended) = combined(ctx, &Tool::new(daemon, ["--check-schema", db_path])).await;
    ended.map_err(|failure| {
        let why = last_line(&printed, &failure.text);
        format!("build {build} refuses this database: {why}")
    })
}

/// Runs a step whose output goes to the log. The error is the last line that says something.
pub(super) async fn run_in(
    ctx: &CancelCtx,
    dir: &str,
    env: &[String],
    log: &Log,
    program: &str,
    args: Vec<String>,
) -> Result<(), String> {
    let _ = log
        .write(format!(">>> {program} {} (in {dir})\n", args.join(" ")))
        .await;
    let tool = Tool {
        dir: Some(dir),
        env: Some(env),
        group: true,
        ..Tool::new(program, args)
    };
    let (child, printed) = start_combined(ctx, &tool).await.map_err(|err| err.text)?;
    let tail = parking_lot::Mutex::new(Vec::new());
    let copying = async {
        let mut printed = printed;
        let mut chunk = vec![0; 32 << 10];
        loop {
            let count = match printed.read(&mut chunk).await {
                Ok(0) | Err(_) => return Ok(()),
                Ok(count) => count,
            };
            log.write(&chunk[..count]).await?;
            let mut tail = tail.lock();
            tail.extend_from_slice(&chunk[..count]);
            let over = tail.len().saturating_sub(TAIL);
            tail.drain(..over);
        }
    };
    let delay = Some(OUTPUT_ENDS_WITHIN);
    let (ended, copied) = finish(ctx, child, true, delay, copying).await;
    let failed = match (ended, copied) {
        (Err(failure), _) => failure.text,
        (Ok(()), Some(Err(why))) => why,
        (Ok(()), None) => "exec: WaitDelay expired before I/O complete".into(),
        (Ok(()), Some(Ok(()))) => return Ok(()),
    };
    let tail = tail.lock();
    Err(last_line(&tail, &failed))
}

/// The last line of an output that is not make's, or else `failed`.
pub(super) fn last_line(output: &[u8], failed: &str) -> String {
    let text = tolerant_text(output);
    let mut lines = text.trim().rsplit('\n').map(str::trim);
    let said = lines.find(|line| !line.is_empty() && !is_make_chatter(line));
    said.unwrap_or(failed).to_string()
}

fn is_make_chatter(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("make") else {
        return false;
    };
    let rest = match rest.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
        Some((level, rest)) if !level.is_empty() && level.bytes().all(|b| b.is_ascii_digit()) => {
            rest
        }
        _ => rest,
    };
    [": Entering directory", ": Leaving directory"]
        .iter()
        .any(|chatter| rest.starts_with(chatter))
}
