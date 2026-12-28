use attn_rt::CancelCtx;
use bstr::ByteSlice;

use super::command::{Client, Operation, trimmed};
use super::expand_path;
use super::identity::{Identity, parse_remote};
use crate::Result;
use crate::error::Error;

impl Client {
    pub async fn resolve_repo_dir(&self, ctx: &CancelCtx, repo_dir: &str) -> Result<String> {
        let expanded = expand_path(repo_dir);
        match self.is_git_repo(ctx, &expanded).await {
            true => Ok(expanded),
            false => Err(Error::new(format!("repo path not found: {expanded}"))),
        }
    }

    /// None when the origin names no hosted repository.
    pub async fn origin_identity(&self, ctx: &CancelCtx, path: &str) -> Result<Option<Identity>> {
        let remote = self.configured_origin_url(ctx, path).await?;
        Ok(parse_remote(&remote))
    }

    pub(super) async fn configured_origin_url(
        &self,
        ctx: &CancelCtx,
        path: &str,
    ) -> Result<String> {
        let args = ["config", "--get-all", "remote.origin.url"];
        let out = self.output(ctx, Operation::Metadata, path, &args).await?;
        let first = out.trim().split(|byte| *byte == b'\n').next();
        Ok(first.unwrap_or_default().to_str_lossy().into_owned())
    }

    /// Go's origin.go: the identity of the origin that git would fetch from, or empty.
    pub async fn repository_origin(&self, ctx: &CancelCtx, repository: &str) -> String {
        let args = ["remote", "get-url", "origin"];
        let remote = self.output(ctx, Operation::Metadata, repository, &args);
        let id = match remote.await {
            Ok(remote) => parse_remote(&trimmed(&remote)),
            Err(_) => None,
        };
        id.map_or_else(String::new, |id| id.to_string())
    }
}
