use std::sync::Arc;
use std::time::Duration;

use attn_git::Result;
use attn_git::checkout_coordinator::canonical;
use attn_git::git::Client;
use attn_git::git_executor::{GitTask, GitTaskKind};
use attn_protocol::{GetRepoInfoMessage, GetRepoInfoResultMessage, RepoInfo};
use attn_rt::CancelCtx;
use attn_rt::receive::{Beside, From, Recovery, Rules, everyone};

use crate::prelude::*;
use crate::worktree::{listed_worktrees, stored_worktrees};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

const MONITOR_TIMER: &str = "daemon-branch-monitor";

// Go's own number.
const MONITOR_EVERY: Duration = Duration::from_secs(15);

pub fn register(f: &mut Features) {
    let c = &mut f.commands;
    c.app(
        Daemon::answer_repo_info,
        Beside,
        everyone("git repository inspection on disk is machine-wide"),
        Recovery::Served,
        Rules::default(),
    );
    c.machine(
        true,
        |d: Arc<Daemon>, ctx, m: GetRepoInfoMessage| async move {
            Ok(d.read_repo_info_here(&ctx, m).await?)
        },
    );
    f.step(Step::MonitorBranches, |d, _| async move {
        let monitoring = d.clone();
        d.life.go("monitorBranches", async move {
            monitoring.logf("Branch monitoring started (15s interval)");
            monitoring.check_all_branches().await;
            let check = || monitoring.check_all_branches();
            monitoring.every(MONITOR_TIMER, MONITOR_EVERY, check).await;
        });
        Ok(())
    });
}

#[methods]
impl Daemon {
    async fn check_all_branches(&self) {
        let checking = async {
            for monitor in self.monitors.each() {
                monitor.check_branch().await;
            }
        };
        self.snapshots.coalesce(checking).await;
    }

    async fn answer_repo_info(self: Arc<Self>, from: From<Self>, m: GetRepoInfoMessage) {
        let request_id = m.request_id.clone();
        let read = self.call(&CancelCtx::background(), m).await;
        let read = read.unwrap_or_else(|err| GetRepoInfoResultMessage {
            error: Some(err.to_string()),
            ..GetRepoInfoResultMessage::new()
        });
        let result = GetRepoInfoResultMessage { request_id, ..read };
        self.send_to_client(&from.client, &result);
    }

    pub async fn read_repo_info_here(
        &self,
        ctx: &CancelCtx,
        asked: GetRepoInfoMessage,
    ) -> Result<GetRepoInfoResultMessage> {
        let repo = &canonical(&asked.repo).await[..];
        let task = GitTask::interactive(GitTaskKind::RepositoryInfo);
        let read = self
            .repositories
            .git
            .run(ctx, task, |ctx, client| async move {
                let current_branch = client.current_branch(&ctx, repo).await?;
                let head = client.head_commit_info(&ctx, repo).await;
                let (current_commit_hash, current_commit_time) = head.unwrap_or_default();
                let default_branch =
                    default_starting_point(&ctx, &client, repo, &current_branch).await?;
                let info = RepoInfo {
                    repo: repo.into(),
                    current_branch,
                    current_commit_hash,
                    current_commit_time,
                    default_branch,
                    worktrees: Vec::new(),
                };
                Ok((info, client.observe_live_worktrees(&ctx, repo).await))
            });
        let (mut info, live) = read.await?;
        let stored = self.store.worktrees_of_repo(repo).await;
        info.worktrees = match live {
            Ok(live) => listed_worktrees(repo, live, &stored),
            Err(_) => stored_worktrees(&stored),
        };
        Ok(GetRepoInfoResultMessage {
            info: Some(info),
            success: true,
            ..GetRepoInfoResultMessage::new()
        })
    }
}

pub(super) async fn default_starting_point(
    ctx: &CancelCtx,
    client: &Client,
    repo: &str,
    current_branch: &str,
) -> Result<String> {
    let branch = client.default_branch(ctx, repo).await?;
    for name in [format!("origin/{branch}"), branch] {
        if client.ref_exists(ctx, repo, &name).await? {
            return Ok(name);
        }
    }
    Ok(current_branch.into())
}
