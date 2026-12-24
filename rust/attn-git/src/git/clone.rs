use std::ffi::OsString;

use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::golang::filepath::dir;

use super::command::{Client, GitProcess, Operation, args_of, launch, text};
use super::expand_path;
use super::materialize::authorization_for_git_url;
use crate::Result;
use crate::disk;
use crate::error::{Error, Failed};

impl Client {
    /// With exactly this environment, whose PATH also finds git.
    pub async fn clone_depth_one(
        &self,
        ctx: &CancelCtx,
        source: &str,
        target: &str,
        environment: Vec<(OsString, OsString)>,
    ) -> Result<Vec<u8>, Failed> {
        let process = GitProcess {
            combined: true,
            env: Some(environment),
            resolve_git_on_env_path: true,
            ..GitProcess::default()
        };
        let args = args_of(&["clone", "--depth", "1", source, target]);
        let limit = Operation::Clone.timeout();
        launch(ctx, Operation::Clone, limit, process, args).await
    }

    pub async fn clone_repo(&self, ctx: &CancelCtx, url: &str, target: &str) -> Result<()> {
        self.clone_with_http_authorization(ctx, url, target, "")
            .await
    }

    pub(super) async fn clone_with_http_authorization(
        &self,
        ctx: &CancelCtx,
        url: &str,
        target: &str,
        authorization: &str,
    ) -> Result<()> {
        let target = expand_path(target);
        let authorization = authorization_for_git_url(url, authorization)?;
        let path = target.clone();
        files::outside(move |fs| {
            if disk::stat(fs, &path).is_ok() {
                return Err(Error::new(format!("target path already exists: {path}")));
            }
            disk::make_dirs(fs, dir(&path), 0o755)
                .map_err(|err| err.within("failed to create parent directory"))
        })
        .await?;
        let args = ["clone", url, &target];
        let cloned = self.combined_with_http_authorization(
            ctx,
            Operation::Clone,
            "",
            url,
            authorization,
            &args,
        );
        cloned
            .await
            .map_err(|failed| Error::new(format!("git clone failed: {}", text(&failed.output))))?;
        Ok(())
    }

    /// True when it cloned.
    pub async fn ensure_repo(&self, ctx: &CancelCtx, url: &str, target: &str) -> Result<bool> {
        let target = expand_path(target);
        if self.is_git_repo(ctx, &target).await {
            if self.has_remote_for(ctx, &target, url).await {
                return Ok(false);
            }
            return Err(Error::new(format!(
                "{target} holds a different repository: none of its remotes is {url}. Move it aside or change the Projects Directory"
            )));
        }
        self.clone_repo(ctx, url, &target).await?;
        Ok(true)
    }
}
