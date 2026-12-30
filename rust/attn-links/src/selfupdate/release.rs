use std::collections::HashMap;

use attn_foundation::http::Proxies;
use attn_machine::{GO_ARCH, GO_OS};
use attn_network::http::{client, read_up_to, status_line, unanswered};
use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::text::{PathError, os_error};
use attn_rt::golang::{filepath, quote, tolerant_text};
use reqwest::StatusCode;

use super::plan::{last_line, run_in};
use super::{IN_BUNDLE, Install, Kind, Log, Plan};
use crate::disk;
use crate::outpostbuild::{
    Binaries, HOST_BINARY, download, download_release, release_url, releases,
};
use crate::process::{Tool, combined};

pub const BUNDLE_NAME: &str = "attn.app";
const APP_ARCHIVE: &str = "attn_aarch64.app.tar.gz";

// The feed of 10 releases was 6 KB on 30 December 2026.
const FEED_LIMIT: usize = 1 << 20;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub url: String,
}

/// Which published versions an install follows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Releases,
    Nightly,
}

impl Line {
    pub fn of_version(version: &str) -> Line {
        match version.contains("-nightly.") {
            true => Line::Nightly,
            false => Line::Releases,
        }
    }

    /// What `chosen` in the settings names. Whoever chose nothing stays on the line of their version.
    pub fn followed(chosen: &str, version: &str) -> Line {
        match chosen {
            "release" => Line::Releases,
            "nightly" => Line::Nightly,
            _ => Line::of_version(version),
        }
    }

    fn noun(self) -> &'static str {
        match self {
            Line::Releases => "release",
            Line::Nightly => "nightly",
        }
    }
}

/// Orders as semantic versioning does.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    numbers: [i64; 3],
    stage: Stage,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Before(Vec<Identifier>),
    Released,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Identifier {
    Number(u64),
    Word(String),
}

/// A version may have a v before it.
fn parse_version(version: &str) -> Option<Version> {
    let version = version.strip_prefix('v').unwrap_or(version);
    if version.contains('\n') {
        return None;
    }
    let version = version.split('+').next().unwrap_or_default();
    let (numbers, stage) = match version.split_once('-') {
        Some((numbers, before)) => (numbers, Stage::Before(identifiers(before))),
        None => (version, Stage::Released),
    };
    let mut parts = numbers.split('.').map(|part| {
        let digits = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse().ok())
    });
    let mut next = || parts.next().flatten().flatten();
    let numbers = [next()?, next()?, next()?];
    parts.next().is_none().then_some(Version { numbers, stage })
}

fn identifiers(before: &str) -> Vec<Identifier> {
    let parts = before.split('.');
    let known = parts.map(|part| match part.parse() {
        Ok(number) => Identifier::Number(number),
        Err(_) => Identifier::Word(part.into()),
    });
    known.collect()
}

pub fn is_newer(current: &str, candidate: &str) -> bool {
    match (
        parse_version(current.trim()),
        parse_version(candidate.trim()),
    ) {
        (Some(have), Some(want)) => want > have,
        _ => false,
    }
}

/// The newest version of a line. Nothing when no nightly is published.
pub async fn find_latest(
    ctx: &CancelCtx,
    release_source: &str,
    line: Line,
) -> Result<Option<Release>, String> {
    match line {
        Line::Releases => latest_release(ctx, release_source).await.map(Some),
        Line::Nightly => latest_nightly(ctx, release_source).await,
    }
}

/// The newest release, by where the page of the latest one leads.
async fn latest_release(ctx: &CancelCtx, release_source: &str) -> Result<Release, String> {
    let latest = format!("{}/latest", releases(release_source));
    let client = client(Proxies::of_environment()).await?;
    let answer = ctx.wait(client.head(&latest).send()).await;
    let answer = answer.map_err(|err| format!("Head {}: {err}", quote(&latest)))?;
    let answer = answer.map_err(|err| unanswered("Head", &latest, &err))?;
    if answer.status() != StatusCode::OK {
        return Err(format!("{latest} answered {}", status_line(&answer)));
    }
    let url = answer.url();
    let tag = filepath::base(url.path());
    if parse_version(tag).is_none() {
        return Err(format!(
            "{latest} led to {url}, which names no release version"
        ));
    }
    Ok(Release {
        version: tag.strip_prefix('v').unwrap_or(tag).into(),
        url: url.to_string(),
    })
}

/// The newest nightly in GitHub's feed of the newest releases, which it serves without the limits of its API.
async fn latest_nightly(ctx: &CancelCtx, release_source: &str) -> Result<Option<Release>, String> {
    let feed = format!("{}.atom", releases(release_source));
    let client = client(Proxies::of_environment()).await?;
    let ended = |err| format!("Get {}: {err}", quote(&feed));
    let answer = ctx.wait(client.get(&feed).send()).await.map_err(ended)?;
    let mut answer = answer.map_err(|err| unanswered("Get", &feed, &err))?;
    if answer.status() != StatusCode::OK {
        return Err(format!("{feed} answered {}", status_line(&answer)));
    }
    let read = ctx.wait(read_up_to(&mut answer, FEED_LIMIT)).await;
    let read = read.map_err(ended)?;
    let text = tolerant_text(&read.map_err(|err| format!("read {feed}: {err}"))?).to_string();
    let nightlies = text.split("href=\"").skip(1).filter_map(|link| {
        let url = link.split('"').next()?;
        let (_, tag) = url.rsplit_once("/tag/v")?;
        let version = parse_version(tag).filter(|_| Line::of_version(tag) == Line::Nightly)?;
        let release = Release {
            version: tag.into(),
            url: url.into(),
        };
        Some((version, release))
    });
    let newest = nightlies.max_by(|(a, _), (b, _)| a.cmp(b));
    Ok(newest.map(|(_, release)| release))
}

impl Plan {
    pub(super) fn of_release(install: &Install, data_dir: &str) -> Result<Plan, String> {
        let executable = &install.facts.executable;
        let root = if install.kind == Kind::ReleaseApp {
            let bundle = executable.find(IN_BUNDLE).unwrap_or_default() + ".app".len();
            executable[..bundle].to_string()
        } else if GO_OS == "linux" {
            filepath::dir(executable)
        } else {
            return Err(format!(
                "attn publishes no {GO_OS} release binaries, so {executable} cannot update itself. Install the app from the releases page"
            ));
        };
        Ok(Plan {
            kind: install.kind,
            dir: filepath::join(&[data_dir, "update-release"]),
            root,
            ..Plan::default()
        })
    }

    /// Fetches the latest version of a line into the plan's folder and checks it. False when it is not newer than
    /// `current`. What did not pass its check is removed.
    pub async fn download(
        &self,
        ctx: &CancelCtx,
        release_source: &str,
        line: Line,
        current: &str,
        env: &[String],
        log: &Log,
    ) -> Result<(Option<Release>, bool), String> {
        let latest = find_latest(ctx, release_source, line).await;
        let noun = line.noun();
        let latest = latest.map_err(|err| format!("could not find the latest {noun}: {err}"))?;
        let Some(latest) = latest else {
            return Ok((None, false));
        };
        let version = &latest.version;
        if !is_newer(current, version) {
            return Ok((Some(latest), false));
        }
        let dir = self.dir.clone();
        files::run(move |fs| {
            disk::remove_all(fs, &dir).map_err(|err| format!("clear {dir}: {err}"))?;
            filepath::mkdir_all(fs, &dir, 0o700).map_err(|err| format!("create {dir}: {err}"))
        })
        .await?;
        let told = format!(">>> downloading {noun} {version} from {release_source}\n");
        let _ = log.write(told).await;
        let fetched = if self.kind == Kind::ReleaseApp {
            self.download_app(ctx, release_source, version, env, log)
                .await
        } else {
            self.download_binaries(ctx, release_source, version).await
        };
        if let Err(err) = fetched {
            let dir = self.dir.clone();
            let _ = files::run(move |fs| disk::remove_all(fs, &dir)).await;
            return Err(err);
        }
        Ok((Some(latest), true))
    }

    async fn download_binaries(
        &self,
        ctx: &CancelCtx,
        release_source: &str,
        version: &str,
    ) -> Result<(), String> {
        let words = |err: crate::outpostbuild::Error| err.to_string();
        let staged = Binaries::within(&self.dir);
        let fetched = download_release(ctx, release_source, version, GO_ARCH, &staged).await;
        fetched.map_err(words)?;
        let sums_name = format!("SHA256SUMS-linux-{GO_ARCH}");
        let sums_path = filepath::join(&[&self.dir, &sums_name]);
        let url = release_url(release_source, version) + &sums_name;
        download(ctx, &url, &sums_path).await.map_err(words)?;
        let version = version.to_string();
        files::run(move |fs| {
            let sums = read_sums(fs, &sums_path);
            let sums = sums.map_err(|err| format!("read {sums_name}: {err}"))?;
            let programs = [
                ("attnd", &staged.attnd),
                ("attn", &staged.attn),
                (HOST_BINARY, &staged.host),
            ];
            for (program, path) in programs {
                let asset = format!("{program}-linux-{GO_ARCH}");
                let want = sums.get(&asset).map_or("", String::as_str);
                check_sum(fs, path, &asset, want, &version)?;
            }
            let removed = fs.remove_file(&sums_path);
            removed.map_err(|err| PathError::new("remove", &sums_path, err).to_string())
        })
        .await
    }

    async fn download_app(
        &self,
        ctx: &CancelCtx,
        release_source: &str,
        version: &str,
        env: &[String],
        log: &Log,
    ) -> Result<(), String> {
        let archive = filepath::join(&[&self.dir, APP_ARCHIVE]);
        let url = release_url(release_source, version) + APP_ARCHIVE;
        download(ctx, &url, &archive)
            .await
            .map_err(|err| err.to_string())?;
        let args = vec!["-xzf".into(), archive.clone()];
        let unpacked = run_in(ctx, &self.dir, env, log, "tar", args).await;
        unpacked
            .map_err(|err| format!("the downloaded {APP_ARCHIVE} could not be unpacked: {err}"))?;
        files::run(move |fs| {
            let removed = fs.remove_file(&archive);
            removed.map_err(|err| PathError::new("remove", &archive, err).to_string())
        })
        .await?;
        let requirement = self.installed_requirement(ctx, env).await?;
        let args = vec![
            "--verify".into(),
            "--deep".into(),
            "--strict".into(),
            "-R".into(),
            format!("={requirement}"),
            filepath::join(&[&self.dir, BUNDLE_NAME]),
        ];
        let verified = run_in(ctx, &self.dir, env, log, "codesign", args).await;
        verified.map_err(|err| {
            format!("the downloaded app's signature does not match the installed app's team, so it was not installed: {err}")
        })
    }

    /// Who has to have signed the next version: the team that signed the installed one.
    async fn installed_requirement(
        &self,
        ctx: &CancelCtx,
        env: &[String],
    ) -> Result<String, String> {
        let root = &self.root;
        let tool = Tool {
            env: Some(env),
            ..Tool::new("codesign", ["-d", "-r-", root])
        };
        let (printed, ended) = combined(ctx, &tool).await;
        ended.map_err(|failure| {
            let why = last_line(&printed, &failure.text);
            format!("could not read the signature of {root}: {why}")
        })?;
        let printed = tolerant_text(&printed);
        let mut lines = printed.split('\n');
        let named = lines.find_map(|line| line.trim().strip_prefix("designated => "));
        match named {
            None => Err(format!(
                "codesign named no designated requirement for {root}"
            )),
            Some(requirement) if !requirement.contains("subject.OU") => Err(format!(
                "{root} is not signed with a team ID ({requirement}), so attn cannot check an update against it. Install the new version from the releases page"
            )),
            Some(requirement) => Ok(requirement.into()),
        }
    }
}

fn read_sums(fs: &Fs, path: &str) -> Result<HashMap<String, String>, String> {
    let text = fs.read(path);
    let text = text.map_err(|err| PathError::new("open", path, err).to_string())?;
    let text = tolerant_text(&text);
    let pairs = text.lines().filter_map(|line| {
        let mut fields = line.split_whitespace();
        let (sum, name) = (fields.next()?, fields.next()?);
        let name = name.strip_prefix('*').unwrap_or(name);
        fields.next().is_none().then(|| (name.into(), sum.into()))
    });
    Ok(pairs.collect())
}

fn check_sum(fs: &Fs, path: &str, asset: &str, want: &str, version: &str) -> Result<(), String> {
    if want.is_empty() {
        return Err(format!(
            "release {version} lists no checksum for {asset}, so it was not installed"
        ));
    }
    let read = disk::digest(&mut disk::open(fs, path)?);
    let (_, got) =
        read.map_err(|err| format!("read the downloaded {asset}: {}", os_error(&err)))?;
    if got == want {
        return Ok(());
    }
    Err(format!(
        "the downloaded {asset} does not match release {version} (sha256 {got}, want {want}), so it was not installed"
    ))
}
