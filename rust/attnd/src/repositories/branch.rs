use attn_git::Result;
use attn_git::git::Client;
use attn_protocol::{GetRepoInfoMessage, GetRepoInfoResultMessage, RepoInfo};
use attn_rt::CancelCtx;

use super::checkout_coordinator::canonical;
use super::git_executor::{GitTask, GitTaskKind};
use super::worktree::{listed_worktrees, stored_worktrees};
use crate::daemon::Daemon;

impl Daemon {
    pub async fn read_repo_info_here(
        &self,
        ctx: &CancelCtx,
        asked: GetRepoInfoMessage,
    ) -> Result<GetRepoInfoResultMessage> {
        let repo = &canonical(&asked.repo).await[..];
        let task = GitTask::interactive(GitTaskKind::RepositoryInfo);
        let read = self
            .repositories
            .git
            .run(ctx, task, |ctx, client| async move {
                let current_branch = client.current_branch(&ctx, repo).await?;
                let head = client.head_commit_info(&ctx, repo).await;
                let (current_commit_hash, current_commit_time) = head.unwrap_or_default();
                let default_branch =
                    default_starting_point(&ctx, &client, repo, &current_branch).await?;
                let info = RepoInfo {
                    repo: repo.into(),
                    current_branch,
                    current_commit_hash,
                    current_commit_time,
                    default_branch,
                    worktrees: Vec::new(),
                };
                Ok((info, client.observe_live_worktrees(&ctx, repo).await))
            });
        let (mut info, live) = read.await?;
        let stored = self.store.worktrees_of_repo(repo).await;
        info.worktrees = match live {
            Ok(live) => listed_worktrees(repo, live, &stored),
            Err(_) => stored_worktrees(&stored),
        };
        Ok(GetRepoInfoResultMessage {
            info: Some(info),
            success: true,
            ..GetRepoInfoResultMessage::new()
        })
    }
}

pub(super) async fn default_starting_point(
    ctx: &CancelCtx,
    client: &Client,
    repo: &str,
    current_branch: &str,
) -> Result<String> {
    let branch = client.default_branch(ctx, repo).await?;
    for name in [format!("origin/{branch}"), branch] {
        if client.ref_exists(ctx, repo, &name).await? {
            return Ok(name);
        }
    }
    Ok(current_branch.into())
}
