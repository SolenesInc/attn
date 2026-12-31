use attn_rt::CancelCtx;
use attn_rt::files::{self, Fs};
use attn_rt::golang::filepath::{base, clean, dir, join};
use attn_rt::golang::text::equal_fold;
use bstr::ByteSlice;

use super::branch::still_wanted;
use super::command::{Client, Operation, classify_git_failure, text, trimmed};
use super::expand_path;
use super::repository::{canonical, canonicalize_path, same_directory};
use crate::Result;
use crate::disk;
use crate::error::{Error, Failed};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorktreeEntry {
    pub path: String,
    pub branch: String,
    pub prunable: bool,
}

fn add_failed(failed: Failed) -> Error {
    Error::new(format!("git worktree add failed: {}", text(&failed.output)))
}

/// Git locks the worktree with the reason before it writes anything else there. An empty reason leaves it unlocked.
fn add_locked(reason: &str) -> Vec<&str> {
    let mut args = vec!["worktree", "add"];
    if !reason.is_empty() {
        args.extend(["--lock", "--reason", reason]);
    }
    args
}

impl Client {
    pub async fn unlock_worktree(&self, ctx: &CancelCtx, path: &str) -> Result<()> {
        let args = ["worktree", "unlock", path];
        self.no_output(ctx, Operation::Worktree, path, &args).await
    }

    pub async fn observe_worktrees(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
    ) -> Result<Vec<WorktreeEntry>> {
        let states = self.list_worktree_states(ctx, repo_dir).await?;
        let entries = states.into_iter().map(|state| WorktreeEntry {
            path: state.path,
            branch: state.branch,
            prunable: state.prunable,
        });
        Ok(entries.collect())
    }

    pub async fn observe_live_worktrees(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
    ) -> Result<Vec<WorktreeEntry>> {
        let mut worktrees = self.observe_worktrees(ctx, repo_dir).await?;
        worktrees.retain(|worktree| !worktree.prunable);
        Ok(worktrees)
    }

    pub async fn prune_worktrees(&self, ctx: &CancelCtx, repo_dir: &str) -> Result<()> {
        let args = ["worktree", "prune"];
        self.no_output(ctx, Operation::Worktree, repo_dir, &args)
            .await
    }

    pub async fn forget_missing_worktree(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        path: &str,
    ) -> Result<()> {
        let looked = path.to_string();
        if files::outside(move |fs| disk::exists(fs, &looked)).await {
            return Err(Error::new(format!("worktree {path} is not missing")));
        }
        let args = ["worktree", "remove", &expand_path(path)];
        self.no_output(ctx, Operation::Worktree, repo_dir, &args)
            .await
    }

    pub async fn finish_worktree_checkout(&self, ctx: &CancelCtx, path: &str) -> Result<()> {
        let args = ["reset", "-q", "--hard"];
        self.no_output(ctx, Operation::Worktree, path, &args).await
    }

    /// An empty starting point means HEAD.
    pub async fn create_worktree_from_point(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        branch: &str,
        path: &str,
        starting_from: &str,
        lock: &str,
    ) -> Result<()> {
        let path = canonical(path).await;
        let mut args = add_locked(lock);
        args.extend(["-b", branch, &path]);
        if !starting_from.is_empty() {
            args.push(starting_from);
        }
        self.combined(ctx, Operation::Worktree, repo_dir, &args)
            .await
            .map_err(add_failed)?;
        Ok(())
    }

    /// True when it made the worktree.
    pub async fn ensure_detached_worktree_at_revision(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        path: &str,
        revision: &str,
        authorization: &str,
    ) -> Result<bool> {
        self.ensure_automation_session_worktree(ctx, repo_dir, path, revision, authorization, false)
            .await
    }

    /// The same, but a worktree whose session was saved is taken as it is.
    pub async fn ensure_automation_session_worktree(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        path: &str,
        revision: &str,
        authorization: &str,
        session_persisted: bool,
    ) -> Result<bool> {
        let repo_dir = &self.resolve_main_repo_path(ctx, repo_dir).await;
        let path = &canonical(path).await;
        let looked = path.clone();
        match files::outside(move |fs| disk::stat(fs, &looked)).await {
            Ok(info) if !info.is_dir() => {
                return Err(Error::new(format!(
                    "automation worktree path is not a directory: {path}"
                )));
            }
            Ok(_) => {
                self.check_automation_worktree(ctx, repo_dir, path, revision, session_persisted)
                    .await?;
                return Ok(false);
            }
            Err(err) if err.not_found() => {}
            Err(err) => return Err(err.within("inspect automation worktree path")),
        }
        let parent = dir(path);
        files::outside(move |fs| disk::make_dirs(fs, &parent, 0o700))
            .await
            .map_err(|err| err.within("create automation worktree parent"))?;
        let args = ["worktree", "prune", "--expire", "now"];
        let _ = self
            .no_output(ctx, Operation::Worktree, repo_dir, &args)
            .await;
        let mut remote_url = String::new();
        if !authorization.is_empty() {
            let args = ["remote", "get-url", "origin"];
            let out = self.output(ctx, Operation::Metadata, repo_dir, &args).await;
            remote_url = out.map_or_else(|_| String::new(), |out| trimmed(&out));
        }
        let args = ["worktree", "add", "--detach", path, revision];
        self.combined_with_http_authorization(
            ctx,
            Operation::Worktree,
            repo_dir,
            &remote_url,
            authorization,
            &args,
        )
        .await
        .map_err(|failed| {
            let output = trimmed(&failed.output);
            let message = format!("git worktree add --detach failed: {output}");
            classify_git_failure(&failed, message)
        })?;
        Ok(true)
    }

    async fn check_automation_worktree(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        path: &str,
        revision: &str,
        session_persisted: bool,
    ) -> Result<()> {
        let main_repo = self.resolve_main_repo_path(ctx, path).await;
        let (left, right) = (main_repo.clone(), repo_dir.to_string());
        if !files::outside(move |fs| same_directory(fs, &left, &right)).await {
            return Err(Error::new(format!(
                "automation worktree repository mismatch: got {main_repo} want {repo_dir}"
            )));
        }
        if session_persisted {
            return Ok(());
        }
        let head = self
            .head_commit(ctx, path)
            .await
            .map_err(|err| err.within("read automation worktree HEAD"))?;
        if !equal_fold(&head, revision) {
            return Err(Error::new(format!(
                "automation worktree revision mismatch: got {head} want {revision}"
            )));
        }
        let args = ["symbolic-ref", "--quiet", "HEAD"];
        if let Ok(branch) = self.output(ctx, Operation::Metadata, path, &args).await {
            return Err(Error::new(format!(
                "automation worktree is attached to branch {}; expected detached HEAD",
                trimmed(&branch)
            )));
        }
        let clean = self
            .is_worktree_clean(ctx, path)
            .await
            .map_err(|err| err.within("inspect automation worktree"))?;
        if !clean {
            return Err(Error::new(format!(
                "automation worktree has local changes: {path}"
            )));
        }
        Ok(())
    }

    pub async fn create_worktree_from_branch(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        branch: &str,
        path: &str,
        lock: &str,
    ) -> Result<()> {
        let resolved = self.resolve_repo_dir(ctx, repo_dir).await?;
        let path = expand_path(path);
        let mut args = add_locked(lock);
        args.extend([&path, branch]);
        self.combined(ctx, Operation::Worktree, &resolved, &args)
            .await
            .map_err(add_failed)?;
        Ok(())
    }

    /// The local branch that it made.
    pub async fn create_worktree_from_remote_branch(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        remote_branch: &str,
        path: &str,
        lock: &str,
    ) -> Result<String> {
        let local_branch = remote_branch
            .split_once('/')
            .map_or(remote_branch, |(_, branch)| branch);
        let resolved = self.resolve_repo_dir(ctx, repo_dir).await?;
        let path = expand_path(path);
        let mut args = add_locked(lock);
        args.extend([&path, "-b", local_branch, remote_branch]);
        self.combined(ctx, Operation::Worktree, &resolved, &args)
            .await
            .map_err(add_failed)?;
        Ok(local_branch.into())
    }

    pub async fn delete_worktree(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        path: &str,
        force: bool,
    ) -> Result<()> {
        let path = canonical(path).await;
        let looked = path.clone();
        let looked = files::outside(move |fs| disk::stat(fs, &looked)).await;
        let failed = |what: &str, failed: Failed| {
            let out = text(&failed.output);
            failed
                .error
                .reworded(format!("git worktree {what} failed: {out}"))
        };
        let prune = ["worktree", "prune"];
        if looked.is_err_and(|err| err.not_found()) {
            self.combined(ctx, Operation::Worktree, repo_dir, &prune)
                .await
                .map_err(|err| failed("prune", err))?;
            return Ok(());
        }
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.push(&path);
        self.combined(ctx, Operation::Worktree, repo_dir, &args)
            .await
            .map_err(|err| failed("remove", err))?;
        let _ = self
            .no_output(ctx, Operation::Worktree, repo_dir, &prune)
            .await;
        Ok(())
    }

    pub async fn is_worktree_clean(&self, ctx: &CancelCtx, path: &str) -> Result<bool> {
        Ok(self.worktree_dirty_count(ctx, path).await? == 0)
    }

    pub async fn resolve_main_repo_path(&self, ctx: &CancelCtx, repo_path: &str) -> String {
        let expanded = expand_path(repo_path);
        let looked = expanded.clone();
        if let Some(main_repo) =
            files::outside(move |fs| main_repo_from_worktree(fs, &looked)).await
        {
            return clean(&main_repo);
        }
        match self.resolve_repo_dir(ctx, &expanded).await {
            Ok(resolved) => resolved,
            Err(_) => clean(&expanded),
        }
    }

    /// The main repository of the folder, or empty when it is in none.
    pub async fn repository_root(&self, ctx: &CancelCtx, folder: &str) -> Result<String> {
        let (ctx, folder) = (ctx.clone(), folder.to_string());
        files::outside(move |fs| repository_root(fs, &ctx, &folder)).await
    }
}

pub(super) fn repository_root(fs: &Fs, ctx: &CancelCtx, folder: &str) -> Result<String> {
    let mut current = canonicalize_path(fs, folder);
    loop {
        still_wanted(ctx)?;
        if marks_repository(fs, &join(&[&current, ".git"])) {
            if let Some(main_repo) = main_repo_from_worktree(fs, &current) {
                return Ok(canonicalize_path(fs, &main_repo));
            }
            return Ok(current);
        }
        let parent = dir(&current);
        if parent == current {
            return Ok(String::new());
        }
        current = parent;
    }
}

/// None when the folder is no linked worktree.
pub fn main_repo_from_worktree(fs: &Fs, worktree: &str) -> Option<String> {
    let git_path = join(&[worktree, ".git"]);
    if disk::stat(fs, &git_path).ok()?.is_dir() {
        return None;
    }
    let content = disk::read_text(fs, &git_path).ok()?;
    let git_dir = content.trim().strip_prefix("gitdir: ")?;
    let (main_repo, _) = git_dir.split_once("/.git/worktrees/")?;
    Some(main_repo.to_string()).filter(|main_repo| !main_repo.is_empty())
}

/// The main repository first, then its linked worktrees.
pub fn repository_worktrees(fs: &Fs, worktree: &str) -> Vec<String> {
    let main_repo = match main_repo_from_worktree(fs, worktree) {
        Some(main_repo) => main_repo,
        None if disk::stat(fs, join(&[worktree, ".git"])).is_ok_and(|info| info.is_dir()) => {
            worktree.into()
        }
        None => return Vec::new(),
    };
    let linked = disk::read_dir(fs, join(&[&main_repo, ".git", "worktrees"])).unwrap_or_default();
    let mut worktrees = vec![main_repo];
    for entry in linked {
        if let Ok(content) = disk::read(fs, entry.path().join("gitdir")) {
            let path = content.trim();
            let path = path.strip_suffix(b"/.git").unwrap_or(path);
            worktrees.push(path.to_str_lossy().into_owned());
        }
    }
    worktrees
}

pub fn generate_worktree_path(main_repo: &str, branch: &str) -> String {
    let name = format!("{}--{}", base(main_repo), branch.replace('/', "-"));
    join(&[&dir(main_repo), &name])
}

/// The nearest folder with a .git in it that git takes for a repository, or empty.
pub fn repository_top(fs: &Fs, path: &str) -> String {
    let mut current = clean(path);
    loop {
        if marks_repository(fs, &join(&[&current, ".git"])) {
            return current;
        }
        let parent = dir(&current);
        if parent == current {
            return String::new();
        }
        current = parent;
    }
}

fn marks_repository(fs: &Fs, git_path: &str) -> bool {
    disk::stat(fs, git_path)
        .is_ok_and(|info| !info.is_dir() || disk::lstat(fs, join(&[git_path, "HEAD"])).is_ok())
}
