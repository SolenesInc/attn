use std::io::ErrorKind;
use std::sync::LazyLock;

use attn_foundation::launchenv;
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::PathError;
use attn_rt::golang::{self, filepath, quote, tolerant_text};
use attn_rt::keyed::KeyedLocks;
use sha2::{Digest, Sha256};

use super::Error;
use super::download::download_release;
use crate::bridge::Build;
use crate::disk;
use crate::process::{Tool, combined};

pub const HOST_BINARY: &str = attn_ptyhost::ptyhost::BINARY_NAME;

/// Which build is wanted, and where it may come from.
#[derive(Clone, Debug, Default)]
pub struct Request {
    pub build: Build,
    pub channel: String,
    pub repository: String,
    pub release_source: String,
    pub cache: String,
    pub platform: String,
    /// What the build runs with, each entry NAME=value.
    pub env: Vec<String>,
}

/// The paths of the three programs of a build.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Binaries {
    pub attn: String,
    pub attnd: String,
    pub host: String,
}

impl Binaries {
    pub fn within(dir: &str) -> Binaries {
        Binaries {
            attn: filepath::join(&[dir, "attn"]),
            attnd: filepath::join(&[dir, "attnd"]),
            host: filepath::join(&[dir, HOST_BINARY]),
        }
    }

    fn complete(&self, fs: &Fs) -> bool {
        let filled = |path: &String| fs.metadata(path).is_ok_and(|info| info.len() > 0);
        [&self.attn, &self.attnd, &self.host]
            .into_iter()
            .all(filled)
    }
}

static BUILDING: LazyLock<KeyedLocks<String>> = LazyLock::new(KeyedLocks::default);

fn cache_key(build: &Build) -> String {
    let identity = golang::json(build).unwrap_or_default();
    disk::hex(Sha256::digest(identity))
}

pub fn cache_dir(cache: &str, build: &Build, platform: &str) -> String {
    let arch = platform.strip_prefix("linux/").unwrap_or(platform);
    filepath::join(&[cache, &cache_key(build), arch])
}

/// The programs of a build that is already here.
pub fn cached(fs: &Fs, cache: &str, build: &Build, platform: &str) -> Option<Binaries> {
    let kept = Binaries::within(&cache_dir(cache, build, platform));
    kept.complete(fs).then_some(kept)
}

/// A folder that goes away with what is in it.
struct Staging(String);

impl Drop for Staging {
    fn drop(&mut self) {
        let dir = std::mem::take(&mut self.0);
        drop(files::start(move |fs| disk::remove_all(fs, &dir)));
    }
}

/// The programs of the build, which `phase` hears about while they are fetched or built. Callers that want the same build at
/// once share it. A caller ends it through `ctx` and awaits it.
pub async fn acquire(
    ctx: &CancelCtx,
    req: &Request,
    phase: &mut (dyn FnMut(&str) + Send),
) -> Result<Binaries, Error> {
    let arch = match req.platform.strip_prefix("linux/") {
        Some(arch @ ("amd64" | "arm64")) => arch,
        _ => {
            let platform = &req.platform;
            let why = format!(
                "outpost platform {platform} is unsupported; need linux/amd64 or linux/arm64"
            );
            return Err(why.into());
        }
    };
    let dir = cache_dir(&req.cache, &req.build, &req.platform);
    let kept = Binaries::within(&dir);
    if req.keeps(&kept, arch).await? {
        return Ok(kept);
    }
    let released = match &req.channel[..] {
        "release" => true,
        "source" => false,
        channel => {
            let channel = quote(channel);
            let why = format!(
                "home install channel {channel} cannot provide an outpost build; need source or release"
            );
            return Err(why.into());
        }
    };
    if !released && req.is_worktree() {
        req.check_worktree(ctx).await?;
    }
    let made = dir.clone();
    files::run(move |fs| filepath::mkdir_all(fs, &made, 0o700).map_err(|err| err.to_string()))
        .await?;
    phase(if released { "downloading" } else { "building" });
    let _turn = ctx.wait(BUILDING.lock(dir.clone())).await?;
    if req.keeps(&kept, arch).await? {
        return Ok(kept);
    }
    let within = dir.clone();
    let staging = files::run(move |fs| {
        let made = fs.create_temp_dir(&within, ".build-");
        let made = made.map_err(|err| PathError::new("mkdir", &within, err).to_string())?;
        Ok::<_, String>(Staging(made.to_string_lossy().into_owned()))
    });
    let staging = staging.await?;
    let done = req.fill(ctx, arch, released, &dir, &staging.0, &kept).await;
    let left = staging.0.clone();
    let _ = files::run(move |fs| disk::remove_all(fs, &left)).await;
    done?;
    Ok(kept)
}

impl Request {
    async fn keeps(&self, kept: &Binaries, arch: &str) -> Result<bool, Error> {
        let (kept, prune) = (kept.clone(), self.pruning(arch));
        let there = files::run(move |fs| match kept.complete(fs) {
            true => prune(fs).map(|()| true),
            false => Ok(false),
        });
        Ok(there.await?)
    }

    async fn fill(
        &self,
        ctx: &CancelCtx,
        arch: &str,
        released: bool,
        dir: &str,
        staging: &str,
        kept: &Binaries,
    ) -> Result<(), Error> {
        let staged = Binaries::within(staging);
        if released {
            let (source, version) = (&self.release_source, &self.build.version);
            download_release(ctx, source, version, arch, &staged).await?;
        } else {
            let name = filepath::base(staging);
            let name = name.strip_prefix('.').unwrap_or(name);
            let log = filepath::join(&[dir, &format!("{name}.log")]);
            self.make(ctx, arch, &log, staging, &staged).await?;
        }
        let (kept, prune) = (kept.clone(), self.pruning(arch));
        let placed = files::run(move |fs| {
            disk::rename(fs, &staged.host, &kept.host)?;
            disk::rename(fs, &staged.attnd, &kept.attnd)?;
            disk::rename(fs, &staged.attn, &kept.attn)?;
            prune(fs)
        });
        Ok(placed.await?)
    }

    fn is_worktree(&self) -> bool {
        self.build.source_fingerprint.starts_with("tree:")
    }

    async fn make(
        &self,
        ctx: &CancelCtx,
        arch: &str,
        log: &str,
        staging: &str,
        staged: &Binaries,
    ) -> Result<(), Error> {
        let target = match arch {
            "arm64" => "aarch64-unknown-linux-gnu",
            _ => "x86_64-unknown-linux-gnu",
        };
        let platform = &self.platform;
        if files::outside(|fs| launchenv::look_path(fs, "cargo"))
            .await
            .is_none()
        {
            let why = format!(
                "building {HOST_BINARY} for outpost {platform} needs a Rust toolchain, and cargo is not on PATH; install Rust through rustup and run: rustup target add {target}"
            );
            return Err(why.into());
        }
        let repository = &self.repository;
        if repository.is_empty() {
            return Err(NO_REPOSITORY.to_string().into());
        }
        let Build {
            version,
            source_fingerprint: fingerprint,
            ..
        } = &self.build;
        let commit = fingerprint.strip_prefix("git:");
        let source = match commit {
            Some(commit) => self.export(ctx, commit, staging).await?,
            None if self.is_worktree() => repository.clone(),
            None => {
                let fingerprint = quote(fingerprint);
                let why = format!(
                    "source fingerprint {fingerprint} names neither a git commit nor a worktree"
                );
                return Err(why.into());
            }
        };
        let mut args = vec![
            format!("build-linux-{arch}"),
            format!("OUTPUT={}", staged.attn),
            format!("VERSION={version}"),
            "CHANNEL=source".into(),
            format!("SOURCE_FINGERPRINT={fingerprint}"),
            format!("REPOSITORY_PATH={repository}"),
        ];
        args.extend(commit.map(|commit| format!("GIT_COMMIT={commit}")));
        let made = command(ctx, &source, Some(log), Some(&self.env), "make", args).await;
        made.map_err(|err| err.within(&format!("build outpost {platform}")))?;
        let host_dir = format!("linux_{arch}");
        let built = filepath::join(&[&source, "dist", "pty-host", &host_dir, HOST_BINARY]);
        command(
            ctx,
            &source,
            None,
            None,
            "cp",
            vec![built, staged.host.clone()],
        )
        .await?;
        if self.is_worktree() {
            self.check_worktree(ctx).await?;
        }
        Ok(())
    }

    /// The files of a commit, in a folder of their own.
    async fn export(&self, ctx: &CancelCtx, commit: &str, into: &str) -> Result<String, Error> {
        let repository = &self.repository;
        let archive = filepath::join(&[into, "source.tar"]);
        let args = vec![
            "archive".into(),
            "--format=tar".into(),
            format!("--output={archive}"),
            commit.into(),
        ];
        let exported = command(ctx, repository, None, None, "git", args).await;
        let fingerprint = &self.build.source_fingerprint;
        exported.map_err(|err| {
            err.within(&format!(
                "export home build {fingerprint} from {repository}"
            ))
        })?;
        let source = filepath::join(&[into, "source"]);
        let made = source.clone();
        files::run(move |fs| {
            let made_dir = fs.create_dir(&made, 0o700);
            made_dir.map_err(|err| PathError::new("mkdir", &made, err).to_string())
        })
        .await?;
        let args = vec!["-xf".into(), archive, "-C".into(), source.clone()];
        command(ctx, into, None, None, "tar", args).await?;
        Ok(source)
    }

    /// The worktree still holds what this build was made from.
    async fn check_worktree(&self, ctx: &CancelCtx) -> Result<(), Error> {
        let (repository, wanted) = (&self.repository, &self.build.source_fingerprint);
        if repository.is_empty() {
            return Err(NO_REPOSITORY.to_string().into());
        }
        let args = ["scripts/source-fingerprint.sh", "--field", "fingerprint"];
        let args = args.map(String::from).to_vec();
        let printed = command(ctx, repository, None, None, "bash", args).await?;
        let printed = tolerant_text(&printed);
        let actual = printed.trim();
        if actual == wanted {
            return Ok(());
        }
        let why = format!(
            "recorded worktree {repository} now has fingerprint {actual}; home build requires {wanted}"
        );
        Err(why.into())
    }

    /// Removes the other builds of the platform.
    fn pruning(&self, arch: &str) -> impl FnOnce(&Fs) -> Result<(), String> + Send + 'static {
        let (cache, arch, current) = (self.cache.clone(), arch.to_string(), cache_key(&self.build));
        move |fs| {
            let builds = fs.read_dir(&cache).map_err(|err| {
                let err = PathError::new("open", &cache, err);
                format!("prune outpost build cache: {err}")
            })?;
            for build in builds {
                let name = build.file_name().to_string_lossy().into_owned();
                if name == current || !build.file_type().is_ok_and(|kind| kind.is_dir()) {
                    continue;
                }
                let dir = filepath::join(&[&cache, &name]);
                let removed = disk::remove_all(fs, &filepath::join(&[&dir, &arch]));
                removed
                    .map_err(|err| format!("prune outpost build cache {name} for {arch}: {err}"))?;
                match fs.remove_dir(&dir) {
                    Err(err)
                        if !matches!(
                            err.kind(),
                            ErrorKind::NotFound | ErrorKind::DirectoryNotEmpty
                        ) =>
                    {
                        let err = PathError::new("remove", &dir, err);
                        return Err(format!("prune outpost build cache {name}: {err}"));
                    }
                    _ => {}
                }
            }
            Ok(())
        }
    }
}

const NO_REPOSITORY: &str = "source build has no recorded repository path";

async fn command(
    ctx: &CancelCtx,
    dir: &str,
    log: Option<&str>,
    env: Option<&[String]>,
    program: &str,
    args: Vec<String>,
) -> Result<Vec<u8>, Error> {
    let tool = Tool {
        dir: Some(dir),
        env,
        group: true,
        ..Tool::new(program, args)
    };
    let (output, ended) = combined(ctx, &tool).await;
    let Err(failure) = ended else {
        return Ok(output);
    };
    let cause = cause_in(&tolerant_text(&output));
    let mut text = format!("{program}: {}", failure.text);
    if !cause.is_empty() {
        text += &format!(": {cause}");
    }
    if let Some(log) = log {
        let path = log.to_string();
        let kept = files::run(move |fs| disk::write(fs, &path, &output, 0o600));
        if kept.await.is_ok() {
            text += &format!("; full output in {log}");
        }
    }
    Err(Error {
        text,
        cause,
        ended: failure.ended,
    })
}

/// The line that says why a build failed: the first error with its remarks, or else the last line that is not make's.
pub(super) fn cause_in(output: &str) -> String {
    let lines: Vec<&str> = output.trim().split('\n').map(str::trim).collect();
    if let Some(at) = lines.iter().position(|line| reports_error(line)) {
        let mut said = vec![lines[at]];
        for under in &lines[at + 1..] {
            match under.strip_prefix("= ") {
                Some(remark) => said.push(remark),
                None if *under == "|" => {}
                None => break,
            }
        }
        return said.join("; ");
    }
    let mut last = lines.iter().rev();
    let last = last.find(|line| !line.is_empty() && !is_make_report(line));
    last.map(|line| (*line).to_string()).unwrap_or_default()
}

fn reports_error(line: &str) -> bool {
    let lower = line.to_lowercase();
    lower.contains("error:") || lower.contains("error[")
}

fn is_make_report(line: &str) -> bool {
    line.split_once(": ").is_some_and(|(name, report)| {
        (name == "make" || name.starts_with("make[")) && report.starts_with("***")
    })
}
