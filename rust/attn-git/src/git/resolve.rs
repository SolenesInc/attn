use attn_rt::CancelCtx;
use attn_rt::files;
use attn_rt::golang::filepath::{base, dir, join};
use bstr::ByteSlice;

use super::command::{Client, Operation, trimmed};
use super::expand_path;
use super::identity::{Identity, parse_remote};
use crate::Result;
use crate::disk;
use crate::error::Error;

impl Client {
    pub async fn resolve_repo_dir(&self, ctx: &CancelCtx, repo_dir: &str) -> Result<String> {
        let expanded = expand_path(repo_dir);
        if self.is_git_repo(ctx, &expanded).await {
            return Ok(expanded);
        }
        let parent = dir(&expanded);
        let name = base(&expanded).to_string();
        let not_found = format!("repo path not found: {expanded}");
        if parent == expanded {
            return Err(Error::new(not_found));
        }
        let looked = parent.clone();
        let folders = files::outside(move |fs| {
            let entries = disk::read_dir(fs, &looked)?.into_iter();
            let folders = entries.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
            Ok(folders
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .collect::<Vec<_>>())
        })
        .await
        .map_err(|err: Error| err.within(&not_found))?;

        let (mut matches, mut without_origin, mut mismatches) = (vec![], vec![], vec![]);
        for folder in folders {
            let candidate = join(&[&parent, &folder, &name]);
            if !self.is_git_repo(ctx, &candidate).await {
                continue;
            }
            match &self.origin_repo_name(ctx, &candidate).await {
                origin if *origin == name => matches.push(candidate),
                origin if origin.is_empty() => without_origin.push(candidate),
                _ => mismatches.push(candidate),
            }
        }
        let refused = |why: &str, found: &[String]| {
            Error::new(format!("{not_found} ({why}: {})", found.join(", ")))
        };
        match (&matches[..], &without_origin[..], &mismatches[..]) {
            ([only], _, _) | ([], [only], _) => Ok(only.clone()),
            ([], [], []) => Err(Error::new(not_found)),
            ([], [], mismatches) => Err(refused("origin mismatch", mismatches)),
            ([], several, _) => Err(refused("multiple matches without origin", several)),
            (several, _, _) => Err(refused("multiple matches", several)),
        }
    }

    async fn origin_repo_name(&self, ctx: &CancelCtx, path: &str) -> String {
        let remote = self.configured_origin_url(ctx, path).await;
        repo_name_from_remote(&remote.unwrap_or_default())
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

    pub(super) async fn has_remote_for(&self, ctx: &CancelCtx, folder: &str, url: &str) -> bool {
        let args = ["config", "--get-regexp", r"^remote\..*\.url$"];
        let out = match self.output(ctx, Operation::Metadata, folder, &args).await {
            Ok(out) => out,
            Err(failed) => failed.output,
        };
        trimmed(&out).split('\n').any(|line| {
            line.split_once(' ')
                .is_some_and(|(_, remote)| same_repository(remote, url))
        })
    }
}

pub(super) fn repo_name_from_remote(remote: &str) -> String {
    let remote = remote.strip_suffix(".git").unwrap_or(remote);
    let name = remote.rsplit([':', '/']).next();
    name.unwrap_or_default().into()
}

pub(super) fn same_repository(a: &str, b: &str) -> bool {
    match (parse_remote(a), parse_remote(b)) {
        (None, None) => {
            let local = |path: &str| {
                let path = path.trim_end_matches('/');
                path.strip_suffix(".git").unwrap_or(path).to_string()
            };
            local(a) == local(b)
        }
        (a, b) => a == b,
    }
}
