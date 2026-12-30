use std::path::Path;
use std::sync::Arc;

use attn_foundation::who::Party;
use attn_git::checkout_coordinator::canonical;
use attn_git::git::{Client, Operation};
use attn_git::{Error, Result, disk};
use attn_harness::harness::{CHAT_LOG_GONE, Kind};
use attn_protocol::{Command, ReopenInspectMessage, SessionLedgerEntry};
use attn_rt::golang::quote;
use attn_rt::{CancelCtx, files};

use crate::prelude::*;
use crate::session_reopen::{DIRECTORY_UNKNOWN, SessionReopenVerdict};
use attnd_base::repositories::error_of;
use attnd_base::repositories::worktree_saved::REOPEN;
use attnd_macros::methods;
use attnd_state::conversations::session_reopen::{BranchInspection, BranchState};
use attnd_state::conversations::session_reopen_resolver::ReopenBranchKey;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::shared_call::SharedCalls;

async fn inspect_reopen_branch(
    ctx: &CancelCtx,
    client: &Client,
    of: &ReopenBranchKey,
) -> Result<BranchInspection> {
    let ReopenBranchKey { repository, branch } = of;
    let mut inspected = BranchInspection::default();
    let local = format!("refs/heads/{branch}");
    if client.ref_exists(ctx, repository, &local).await? {
        inspected.state = BranchState::Local;
    } else {
        let remotes = client.list_remotes(ctx, repository).await;
        let remotes =
            remotes.map_err(|err| err.within(&format!("read remotes of {repository}")))?;
        for remote in remotes {
            let there = format!("{remote}/{branch}");
            if client.ref_exists(ctx, repository, &there).await? {
                inspected.state = BranchState::RemoteOnly;
                inspected.remote = remote;
                break;
            }
        }
    }
    let worktrees = client.observe_worktrees(ctx, repository).await;
    let worktrees =
        worktrees.map_err(|err| err.within(&format!("read worktrees of {repository}")))?;
    for worktree in worktrees {
        if worktree.branch.trim() != branch {
            if worktree.prunable {
                inspected.missing_elsewhere.push(worktree);
            }
            continue;
        }
        match worktree.prunable {
            true => inspected.stale_registration = true,
            false => inspected.already_checked_out = true,
        }
        inspected.registered.push(worktree.path);
    }
    Ok(inspected)
}

#[methods]
impl Daemon {
    pub async fn resolve_reopen(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        entry: &SessionLedgerEntry,
    ) -> Result<SessionReopenVerdict> {
        let id = &entry.id;
        let link = self.store.session_link(id).await;
        let driver_id = link
            .as_ref()
            .map_or(id.as_str(), |link| link.main_session_id.as_str());
        let closed = entry.closed_at.as_deref().unwrap_or_default() != "";
        let mut verdict = SessionReopenVerdict {
            session_id: id.clone(),
            kind: entry.kind.clone(),
            directory_state: DIRECTORY_UNKNOWN.into(),
            execution: self.reopen_execution_from_ledger(entry).await,
            resume: self.store.resume_session_id(driver_id).await.trim().into(),
            live: !closed && self.parties_now().await.holds(&Party::session(id)),
            ..SessionReopenVerdict::default()
        };
        self.plan_reopen_profile(&mut verdict).await;
        if !closed && self.is_session_launching(id).await {
            verdict.live = false;
            verdict.reason = format!(
                "session {id} is launching; wait for it or retry its launch instead of reopening it"
            );
            return Ok(verdict);
        }
        if verdict.live {
            verdict.reason = format!("session {id} is running; focus it instead of reopening it");
            return Ok(verdict);
        }
        if verdict.profile_deleted {
            let profile = &verdict.profile_id;
            verdict.reason = format!(
                "profile {profile} was deleted; this session cannot reopen in another profile"
            );
            return Ok(verdict);
        }
        if entry.kind == Kind::Chat.as_str() {
            let kept = self.store.chat_log_is_kept(driver_id).await;
            if !kept.map_err(|err| Error::new(err.to_string()))? {
                verdict.reason = CHAT_LOG_GONE.into();
                verdict.conversation_gone = true;
                return Ok(verdict);
            }
        }
        let host = entry.host.clone().unwrap_or_default();
        let mut target = verdict.machine_target();
        if driver_id != id {
            target.session_id = driver_id.into();
        }
        let asked = ReopenInspectMessage {
            cmd: ReopenInspectMessage::CMD.into(),
            host: host.clone(),
            target,
            has_launch_intent: self.store.launch_intent(driver_id).await.is_some(),
            branch_merged: self
                .branch_merged(driver_id, &verdict.execution.branch)
                .await,
        };
        let inspected = self.call(ctx, asked).await.map_err(error_of)?;
        verdict.apply_inspection(inspected);
        if !host.is_empty() && !verdict.reason.is_empty() {
            let outpost = quote(&self.outpost_name(&host).await);
            verdict.reason = format!("on outpost {outpost}: {}", verdict.reason);
        }
        Ok(verdict)
    }

    /// What the repository has of the branch, read once for all who ask at the same time.
    pub async fn branch_availability(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        repository: &str,
        branch: &str,
    ) -> Result<BranchInspection> {
        let looked = repository.to_string();
        let looked = files::outside(move |fs| disk::stat(fs, Path::new(&looked)).map(drop));
        if let Err(err) = looked.await {
            if err.not_found() {
                return Ok(BranchInspection {
                    repo_missing: true,
                    ..BranchInspection::default()
                });
            }
            return Err(err.within(&format!("inspect repository {repository}")));
        }
        let key = ReopenBranchKey {
            repository: canonical(repository).await,
            branch: branch.trim().into(),
        };
        let (d, of) = (self.clone(), key.clone());
        let branches = &self.conversations.branches;
        let branches = branches.get_or_init(|| SharedCalls::new(self.life.clone(), "reopenBranch"));
        let read = branches.run(ctx, key, move |ctx| {
            Box::pin(async move {
                let of = &of;
                let git = &d.repositories.git;
                let read = git.run(&ctx, REOPEN, |ctx, client| async move {
                    inspect_reopen_branch(&ctx, &client, of).await
                });
                read.await.map_err(|err| err.to_string())
            })
        });
        read.await.map_err(Error::new)
    }

    pub async fn branch_holds_directory(
        &self,
        ctx: &CancelCtx,
        repository: &str,
        branch: &str,
        subdir: &str,
    ) -> Result<bool> {
        if subdir.is_empty() {
            return Ok(true);
        }
        let named = format!("refs/heads/{branch}:{subdir}");
        let git = &self.repositories.git;
        let read = git.run(ctx, REOPEN, |ctx, client| async move {
            let args = ["cat-file", "-t", &named];
            let kind = client.output(&ctx, Operation::Metadata, repository, &args);
            match kind.await {
                Ok(kind) => Ok(kind.trim_ascii() == b"tree"),
                Err(failed) if failed.error.exit().is_some() => Ok(false),
                Err(failed) => Err(failed.error),
            }
        });
        read.await
    }
}
