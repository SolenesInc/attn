use attn_rt::CancelCtx;
use attn_rt::golang::filepath::join;

use super::command::{Client, Operation, text, trimmed};
use super::materialize::{
    authorization_for_git_url, authorization_missing, missing_https_authorization,
};
use crate::Result;
use crate::error::{Error, Failed};

pub fn expand_path(path: &str) -> String {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
    match (path.strip_prefix("~/"), home) {
        (Some(rest), Some(home)) => join(&[&home.to_string_lossy(), rest]),
        _ => path.into(),
    }
}

fn fetch_failed(failed: Failed) -> Error {
    match trimmed(&failed.output) {
        out if out.is_empty() => failed.error.within("git fetch failed"),
        out => {
            let message = format!("git fetch failed: {out} ({})", failed.error);
            failed.error.reworded(message)
        }
    }
}

impl Client {
    pub async fn delete_branch(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        branch: &str,
        force: bool,
    ) -> Result<()> {
        let flag = if force { "-D" } else { "-d" };
        let args = ["branch", flag, branch];
        self.combined(ctx, Operation::Metadata, repo_dir, &args)
            .await
            .map_err(|failed| {
                Error::new(format!(
                    "git branch {flag} failed: {}",
                    text(&failed.output)
                ))
            })?;
        Ok(())
    }

    pub async fn switch_branch(&self, ctx: &CancelCtx, repo_dir: &str, branch: &str) -> Result<()> {
        let args = ["checkout", branch];
        self.combined(ctx, Operation::Worktree, repo_dir, &args)
            .await
            .map_err(|failed| {
                Error::new(format!("git checkout failed: {}", text(&failed.output)))
            })?;
        Ok(())
    }

    pub async fn create_branch(&self, ctx: &CancelCtx, repo_dir: &str, branch: &str) -> Result<()> {
        let args = ["branch", branch];
        self.combined(ctx, Operation::Metadata, repo_dir, &args)
            .await
            .map_err(|failed| Error::new(format!("git branch failed: {}", text(&failed.output))))?;
        Ok(())
    }

    pub async fn current_branch(&self, ctx: &CancelCtx, repo_dir: &str) -> Result<String> {
        self.head_name(ctx, repo_dir)
            .await
            .map_err(|err| err.within("git current branch failed"))
    }

    /// Empty when HEAD is detached.
    pub async fn checked_out_branch(&self, ctx: &CancelCtx, folder: &str) -> Result<String> {
        let args = ["symbolic-ref", "--quiet", "HEAD"];
        match self.output(ctx, Operation::Metadata, folder, &args).await {
            Ok(out) => {
                let name = trimmed(&out);
                Ok(name.strip_prefix("refs/heads/").unwrap_or(&name).into())
            }
            Err(failed) if failed.error.exited_with(1) => Ok(String::new()),
            Err(failed) => Err(failed.error.within("git checked out branch failed")),
        }
    }

    pub async fn list_remotes(&self, ctx: &CancelCtx, repo_dir: &str) -> Result<Vec<String>> {
        let resolved = self.resolve_repo_dir(ctx, repo_dir).await?;
        let out = self
            .output(ctx, Operation::Metadata, &resolved, &["remote"])
            .await
            .map_err(|failed| failed.error.within("git remote failed"))?;
        let out = trimmed(&out);
        let remotes = out.split('\n').filter(|line| !line.is_empty());
        Ok(remotes.map(str::to_string).collect())
    }

    pub async fn ref_exists(&self, ctx: &CancelCtx, repo_dir: &str, name: &str) -> Result<bool> {
        let resolved = self.resolve_repo_dir(ctx, repo_dir).await?;
        let commit = format!("{name}^{{commit}}");
        let args = ["rev-parse", "--verify", "--quiet", &commit];
        let asked = self
            .no_output(ctx, Operation::Metadata, &resolved, &args)
            .await;
        yes_or_exit_1(ctx, asked)
    }

    /// "" for a local branch that is not there.
    pub async fn branch_commit(&self, ctx: &CancelCtx, repo: &str, branch: &str) -> Result<String> {
        let commit = format!("refs/heads/{branch}^{{commit}}");
        let args = [
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &commit,
        ];
        match self.ask(ctx, Operation::Metadata, repo, &args).await {
            Ok(out) => Ok(trimmed(&out)),
            Err(err) if err.exited_with(1) => Ok(String::new()),
            Err(err) => Err(err.within(&format!("look for branch {branch} in {repo}"))),
        }
    }

    pub async fn fetch_remote_branch(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        remote: &str,
        branch: &str,
    ) -> Result<()> {
        let resolved = self.resolve_repo_dir(ctx, repo_dir).await?;
        let args = ["fetch", remote, branch];
        self.combined(ctx, Operation::Network, &resolved, &args)
            .await
            .map_err(fetch_failed)?;
        Ok(())
    }

    pub async fn ensure_pull_request_revision(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        remote: &str,
        number: i64,
        expected_sha: &str,
        authorization: &str,
    ) -> Result<()> {
        let resolved = self.resolve_repo_dir(ctx, repo_dir).await?;
        let name = format!("refs/pull/{number}/head");
        let here = self.ref_exists(ctx, &resolved, expected_sha).await;
        if here.unwrap_or(false) {
            return Ok(());
        }
        let args = ["remote", "get-url", remote];
        let remote_url = self
            .output(ctx, Operation::Metadata, &resolved, &args)
            .await
            .map_err(|failed| failed.error.within("read pull request remote"))?;
        let remote_url = trimmed(&remote_url);
        if missing_https_authorization(&remote_url, authorization) {
            return Err(authorization_missing());
        }
        let authorization = authorization_for_git_url(&remote_url, authorization)?;
        self.combined_with_http_authorization(
            ctx,
            Operation::Network,
            &resolved,
            &remote_url,
            authorization,
            &["fetch", "--no-tags", remote, &name],
        )
        .await
        .map_err(|failed| {
            let message = match trimmed(&failed.output) {
                out if out.is_empty() => failed.error.to_string(),
                out => out,
            };
            Error::new(format!("fetch pull request head: {message}"))
        })?;
        let here = self.ref_exists(ctx, &resolved, expected_sha).await;
        if here.unwrap_or(false) {
            return Ok(());
        }
        Err(Error::new(format!(
            "snapshotted pull request revision {expected_sha} is unavailable after fetching {name}"
        )))
    }

    pub async fn fetch_remotes(&self, ctx: &CancelCtx, repo_dir: &str) -> Result<()> {
        let resolved = self.resolve_repo_dir(ctx, repo_dir).await?;
        let args = ["fetch", "--all", "--prune"];
        self.combined(ctx, Operation::Network, &resolved, &args)
            .await
            .map_err(fetch_failed)?;
        Ok(())
    }

    /// The short hash and the time of the commit, or None when there is none.
    pub async fn head_commit_info(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
    ) -> Option<(String, String)> {
        let args = ["log", "-1", "--format=%h|%cI"];
        let out = self
            .output(ctx, Operation::Metadata, repo_dir, &args)
            .await
            .ok()?;
        let out = trimmed(&out);
        let mut parts = out.split('|');
        Some((parts.next()?.into(), parts.next()?.into()))
    }

    pub async fn default_branch(&self, ctx: &CancelCtx, repo_dir: &str) -> Result<String> {
        let args = ["config", "--get", "attn.baseBranch"];
        match self.output(ctx, Operation::Metadata, repo_dir, &args).await {
            Ok(out) if !trimmed(&out).is_empty() => return Ok(trimmed(&out)),
            Ok(_) => {}
            Err(_) => still_wanted(ctx)?,
        }
        let args = ["symbolic-ref", "refs/remotes/origin/HEAD"];
        match self.output(ctx, Operation::Metadata, repo_dir, &args).await {
            Ok(out) => {
                let name = trimmed(&out);
                let branch = name.strip_prefix("refs/remotes/origin/");
                return Ok(branch.unwrap_or(&name).into());
            }
            Err(_) => still_wanted(ctx)?,
        }
        for branch in ["main", "master"] {
            let args = ["rev-parse", "--verify", branch];
            let found = self.no_output(ctx, Operation::Metadata, repo_dir, &args);
            match found.await {
                Ok(()) => return Ok(branch.into()),
                Err(_) => still_wanted(ctx)?,
            }
        }
        Ok("main".into())
    }
}

/// The cause when the context has ended, so that a cut call is not read as an answer.
pub(super) fn still_wanted(ctx: &CancelCtx) -> Result<()> {
    ctx.err().map_or(Ok(()), |cause| Err(Error::ended(cause)))
}

/// Git's way to answer a question: exit 0 for yes, 1 for no.
pub(super) fn yes_or_exit_1(ctx: &CancelCtx, asked: Result<()>) -> Result<bool> {
    still_wanted(ctx)?;
    match asked {
        Ok(()) => Ok(true),
        Err(err) if err.exited_with(1) => Ok(false),
        Err(err) => Err(err),
    }
}
