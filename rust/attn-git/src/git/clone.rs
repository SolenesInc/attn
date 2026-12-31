use std::ffi::OsString;

use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::golang::filepath::dir;

use super::command::{Client, GitProcess, Operation, args_of, classify_git_failure, launch, text};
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
        git_ref: Option<&str>,
        mut environment: Vec<(OsString, OsString)>,
    ) -> Result<Vec<u8>, Failed> {
        if !environment
            .iter()
            .any(|(name, _)| name == "GIT_TERMINAL_PROMPT")
        {
            environment.push((OsString::from("GIT_TERMINAL_PROMPT"), OsString::from("0")));
        }
        let process = GitProcess {
            combined: true,
            env: Some(environment),
            resolve_git_on_env_path: true,
            ..GitProcess::default()
        };
        let git_ref = git_ref.map(str::trim).filter(|git_ref| !git_ref.is_empty());
        let args = match git_ref {
            Some(git_ref) => {
                args_of(&["clone", "--depth", "1", "--branch", git_ref, source, target])
            }
            None => args_of(&["clone", "--depth", "1", source, target]),
        };
        let limit = Operation::Clone.timeout();
        launch(ctx, Operation::Clone, limit, process, args).await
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
        cloned.await.map_err(|failed| {
            classify_git_failure(
                &failed,
                format!("git clone failed: {}", text(&failed.output)),
            )
        })?;
        Ok(())
    }
}
