use attn_git::Result;
use attn_git::git::{BranchInfo, Operation};
use attn_rt::CancelCtx;

use super::git_executor::GitTask;
use crate::daemon::Daemon;

impl Daemon {
    pub async fn read_branch_info(
        &self,
        ctx: &CancelCtx,
        task: GitTask,
        dir: &str,
    ) -> Result<BranchInfo> {
        let git = &self.repositories.git;
        git.run(ctx, task, |ctx, client| async move {
            Ok(client.branch_info(&ctx, dir).await)
        })
        .await
    }

    pub async fn resolve_main_repo(
        &self,
        ctx: &CancelCtx,
        task: GitTask,
        path: &str,
    ) -> Result<String> {
        let git = &self.repositories.git;
        git.run(ctx, task, |ctx, client| async move {
            let resolved = client.resolve_repo_dir(&ctx, path).await?;
            let root = client.repo_root(&ctx, &resolved).await?;
            Ok(client.resolve_main_repo_path(&ctx, &root).await)
        })
        .await
    }

    pub async fn git_output(
        &self,
        ctx: &CancelCtx,
        task: GitTask,
        op: Operation,
        dir: &str,
        args: &[&str],
    ) -> Result<Vec<u8>> {
        let git = &self.repositories.git;
        git.run(ctx, task, |ctx, client| async move {
            Ok(client.output(&ctx, op, dir, args).await?)
        })
        .await
    }

    pub async fn ref_exists(
        &self,
        ctx: &CancelCtx,
        task: GitTask,
        repo: &str,
        name: &str,
    ) -> Result<bool> {
        let git = &self.repositories.git;
        git.run(ctx, task, |ctx, client| async move {
            client.ref_exists(&ctx, repo, name).await
        })
        .await
    }
}
