//! The worktree that a session starts in: made as steps of its launch, and thrown away when the launch is dropped.

use std::sync::Arc;

use attn_adapters::plugin::registration::{AFTER_CREATE, BEFORE_CREATE, CREATE_PROVIDER};
use attn_foundation::crashpoint;
use attn_git::checkout::LocalPath;
use attn_git::checkout_coordinator::{
    CheckoutKey, CheckoutLease, LeaseKind, canonical, checkout_mutation, path_at_or_below,
};
use attn_git::git_executor::{GitLane, GitTask, GitTaskKind};
use attn_git::worktree_maintenance::{CleanupProtection, ForegroundProtection};
use attn_git::{Error, Result, disk};
use attn_machine::jobs::{Failure, HandlerConfig};
use attn_protocol::{
    CreateWorktreeFromBranchMessage, CreateWorktreeMessage, GetRepoInfoMessage,
    GetRepoInfoResultMessage, LaunchStep, LaunchStepKind, LaunchWorktree, WorktreeCreation,
};
use attn_rt::golang::filepath;
use attn_rt::{CancelCtx, files};
use attn_store::Worktree;

use crate::branch::default_starting_point;
use crate::prelude::*;
use crate::worktree_machine::NotAdopted;
use attnd_api::repositories::launch_worktree::WorktreeLaunch;
use attnd_base::plugins::worktree::AfterCreate;
use attnd_base::repositories::launch_worktree::{
    DROPPED_KIND, DroppedLaunch, LaunchedWorktree, WorktreeStep, step,
};
use attnd_base::repositories::worktree::{DeleteOptions, WorktreeRequest};
use attnd_base::repositories::worktree_saved::RemovalFailure;
use attnd_base::repositories::worktree_surface::normalized;
use attnd_base::repositories::worktree_unrecoverable::observing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const LAUNCH_WORKTREE_MADE: &str = "launch-worktree-made-crash";

pub fn register(f: &mut Features) {
    let config = HandlerConfig {
        max_concurrent: usize::MAX,
        ..HandlerConfig::default()
    };
    f.job(
        DROPPED_KIND,
        Runs::Everywhere,
        config,
        |d, _, job| async move {
            let removed = d.follow_dropped_launch(job.decode_payload()?).await;
            removed.map_err(|err| Failure::from(err.to_string()))?;
            Ok(String::new())
        },
    );
}

fn text(value: &Option<String>) -> &str {
    value.as_deref().unwrap_or_default()
}

fn worktree_step_label(asked: &LaunchWorktree) -> String {
    let branch = &asked.branch;
    if asked.existing.unwrap_or_default() {
        return format!("Check out {branch}");
    }
    match text(&asked.starting_from) {
        "" => format!("Create worktree {branch}"),
        from => format!("Create worktree {branch} from {from}"),
    }
}

async fn stat_missing(path: &str) -> bool {
    let path = path.to_string();
    let looked = files::outside(move |fs| disk::stat(fs, path)).await;
    looked.is_err_and(|err| err.not_found())
}

#[methods]
impl Daemon {
    /// What a launch starts with. The plugins of now take part in it, also when it is retried.
    pub fn new_launch_worktree(&self, host: &str) -> LaunchedWorktree {
        match host {
            "" => LaunchedWorktree {
                before_create: self.surface_plugins(BEFORE_CREATE),
                providers: self.surface_plugins(CREATE_PROVIDER),
                after_create: self.surface_plugins(AFTER_CREATE),
                ..LaunchedWorktree::default()
            },
            _ => LaunchedWorktree::default(),
        }
    }

    pub async fn launch_worktree_steps(
        &self,
        launch: &WorktreeLaunch<'_>,
    ) -> Vec<(LaunchStep, WorktreeStep)> {
        let make = worktree_step_label(launch.asked);
        let name = filepath::base(&launch.cwd);
        let mut steps = Vec::new();
        if !launch.host.is_empty() {
            let on = format!(" on {}", self.outpost_name(launch.host).await);
            if !launch.found_repository {
                let label = format!("Read {name}{on}");
                steps.push(step(
                    LaunchStepKind::Repository,
                    label,
                    WorktreeStep::ReadRepository,
                ));
            }
            steps.push(step(
                LaunchStepKind::Worktree,
                make + &on,
                WorktreeStep::Make,
            ));
            return steps;
        }
        if !launch.found_repository {
            let label = format!("Read {name}");
            steps.push(step(
                LaunchStepKind::Repository,
                label,
                WorktreeStep::ReadRepository,
            ));
        }
        for plugin in &launch.worktree.before_create {
            let label = format!("Run {plugin} before creating the worktree");
            let does = WorktreeStep::BeforeCreate(plugin.clone());
            steps.push(step(LaunchStepKind::WorktreeHook, label, does));
        }
        steps.push(step(LaunchStepKind::Worktree, make, WorktreeStep::Make));
        for plugin in &launch.worktree.after_create {
            let label = format!("Run {plugin} after creating the worktree");
            let does = WorktreeStep::AfterCreate(plugin.clone());
            steps.push(step(LaunchStepKind::WorktreeHook, label, does));
        }
        steps
    }

    pub async fn run_worktree_step(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        launch: &mut WorktreeLaunch<'_>,
        step: &WorktreeStep,
    ) -> Result<()> {
        let ctx = protection.ctx();
        match step {
            WorktreeStep::ReadRepository => self.read_worktree_repository(ctx, launch).await,
            WorktreeStep::Make if launch.host.is_empty() => {
                self.make_launch_worktree(protection, launch).await
            }
            WorktreeStep::Make => self.make_remote_launch_worktree(ctx, launch).await,
            WorktreeStep::BeforeCreate(plugin) => {
                if launch.worktree.shared {
                    return Ok(());
                }
                self.ensure_launch_worktree_lease(ctx, launch).await?;
                let params = launch.request().before_create();
                self.run_worktree_hook(ctx, plugin, BEFORE_CREATE, &params)
                    .await
            }
            WorktreeStep::AfterCreate(plugin) => {
                if launch.worktree.shared || launch.worktree.put_back {
                    return Ok(());
                }
                self.ensure_launch_worktree_lease(ctx, launch).await?;
                let made = &launch.worktree;
                let params = AfterCreate {
                    main_repo: made.main_repo.clone(),
                    path: made.path.clone(),
                    branch: made.branch.clone(),
                };
                self.run_worktree_hook(ctx, plugin, AFTER_CREATE, &params)
                    .await
            }
        }
    }

    /// Whoever calls it knows that the worktree is the launch's own and on this machine.
    async fn ensure_launch_worktree_lease(
        &self,
        ctx: &CancelCtx,
        launch: &mut WorktreeLaunch<'_>,
    ) -> Result<()> {
        let request = launch.request();
        let path = match launch.worktree.path.as_str() {
            "" => request.path().await,
            path => path.into(),
        };
        let key = CheckoutKey {
            extra_path: launch.worktree.planned.clone(),
            ..CheckoutKey::of(&path, &request.main_repo, request.local_branch())
        };
        match &mut launch.lease {
            Some(lease) => {
                lease.expand(ctx, key).await?;
            }
            None => {
                let checkouts = &self.repositories.checkouts;
                let lease = checkouts.acquire_exclusive(ctx, key, LeaseKind::Creating);
                launch.lease = Some(lease.await?);
            }
        }
        Ok(())
    }

    pub async fn read_worktree_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        launch: &mut WorktreeLaunch<'_>,
    ) -> Result<()> {
        if !launch.host.is_empty() {
            return self.read_remote_launch_repository(ctx, launch).await;
        }
        let git = &self.repositories.git;
        let cwd = &launch.cwd[..];
        let main_repo = self.resolve_worktree_repository(ctx, cwd).await?;
        let mut from = text(&launch.asked.starting_from).to_string();
        if from.is_empty() && !launch.existing() {
            let repo = &main_repo[..];
            let task = GitTask::interactive(GitTaskKind::RepositoryInfo);
            let read = git.run(ctx, task, |ctx, client| async move {
                let current = client.current_branch(&ctx, repo).await?;
                default_starting_point(&ctx, &client, repo, &current).await
            });
            from = read.await?;
        }
        launch.worktree.main_repo = main_repo;
        launch.worktree.starting_from = from;
        if launch.existing() {
            self.find_branch_worktree(ctx, launch).await?;
        }
        launch.progressed().await
    }

    async fn find_branch_worktree(
        &self,
        ctx: &CancelCtx,
        launch: &mut WorktreeLaunch<'_>,
    ) -> Result<()> {
        let request = launch.request();
        let (repo, branch) = (&request.main_repo, request.local_branch());
        let git = &self.repositories.git;
        let entries = git.run(
            ctx,
            observing(GitLane::Interactive),
            |ctx, client| async move { client.observe_live_worktrees(&ctx, repo).await },
        );
        let mut entries = entries.await?.into_iter();
        if let Some(entry) = entries.find(|entry| entry.branch.trim() == branch) {
            launch.share(entry.path, branch);
        }
        Ok(())
    }

    async fn read_remote_launch_repository(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        launch: &mut WorktreeLaunch<'_>,
    ) -> Result<()> {
        let asked = GetRepoInfoMessage {
            host: Some(launch.host.into()),
            repo: launch.cwd.clone(),
            ..GetRepoInfoMessage::new()
        };
        let read = match self.call::<_, GetRepoInfoResultMessage>(ctx, asked).await {
            Ok(answer) => match answer.info.filter(|_| answer.success) {
                Some(info) => Ok(info),
                None => Err(Error::new(answer.error.unwrap_or_default())),
            },
            Err(err) => Err(Error::new(err.to_string())),
        };
        let info =
            read.map_err(|err| err.within(&format!("read the repository at {}", launch.cwd)))?;
        let from = text(&launch.asked.starting_from);
        launch.worktree.starting_from = match from.is_empty() && !launch.existing() {
            true => info.default_branch,
            false => from.into(),
        };
        launch.worktree.main_repo = info.repo.clone();
        if launch.existing() {
            let request = launch.request();
            let branch = request.local_branch();
            if info.current_branch.trim() == branch {
                launch.share(info.repo, branch);
            } else {
                let mut others = info.worktrees.into_iter();
                if let Some(wt) = others.find(|wt| wt.branch.trim() == branch) {
                    launch.share(wt.path, branch);
                }
            }
        }
        launch.progressed().await
    }

    async fn make_launch_worktree(
        &self,
        protection: &ForegroundProtection,
        launch: &mut WorktreeLaunch<'_>,
    ) -> Result<()> {
        if launch.worktree.shared {
            return launch.start_in_shared().await;
        }
        let ctx = protection.ctx();
        self.ensure_launch_worktree_lease(ctx, launch).await?;
        let (request, owner) = (launch.request(), launch.owner());
        let (repo, branch) = (&request.main_repo, request.local_branch());
        let made = match launch.worktree.path.as_str() {
            "" => request.path().await,
            path => path.into(),
        };
        let adopted = self
            .adopt_owned_worktree_claimed(ctx, repo, branch, &made, &owner)
            .await;
        let adopted = match adopted {
            Err(NotAdopted::Unclaimed(_)) if made == launch.worktree.planned => {
                let finished = self.finish_planned_worktree_claimed(ctx, launch, &request);
                Some(finished.await?)
            }
            adopted => adopted.map_err(NotAdopted::into_error)?,
        };
        let path = match adopted {
            Some(path) => path,
            None => {
                self.make_new_launch_worktree(protection, launch, &request)
                    .await?
            }
        };
        let claimed = self
            .claim_worktree(ctx, &path, branch, "", Some(&owner))
            .await?;
        launch.start_in(&path, &claimed).await
    }

    async fn make_new_launch_worktree(
        &self,
        protection: &ForegroundProtection,
        launch: &mut WorktreeLaunch<'_>,
        request: &WorktreeRequest,
    ) -> Result<String> {
        let ctx = protection.ctx();
        let (repo, branch) = (&request.main_repo, request.local_branch());
        for provider in &launch.worktree.providers {
            self.await_surface_handler(ctx, provider, CREATE_PROVIDER)
                .await?;
        }
        let before = self.branch_commit(ctx, repo, branch).await?;
        launch.worktree.planned = request.path().await;
        launch.worktree.branch = branch.into();
        launch.worktree.branch_existed = !before.is_empty();
        launch.progressed().await?;
        let Some(lease) = launch.lease.as_mut() else {
            return Err(Error::new("the launch holds no lease of its worktree"));
        };
        let made = self.make_worktree_claimed(protection, request, lease).await;
        let made = match made {
            Ok(made) => made,
            Err(err) => {
                if stat_missing(&launch.worktree.planned).await {
                    launch.worktree.planned.clear();
                    launch.worktree.branch.clear();
                    launch.worktree.branch_existed = false;
                    _ = launch.progressed().await;
                }
                return Err(err);
            }
        };
        launch.worktree.put_back = made.put_back;
        if !launch.worktree.branch_existed {
            let made = self.made_branch_commit(ctx, launch.session, repo, branch);
            launch.worktree.branch_made_at = made.await;
        }
        if !launch.worktree.branch_existed || launch.worktree.put_back {
            launch.progressed().await?;
        }
        crashpoint::at(LAUNCH_WORKTREE_MADE).await;
        Ok(made.path)
    }

    /// Ends the checkout that a daemon was making when it ended.
    async fn finish_planned_worktree_claimed(
        &self,
        ctx: &CancelCtx,
        launch: &mut WorktreeLaunch<'_>,
        request: &WorktreeRequest,
    ) -> Result<String> {
        let path = launch.worktree.planned.clone();
        let (repo, branch) = (&request.main_repo, request.local_branch());
        self.finish_cut_checkout_claimed(ctx, launch.lease.as_ref(), repo, branch, &path)
            .await?;
        if !launch.worktree.branch_existed && launch.worktree.branch_made_at.is_empty() {
            let made = self.made_branch_commit(ctx, launch.session, repo, branch);
            launch.worktree.branch_made_at = made.await;
        }
        let mut setup = launch.worktree.providers.clone();
        for hook in &launch.worktree.after_create {
            if !setup.contains(hook) {
                setup.push(hook.clone());
            }
        }
        self.register_created_worktree(repo, &path, branch, Some(setup))
            .await;
        Ok(path)
    }

    pub async fn finish_cut_checkout_claimed(
        &self,
        ctx: &CancelCtx,
        lease: Option<&CheckoutLease>,
        repo: &str,
        branch: &str,
        path: &str,
    ) -> Result<()> {
        let there = self.read_worktree_from_git(ctx, path).await;
        if there.is_none_or(|wt| wt.branch.trim() != branch) {
            return Err(Error::new(format!(
                "the checkout of {branch} at {path} was cut short before git registered it; remove {path} and retry"
            )));
        }
        let key = CheckoutKey::of(path, repo, branch);
        let task = GitTask::interactive(GitTaskKind::WorktreeMutation);
        let git = &self.repositories.git;
        let finished = checkout_mutation(git, ctx, lease, &key, task, |ctx, client| async move {
            client.finish_worktree_checkout(&ctx, path).await
        });
        finished.await
    }

    async fn make_remote_launch_worktree(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        launch: &mut WorktreeLaunch<'_>,
    ) -> Result<()> {
        if launch.worktree.shared {
            return launch.start_in_shared().await;
        }
        let (host, owner) = (Some(launch.host.to_string()), Some(launch.owner()));
        let main_repo = launch.worktree.main_repo.clone();
        let branch = launch.asked.branch.clone();
        let made = if launch.existing() {
            let asked = CreateWorktreeFromBranchMessage {
                host,
                owner,
                main_repo,
                branch,
                fetch: Some(launch.found_repository),
                ..CreateWorktreeFromBranchMessage::new()
            };
            self.call::<_, WorktreeCreation>(ctx, asked).await
        } else {
            let asked = CreateWorktreeMessage {
                host,
                owner,
                main_repo,
                branch,
                starting_from: Some(launch.worktree.starting_from.clone()),
                ..CreateWorktreeMessage::new()
            };
            self.call(ctx, asked).await
        };
        let made = made.map_err(|err| Error::new(err.to_string()))?;
        if !made.path.is_empty() && !made.branch.is_empty() {
            let started = launch.start_in(&made.path, &made.branch).await;
            if made.error.is_none() {
                started?;
            }
        }
        made.error.map_or(Ok(()), |err| Err(Error::new(err)))
    }

    async fn branch_commit(&self, ctx: &CancelCtx, repo: &str, branch: &str) -> Result<String> {
        let git = &self.repositories.git;
        let commit = git.run(
            ctx,
            observing(GitLane::Interactive),
            |ctx, client| async move { client.branch_commit(&ctx, repo, branch).await },
        );
        commit.await
    }

    /// "" when git cannot say, which keeps the branch when the launch is dropped.
    async fn made_branch_commit(
        &self,
        ctx: &CancelCtx,
        id: &str,
        repo: &str,
        branch: &str,
    ) -> String {
        let commit = self.branch_commit(ctx, repo, branch).await;
        commit.unwrap_or_else(|err| {
            self.logf(&format!("launch {id}: {err}"));
            String::new()
        })
    }

    /// Throws away the worktree that a dropped launch made, unless it is somebody else's.
    pub async fn remove_dropped_launch_worktree(
        self: &Arc<Self>,
        id: &str,
        worktree: &LaunchedWorktree,
        host: &str,
    ) -> Result<()> {
        if worktree.shared {
            return Ok(());
        }
        let unclaimed = worktree.path.is_empty();
        let path = match unclaimed {
            true => &worktree.planned,
            false => &worktree.path,
        };
        if path.is_empty() {
            return Ok(());
        }
        if !host.is_empty() {
            self.logf(&format!(
                "launch {id}: kept the worktree {path} on {host} that the dropped launch made"
            ));
            return Ok(());
        }
        let maintenance = &self.repositories.maintenance;
        let protection = maintenance
            .protect_from_automatic_cleanup(self.life.ctx())
            .await;
        let path = &canonical(path).await;
        let removed = self.remove_dropped(&protection, id, worktree, path, unclaimed);
        let removed = removed.await;
        removed.map_err(|err| err.within(&format!("remove the worktree {path} it made")))
    }

    /// Safe to run twice: a second run goes on with what the first left.
    async fn follow_dropped_launch(self: &Arc<Self>, dropped: DroppedLaunch) -> Result<()> {
        let DroppedLaunch {
            machine,
            session,
            host,
            worktree,
            ..
        } = dropped;
        if !self.is_here(&machine) {
            self.logf(&format!(
                "launch {session}: kept the worktree {} on {machine}, which was the home when the launch was dropped",
                worktree.path
            ));
            return Ok(());
        }
        self.remove_dropped_launch_worktree(&session, &worktree, &host)
            .await
    }

    async fn remove_dropped(
        self: &Arc<Self>,
        protection: &ForegroundProtection,
        id: &str,
        worktree: &LaunchedWorktree,
        path: &str,
        unclaimed: bool,
    ) -> Result<()> {
        let ctx = protection.ctx();
        let named = CheckoutKey::of(path, &worktree.main_repo, &worktree.branch);
        let key = self.checkout_key_for_path(path).await.merged(named).await;
        let (mut main_repo, mut branch) = (key.main_repo.clone(), key.branch.clone());
        let checkouts = &self.repositories.checkouts;
        let mut lease = checkouts
            .acquire_exclusive(ctx, key, LeaseKind::Removing)
            .await?;
        loop {
            if unclaimed && worktree.branch_made_at.is_empty() && stat_missing(path).await {
                return Ok(());
            }
            if !main_repo.is_empty() && !branch.is_empty() {
                break;
            }
            let Some(found) = self.read_worktree_from_git(ctx, path).await else {
                break;
            };
            if main_repo.is_empty() {
                main_repo = found.main_repo;
            }
            if branch.is_empty() {
                branch = found.branch;
            }
            let key = CheckoutKey::of(path, &main_repo, &branch);
            if !lease.expand(ctx, key).await? {
                break;
            }
        }
        if !stat_missing(path).await
            && let Err(err) = self.verify_delegation_worktree_owner(path, id).await
        {
            let planned = unclaimed
                && err.not_found()
                && self.is_planned_launch_worktree(ctx, worktree, path).await;
            if !planned {
                self.logf(&format!("launch {id}: kept the worktree {path}: {err}"));
                return Ok(());
            }
        }
        if self.another_session_in(path, id).await {
            self.logf(&format!(
                "launch {id}: kept the worktree {path}, where another session runs"
            ));
            return Ok(());
        }
        let made_at = &worktree.branch_made_at;
        let branch_made = !made_at.is_empty()
            && !main_repo.is_empty()
            && !branch.is_empty()
            && self.made_branch_commit(ctx, id, &main_repo, &branch).await == *made_at;
        if !branch_made && !branch.is_empty() {
            self.logf(&format!(
                "launch {id}: kept the branch {branch}, which the launch did not make or which moved since"
            ));
        }
        let wt = Worktree {
            path: path.into(),
            main_repo,
            branch,
            ..Worktree::default()
        };
        let opts = DeleteOptions {
            action: "removed".into(),
            reason: "its launch was dropped before its session started".into(),
            ..DeleteOptions::default()
        };
        let disposed = self
            .dispose_unstarted_launch(protection, &wt, branch_made, &opts, lease)
            .await;
        match disposed {
            Err(failed @ RemovalFailure::Kept(_)) => {
                self.logf(&format!("launch {id}: {failed}"));
                return Ok(());
            }
            disposed => disposed.map_err(|failed| failed.into_error())?,
        }
        self.record_worktree_removal(&wt, &opts, self.clock.wall())
            .await;
        Ok(())
    }

    async fn is_planned_launch_worktree(
        &self,
        ctx: &CancelCtx,
        worktree: &LaunchedWorktree,
        path: &str,
    ) -> bool {
        let Some(wt) = self.read_worktree_from_git(ctx, path).await else {
            return false;
        };
        !worktree.main_repo.is_empty()
            && !worktree.branch.is_empty()
            && canonical(&wt.main_repo).await == canonical(&worktree.main_repo).await
            && wt.branch.trim() == worktree.branch
    }

    async fn another_session_in(&self, path: &str, id: &str) -> bool {
        let wanted = normalized(path).await;
        for session in self
            .store
            .across_profiles("worktree launch checks whether any profile's session uses the path")
            .sessions("")
            .await
        {
            let place = self.store.session_host(session.id.as_str()).await;
            if session.id.as_str() != id
                && place.is_some_and(|(host, copied)| copied || self.is_here(&host))
                && path_at_or_below(
                    &normalized(
                        LocalPath::saved_here(&session.directory, "is_here read its host").as_str(),
                    )
                    .await,
                    &wanted,
                )
            {
                return true;
            }
        }
        false
    }
}
