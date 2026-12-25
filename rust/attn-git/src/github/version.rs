use std::cmp::Ordering;

use attn_rt::CancelCtx;
use attn_rt::golang::quote;

use crate::Result;
use crate::error::{Cause, Error};
use crate::github::discovery::gh;

fn hint(brew: &str) -> String {
    if cfg!(target_os = "macos") {
        return format!("Run: {brew}");
    }
    "See https://github.com/cli/cli/blob/trunk/docs/install_linux.md".into()
}

pub fn install_hint() -> String {
    hint("brew install gh")
}

pub fn upgrade_hint() -> String {
    hint("brew upgrade gh")
}

pub async fn check_gh_version() -> Result<String> {
    let printed = gh(&CancelCtx::background(), &["--version"]).await;
    let printed = printed.map_err(|err| err.within("gh --version failed"))?;
    parse_gh_version_output(&printed)
}

/// Fails with Cause::GhTooOld when the gh of this machine is older.
pub async fn require_gh_version(want: &str) -> Result<()> {
    let have = check_gh_version().await?;
    if compare_versions(&have, want)? == Ordering::Less {
        let hint = upgrade_hint();
        return Err(Error::caused(
            format!("gh CLI v{have} is too old (need v{want}+). {hint}"),
            Cause::GhTooOld { have },
        ));
    }
    Ok(())
}

pub(super) fn parse_gh_version_output(printed: &str) -> Result<String> {
    let mut versions = printed.split('\n').filter_map(|line| {
        let version = line.strip_prefix("gh version ")?;
        let mut parts = version.splitn(3, '.');
        let (major, minor, rest) = (parts.next()?, parts.next()?, parts.next()?);
        let end = rest.find(|c: char| !c.is_ascii_digit());
        let patch = &rest[..end.unwrap_or(rest.len())];
        let parts = [major, minor, patch];
        let number = |part: &&str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        parts.iter().all(number).then(|| parts.join("."))
    });
    let version = versions.next();
    version.ok_or_else(|| Error::new("unable to parse gh version from output"))
}

pub(super) fn compare_versions(a: &str, b: &str) -> Result<Ordering> {
    let (mut a, mut b) = (parse_version_parts(a)?, parse_version_parts(b)?);
    let parts = a.len().max(b.len());
    a.resize(parts, 0);
    b.resize(parts, 0);
    Ok(a.cmp(&b))
}

fn parse_version_parts(version: &str) -> Result<Vec<i64>> {
    let version = version.trim();
    let version = version.strip_prefix('v').unwrap_or(version);
    if version.is_empty() {
        return Err(Error::new("empty version"));
    }
    let base = version.split('-').next().unwrap_or_default();
    let part = |part: &str| {
        let part = part.trim();
        if part.is_empty() {
            return Ok(0);
        }
        let end = part.find(|c: char| !c.is_ascii_digit());
        let digits = &part[..end.unwrap_or(part.len())];
        let invalid = |_| Error::new(format!("invalid version segment: {}", quote(part)));
        digits.parse().map_err(invalid)
    };
    base.split('.').map(part).collect()
}
