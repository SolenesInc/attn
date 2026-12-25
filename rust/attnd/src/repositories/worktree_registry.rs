use std::collections::{HashMap, HashSet};
use std::time::SystemTime;

use attn_git::git::{Client, WorktreeState, newest_tree_mod_time};
use attn_git::{Error, Result, disk};
use attn_protocol::Worktree as WireWorktree;
use attn_rt::golang::{parse_rfc3339, rfc3339, rfc3339_local};
use attn_rt::{CancelCtx, files};
use attn_store::*;

use super::worktree_sweep;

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
