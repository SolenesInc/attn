//! Go's git.go.

use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;

use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{base, clean, dir, eval_symlinks, is_abs, join};
use serde::{Deserialize, Serialize};

use super::command::{Client, Operation, trimmed};
use super::expand_path;
use super::traits::file_exists;
use super::worktree::{main_repo_from_worktree, repository_root};
use crate::Result;
use crate::disk;

pub fn canonicalize_path(fs: &Fs, path: &str) -> String {
    let expanded = expand_path(path);
    let resolve = |path: &str| match eval_symlinks(fs, path) {
        Ok(resolved) => Some(Ok(resolved)),
        Err(err) if err.err.kind() == ErrorKind::NotFound => None,
        Err(err) => Some(Err(err)),
    };
    let cleaned = clean(&expanded);
    if let Some(answer) = resolve(&expanded) {
        return answer.map_or(cleaned, |resolved| clean(&resolved));
    }
    if cleaned != expanded
        && let Some(answer) = resolve(&cleaned)
    {
        return answer.map_or(cleaned, |resolved| clean(&resolved));
    }
    let mut tail = Vec::new();
    let mut current = cleaned.clone();
    loop {
        let parent = dir(&current);
        if parent == current {
            return cleaned;
        }
        tail.push(base(&current).to_string());
        current = parent;
        match resolve(&current) {
            None => {}
            Some(Err(_)) => return cleaned,
            Some(Ok(resolved)) => {
                let parts = std::iter::once(&resolved).chain(tail.iter().rev());
                return join(&parts.map(String::as_str).collect::<Vec<_>>());
            }
        }
    }
}

pub(super) async fn canonical(path: &str) -> String {
    let path = path.to_string();
    files::outside(move |fs| canonicalize_path(fs, &path)).await
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct BranchInfo {
    pub branch: String,
    pub is_worktree: bool,
    pub main_repo: String,
    pub repository: String,
    pub origin: String,
}

const REDIRECTS: [&str; 7] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_CEILING_DIRECTORIES",
    "GIT_DISCOVERY_ACROSS_FILESYSTEM",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_PARAMETERS",
];

fn owned_by_current_user(info: &std::fs::Metadata) -> bool {
    info.uid() == unsafe { libc::geteuid() }
}

fn branch_info_from_files(fs: &Fs, ctx: &CancelCtx, folder: &str) -> Option<BranchInfo> {
    let (root, git_dir) = locate_git_dir(fs, ctx, folder)?;
    for path in [&root, &git_dir] {
        if !owned_by_current_user(&disk::stat(fs, path).ok()?) {
            return None;
        }
    }
    let common_dir = common_git_dir(fs, &git_dir);
    if !recognizes_worktree_config(fs, &common_dir, &root) {
        return None;
    }
    let absent = |path: String| disk::stat(fs, path).is_err_and(|err| err.not_found());
    if !absent(join(&[&git_dir, "config.worktree"]))
        || !absent(join(&[&git_dir, "reftable"]))
        || !absent(join(&[&common_dir, "reftable"]))
    {
        return None;
    }
    let head_path = join(&[&git_dir, "HEAD"]);
    if !disk::lstat(fs, &head_path).ok()?.is_file() {
        return None;
    }
    let content = disk::read_text(fs, &head_path).ok()?;
    let head = content.trim();
    let mut info = BranchInfo::default();
    if let Some(branch) = head.strip_prefix("ref: refs/heads/") {
        if branch.is_empty() || branch == ".invalid" {
            return None;
        }
        info.branch = branch.into();
    } else if matches!(head.len(), 40 | 64) && head.bytes().all(|b| b.is_ascii_hexdigit()) {
        info.branch = head[..7].into();
    } else {
        return None;
    }
    let holder = dir(&git_dir);
    if base(&holder) == "worktrees" {
        let main_git_dir = dir(&holder);
        if base(&main_git_dir) != ".git" {
            return None;
        }
        info.main_repo = dir(&main_git_dir);
        info.is_worktree = true;
    }
    info.repository = repository_root(fs, ctx, folder).unwrap_or_default();
    Some(info)
}

pub(super) fn locate_git_dir(fs: &Fs, ctx: &CancelCtx, folder: &str) -> Option<(String, String)> {
    let mut root = canonicalize_path(fs, folder);
    loop {
        if ctx.err().is_some() {
            return None;
        }
        if file_exists(fs, &join(&[&root, "HEAD"]))
            && disk::stat(fs, join(&[&root, "objects"])).is_ok_and(|objects| objects.is_dir())
        {
            return None;
        }
        let git_path = join(&[&root, ".git"]);
        match disk::lstat(fs, &git_path) {
            Ok(entry) if entry.is_dir() && !file_exists(fs, &join(&[&git_path, "HEAD"])) => {}
            Ok(entry) => {
                if !owned_by_current_user(&entry) || !(entry.is_dir() || entry.is_file()) {
                    return None;
                }
                if entry.is_dir() {
                    return Some((root, git_path));
                }
                let content = disk::read_text(fs, &git_path).ok()?;
                let git_dir = content.strip_prefix("gitdir: ")?.trim();
                if git_dir.is_empty() {
                    return None;
                }
                let git_dir = absolute(git_dir, &root);
                return Some((root, git_dir));
            }
            Err(err) if err.not_found() => {}
            Err(_) => return None,
        }
        let parent = dir(&root);
        if parent == root {
            return None;
        }
        root = parent;
    }
}

/// The clean path, read from the folder when it is not absolute.
pub(super) fn absolute(path: &str, from: &str) -> String {
    if is_abs(path) {
        clean(path)
    } else {
        join(&[from, path])
    }
}

pub(super) fn common_git_dir(fs: &Fs, git_dir: &str) -> String {
    match disk::read_text(fs, join(&[git_dir, "commondir"])) {
        Ok(content) => absolute(content.trim(), git_dir),
        Err(_) => git_dir.into(),
    }
}

fn recognizes_worktree_config(fs: &Fs, git_dir: &str, root: &str) -> bool {
    let Ok(content) = disk::read_text(fs, join(&[git_dir, "config"])) else {
        return false;
    };
    let (mut core, mut worktree) = (false, false);
    for line in content.split('\n').map(str::trim) {
        if line.starts_with('[') {
            if line.to_ascii_lowercase().starts_with("[include") {
                return false;
            }
            core = line.eq_ignore_ascii_case("[core]");
            continue;
        }
        if !core {
            continue;
        }
        let (key, value) = line.split_once('=').unwrap_or((line, ""));
        match &key.trim().to_ascii_lowercase()[..] {
            "worktree" => {
                let path = value.trim();
                let path = if is_abs(path) {
                    path.into()
                } else {
                    join(&[git_dir, path])
                };
                if canonicalize_path(fs, &path) != root {
                    return false;
                }
            }
            "bare" => match &value.trim().to_ascii_lowercase()[..] {
                "false" | "no" | "off" | "0" => worktree = true,
                _ => return false,
            },
            _ => {}
        }
    }
    worktree
}

pub(super) fn same_directory(fs: &Fs, left: &str, right: &str) -> bool {
    match (disk::stat(fs, left), disk::stat(fs, right)) {
        (Ok(left), Ok(right)) => left.dev() == right.dev() && left.ino() == right.ino(),
        _ => clean(left) == clean(right),
    }
}

impl Client {
    pub async fn branch_info(&self, ctx: &CancelCtx, folder: &str) -> BranchInfo {
        let redirected =
            |name: &&str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
        if !REDIRECTS.iter().any(redirected) {
            let (ctx, folder) = (ctx.clone(), folder.to_string());
            let read = files::outside(move |fs| branch_info_from_files(fs, &ctx, &folder)).await;
            if let Some(info) = read {
                return info;
            }
        }
        self.branch_info_from_git(ctx, folder).await
    }

    async fn branch_info_from_git(&self, ctx: &CancelCtx, folder: &str) -> BranchInfo {
        let mut info = BranchInfo::default();
        if !self.is_git_repo(ctx, folder).await {
            return info;
        }
        let Ok(branch) = self.head_name(ctx, folder).await else {
            return info;
        };
        info.branch = branch;
        if let Some(main_repo) = self.worktree_info(ctx, folder).await {
            info.is_worktree = true;
            info.main_repo = main_repo;
        }
        info.repository = self.repository_root(ctx, folder).await.unwrap_or_default();
        info
    }

    pub(super) async fn is_git_repo(&self, ctx: &CancelCtx, folder: &str) -> bool {
        let args = ["rev-parse", "--is-inside-work-tree"];
        self.output(ctx, Operation::Metadata, folder, &args)
            .await
            .is_ok_and(|out| trimmed(&out) == "true")
    }

    pub(super) async fn head_name(&self, ctx: &CancelCtx, folder: &str) -> Result<String> {
        let named = ["symbolic-ref", "--short", "HEAD"];
        if let Ok(out) = self.output(ctx, Operation::Metadata, folder, &named).await {
            return Ok(trimmed(&out));
        }
        let detached = ["rev-parse", "--short", "HEAD"];
        let out = self
            .output(ctx, Operation::Metadata, folder, &detached)
            .await?;
        Ok(trimmed(&out))
    }

    pub async fn repo_root(&self, ctx: &CancelCtx, folder: &str) -> Result<String> {
        let args = ["rev-parse", "--show-toplevel"];
        let out = self.output(ctx, Operation::Metadata, folder, &args).await?;
        Ok(canonical(&trimmed(&out)).await)
    }

    /// The git folder that every checkout of the repository shares.
    pub async fn common_dir(&self, ctx: &CancelCtx, folder: &str) -> Result<String> {
        let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        let out = self.output(ctx, Operation::Metadata, folder, &args).await?;
        Ok(canonical(&trimmed(&out)).await)
    }

    /// The repository that a folder stands for in the picker, or None when the folder is not the top of a checkout.
    pub async fn resolve_picker_repo_target(
        &self,
        ctx: &CancelCtx,
        folder: &str,
    ) -> Option<String> {
        let resolved = canonical(folder).await;
        let root = self.repo_root(ctx, &resolved).await.ok()?;
        files::outside(move |fs| {
            if root.is_empty() || !same_directory(fs, &resolved, &root) {
                return None;
            }
            Some(match main_repo_from_worktree(fs, &resolved) {
                Some(main_repo) => canonicalize_path(fs, &main_repo),
                None => resolved,
            })
        })
        .await
    }

    pub async fn head_commit(&self, ctx: &CancelCtx, folder: &str) -> Result<String> {
        let args = ["rev-parse", "HEAD"];
        let out = self.output(ctx, Operation::Metadata, folder, &args).await?;
        Ok(trimmed(&out))
    }

    async fn worktree_info(&self, ctx: &CancelCtx, folder: &str) -> Option<String> {
        let args = ["rev-parse", "--git-dir"];
        let out = self
            .output(ctx, Operation::Metadata, folder, &args)
            .await
            .ok()?;
        let git_dir = trimmed(&out);
        if !git_dir.contains("worktrees") {
            return None;
        }
        let main_repo = git_dir.split(".git/worktrees").next().unwrap_or_default();
        let main_repo = main_repo.strip_suffix('/').unwrap_or(main_repo);
        Some(absolute(main_repo, folder))
    }
}
