use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::golang::filepath::{dir, join};
use attn_rt::golang::text::to_lower;
use attn_rt::golang::url::Url;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::command::{Client, Operation, classify_git_failure, text};
use super::repository::{canonical, same_directory};
use crate::Result;
use crate::disk;
use crate::error::{Cause, Error};

pub(super) fn authorization_missing() -> Error {
    Error::caused(
        "fetching over HTTPS needs an authorization",
        Cause::AuthorizationMissing,
    )
}

pub(super) fn missing_https_authorization(url: &str, authorization: &str) -> bool {
    authorization.is_empty() && Url::parse(url.trim()).is_ok_and(|url| url.scheme == "https")
}

pub fn repository_cache_key(identity: &str) -> String {
    URL_SAFE_NO_PAD.encode(to_lower(identity.trim()))
}

/// The authorization when the address takes one, and an empty one when it does not.
pub(super) fn authorization_for_git_url<'a>(url: &str, authorization: &'a str) -> Result<&'a str> {
    if authorization.is_empty() || !url.contains("://") {
        return Ok("");
    }
    let parsed =
        Url::parse(url.trim()).map_err(|err| Error::new(format!("parse git remote URL: {err}")))?;
    match &parsed.scheme[..] {
        "https" => Ok(authorization),
        "http" => Err(Error::new(
            "refusing authenticated Git access over plaintext HTTP",
        )),
        _ => Ok(""),
    }
}

impl Client {
    pub async fn validate_local_clone(
        &self,
        ctx: &CancelCtx,
        path: &str,
        expected_identity: &str,
    ) -> Result<String> {
        let (main_repo, _) = self.local_clone(ctx, path, expected_identity).await?;
        Ok(main_repo)
    }

    pub async fn local_clone_origin(
        &self,
        ctx: &CancelCtx,
        path: &str,
        expected_identity: &str,
    ) -> Result<String> {
        let (_, origin) = self.local_clone(ctx, path, expected_identity).await?;
        Ok(origin)
    }

    async fn local_clone(
        &self,
        ctx: &CancelCtx,
        path: &str,
        expected_identity: &str,
    ) -> Result<(String, String)> {
        let path = canonical(path).await;
        let looked = path.clone();
        let info = files::outside(move |fs| disk::stat(fs, &looked))
            .await
            .map_err(|err| err.within("local clone"))?;
        if !info.is_dir() {
            return Err(Error::new(format!(
                "local clone is not a directory: {path}"
            )));
        }
        let not_root = || Error::new(format!("local clone is not a repository root: {path}"));
        let root = self.repo_root(ctx, &path).await.map_err(|_| not_root())?;
        let (left, right) = (root.clone(), path.clone());
        if !files::outside(move |fs| same_directory(fs, &left, &right)).await {
            return Err(not_root());
        }
        let main_repo = self.resolve_main_repo_path(ctx, &root).await;
        let identity = self.origin_identity(ctx, &main_repo).await;
        let identity = identity.ok().flatten();
        let identity = identity.map_or_else(String::new, |id| id.to_string());
        let expected = to_lower(expected_identity);
        if identity != expected {
            return Err(Error::new(format!(
                "local clone origin mismatch: got {identity} want {expected}"
            )));
        }
        let remote_url = self
            .configured_origin_url(ctx, &main_repo)
            .await
            .map_err(|err| err.within("read local clone origin"))?;
        authorization_for_git_url(&remote_url, "validation")?;
        Ok((main_repo, remote_url))
    }

    /// The clone's folder, and true when it cloned.
    pub async fn ensure_managed_clone(
        &self,
        ctx: &CancelCtx,
        clone_url: &str,
        target: &str,
        expected_identity: &str,
        authorization: &str,
    ) -> Result<(String, bool)> {
        let looked = target.to_string();
        match files::outside(move |fs| disk::stat(fs, &looked)).await {
            Ok(_) => {
                let validated = self.validate_local_clone(ctx, target, expected_identity);
                return Ok((validated.await?, false));
            }
            Err(err) if err.not_found() => {}
            Err(err) => return Err(err.within("inspect managed clone")),
        }
        if missing_https_authorization(clone_url, authorization) {
            return Err(authorization_missing());
        }
        let main_repo = self
            .clone_through_staging(
                ctx,
                clone_url,
                target,
                expected_identity,
                authorization,
                true,
            )
            .await?;
        Ok((main_repo, true))
    }

    pub async fn clone_personal(
        &self,
        ctx: &CancelCtx,
        clone_url: &str,
        target: &str,
        expected_identity: &str,
    ) -> Result<String> {
        self.clone_through_staging(ctx, clone_url, target, expected_identity, "", false)
            .await
    }

    async fn clone_through_staging(
        &self,
        ctx: &CancelCtx,
        clone_url: &str,
        target: &str,
        expected_identity: &str,
        authorization: &str,
        bitmaps: bool,
    ) -> Result<String> {
        let parent = dir(target);
        let staging = files::outside(move |fs| {
            disk::make_dirs(fs, &parent, 0o700).map_err(|err| err.within("create clone parent"))?;
            disk::make_temp_dir(fs, &parent, ".clone-")
                .map_err(|err| err.within("create clone staging directory"))
        })
        .await?;
        let repo = join(&[&staging.to_string_lossy(), "repo"]);
        let published = async {
            self.clone_with_http_authorization(ctx, clone_url, &repo, authorization)
                .await?;
            if bitmaps {
                self.write_pack_bitmaps(ctx, &repo).await?;
            }
            self.publish_managed_clone(ctx, &repo, target, expected_identity)
                .await
        }
        .await;
        let _ = files::outside(move |fs| disk::remove_all(fs, &staging)).await;
        published
    }

    async fn write_pack_bitmaps(&self, ctx: &CancelCtx, repo: &str) -> Result<()> {
        let args = ["config", "repack.writeBitmaps", "true"];
        self.combined(ctx, Operation::Metadata, repo, &args)
            .await
            .map_err(|failed| {
                classify_git_failure(
                    &failed,
                    format!("enable pack bitmaps: {}", text(&failed.output)),
                )
            })?;
        let args = ["repack", "-a", "-d", "-b"];
        self.combined(ctx, Operation::Clone, repo, &args)
            .await
            .map_err(|failed| {
                classify_git_failure(
                    &failed,
                    format!("repack with bitmaps: {}", text(&failed.output)),
                )
            })?;
        Ok(())
    }

    pub(super) async fn publish_managed_clone(
        &self,
        ctx: &CancelCtx,
        staging: &str,
        target: &str,
        expected_identity: &str,
    ) -> Result<String> {
        self.validate_local_clone(ctx, staging, expected_identity)
            .await?;
        let (from, to) = (staging.to_string(), target.to_string());
        files::outside(move |fs| disk::rename(fs, &from, &to))
            .await
            .map_err(|err| err.within("publish managed clone"))?;
        self.validate_local_clone(ctx, target, expected_identity)
            .await
            .map_err(|err| err.within("validate published managed clone"))
    }
}
