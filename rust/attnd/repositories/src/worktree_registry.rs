use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime};

use attn_git::checkout_coordinator::path_at_or_below;
use attn_git::failure::{INTEGRATION_REF_UNRESOLVED, STASHES_UNREADABLE, named};
use attn_git::git::{Client, Operation, WorktreeState, newest_tree_mod_time};
use attn_git::git_executor::GitLane;
use attn_git::{Cause, Error, Result, disk};
use attn_protocol::Worktree as WireWorktree;
use attn_rt::bus::Event;
use attn_rt::golang::{parse_rfc3339, rfc3339, rfc3339_local};
use attn_rt::{CancelCtx, files};
use attn_store::*;

use crate::git_operation::REFRESH_REPOSITORY;
use crate::prelude::*;
use crate::worktree_sweep;
use attnd_base::repositories::github_polling;
use attnd_base::repositories::worktree_surface::normalized;
use attnd_base::repositories::worktree_unrecoverable::observing;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

pub const WORKTREE_CREATED: &str = "worktree.created";

pub const WORKTREE_DELETED: &str = "worktree.deleted";

pub const WORKTREE_STATE_CHANGED: &str = "worktree.state.changed";

const MERGED_UNAVAILABLE: &str = "merged pull requests unavailable";

const FROM_PULL_REQUESTS: &str = "pull_requests";

const FROM_ORIGIN_HEAD: &str = "origin_head";

/// Go's own number.
const INTEGRATION_BRANCH_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// What is known of a repository while its worktrees are looked at.
#[derive(Default)]
pub struct RepositoryFacts {
    pub repo: String,
    pub integration_branch: String,
    pub integration_sha: String,
    /// Empty when they could not be read.
    pub tree_hashes: HashSet<String>,
    pub stashes: HashMap<String, usize>,
    pub merged_branches: HashMap<String, MergedBranch>,
    pub session_activity: HashMap<String, SystemTime>,
}

/// The branch that most were merged into, and of two alike the first by name.
pub fn modal_base_branch(counts: HashMap<String, usize>) -> Option<String> {
    let named = counts.into_iter().filter(|(branch, _)| !branch.is_empty());
    let most = named.max_by(|(a, more), (b, count)| more.cmp(count).then_with(|| b.cmp(a)));
    most.map(|(branch, _)| branch)
}

/// The error, but the cause of the end when the call ended.
fn unless_ended(ctx: &CancelCtx) -> Result<()> {
    ctx.err().map_or(Ok(()), |ended| Err(Error::ended(ended)))
}

pub async fn observe_worktree(
    ctx: &CancelCtx,
    client: &Client,
    facts: &RepositoryFacts,
    state: &WorktreeState,
    now: SystemTime,
) -> Result<WorktreeObservation> {
    let stashes = facts.stashes.get(&state.branch).copied();
    let seen = WorktreeObservation {
        branch: state.branch.clone(),
        head_sha: state.head_sha.clone(),
        detached: state.detached,
        stashes: stashes.unwrap_or_default() as i64,
        prunable: state.prunable,
        ..WorktreeObservation::default()
    };
    let path = state.path.clone();
    if files::outside(move |fs| disk::stat(fs, path))
        .await
        .is_err()
    {
        return Ok(WorktreeObservation {
            prunable: true,
            ..seen
        });
    }
    let dirty_files = client.worktree_dirty_count(ctx, &state.path).await?;
    let merged_signal = merged_signal(ctx, client, facts, state).await?;
    let unpushed = commits_beyond_the_merge(ctx, client, facts, state, merged_signal).await?;
    Ok(WorktreeObservation {
        dirty: dirty_files > 0,
        dirty_files: dirty_files as i64,
        merged_signal: merged_signal.into(),
        unpushed,
        last_activity_at: last_activity(ctx, client, facts, state, now).await?,
        ..seen
    })
}

/// How the work on the worktree is known to be merged, or "".
async fn merged_signal(
    ctx: &CancelCtx,
    client: &Client,
    facts: &RepositoryFacts,
    state: &WorktreeState,
) -> Result<&'static str> {
    if !state.branch.is_empty() && facts.merged_branches.contains_key(&state.branch) {
        return Ok(MERGED_SIGNAL_PULL_REQUEST);
    }
    let name = match state.branch.as_str() {
        "" => &state.head_sha,
        _ => &state.branch,
    };
    if name.is_empty() || facts.integration_branch.is_empty() {
        return Ok("");
    }
    let (repo, base) = (&facts.repo, &facts.integration_sha);
    if client.is_ancestor(ctx, repo, name, base).await? {
        return Ok(MERGED_SIGNAL_ANCESTOR);
    }
    if !facts.tree_hashes.is_empty() {
        match client.tree_hash(ctx, repo, name).await {
            Ok(hash) if facts.tree_hashes.contains(&hash) => return Ok(MERGED_SIGNAL_TREE),
            _ => unless_ended(ctx)?,
        }
    }
    let landed = client.landed_as_patches(ctx, repo, base, name).await;
    let landed = landed.map_err(|err| {
        let branch = &facts.integration_branch;
        err.within(&format!("looking for the changes of {name} on {branch}"))
    })?;
    Ok(if landed { MERGED_SIGNAL_PATCH } else { "" })
}

/// How many commits the merge does not account for.
async fn commits_beyond_the_merge(
    ctx: &CancelCtx,
    client: &Client,
    facts: &RepositoryFacts,
    state: &WorktreeState,
    signal: &str,
) -> Result<i64> {
    let landed = [
        MERGED_SIGNAL_ANCESTOR,
        MERGED_SIGNAL_TREE,
        MERGED_SIGNAL_PATCH,
    ];
    if facts.integration_branch.is_empty() || state.branch.is_empty() || landed.contains(&signal) {
        return Ok(0);
    }
    let (repo, branch) = (&facts.repo, &state.branch);
    let ahead = client.commits_ahead(ctx, repo, &facts.integration_sha, branch);
    let ahead = ahead.await.map_err(|err| {
        let base = &facts.integration_branch;
        err.within(&format!("counting {branch} past {base}"))
    })?;
    if ahead == 0 || signal != MERGED_SIGNAL_PULL_REQUEST {
        return Ok(ahead);
    }
    let merged = facts.merged_branches.get(branch);
    let merged_head = merged.map_or("", |merged| &merged.head_sha);
    if merged_head.is_empty() || merged_head == state.head_sha {
        return Ok(0);
    }
    let beyond = client.commits_ahead(ctx, repo, merged_head, branch).await;
    Ok(beyond.unwrap_or(ahead))
}

/// None when nothing tells it. A time to come is a wrong one.
async fn last_activity(
    ctx: &CancelCtx,
    client: &Client,
    facts: &RepositoryFacts,
    state: &WorktreeState,
    now: SystemTime,
) -> Result<Option<SystemTime>> {
    let changed = newest_tree_mod_time(ctx, &state.path).await;
    if changed.is_err() {
        unless_ended(ctx)?;
    }
    let committed = client.last_commit_time(ctx, &state.path).await;
    if committed.is_err() {
        unless_ended(ctx)?;
    }
    let used = facts.session_activity.get(&state.path).copied();
    let known = [changed.ok().flatten(), committed.ok(), used];
    Ok(known.into_iter().flatten().filter(|at| *at <= now).max())
}

pub fn worktree_state_changed(wt: &Worktree) -> Vec<Event> {
    vec![Event::with_payload(
        WORKTREE_STATE_CHANGED,
        &wt.path,
        &wire_worktree(wt),
    )]
}

pub fn wire_worktree(wt: &Worktree) -> WireWorktree {
    let text = |text: &str| (!text.is_empty()).then(|| text.to_string());
    let count = |count: i64| (count > 0).then_some(count);
    WireWorktree {
        path: wt.path.clone(),
        branch: wt.branch.clone(),
        main_repo: wt.main_repo.clone(),
        origin: Some(wt.origin.clone()),
        detached: Some(wt.detached),
        dirty: Some(wt.dirty),
        prunable: Some(wt.prunable),
        pinned: Some(wt.pinned()),
        created_at: wt.created_at.map(rfc3339_local),
        head_sha: text(&wt.head_sha),
        dirty_files: count(wt.dirty_files),
        stashes: count(wt.stashes),
        unpushed: count(wt.unpushed),
        merged_signal: text(&wt.merged_signal),
        observed_at: text(&wt.observed_at),
        last_activity_at: text(&wt.last_activity_at),
        pinned_at: text(&wt.pinned_at),
        sweep_status: text(&wt.sweep_status),
        sweep_reason: text(&wt.sweep_reason),
        sweep_at: text(&wt.sweep_at),
        next_check_at: next_check(wt).map(rfc3339),
        refresh_error: text(&wt.refresh_error),
    }
}

fn next_check(wt: &Worktree) -> Option<SystemTime> {
    if wt.pinned() {
        return None;
    }
    let observed = parse_rfc3339(&wt.observed_at).map(|at| at + worktree_sweep::interval());
    observed.max(parse_rfc3339(&wt.sweep_at))
}

/// Why the facts of a repository are not known.
#[derive(Debug)]
pub struct FactsError {
    pub err: Error,
    /// Git did not tell the stashes, whatever the cause.
    pub stashes: bool,
}

impl From<Error> for FactsError {
    fn from(err: Error) -> FactsError {
        FactsError {
            err,
            stashes: false,
        }
    }
}

struct Observed {
    integration_sha: String,
    tree_hashes: Result<HashSet<String>>,
    stashes: HashMap<String, usize>,
}

async fn observe_repository(
    ctx: &CancelCtx,
    client: &Client,
    repo: &str,
    branch: &str,
) -> Result<Observed, FactsError> {
    let commit = format!("{branch}^{{commit}}");
    let args = ["rev-parse", &commit];
    let sha = client.output(ctx, Operation::Metadata, repo, &args).await;
    let sha = sha.map_err(|failed| {
        let err = failed
            .error
            .within(&format!("{INTEGRATION_REF_UNRESOLVED} {branch}"));
        named(err, INTEGRATION_REF_UNRESOLVED)
    })?;
    let integration_sha = String::from_utf8_lossy(&sha).trim().to_string();
    let tree_hashes = client
        .tree_hashes_on_history(ctx, repo, &integration_sha)
        .await;
    unless_ended(ctx)?;
    let stashes = client.stash_counts_by_branch(ctx, repo).await;
    let stashes = stashes.map_err(|err| FactsError {
        err: named(
            err.within(&format!("{STASHES_UNREADABLE} for {repo}")),
            STASHES_UNREADABLE,
        ),
        stashes: true,
    })?;
    Ok(Observed {
        integration_sha,
        tree_hashes,
        stashes,
    })
}

#[methods]
impl Daemon {
    pub async fn list_worktree_states(
        &self,
        ctx: &CancelCtx,
        lane: GitLane,
        repo: &str,
    ) -> Result<Vec<WorktreeState>> {
        let git = &self.repositories.git;
        git.run(ctx, observing(lane), |ctx, client| async move {
            client.list_worktree_states(&ctx, repo).await
        })
        .await
    }

    /// Makes attn's list of the repository's worktrees the one of git, which it gives back without the repository itself.
    pub async fn reconcile_worktree_registry(
        &self,
        ctx: &CancelCtx,
        repo: &str,
        now: SystemTime,
    ) -> Result<Vec<WorktreeState>> {
        let profiles = self.repo_owner_profiles(repo).await;
        let operation = self
            .begin_git_operation(REFRESH_REPOSITORY, repo, profiles)
            .await;
        let states = self
            .list_worktree_states(ctx, GitLane::Deferred, repo)
            .await;
        operation.finish(self, states.as_ref().err()).await;
        let mut states = states?;
        states.retain(|state| state.path != repo);

        for state in &states {
            if self.store.worktree(&state.path).await.is_none() {
                let found = Worktree {
                    path: state.path.clone(),
                    branch: state.branch.clone(),
                    main_repo: repo.into(),
                    created_at: Some(now),
                    origin: WORKTREE_ORIGIN_GIT.into(),
                    ..Worktree::default()
                };
                self.store.add_worktree(found, Vec::new()).await;
            }
            let (path, branch, head) = (&state.path, &state.branch, &state.head_sha);
            self.store
                .apply_worktree_inventory(path, branch, head, state.detached, state.prunable)
                .await;
        }

        let mut deleted = false;
        for row in self.store.worktrees_of_repo(repo).await {
            if !states.iter().any(|state| state.path == row.path) {
                let gone = Event::new(WORKTREE_DELETED, &row.path);
                deleted |= self.store.remove_worktree(&row.path, vec![gone]).await;
            }
        }
        if deleted {
            self.announce_committed().await;
        }
        self.store.discard_forgotten_worktree_pins(repo).await;
        Ok(states)
    }

    pub async fn repository_facts(
        &self,
        ctx: &CancelCtx,
        repo: &str,
        now: SystemTime,
    ) -> Result<RepositoryFacts, FactsError> {
        if let Err(err) = self.refresh_merged_pull_requests(ctx, repo, now).await {
            if !err.is_named(MERGED_UNAVAILABLE) {
                return Err(err.into());
            }
            if !self
                .integration_branch_learned_from_pull_requests(repo)
                .await
            {
                let message =
                    format!("{err}; no integration branch has been learned from them yet");
                return Err(err.reworded(message).into());
            }
            self.logf(&format!(
                "worktree refresh: {repo}: {err}; keeping the recorded integration branch and merged branches"
            ));
        }
        let integration_branch = self.integration_branch(ctx, repo, now).await?;
        let branch = &integration_branch;

        let profiles = self.repo_owner_profiles(repo).await;
        let operation = self
            .begin_git_operation(REFRESH_REPOSITORY, repo, profiles)
            .await;
        let git = &self.repositories.git;
        let observed = git.run(
            ctx,
            observing(GitLane::Deferred),
            |ctx, client| async move { Ok(observe_repository(&ctx, &client, repo, branch).await) },
        );
        let observed = observed.await.map_err(FactsError::from).flatten();
        let observed = unless_ended(ctx).map_err(FactsError::from).and(observed);
        let failed = observed.as_ref().err().map(|failed| &failed.err);
        operation.finish(self, failed).await;
        let observed = observed?;
        let tree_hashes = observed.tree_hashes.unwrap_or_else(|err| {
            self.logf(&format!(
                "worktree refresh: {repo}: tree hashes for {integration_branch}: {err}"
            ));
            HashSet::new()
        });

        let mut merged_branches = self.store.repo_merged_branches(repo).await;
        for (branch, record) in self.store.merged_session_pull_request_branches().await {
            merged_branches.entry(branch).or_insert(record);
        }
        let live = self.live_sessions_by_worktree(repo).await;
        Ok(RepositoryFacts {
            repo: repo.into(),
            integration_branch,
            integration_sha: observed.integration_sha,
            tree_hashes,
            stashes: observed.stashes,
            merged_branches,
            session_activity: self.session_activity_by_worktree(live).await,
        })
    }

    /// Records whether each worktree's work is merged. One that could not be read holds the error instead.
    pub async fn refresh_merge_facts(
        &self,
        ctx: &CancelCtx,
        rows: Vec<Worktree>,
        states: &HashMap<String, WorktreeState>,
        now: SystemTime,
    ) -> Result<()> {
        let mut by_repo: HashMap<String, Vec<&WorktreeState>> = HashMap::new();
        for row in rows {
            if let Some(state) = states.get(&row.path) {
                by_repo.entry(row.main_repo).or_default().push(state);
            }
        }
        for (repo, states) in by_repo {
            let facts = self.repository_facts(ctx, &repo, now).await;
            unless_ended(ctx)?;
            for state in states {
                let seen = match &facts {
                    Err(failed) => Err(failed.err.to_string()),
                    Ok(facts) => {
                        let git = &self.repositories.git;
                        let seen = git.run(
                            ctx,
                            observing(GitLane::Deferred),
                            |ctx, client| async move {
                                observe_worktree(&ctx, &client, facts, state, now).await
                            },
                        );
                        seen.await.map_err(|err| err.to_string())
                    }
                };
                unless_ended(ctx)?;
                let (store, path) = (&self.store, &state.path);
                match seen {
                    Ok(seen) => store.record_worktree_observation(path, seen, now).await,
                    Err(err) => store.record_worktree_refresh_error(path, &err).await,
                }
            }
        }
        Ok(())
    }

    async fn session_activity_by_worktree(
        &self,
        live: HashMap<String, Vec<String>>,
    ) -> HashMap<String, SystemTime> {
        let mut activity = HashMap::new();
        for (path, sessions) in live {
            let mut newest = None;
            for id in sessions {
                let session = self.store.session(&id).await;
                newest = newest.max(session.and_then(|session| parse_rfc3339(&session.last_seen)));
            }
            activity.extend(newest.map(|at| (path, at)));
        }
        activity
    }

    async fn refresh_merged_pull_requests(
        &self,
        ctx: &CancelCtx,
        repo: &str,
        now: SystemTime,
    ) -> Result<()> {
        let git = &self.repositories.git;
        let identity = git.run(
            ctx,
            observing(GitLane::Deferred),
            |ctx, client| async move { client.origin_identity(&ctx, repo).await },
        );
        let identity = match identity.await {
            Ok(Some(identity)) => identity,
            Ok(None) => return Ok(()),
            Err(_) => return unless_ended(ctx),
        };
        let unavailable = |why: String| {
            let message = format!("{MERGED_UNAVAILABLE}: {why}");
            Error::caused(message, Cause::Named(MERGED_UNAVAILABLE))
        };
        let host = &identity.host;
        let Some(client) = self.repositories.github.clients.get(host) else {
            if !self.store.home().is_github_host(host).await {
                return Ok(());
            }
            let remedy = github_polling::off_reason();
            let remedy =
                remedy.unwrap_or_else(|| format!("sign in with gh auth login --hostname {host}"));
            return Err(unavailable(format!(
                "attn has no GitHub client for {host} ({remedy})"
            )));
        };
        if let Some(reset_at) = client.rate_limited_until("core") {
            let reset_at = rfc3339_local(reset_at);
            return Err(unavailable(format!("{host} rate limited until {reset_at}")));
        }
        let of = format!("{}/{}", identity.owner, identity.name);
        let merged = client.list_merged_pull_requests(ctx, &of).await;
        unless_ended(ctx)?;
        let merged = merged.map_err(|err| unavailable(format!("listing {of}: {err}")))?;

        let mut bases: HashMap<String, usize> = HashMap::new();
        for pr in &merged {
            *bases.entry(pr.base_ref.clone()).or_default() += 1;
        }
        let merged = merged.into_iter().map(|pr| MergedBranch {
            branch: pr.head_ref,
            merged_at: pr.merged_at,
            number: pr.number,
            url: pr.url,
            head_sha: pr.head_sha,
        });
        self.store
            .record_repo_merged_branches(repo, merged.collect(), now)
            .await;
        if let Some(base) = modal_base_branch(bases) {
            self.store
                .set_repo_integration_branch(repo, &base, FROM_PULL_REQUESTS, now)
                .await;
        }
        Ok(())
    }

    async fn integration_branch_learned_from_pull_requests(&self, repo: &str) -> bool {
        let record = self.store.repo_integration_branch(repo).await;
        record
            .is_some_and(|record| record.source == FROM_PULL_REQUESTS && !record.branch.is_empty())
    }

    pub async fn stored_integration_branch(&self, repo: &str) -> String {
        let record = self.store.repo_integration_branch(repo).await;
        record.map_or_else(String::new, |record| record.branch)
    }

    async fn integration_branch(
        &self,
        ctx: &CancelCtx,
        repo: &str,
        now: SystemTime,
    ) -> Result<String> {
        let record = self.store.repo_integration_branch(repo).await;
        if let Some(record) = record.filter(|record| !record.branch.is_empty()) {
            let resolved_at = parse_rfc3339(&record.resolved_at);
            let fresh = resolved_at.is_some_and(|at| now < at + INTEGRATION_BRANCH_TTL);
            if fresh || record.source == FROM_PULL_REQUESTS {
                return self.resolve_integration_ref(ctx, repo, record.branch).await;
            }
        }
        let git = &self.repositories.git;
        let branch = git.run(
            ctx,
            observing(GitLane::Deferred),
            |ctx, client| async move { client.default_branch(&ctx, repo).await },
        );
        let branch = branch.await;
        unless_ended(ctx)?;
        let branch = branch.ok().filter(|branch| !branch.is_empty());
        let branch = branch.unwrap_or_else(|| "main".into());
        self.store
            .set_repo_integration_branch(repo, &branch, FROM_ORIGIN_HEAD, now)
            .await;
        self.resolve_integration_ref(ctx, repo, branch).await
    }

    async fn resolve_integration_ref(
        &self,
        ctx: &CancelCtx,
        repo: &str,
        branch: String,
    ) -> Result<String> {
        if branch.starts_with("origin/") {
            return Ok(branch);
        }
        let remote = format!("origin/{branch}");
        let task = observing(GitLane::Deferred);
        let exists = self.ref_exists(ctx, task, repo, &remote).await?;
        Ok(if exists { remote } else { branch })
    }

    /// The sessions of this machine that work in each worktree of the repository.
    pub async fn live_sessions_by_worktree(&self, repo: &str) -> HashMap<String, Vec<String>> {
        let mut roots = Vec::new();
        for row in self.store.worktrees_of_repo(repo).await {
            roots.push((normalized(&row.path).await, row.path));
        }
        let mut by_path: HashMap<String, Vec<String>> = HashMap::new();
        for session in self.store.sessions("").await {
            let directory = normalized(&self.local_directory(&session).await).await;
            for (root, path) in &roots {
                if path_at_or_below(&directory, root) {
                    let sessions = by_path.entry(path.clone()).or_default();
                    sessions.push(session.id.to_string());
                }
            }
        }
        by_path
    }
}
