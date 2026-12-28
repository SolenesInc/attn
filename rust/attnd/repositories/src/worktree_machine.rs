//! Making worktrees on the machine that has the repository, and the mark of the delegation that owns one.

use std::sync::Arc;

use attn_adapters::plugin::registration::{AFTER_CREATE, BEFORE_CREATE};
use attn_foundation::crashpoint;
use attn_git::checkout_coordinator::{CheckoutKey, LeaseKind, canonical};
use attn_git::git::{DELEGATION_OWNER_FILE, Operation, generate_worktree_path};
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_git::{Error, Result, disk};
use attn_protocol::{
    CreateWorktreeFromBranchMessage, CreateWorktreeMessage, DelegationWorktreeOwner,
    WorktreeCreation,
};
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, files};

use crate::prelude::*;
use attnd_base::pausepoints::DELEGATION_WORKTREE_MADE;
use attnd_base::plugins::worktree::AfterCreate;
use attnd_base::repositories::worktree::WorktreeRequest;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub const DELEGATION: GitTask = GitTask::interactive(GitTaskKind::Delegation);

/// Where git keeps why a worktree is locked.
const LOCK_FILE: &str = "locked";

const UNCLAIMED: &str = "ownership cannot be proven";

/// Why a worktree that is there is not taken over.
#[derive(Debug)]
pub enum NotAdopted {
    /// Nothing says whose it is.
    Unclaimed(Error),
    Failed(Error),
}

impl From<Error> for NotAdopted {
    fn from(err: Error) -> NotAdopted {
        NotAdopted::Failed(err)
    }
}

impl NotAdopted {
    pub fn into_error(self) -> Error {
        match self {
            NotAdopted::Unclaimed(err) | NotAdopted::Failed(err) => err,
        }
    }
}

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.machine(
        false,
        |d: Arc<Daemon>, ctx, m: CreateWorktreeMessage| async move {
            Ok(d.create_worktree_here(&ctx, m).await)
        },
    );
    c.machine(
        false,
        |d: Arc<Daemon>, ctx, m: CreateWorktreeFromBranchMessage| async move {
            Ok(d.create_worktree_from_branch_here(&ctx, m).await)
        },
    );
}

/// Proves whose worktree it is from its first moment until it has the owner's marker.
fn creation_lock(owner: &DelegationWorktreeOwner) -> String {
    format!("attn is making it for {}", owner.token)
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_default()
}

#[methods]
impl Daemon {
    async fn delegation_worktree_owner_path(&self, worktree: &str) -> Result<String> {
        let context = "resolve delegation worktree owner marker";
        self.worktree_git_path(worktree, DELEGATION_OWNER_FILE, context)
            .await
    }

    async fn worktree_git_path(&self, worktree: &str, file: &str, context: &str) -> Result<String> {
        let args = ["rev-parse", "--git-path", file];
        let ctx = &CancelCtx::background();
        let named = self
            .git_output(ctx, DELEGATION, Operation::Metadata, worktree, &args)
            .await
            .map_err(|err| err.within(context))?;
        let named = String::from_utf8_lossy(&named);
        match named.trim() {
            "" => Err(Error::new(format!("{context}: git returned an empty path"))),
            path if filepath::is_abs(path) => Ok(filepath::clean(path)),
            path => Ok(filepath::join(&[worktree, path])),
        }
    }

    async fn write_delegation_worktree_owner(&self, worktree: &str, token: &str) -> Result<()> {
        let path = self.delegation_worktree_owner_path(worktree).await?;
        let (worktree, token) = (worktree.to_string(), token.to_string());
        files::outside(move |fs| {
            if disk::read_text(fs, &path).is_ok_and(|owner| owner.trim() != token) {
                return Err(Error::new(format!(
                    "worktree {worktree} carries another owner's marker; {UNCLAIMED}, so it was left untouched"
                )));
            }
            let failed = |err: Error| err.within("write delegation worktree owner marker");
            let written = disk::write(fs, &path, format!("{token}\n").as_bytes(), 0o600);
            disk::close(written.map_err(failed)?, &path).map_err(failed)
        })
        .await
    }

    async fn is_locked_as(&self, worktree: &str, lock: &str) -> bool {
        if lock.is_empty() {
            return false;
        }
        let context = "resolve worktree lock";
        let Ok(path) = self.worktree_git_path(worktree, LOCK_FILE, context).await else {
            return false;
        };
        let reason = files::outside(move |fs| disk::read_text(fs, &path)).await;
        reason.is_ok_and(|reason| reason.trim() == lock)
    }

    async fn unlock_made_worktree(&self, worktree: &str, lock: &str) {
        if !self.is_locked_as(worktree, lock).await {
            return;
        }
        let ctx = &CancelCtx::background();
        let task = GitTask::interactive(GitTaskKind::WorktreeMutation);
        let git = &self.repositories.git;
        let unlocked = git.run(ctx, task, |ctx, client| async move {
            client.unlock_worktree(&ctx, worktree).await
        });
        if let Err(err) = unlocked.await {
            self.logf(&format!("worktree {worktree} stays locked: {err}"));
        }
    }

    pub async fn verify_delegation_worktree_owner(
        &self,
        worktree: &str,
        token: &str,
    ) -> Result<()> {
        let path = self.delegation_worktree_owner_path(worktree).await?;
        let owner = files::outside(move |fs| disk::read_text(fs, &path)).await;
        let owner = owner.map_err(|err| err.within("read delegation worktree owner marker"))?;
        if token.is_empty() || owner.trim() != token {
            let why = "delegation worktree owner marker does not match";
            return Err(Error::new(why));
        }
        Ok(())
    }

    pub async fn create_worktree_here(
        &self,
        ctx: &CancelCtx,
        asked: CreateWorktreeMessage,
    ) -> WorktreeCreation {
        let request = WorktreeRequest {
            branch: asked.branch,
            starting_from: text(asked.starting_from),
            requested_path: text(asked.path),
            ..WorktreeRequest::default()
        };
        self.create_owned_worktree(ctx, &asked.main_repo, asked.owner, request)
            .await
    }

    pub async fn create_worktree_from_branch_here(
        &self,
        ctx: &CancelCtx,
        asked: CreateWorktreeFromBranchMessage,
    ) -> WorktreeCreation {
        let request = WorktreeRequest {
            branch: asked.branch,
            existing: true,
            fetch: asked.fetch.unwrap_or_default(),
            requested_path: text(asked.path),
            ..WorktreeRequest::default()
        };
        self.create_owned_worktree(ctx, &asked.main_repo, asked.owner, request)
            .await
    }

    /// Names the worktree also when something failed after it was made.
    async fn create_owned_worktree(
        &self,
        ctx: &CancelCtx,
        repo: &str,
        owner: Option<DelegationWorktreeOwner>,
        request: WorktreeRequest,
    ) -> WorktreeCreation {
        let mut result = WorktreeCreation::default();
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance.protect_from_automatic_cleanup(ctx).await;
        let created = self
            .create_protected(&protection, repo, owner, request, &mut result)
            .await;
        result.error = created.err().map(|err| err.to_string());
        result
    }

    async fn create_protected(
        &self,
        protection: &ForegroundProtection,
        repo: &str,
        owner: Option<DelegationWorktreeOwner>,
        mut request: WorktreeRequest,
        result: &mut WorktreeCreation,
    ) -> Result<()> {
        let ctx = protection.ctx();
        let main_repo = self.resolve_worktree_repository(ctx, repo).await?;
        request.main_repo = main_repo.clone();
        request.recovering = owner.as_ref().is_some_and(|owner| owner.recovering);
        request.lock = owner.as_ref().map(creation_lock).unwrap_or_default();
        let wanted = request.local_branch().to_string();
        let planned = request.path().await;
        let key = CheckoutKey::of(&planned, &main_repo, &wanted);
        let checkouts = &self.repositories.checkouts;
        let mut lease = checkouts
            .acquire_exclusive(ctx, key, LeaseKind::Creating)
            .await?;
        let adopted = match &owner {
            Some(owner) => {
                let adopted = self
                    .adopt_owned_worktree_claimed(
                        ctx,
                        &main_repo,
                        &wanted,
                        &request.requested_path,
                        owner,
                    )
                    .await;
                match adopted {
                    Err(NotAdopted::Unclaimed(_))
                        if self.is_locked_as(&planned, &request.lock).await =>
                    {
                        let finished = self
                            .finish_cut_checkout_claimed(
                                ctx,
                                Some(&lease),
                                &main_repo,
                                &wanted,
                                &planned,
                            )
                            .await;
                        if finished.is_err() {
                            self.unlock_made_worktree(&planned, &request.lock).await;
                        }
                        finished?;
                        let setup = self.setup_of_new_worktree("");
                        self.register_created_worktree(&main_repo, &planned, &wanted, Some(setup))
                            .await;
                        Some(planned.clone())
                    }
                    adopted => adopted.map_err(NotAdopted::into_error)?,
                }
            }
            None => None,
        };
        let (path, branch, put_back) = match adopted {
            Some(path) => (path, wanted.clone(), false),
            None => {
                self.dispatch_worktree_hooks(ctx, BEFORE_CREATE, &request.before_create())
                    .await?;
                let made = self
                    .make_worktree_claimed(protection, &request, &mut lease)
                    .await;
                if made.is_err() {
                    self.unlock_made_worktree(&planned, &request.lock).await;
                }
                let made = made?;
                crashpoint::at(DELEGATION_WORKTREE_MADE).await;
                (canonical(&made.path).await, made.branch, made.put_back)
            }
        };
        let claimed = self
            .claim_worktree(ctx, &path, &wanted, &request.requested_path, owner.as_ref())
            .await;
        self.unlock_made_worktree(&path, &request.lock).await;
        let claimed = claimed?;
        (result.path, result.branch) = (path.clone(), claimed);
        if put_back {
            return Ok(());
        }
        let created = AfterCreate {
            main_repo,
            path,
            branch,
        };
        self.dispatch_worktree_hooks(ctx, AFTER_CREATE, &created)
            .await
    }

    /// Marks the worktree as the owner's, and answers its branch.
    pub async fn claim_worktree(
        &self,
        ctx: &CancelCtx,
        path: &str,
        branch: &str,
        requested: &str,
        owner: Option<&DelegationWorktreeOwner>,
    ) -> Result<String> {
        if owner.is_some() && !requested.is_empty() && path != canonical(requested).await {
            return Err(Error::new(format!(
                "worktree provider returned {path}, expected requested path {requested}; checkout was left in place"
            )));
        }
        let git = &self.repositories.git;
        let current = git.run(ctx, DELEGATION, |ctx, client| async move {
            client.current_branch(&ctx, path).await
        });
        let current = current.await.unwrap_or_default();
        let Some(owner) = owner else {
            return Ok(current);
        };
        if current != branch {
            let (current, branch) = (quote(&current), quote(branch));
            return Err(Error::new(format!(
                "worktree provider returned branch {current} at {path}, expected {branch}; checkout was left in place"
            )));
        }
        self.write_delegation_worktree_owner(path, &owner.token)
            .await?;
        Ok(current)
    }

    /// Takes over the worktree that an interrupted creation of the same owner left. None when nothing is there.
    pub async fn adopt_owned_worktree_claimed(
        &self,
        ctx: &CancelCtx,
        repo: &str,
        branch: &str,
        path: &str,
        owner: &DelegationWorktreeOwner,
    ) -> std::result::Result<Option<String>, NotAdopted> {
        let path = match path {
            "" => canonical(&generate_worktree_path(repo, branch)).await,
            path => path.to_string(),
        };
        let looked = path.clone();
        let there = files::outside(move |fs| disk::stat(fs, looked)).await;
        let there = match there {
            Err(err) if err.not_found() => return Ok(None),
            Err(err) => return Err(err.within("inspect worktree path").into()),
            Ok(there) => there,
        };
        let other = || {
            let branch = quote(branch);
            Error::new(format!(
                "worktree path already exists and is not branch {branch}: {path}"
            ))
        };
        if !there.is_dir() {
            return Err(other().into());
        }
        if let Ok(of_path) = self.resolve_main_repo(ctx, DELEGATION, &path).await
            && canonical(&of_path).await != canonical(repo).await
        {
            let why = format!(
                "repository placement conflict: selected repository resolves to {repo}, but --worktree-path resolves to {of_path}; choose a worktree path from the selected repository"
            );
            return Err(Error::new(why).into());
        }
        if !owner.recovering {
            let why = format!(
                "worktree {path} already exists; creation cannot be reinterpreted as checkout reuse"
            );
            return Err(Error::new(why).into());
        }
        let verified = self.verify_delegation_worktree_owner(&path, &owner.token);
        if let Err(err) = verified.await {
            return Err(NotAdopted::Unclaimed(Error::new(format!(
                "worktree {path} appeared while its creation was interrupted; {UNCLAIMED} ({err}), so it was left untouched"
            ))));
        }
        let found = self.read_worktree_from_git(ctx, &path).await;
        match found.is_some_and(|wt| wt.branch.trim() == branch) {
            true => Ok(Some(path)),
            false => Err(other().into()),
        }
    }
}
