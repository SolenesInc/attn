use attn_rt::CancelCtx;

use super::branch::still_wanted;
use super::checkout_save::SAVED_CHECKOUT_IDENTITY;
use super::command::{Client, Operation, args_of, trimmed};
use crate::Result;
use crate::error::Error;

const LANDED_PROBE_DATES: [(&str, &str); 2] = [
    ("GIT_AUTHOR_DATE", "2000-01-01T00:00:00Z"),
    ("GIT_COMMITTER_DATE", "2000-01-01T00:00:00Z"),
];

impl Client {
    /// Whether base holds the changes of a ref under other commits: each commit on its own, as a rebase lands them, or all
    /// of them as one, as a squash does.
    pub async fn landed_as_patches(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        base: &str,
        name: &str,
    ) -> Result<bool> {
        let args = ["merge-base", base, name];
        let fork = match self.output(ctx, Operation::Metadata, repo_dir, &args).await {
            Ok(fork) => trimmed(&fork),
            Err(failed) => {
                still_wanted(ctx)?;
                if failed.error.exited_with(1) {
                    return Ok(false);
                }
                return Err(failed.error);
            }
        };
        let range = format!("{base}..{name}");
        let args = ["rev-list", "--merges", "--count", &range];
        let merges = self
            .output(ctx, Operation::Metadata, repo_dir, &args)
            .await
            .map_err(Error::from)?;
        if trimmed(&merges) == "0" && self.every_patch_on(ctx, repo_dir, base, name).await? {
            return Ok(true);
        }
        let env = [&SAVED_CHECKOUT_IDENTITY[..], &LANDED_PROBE_DATES[..]].concat();
        let tree = format!("{name}^{{tree}}");
        let message = "the changes of a branch as one commit";
        let args = args_of(&["commit-tree", &tree, "-p", &fork, "-m", message]);
        let squashed = self
            .output_with_env(ctx, Operation::Metadata, repo_dir, &env, None, args)
            .await?;
        self.every_patch_on(ctx, repo_dir, base, &trimmed(&squashed))
            .await
    }

    async fn every_patch_on(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        base: &str,
        name: &str,
    ) -> Result<bool> {
        let args = ["cherry", base, name];
        let out = self
            .output(ctx, Operation::Metadata, repo_dir, &args)
            .await?;
        let out = trimmed(&out);
        let commits: Vec<&str> = out.split_whitespace().collect();
        Ok(!commits.is_empty() && commits.iter().step_by(2).all(|mark| *mark == "-"))
    }

    pub async fn on_some_branch(
        &self,
        ctx: &CancelCtx,
        repo_dir: &str,
        commit: &str,
    ) -> Result<bool> {
        let args = [
            "for-each-ref",
            "--count=1",
            "--contains",
            commit,
            "refs/heads",
            "refs/remotes",
        ];
        let out = self
            .output(ctx, Operation::Metadata, repo_dir, &args)
            .await?;
        Ok(!trimmed(&out).is_empty())
    }
}
