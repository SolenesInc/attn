use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::join;
use attn_rt::golang::{parse_rfc3339, quote};
use bstr::{BString, ByteSlice};

use super::branch::yes_or_exit_1;
use super::checkout_save::GIT_OPERATION_MARKERS;
use super::command::{Client, Operation, args_of, text, trimmed};
use super::rebuildable::Rebuildable;
use super::replaceable::{IgnoredEntries, sort_ignored};
use super::repository::{canonical, canonicalize_path};
use super::snapshot::split_nul;
use crate::Result;
use crate::disk::{self, Walk};
use crate::error::Error;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeState {
    pub path: String,
    pub branch: String,
    pub head_sha: String,
    pub detached: bool,
    pub locked: bool,
    pub prunable: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unsaved {
    pub changed: usize,
    pub ignored: IgnoredEntries,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeSetup {
    pub added_at: Option<SystemTime>,
    pub git_used: Option<SystemTime>,
    pub underway: Vec<&'static str>,
    pub locks: BTreeMap<String, SystemTime>,
}

/// True for the word alone and for the word with a reason after it.
pub(super) fn is_mark(line: &str, word: &str) -> bool {
    line.strip_prefix(word)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
}

impl Client {
    pub async fn list_worktree_states(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
    ) -> Result<Vec<WorktreeState>> {
        let args = ["worktree", "list", "--porcelain"];
        let out = self
            .output(ctx, Operation::Worktree, repo_dir, &args)
            .await?;
        Ok(files::outside(move |fs| {
            let mut states: Vec<WorktreeState> = Vec::new();
            for line in text(&out)
                .split('\n')
                .map(|line| line.trim_end_matches('\r'))
            {
                if let Some(path) = line.strip_prefix("worktree ") {
                    states.push(WorktreeState {
                        path: canonicalize_path(fs, path),
                        ..WorktreeState::default()
                    });
                    continue;
                }
                let Some(current) = states.last_mut() else {
                    continue;
                };
                if let Some(head) = line.strip_prefix("HEAD ") {
                    current.head_sha = head.trim().into();
                } else if let Some(branch) = line.strip_prefix("branch refs/heads/") {
                    current.branch = branch.into();
                } else if line == "detached" {
                    current.detached = true;
                } else if is_mark(line, "prunable") {
                    current.prunable = true;
                } else if is_mark(line, "locked") {
                    current.locked = true;
                }
            }
            states
        })
        .await)
    }

    pub async fn worktree_dirty_count(&self, ctx: &CancelCtx, path: &str) -> Result<usize> {
        let root = canonical(path).await;
        let args = args_of(&["status", "--porcelain", "--untracked-files=all"]);
        let quiet = [("GIT_OPTIONAL_LOCKS", "0")];
        let out = self
            .output_with_env(ctx, Operation::Status, &root, &quiet, None, args)
            .await?;
        let out = out.trim();
        if out.is_empty() {
            return Ok(0);
        }
        Ok(out.split(|byte| *byte == b'\n').count())
    }

    pub async fn unsaved_files(&self, ctx: &CancelCtx, path: &str) -> Result<Unsaved> {
        let root = canonical(path).await;
        let args = args_of(&["status", "--porcelain", "--untracked-files=normal"]);
        let quiet = [("GIT_OPTIONAL_LOCKS", "0")];
        let status = self
            .output_with_env(ctx, Operation::Status, &root, &quiet, None, args)
            .await?;
        let lines = status.split(|byte| *byte == b'\n');
        let mut unsaved = Unsaved {
            changed: lines.filter(|line| !line.is_empty()).count(),
            ..Unsaved::default()
        };
        if unsaved.changed == 0 {
            unsaved.ignored = self.ignored_entries(ctx, &root).await?;
        }
        Ok(unsaved)
    }

    pub async fn ignored_entries(&self, ctx: &CancelCtx, path: &str) -> Result<IgnoredEntries> {
        let root = canonical(path).await;
        let args = [
            "ls-files",
            "--others",
            "--ignored",
            "--exclude-standard",
            "--directory",
            "-z",
        ];
        let ignored = self.output(ctx, Operation::Status, &root, &args).await?;
        Ok(files::outside(move |fs| {
            let ignored: Vec<BString> = split_nul(&ignored).into_iter().map(Into::into).collect();
            sort_ignored(fs, &root, &ignored, &[], &Rebuildable::default())
        })
        .await)
    }

    pub async fn read_worktree_setup(&self, ctx: &CancelCtx, path: &str) -> Result<WorktreeSetup> {
        let root = canonical(path).await;
        let args = ["rev-parse", "--absolute-git-dir"];
        let out = self.output(ctx, Operation::Metadata, &root, &args).await?;
        let git_dir = trimmed(&out);
        files::outside(move |fs| worktree_setup(fs, &git_dir)).await
    }

    pub async fn is_ancestor(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        commit: &str,
        base: &str,
    ) -> Result<bool> {
        if commit.is_empty() || base.is_empty() {
            return Ok(false);
        }
        let args = ["merge-base", "--is-ancestor", commit, base];
        let asked = self
            .no_output(ctx, Operation::Metadata, repo_dir, &args)
            .await;
        yes_or_exit_1(ctx, asked)
    }

    pub async fn commits_ahead(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        base: &str,
        name: &str,
    ) -> Result<i64> {
        let range = format!("{base}..{name}");
        let args = ["rev-list", "--count", &range];
        let out = self
            .output(ctx, Operation::Metadata, repo_dir, &args)
            .await?;
        let count = trimmed(&out);
        count.parse().map_err(|_| {
            let count = quote(&count);
            Error::new(format!("strconv.Atoi: parsing {count}: invalid syntax"))
        })
    }

    pub async fn tree_hashes_on_history(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        base: &str,
    ) -> Result<HashSet<String>> {
        let args = ["rev-list", "--format=%T", base];
        let out = self
            .output(ctx, Operation::Metadata, repo_dir, &args)
            .await?;
        let out = text(&out);
        let lines = out.split('\n').map(str::trim);
        Ok(lines
            .filter(|line| !line.is_empty() && !line.starts_with("commit "))
            .map(str::to_string)
            .collect())
    }

    pub async fn tree_hash(&self, ctx: &CancelCtx, repo_dir: &str, name: &str) -> Result<String> {
        let tree = format!("{name}^{{tree}}");
        let args = ["rev-parse", &tree];
        let out = self
            .output(ctx, Operation::Metadata, repo_dir, &args)
            .await?;
        Ok(trimmed(&out))
    }

    pub async fn stash_counts_by_branch(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
    ) -> Result<HashMap<String, usize>> {
        let args = ["stash", "list", "--format=%gs"];
        let out = self
            .output(ctx, Operation::Metadata, repo_dir, &args)
            .await?;
        let mut counts = HashMap::new();
        for line in text(&out).split('\n').map(str::trim) {
            let rest = line.strip_prefix("WIP ").unwrap_or(line);
            let rest = rest.strip_prefix("On ").or(rest.strip_prefix("on "));
            let branch = rest.and_then(|rest| rest.split_once(':'));
            let branch = branch.map_or("", |(branch, _)| branch.trim());
            if !branch.is_empty() {
                *counts.entry(branch.to_string()).or_default() += 1;
            }
        }
        Ok(counts)
    }

    pub async fn last_commit_time(&self, ctx: &CancelCtx, folder: &str) -> Result<SystemTime> {
        let args = ["log", "-1", "--format=%cI"];
        let out = self.output(ctx, Operation::Metadata, folder, &args).await?;
        let time = trimmed(&out);
        parse_rfc3339(&time)
            .ok_or_else(|| Error::new(format!("parsing time {} as RFC 3339", quote(&time))))
    }

    pub async fn stop_file_watcher(&self, ctx: &CancelCtx, path: &str) -> Result<()> {
        let args = ["fsmonitor--daemon", "stop"];
        self.output(ctx, Operation::Worktree, path, &args).await?;
        Ok(())
    }
}

fn worktree_setup(fs: &Fs, git_dir: &str) -> Result<WorktreeSetup> {
    let modified = |name: &str| {
        let info = disk::stat(fs, join(&[git_dir, name])).ok()?;
        info.modified().ok()
    };
    let used = [
        last_reflog_time(fs, &join(&[git_dir, "logs", "HEAD"])),
        modified("index"),
        modified("HEAD"),
    ];
    let underway = GIT_OPERATION_MARKERS
        .into_iter()
        .filter(|marker| disk::lstat(fs, join(&[git_dir, marker])).is_ok());
    let mut setup = WorktreeSetup {
        added_at: modified("commondir"),
        git_used: used.into_iter().max().flatten(),
        underway: underway.collect(),
        locks: BTreeMap::new(),
    };
    for entry in disk::read_dir(fs, git_dir)? {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.ends_with(".lock") {
            continue;
        }
        let info = disk::lstat(fs, entry.path()).ok();
        if let Some(modified) = info.and_then(|info| info.modified().ok()) {
            setup.locks.insert(name, modified);
        }
    }
    Ok(setup)
}

fn last_reflog_time(fs: &Fs, path: &str) -> Option<SystemTime> {
    let content = disk::read_text(fs, path).ok()?;
    let last = content.trim_end_matches('\n').rsplit('\n').next()?;
    let entry = last.split('\t').next()?;
    let seconds: i64 = entry.split_whitespace().rev().nth(1)?.parse().ok()?;
    let since = Duration::from_secs(seconds.unsigned_abs());
    if seconds < 0 {
        UNIX_EPOCH.checked_sub(since)
    } else {
        UNIX_EPOCH.checked_add(since)
    }
}

const IDLE_WALK_SKIP_DIRS: [&str; 9] = [
    ".git",
    "node_modules",
    "target",
    "dist",
    "build",
    "vendor",
    ".next",
    ".venv",
    "__pycache__",
];

/// When a file in the tree last changed, or the folder itself when it holds none. None when that is not known.
pub async fn newest_tree_mod_time(ctx: &CancelCtx, path: &str) -> Result<Option<SystemTime>> {
    let (ctx, root) = (ctx.clone(), PathBuf::from(path));
    files::outside(move |fs| {
        let mut newest = None;
        disk::walk(fs, &root, &mut |entry| {
            if let Some(cause) = ctx.err() {
                return Err(Error::ended(cause));
            }
            let is_root = entry.path == root;
            match entry.error {
                Some(err) if is_root => return Err(err),
                Some(_) => return Ok(Walk::On),
                None => {}
            }
            if entry.is_dir {
                let skipped = IDLE_WALK_SKIP_DIRS.iter().any(|name| entry.name == *name);
                return Ok(if skipped && !is_root {
                    Walk::Skip
                } else {
                    Walk::On
                });
            }
            let info = disk::lstat(fs, entry.path).ok();
            newest = newest.max(info.and_then(|info| info.modified().ok()));
            Ok(Walk::On)
        })?;
        Ok(newest.or_else(|| disk::stat(fs, &root).ok()?.modified().ok()))
    })
    .await
}
