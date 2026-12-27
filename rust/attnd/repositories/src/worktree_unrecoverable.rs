use attn_git::checkout_coordinator::{
    CheckoutKey, CheckoutLease, checkout_mutation, path_at_or_below,
};
use attn_git::git::{Rebuildable, Vouched, WorktreeState, sort_ignored};
use attn_git::git_executor::{GitLane, GitTask, GitTaskKind};
use attn_git::{Error, Result, disk};
use attn_rt::bus::Event;
use attn_rt::golang::filepath::rel;
use attn_rt::{CancelCtx, files};
use attn_store::Worktree;
use bstr::BString;

use crate::prelude::*;
use crate::worktree_registry::WORKTREE_DELETED;
use attnd_base::repositories::worktree_surface::normalized;
use attnd_base::repositories::worktree_unrecoverable::observing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub fn kept_ignored_summary(kept: &[impl AsRef<[u8]>]) -> String {
    const NAMED: usize = 3;
    let named = kept.iter().take(NAMED);
    let named = named.map(|entry| String::from_utf8_lossy(entry.as_ref()));
    let named = named.collect::<Vec<_>>().join(", ");
    match kept.len().saturating_sub(NAMED) {
        0 => named,
        more => format!("{named} and {more} more"),
    }
}

#[methods]
impl Daemon {
    /// What the repository declares its tools make again, read from the branch its work merges into, so that the
    /// declaration also covers worktrees older than it.
    pub async fn rebuildable_paths(
        &self,
        ctx: &CancelCtx,
        lane: GitLane,
        repo: &str,
    ) -> Result<Rebuildable> {
        let stored = self.stored_integration_branch(repo).await;
        let stored = stored.strip_prefix("origin/").unwrap_or(&stored);
        let git = &self.repositories.git;
        let declared = git.run(ctx, observing(lane), |ctx, client| async move {
            let mut branch = stored.to_string();
            if branch.is_empty() {
                branch = client.default_branch(&ctx, repo).await.unwrap_or_default();
                if let Some(ended) = ctx.err() {
                    return Err(Error::ended(ended));
                }
            }
            if branch.is_empty() {
                branch = "main".into();
            }
            for at in ["refs/remotes/origin/", "refs/heads/"] {
                let name = format!("{at}{branch}");
                if client.ref_exists(&ctx, repo, &name).await? {
                    return client.rebuildable_at(&ctx, repo, &name).await;
                }
            }
            Ok(Rebuildable::default())
        });
        declared
            .await
            .map_err(|err| err.within(&format!("reading what {repo} declares rebuildable failed")))
    }

    /// What removing the worktree would lose for good. None when nothing.
    pub async fn unrecoverable_in(
        &self,
        ctx: &CancelCtx,
        lane: GitLane,
        wt: &Worktree,
        ignored: Vec<BString>,
        vouched: Vec<Vouched>,
        rebuildable: &Rebuildable,
    ) -> Result<Option<String>> {
        let (path, declared) = (wt.path.clone(), rebuildable.clone());
        let sorted =
            files::outside(move |fs| sort_ignored(fs, &path, &ignored, &vouched, &declared));
        let kept = sorted.await.kept;
        if !kept.is_empty() {
            let kept = kept_ignored_summary(&kept);
            return Ok(Some(format!(
                "ignored {kept} may hold files no build or plugin recreates"
            )));
        }
        let nested = self.checkouts_inside(ctx, lane, wt).await;
        let nested = nested.map_err(|err| err.within("listing the checkouts inside it failed"))?;
        let root = normalized(&wt.path).await;
        for state in nested {
            let within = rel(&root, &state.path).map_err(Error::new)?;
            let row = self.store.worktree(&state.path).await;
            if state.locked {
                return Ok(Some(format!(
                    "git reports the worktree {within} inside it locked"
                )));
            }
            if row.is_some_and(|row| row.pinned()) {
                return Ok(Some(format!(
                    "the worktree {within} inside it is kept forever by you"
                )));
            }
            if !rebuildable.covers(within.as_str().into()) {
                return Ok(Some(format!(
                    "{within} inside it is a worktree of its own; remove that one first"
                )));
            }
            let git = &self.repositories.git;
            let (repo, head) = (&wt.main_repo, &state.head_sha);
            let on_branch = git.run(ctx, observing(lane), |ctx, client| async move {
                client.on_some_branch(&ctx, repo, head).await
            });
            if !on_branch.await? {
                return Ok(Some(format!(
                    "the worktree {within} inside it holds commits that are on no branch"
                )));
            }
        }
        Ok(None)
    }

    pub async fn checkouts_inside(
        &self,
        ctx: &CancelCtx,
        lane: GitLane,
        wt: &Worktree,
    ) -> Result<Vec<WorktreeState>> {
        let states = self.list_worktree_states(ctx, lane, &wt.main_repo).await?;
        let root = normalized(&wt.path).await;
        let mut inside = Vec::new();
        for state in states {
            let path = normalized(&state.path).await;
            if path != root && path_at_or_below(&path, &root) {
                inside.push(state);
            }
        }
        Ok(inside)
    }

    /// Drops the records of the checkouts that went with the folder of `wt`. The end of `ctx` does not stop it.
    pub async fn forget_checkouts_removed_with(&self, wt: &Worktree, lease: &CheckoutLease) {
        let repo = wt.main_repo.clone();
        let repo = files::outside(move |fs| disk::stat(fs, repo)).await;
        if repo.is_err_and(|err| err.not_found()) {
            return;
        }
        let ctx = CancelCtx::background();
        let inside = self.checkouts_inside(&ctx, GitLane::Interactive, wt).await;
        let inside = match inside {
            Ok(inside) => inside,
            Err(err) => {
                let path = &wt.path;
                return self.logf(&format!(
                    "worktree {path}: listing the checkouts that went with it: {err}"
                ));
            }
        };
        let git = &self.repositories.git;
        let key = CheckoutKey::of(&wt.path, &wt.main_repo, &wt.branch);
        let task = GitTask::interactive(GitTaskKind::WorktreeMutation);
        for WorktreeState { path, .. } in inside {
            let (repo, gone) = (&wt.main_repo, &path);
            let forgotten = checkout_mutation(
                git,
                &ctx,
                Some(lease),
                &key,
                task,
                |ctx, client| async move { client.forget_missing_worktree(&ctx, repo, gone).await },
            );
            if let Err(err) = forgotten.await {
                self.logf(&format!(
                    "worktree {}: forgetting the checkout {path} that went with it: {err}",
                    wt.path
                ));
                continue;
            }
            let deleted = Event::new(WORKTREE_DELETED, &path);
            self.store.remove_worktree(&path, vec![deleted]).await;
        }
    }
}
