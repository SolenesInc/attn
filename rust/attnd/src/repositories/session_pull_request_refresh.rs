use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use attn_foundation::protocol::*;
use attn_foundation::{crashpoint, setting};
use attn_garden::garden::COLLECTION_SEEDS;
use attn_garden::inbox::{self, Item};
use attn_git::github::{Client, PullRequestSnapshot, ci_status_from_mergeable_state};
use attn_git::prreadiness::*;
use attn_git::{Cause, Error};
use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_machine::jobs::{self, EnqueueOptions, Failure, HandlerConfig, Job};
use attn_protocol::SessionID;
use attn_rt::CancelCtx;
use attn_rt::bus::Event;
use attn_rt::docstore::DocError;
use attn_rt::golang::{duration_string, quote, rfc3339_local, rfc3339_nano};
use attn_store::{
    Kind, PullRequestWatch, PullRequestWatchReconcile, SessionPullRequestRecord,
    SessionPullRequestStatus, pull_request_watch_coalesce_key,
    pull_request_watch_outage_coalesce_key,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

use super::session_pull_requests::{
    CLOSED, MERGED, OPEN, SESSION_PULL_REQUEST_CHANGED, WatchesByPr, watches_by_pr,
};
use super::ws_pr::{
    PR_DISAPPEARED, PR_UPDATED, RATE_LIMITED, RateLimitWindow, UNKNOWN_LIMIT, earliest,
};
use crate::daemon::{Daemon, Features, Runs};

const REFRESH_KIND: &str = "session_pull_request_refresh";
pub const SETTLE_KIND: &str = "session_pull_request_settle";
/// Go's own number.
const REFRESH_TIMEOUT: Duration = Duration::from_mins(2);
const REFRESH_EVERY: Duration = HEAT_HOT_INTERVAL;
const HINT: &str = "pull request update";
const MERGE_PERSISTED: &str = "pull-request-merge-persisted";

pub fn register(f: &mut Features) {
    let config = HandlerConfig {
        timeout: REFRESH_TIMEOUT,
        ..HandlerConfig::default()
    };
    f.job(
        SETTLE_KIND,
        Runs::AtHome,
        config,
        |d, ctx, job| async move {
            let look: Look = job.decode_payload()?;
            d.run_pull_request_refresh(&ctx, &look.pr_id).await
        },
    );
    let every = |_: &Daemon| Some(REFRESH_EVERY);
    f.cron(
        REFRESH_KIND,
        Runs::AtHome,
        every,
        config,
        |d, ctx, _: Job| async move { d.run_pull_request_refresh(&ctx, "").await },
    );
    f.setting_check(
        &setting::PULL_REQUEST_OWN_COMMENTS,
        |_, _, value| async move {
            parse_own_comments(&value).map_err(|err| err.to_string())?;
            Ok(())
        },
    );
    f.home_reset(|d| d.repositories.session_pull_requests.forget());
    f.reactions
        .on([PR_UPDATED, PR_DISAPPEARED], |d, event| async move {
            d.reheat_session_pull_request(&event.subject).await
        });
}

/// The payload of a job that looks at one pull request.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub pr_id: String,
}

/// One pull request to ask GitHub about, for every session that has it.
pub struct Group {
    pub pr_id: String,
    pub host: String,
    pub repo: String,
    pub number: i64,
    pub previous: SessionPullRequestStatus,
    /// Those that are active.
    pub sessions: Vec<String>,
    pub watches: Vec<PullRequestWatch>,
}

/// The host and the "owner/name" of a stored repository.
fn split_repository(repository: &str) -> Option<(&str, &str)> {
    let (host, repo) = repository.trim().split_once('/')?;
    (!host.is_empty() && !repo.is_empty()).then_some((host, repo))
}

fn since(at: &str, now: SystemTime) -> Option<Duration> {
    let at = timestamp_time(at)?;
    Some(now.duration_since(at).unwrap_or_default())
}

fn refresh_interval(rec: &SessionPullRequestRecord, watched: bool, now: SystemTime) -> Duration {
    if watched {
        return HEAT_HOT_INTERVAL;
    }
    match since(&rec.last_activity_at, now) {
        Some(age) if age < HEAT_HOT_DURATION => HEAT_HOT_INTERVAL,
        Some(age) if age < HEAT_WARM_DURATION => HEAT_WARM_INTERVAL,
        _ => HEAT_COLD_INTERVAL,
    }
}

fn due(rec: &SessionPullRequestRecord, watched: bool, now: SystemTime) -> bool {
    since(&rec.status_checked_at, now).is_none_or(|age| age >= refresh_interval(rec, watched, now))
}

/// The groups to ask about now, and the records whose repository cannot be read.
pub fn due_groups<'a>(
    records: &'a [SessionPullRequestRecord],
    mut by_pr: WatchesByPr,
    active: &HashSet<SessionID>,
    now: SystemTime,
    forced: &str,
) -> (Vec<Group>, Vec<&'a SessionPullRequestRecord>) {
    let mut groups: Vec<(Group, bool)> = Vec::new();
    let mut places: HashMap<&str, usize> = HashMap::new();
    let mut unusable = Vec::new();
    for rec in records {
        let place = match places.get(&rec.pr_id[..]) {
            Some(place) => *place,
            None => {
                let Some((host, repo)) = split_repository(&rec.repository) else {
                    unusable.push(rec);
                    continue;
                };
                let group = Group {
                    pr_id: rec.pr_id.clone(),
                    host: host.to_string(),
                    repo: repo.to_string(),
                    number: rec.number,
                    previous: rec.status.clone(),
                    sessions: Vec::new(),
                    watches: by_pr.remove(&rec.pr_id).unwrap_or_default(),
                };
                groups.push((group, false));
                places.insert(&rec.pr_id, groups.len() - 1);
                groups.len() - 1
            }
        };
        let (group, is_due) = &mut groups[place];
        if active.contains(&rec.session_id) {
            group.sessions.push(rec.session_id.to_string());
        }
        *is_due |= rec.pr_id == forced || due(rec, !group.watches.is_empty(), now);
    }
    let groups = groups
        .into_iter()
        .filter_map(|(group, is_due)| is_due.then_some(group));
    (groups.collect(), unusable)
}

/// Adds the records of the watches that were not selected.
pub fn with_watched(
    mut selected: Vec<SessionPullRequestRecord>,
    all_watched: &[SessionPullRequestRecord],
    watches: &[PullRequestWatch],
) -> Vec<SessionPullRequestRecord> {
    let watched: HashSet<_> = watches
        .iter()
        .map(|watch| (&watch.session_id, &watch.pr_id))
        .collect();
    for rec in all_watched {
        let same = |own: &SessionPullRequestRecord| {
            own.session_id == rec.session_id && own.pr_id == rec.pr_id
        };
        if watched.contains(&(&rec.session_id, &rec.pr_id)) && !selected.iter().any(same) {
            selected.push(rec.clone());
        }
    }
    selected
}

pub fn status_of_observation(seen: &Observation) -> SessionPullRequestStatus {
    SessionPullRequestStatus {
        title: seen.title.clone(),
        draft: seen.draft,
        state: state_of(&seen.state.to_lowercase(), seen.merged).to_string(),
        ci_status: ci_status(&seen.checks).to_string(),
        review_status: review_status(&seen.review_decision).to_string(),
        mergeable_state: seen.merge_state_status.trim().to_lowercase(),
        head_sha: seen.head_sha.clone(),
        head_branch: seen.head_ref.clone(),
    }
}

/// Without the review status, which takes another request while the pull request is open.
pub fn status_of_snapshot(
    previous: &SessionPullRequestStatus,
    seen: &PullRequestSnapshot,
) -> SessionPullRequestStatus {
    let mut status = SessionPullRequestStatus {
        title: seen.title.clone(),
        draft: seen.draft,
        state: if seen.state == OPEN {
            OPEN
        } else if seen.merged {
            MERGED
        } else {
            CLOSED
        }
        .to_string(),
        head_sha: seen.head_sha.clone(),
        head_branch: seen.head_ref.clone(),
        ..previous.clone()
    };
    if status.state == OPEN {
        status.mergeable_state = seen.mergeable_state.clone();
        status.ci_status = ci_status_from_mergeable_state(&seen.mergeable_state).to_string();
    }
    status
}

fn state_of(state: &str, merged: bool) -> &'static str {
    match state {
        OPEN => OPEN,
        MERGED => MERGED,
        _ if merged => MERGED,
        _ => CLOSED,
    }
}

fn ci_status(checks: &[Check]) -> &'static str {
    if checks.is_empty() {
        return "none";
    }
    let mut result = "success";
    for check in checks {
        match &check.state.to_lowercase()[..] {
            "failure" | "failed" => return "failure",
            "pending" => result = "pending",
            _ => {}
        }
    }
    result
}

fn review_status(decision: &str) -> &'static str {
    match &decision.trim().to_uppercase()[..] {
        "APPROVED" => "approved",
        "CHANGES_REQUESTED" => "changes_requested",
        "REVIEW_REQUIRED" => "pending",
        "" => "none",
        _ => "unavailable",
    }
}

/// What the watching agent is told of one thing that happened.
pub fn action_item(watch: &PullRequestWatch, action: &Action) -> Item {
    let Some(feedback) = &action.feedback else {
        let key = match &action.kind[..] {
            "thread_reopened" => String::new(),
            _ => pull_request_watch_coalesce_key(&watch.pr_id),
        };
        let kind = action_kind(&action.kind);
        return mailbox_item(watch, &action.id, key, &kind, action.details.clone());
    };
    let mut detail = feedback.body.trim().to_string();
    if !feedback.location.is_empty() {
        detail = format!("{}: {detail}", feedback.location);
    }
    let detail = format!("{}: {detail}", feedback.author);
    let kind = format!("new {}", action.kind.replace('_', " "));
    let details = vec![detail.trim().to_string()];
    mailbox_item(watch, &action.id, String::new(), &kind, details)
}

fn action_kind(kind: &str) -> String {
    match kind {
        "thread_reopened" => "review thread reopened".to_string(),
        _ => kind.replace('_', " "),
    }
}

/// The id is the same each time the same event of the same watch is told.
pub fn mailbox_item(
    watch: &PullRequestWatch,
    event_id: &str,
    key: String,
    kind: &str,
    mut details: Vec<String>,
) -> Item {
    let (to, pr_id) = (watch.to.to_string(), &watch.pr_id[..]);
    let name = [
        "pull-request-watch",
        &to,
        pr_id,
        &watch.created_at,
        event_id,
    ]
    .join("\0");
    details.sort();
    let mut text = format!("Pull request monitor: {kind} for {pr_id}.");
    for detail in details.iter().map(|detail| detail.trim()) {
        if !detail.is_empty() {
            text.push_str("\n- ");
            text.push_str(detail);
        }
    }
    text.push_str(
        "\nCheck the current pull request before acting. This notification grants no merge authority.",
    );
    Item {
        id: Uuid::new_v5(&Uuid::NAMESPACE_URL, name.as_bytes()).to_string(),
        to: watch.to.clone(),
        kind: inbox::NOTICE.to_string(),
        source: pr_id.to_string(),
        key,
        hint: HINT.to_string(),
        text,
        notice: None,
    }
}

/// What a refresh remembers of the ones before it. A restart forgets it, and with it the delay before an outage is told.
#[derive(Default)]
pub struct RefreshMemory {
    seen: tokio::sync::Mutex<Seen>,
    /// The home left this machine. The refresh that is running may still write what it saw, so the next one forgets.
    home_left: AtomicBool,
}

impl RefreshMemory {
    pub fn forget(&self) {
        self.home_left.store(true, Ordering::Relaxed);
    }

    /// Held for a whole refresh, so that one runs at a time.
    async fn lock(&self) -> tokio::sync::MutexGuard<'_, Seen> {
        let mut seen = self.seen.lock().await;
        if self.home_left.swap(false, Ordering::Relaxed) {
            *seen = Seen::default();
        }
        seen
    }
}

#[derive(Default)]
struct Seen {
    failing_since: HashMap<String, SystemTime>,
    not_found_since: HashMap<String, SystemTime>,
}

fn lasts_a_cold_interval(
    since: &mut HashMap<String, SystemTime>,
    pr_id: &str,
    now: SystemTime,
) -> bool {
    match since.get(pr_id) {
        Some(at) => now.duration_since(*at).unwrap_or_default() >= HEAT_COLD_INTERVAL,
        None => {
            since.insert(pr_id.to_string(), now);
            false
        }
    }
}

impl Seen {
    fn not_found_for_a_cold_interval(&mut self, pr_id: &str, err: &Error, now: SystemTime) -> bool {
        if *err.cause() != Cause::NotOnGitHub {
            self.not_found_since.remove(pr_id);
            return false;
        }
        lasts_a_cold_interval(&mut self.not_found_since, pr_id, now)
    }

    fn forget(&mut self, pr_id: &str) {
        self.not_found_since.remove(pr_id);
        self.failing_since.remove(pr_id);
    }
}

/// What GitHub answered. A watched pull request has an observation, and the error of its feedback if that did not read.
struct Fetched {
    status: SessionPullRequestStatus,
    observation: Option<(Observation, Option<Error>)>,
}

#[derive(Default)]
struct Limits {
    /// By host and resource.
    hosts: HashSet<(String, &'static str)>,
    /// The earliest end of each resource's limits.
    resources: BTreeMap<&'static str, SystemTime>,
}

impl Limits {
    fn record(&mut self, host: &str, resource: &'static str, reset_at: SystemTime) {
        self.hosts.insert((host.to_string(), resource));
        if let Some(reset_at) = earliest([reset_at]) {
            let ends = self.resources.entry(resource).or_insert(reset_at);
            *ends = reset_at.min(*ends);
        }
    }
}

impl Daemon {
    async fn run_pull_request_refresh(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        forced: &str,
    ) -> Result<String, Failure> {
        let now = self.clock.now();
        let (fetched, changed) = self.refresh_session_pull_requests(ctx, now, forced).await;
        match ctx.err() {
            Some(err) => Err(err.to_string().into()),
            None => jobs::encode(&json!({"fetched": fetched, "changed": changed})),
        }
    }

    /// Asks GitHub about each pull request of a session that is due, or that is the forced one. The answer is how many
    /// were read and how many of them changed.
    pub async fn refresh_session_pull_requests(
        self: &Arc<Self>,
        ctx: &CancelCtx,
        now: SystemTime,
        forced: &str,
    ) -> (usize, usize) {
        let mut memory = self.repositories.session_pull_requests.lock().await;
        let open = self.store.open_session_pull_requests().await;
        let watches = self.store.pull_request_watches().await;
        let watched = self.store.watched_session_pull_requests().await;
        let mut records = with_watched(open, &watched, &watches);
        let active = self.active_sessions_of(&records).await;
        let is_active = |rec: &SessionPullRequestRecord| active.contains(&rec.session_id);
        if !records.iter().all(is_active) {
            records = match self.refreshable_pull_requests().await {
                Ok(refreshable) => refreshable,
                Err(problem) => {
                    if let Some(problem) = problem {
                        self.logf(&format!(
                            "session pull requests: selecting armed rows: {problem}"
                        ));
                    }
                    records.retain(is_active);
                    records
                }
            };
        }
        let records = with_watched(records, &watched, &watches);
        let active = self.active_sessions_of(&records).await;
        let (groups, unusable) = due_groups(&records, watches_by_pr(watches), &active, now, forced);
        for rec in unusable {
            let (pr_id, repository) = (&rec.pr_id, quote(&rec.repository));
            self.logf(&format!(
                "session pull requests: {pr_id} has no usable repository {repository}"
            ));
        }
        if groups.is_empty() {
            return (0, 0);
        }

        let mut limits = Limits::default();
        let mut told = Vec::new();
        let (mut fetched, mut changed) = (0, 0);
        for group in &groups {
            if ctx.err().is_some() {
                break;
            }
            let resource = if group.watches.is_empty() {
                "core"
            } else {
                "graphql"
            };
            if limits.hosts.contains(&(group.host.clone(), resource)) {
                continue;
            }
            let (host, pr_id) = (&group.host, &group.pr_id[..]);
            let Some(client) = self.repositories.github.clients.get(host) else {
                self.logf(&format!(
                    "session pull requests: no GitHub client for host {host}, {pr_id} stays as recorded"
                ));
                let failure = format!("GitHub monitoring is unavailable for host {host}");
                let failed = self.record_watch_failures(&mut memory, group, &failure, now);
                told.extend(failed.await);
                self.mark_checked(pr_id, now).await;
                continue;
            };
            if let Some(reset_at) = client.rate_limited_until(resource) {
                let until = rfc3339_local(reset_at);
                self.logf(&format!(
                    "session pull requests: {host} rate limited until {until}"
                ));
                limits.record(host, resource, reset_at);
                let failure = format!("GitHub {resource} rate limited until {until}");
                let failed = self.record_watch_failures(&mut memory, group, &failure, now);
                told.extend(failed.await);
                continue;
            }
            let status = match self.fetch_status(ctx, &client, group).await {
                Ok(Fetched {
                    status,
                    observation,
                }) => {
                    memory.forget(pr_id);
                    fetched += 1;
                    let stored = match &observation {
                        Some((seen, feedback)) => {
                            let looked = self.advance_watches(group, seen, feedback, &status, now);
                            told.extend(looked.await);
                            let status = status.clone();
                            let store = &self.store;
                            store
                                .update_unwatched_session_pull_request_status(pr_id, status, now)
                                .await
                        }
                        None => {
                            let status = status.clone();
                            self.store
                                .update_session_pull_request_status(pr_id, status, now)
                                .await
                        }
                    };
                    if let Err(err) = stored {
                        self.logf(&format!(
                            "session pull requests: store status for {pr_id}: {err}"
                        ));
                        continue;
                    }
                    status
                }
                Err(err) if *err.cause() == Cause::Stopping => break,
                Err(err) => {
                    let gone = memory.not_found_for_a_cold_interval(pr_id, &err, now);
                    if *err.cause() == Cause::RateLimited {
                        self.logf(&format!(
                            "session pull requests: {host} rate limited mid-refresh, stopping there: {err}"
                        ));
                        let limit = client.rate_limit(resource).map(|limit| limit.reset_at);
                        let reset_at = limit.unwrap_or_else(|| self.clock.wall() + UNKNOWN_LIMIT);
                        limits.record(host, resource, reset_at);
                    }
                    if !gone {
                        let limited = *err.cause() == Cause::RateLimited;
                        if !limited {
                            self.logf(&format!("session pull requests: refresh {pr_id}: {err}"));
                        }
                        let failure = err.to_string();
                        let failed = self.record_watch_failures(&mut memory, group, &failure, now);
                        told.extend(failed.await);
                        if !limited {
                            self.mark_checked(pr_id, now).await;
                        }
                        continue;
                    }
                    let lasted = duration_string(HEAT_COLD_INTERVAL);
                    self.logf(&format!(
                        "session pull requests: GitHub has not found {pr_id} for {lasted}, so its watches end and it is recorded closed: {err}"
                    ));
                    memory.forget(pr_id);
                    let status = SessionPullRequestStatus {
                        state: CLOSED.to_string(),
                        ..group.previous.clone()
                    };
                    told.extend(self.end_watches(group, &status, &err, now).await);
                    let closed = status.clone();
                    let store = &self.store;
                    let stored = store.update_session_pull_request_status(pr_id, closed, now);
                    if let Err(err) = stored.await {
                        self.logf(&format!(
                            "session pull requests: store status for {pr_id}: {err}"
                        ));
                        continue;
                    }
                    status
                }
            };
            if status == group.previous {
                continue;
            }
            if status.state == MERGED {
                crashpoint::at(MERGE_PERSISTED).await;
            }
            changed += 1;
            let touched = self.store.touch_session_pull_request_activity(pr_id, now);
            if let Err(err) = touched.await {
                self.logf(&format!(
                    "session pull requests: mark {pr_id} active: {err}"
                ));
            }
            told.extend(group.sessions.iter().cloned());
        }

        let limited = limits.resources.iter().map(|(resource, reset_at)| {
            let reset_at = timestamp(*reset_at);
            Event::with_payload(RATE_LIMITED, resource, &RateLimitWindow { reset_at })
        });
        self.publish_facts(limited.collect()).await;
        let mut published = HashSet::new();
        told.retain(|session| published.insert(session.clone()));
        let facts = told
            .iter()
            .map(|session| Event::new(SESSION_PULL_REQUEST_CHANGED, session));
        self.publish_facts(facts.collect()).await;
        if changed > 0 {
            self.settle_harvest_conditions().await;
        }
        (fetched, changed)
    }

    /// The open ones of an active session, and those that a seed's harvest waits for. Err(None) without a garden.
    async fn refreshable_pull_requests(
        &self,
    ) -> Result<Vec<SessionPullRequestRecord>, Option<String>> {
        let seeds = match self.garden_collection(COLLECTION_SEEDS).await {
            Err(DocError::Undeclared { .. }) => return Err(None),
            seeds => seeds.map_err(|err| Some(err.to_string()))?,
        };
        let field = "harvest_when_pull_request";
        let found = self
            .store
            .open_session_pull_requests_referenced_by(&seeds, field);
        found.await.map_err(|err| Some(err.to_string()))
    }

    async fn active_sessions_of(&self, records: &[SessionPullRequestRecord]) -> HashSet<SessionID> {
        let mut active = HashSet::new();
        let ids: HashSet<&SessionID> = records.iter().map(|rec| &rec.session_id).collect();
        for id in ids {
            let session = self.store.session(id).await;
            if session.is_some_and(|session| session.state != STATE_RECOVERABLE) {
                active.insert(id.clone());
            }
        }
        active
    }

    async fn mark_checked(&self, pr_id: &str, now: SystemTime) {
        let marked = self.store.mark_session_pull_request_checked(pr_id, now);
        if let Err(err) = marked.await {
            self.logf(&format!(
                "session pull requests: move the pacing cursor for {pr_id}: {err}"
            ));
        }
    }

    async fn fetch_status(
        &self,
        ctx: &CancelCtx,
        client: &Client,
        group: &Group,
    ) -> attn_git::Result<Fetched> {
        let (repo, number) = (&group.repo[..], group.number);
        if !group.watches.is_empty() {
            let mut seen = client
                .fetch_pull_request_readiness(ctx, repo, number)
                .await?;
            let feedback = client.fetch_pull_request_feedback(ctx, repo, number).await;
            let failed = match feedback {
                Ok((feedback, threads)) => {
                    seen.feedback = feedback;
                    seen.threads = threads;
                    seen.feedback_complete = true;
                    None
                }
                Err(err) if *err.cause() == Cause::Stopping => return Err(err),
                Err(err) => Some(err),
            };
            return Ok(Fetched {
                status: status_of_observation(&seen),
                observation: Some((seen, failed)),
            });
        }
        let seen = client.fetch_pull_request_snapshot(repo, number).await?;
        let mut status = status_of_snapshot(&group.previous, &seen);
        if status.state == OPEN {
            match client.fetch_pull_request_review_status(repo, number).await {
                Ok(review) => status.review_status = review.to_string(),
                Err(err) => self.logf(&format!(
                    "session pull requests: reviews for {}: {err}",
                    group.pr_id
                )),
            }
        }
        Ok(Fetched {
            status,
            observation: None,
        })
    }

    /// The session that the watch is for, and the one that reads its mailbox now.
    async fn sessions_of_watch(&self, watch: &PullRequestWatch) -> Vec<String> {
        let mut sessions = vec![watch.session_id.to_string()];
        let holder = self.inbox_holder(&watch.to).await;
        let holder = holder.map(|holder| holder.id.to_string());
        sessions.extend(holder.filter(|holder| *holder != sessions[0]));
        sessions
    }

    async fn record_watch_failures(
        &self,
        memory: &mut Seen,
        group: &Group,
        failure: &str,
        now: SystemTime,
    ) -> Vec<String> {
        let mut told = Vec::new();
        let sustained = lasts_a_cold_interval(&mut memory.failing_since, &group.pr_id, now);
        for watch in &group.watches {
            let outage = sustained.then(|| {
                let event = format!("outage:{}", rfc3339_nano(now));
                let key = pull_request_watch_outage_coalesce_key(&watch.pr_id);
                let details = vec![failure.to_string()];
                mailbox_item(watch, &event, key, "monitoring is delayed", details)
            });
            let recorded = self.store.record_pull_request_watch_failure(
                watch.to.clone(),
                &watch.session_id,
                &watch.pr_id,
                &watch.created_at,
                watch.mode.clone(),
                &watch.reviewer,
                failure,
                outage,
                now,
            );
            match recorded.await {
                Ok((put, shown_differs)) => {
                    if put.is_some() {
                        self.kick_inbox(&watch.to);
                    }
                    if shown_differs {
                        told.extend(self.sessions_of_watch(watch).await);
                    }
                }
                Err(err) if err.kind() == Kind::NoRows => {}
                Err(err) => self.logf(&format!(
                    "pull request watch: record failure for {}/{}: {err}",
                    watch.session_id, watch.pr_id
                )),
            }
        }
        told
    }

    async fn end_watches(
        &self,
        group: &Group,
        status: &SessionPullRequestStatus,
        not_found: &Error,
        now: SystemTime,
    ) -> Vec<String> {
        let mut told = Vec::new();
        for watch in &group.watches {
            let why = format!(
                "GitHub cannot find this pull request, so attn stopped watching it: {not_found}"
            );
            let key = pull_request_watch_coalesce_key(&watch.pr_id);
            let last = mailbox_item(watch, "not-found", key, "watch ended", vec![why]);
            let reconciled = self
                .store
                .reconcile_pull_request_watch(PullRequestWatchReconcile {
                    evaluation: Evaluation {
                        state: STATE_CLOSED.to_string(),
                        reason: REASON_CLOSED.to_string(),
                        ..Evaluation::default()
                    },
                    terminal: true,
                    mailbox_items: vec![last],
                    ..look_at(watch, status, now)
                });
            match reconciled.await {
                Ok((put, _)) => {
                    if !put.is_empty() {
                        self.kick_inbox(&watch.to);
                    }
                    self.publish_wait_view_changed(&watch.to).await;
                    told.extend(self.sessions_of_watch(watch).await);
                }
                Err(err) if err.kind() == Kind::NoRows => {}
                Err(err) => self.logf(&format!(
                    "pull request watch: end {}/{}: {err}",
                    watch.session_id, watch.pr_id
                )),
            }
        }
        told
    }

    async fn advance_watches(
        &self,
        group: &Group,
        seen: &Observation,
        feedback: &Option<Error>,
        status: &SessionPullRequestStatus,
        now: SystemTime,
    ) -> Vec<String> {
        let mut told = Vec::new();
        for watch in &group.watches {
            let own_comments = self.own_comments_of(watch).await;
            let (mode, reviewer) = (&watch.mode, &watch.reviewer);
            let next = advance(&watch.cursor, seen, mode, reviewer, own_comments, now);
            let settling_until = next.evaluation.settling_until;
            let ended = [STATE_MERGED, STATE_CLOSED].contains(&&next.evaluation.state[..]);
            let cleared =
                !watch.cursor.last_action.is_empty() && next.cursor.last_action.is_empty();
            let items = next.actions.iter().map(|action| action_item(watch, action));
            let reconciled = self
                .store
                .reconcile_pull_request_watch(PullRequestWatchReconcile {
                    mailbox_items: items.collect(),
                    cursor: next.cursor,
                    evaluation: next.evaluation,
                    feedback_error: feedback.as_ref().map(Error::to_string).unwrap_or_default(),
                    clear_action: cleared,
                    terminal: ended,
                    ..look_at(watch, status, now)
                });
            let (put, shown_differs) = match reconciled.await {
                Ok(reconciled) => reconciled,
                Err(err) if err.kind() == Kind::NoRows => continue,
                Err(err) => {
                    let (session, pr_id) = (&watch.session_id, &watch.pr_id);
                    self.logf(&format!(
                        "pull request watch: reconcile {session}/{pr_id}: {err}"
                    ));
                    continue;
                }
            };
            if !put.is_empty() {
                self.kick_inbox(&watch.to);
            }
            if let Some(deadline) = settling_until {
                let delay = deadline.duration_since(now).unwrap_or_default();
                self.schedule_pull_request_look(&watch.pr_id, Some(delay))
                    .await;
            }
            if shown_differs {
                self.publish_wait_view_changed(&watch.to).await;
                told.extend(self.sessions_of_watch(watch).await);
            }
        }
        told
    }

    async fn pull_request_watch_profile(&self, watch: &PullRequestWatch) -> Result<String, String> {
        match watch.to.as_tender_of() {
            Some(seed) => {
                let seed = self.read_seed(seed).await;
                seed.map(|(seed, _)| seed.profile_id)
                    .map_err(|err| err.to_string())
            }
            None => {
                let profile = self.store.session_profile_id(&watch.session_id).await;
                profile.map_err(|err| err.to_string())
            }
        }
    }

    pub async fn pull_request_watch_profiles(&self, pr_id: &str) -> Vec<String> {
        let mut owners = Vec::new();
        for watch in self.store.pull_request_watches().await {
            if watch.pr_id != pr_id {
                continue;
            }
            match self.pull_request_watch_profile(&watch).await {
                Ok(owner) if !owner.is_empty() && !owners.contains(&owner) => owners.push(owner),
                _ => {}
            }
        }
        owners
    }

    async fn own_comments_of(&self, watch: &PullRequestWatch) -> OwnComments {
        let profile = self.pull_request_watch_profile(watch).await;
        let profile = profile.unwrap_or_else(|err| {
            self.logf(&format!(
                "pull request watch: profile of {}: {err}",
                watch.to
            ));
            String::new()
        });
        self.pull_request_own_comments(&profile).await
    }

    pub async fn pull_request_own_comments(&self, profile: &str) -> OwnComments {
        let key = &setting::PULL_REQUEST_OWN_COMMENTS.key;
        let chosen = self.store.profile_setting(profile, key).await;
        parse_own_comments(&chosen).unwrap_or_default()
    }

    /// Queues a look at one pull request, at once without a delay.
    pub async fn schedule_pull_request_look(&self, pr_id: &str, delay: Option<Duration>) {
        let Some(jobs) = self.jobs.runner().filter(|jobs| !jobs.disabled()) else {
            return;
        };
        let look = Look {
            pr_id: pr_id.to_string(),
        };
        let options = |payload| EnqueueOptions {
            unique_key: pr_id.to_string(),
            payload,
            delay: delay.unwrap_or_default(),
            run_now: delay.is_none(),
            ..EnqueueOptions::default()
        };
        let queued = match jobs::encode(&look) {
            Ok(payload) => jobs.enqueue(SETTLE_KIND, options(payload)).await,
            Err(_) => return,
        };
        if let Err(err) = queued {
            self.logf(&format!(
                "pull request watch: schedule a look at {pr_id}: {err}"
            ));
        }
    }

    /// The pull request is active in the dashboard, so that its sessions ask about it often again.
    pub async fn reheat_session_pull_request(&self, pr_id: &str) {
        let now = self.clock.now();
        let touched = self.store.touch_session_pull_request_activity(pr_id, now);
        if let Err(err) = touched.await {
            self.logf(&format!("session pull requests: reheat {pr_id}: {err}"));
        }
    }
}

/// What a look writes down when it finds nothing.
fn look_at(
    watch: &PullRequestWatch,
    status: &SessionPullRequestStatus,
    now: SystemTime,
) -> PullRequestWatchReconcile {
    PullRequestWatchReconcile {
        to: watch.to.clone(),
        session_id: watch.session_id.clone(),
        pr_id: watch.pr_id.clone(),
        created_at: watch.created_at.clone(),
        mode: watch.mode.clone(),
        reviewer: watch.reviewer.clone(),
        cursor: watch.cursor.clone(),
        status: status.clone(),
        evaluation: Evaluation::default(),
        feedback_error: String::new(),
        clear_action: false,
        terminal: false,
        mailbox_items: Vec::new(),
        at: now,
    }
}

#[cfg(test)]
mod tests {
    use attn_foundation::who::Address;
    use attn_git::prreadiness::{Cursor, Mode};
    use attn_rt::golang::parse_rfc3339;
    use serde::Deserialize;

    use super::*;

    #[derive(Deserialize)]
    struct Values {
        due: Vec<Due>,
        observed: Vec<Observed>,
        news: Vec<News>,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Due {
        watched: bool,
        checked: String,
        activity: String,
        due: bool,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct Observed {
        state: String,
        merged: bool,
        checks: Vec<String>,
        decision: String,
        status: Vec<String>,
    }

    #[derive(Debug, Default, Deserialize)]
    #[serde(default)]
    struct News {
        to: String,
        event: String,
        kind: String,
        details: Vec<String>,
        id: String,
        hint: String,
        text: String,
    }

    #[test]
    fn pull_requests_are_judged_and_told_as_go_does() {
        let values: Values =
            serde_json::from_str(include_str!("../../testdata/pull_requests.json")).unwrap();
        let now = parse_rfc3339("2026-12-25T12:00:00Z").unwrap();
        for case in values.due {
            let rec = SessionPullRequestRecord {
                status_checked_at: case.checked.clone(),
                last_activity_at: case.activity.clone(),
                ..SessionPullRequestRecord::default()
            };
            assert_eq!(due(&rec, case.watched, now), case.due, "{case:?}");
        }
        for case in values.observed {
            let check = |state: &String| Check {
                state: state.clone(),
                ..Check::default()
            };
            let status = status_of_observation(&Observation {
                state: case.state.clone(),
                merged: case.merged,
                checks: case.checks.iter().map(check).collect(),
                review_decision: case.decision.clone(),
                ..Observation::default()
            });
            let shown = [status.state, status.ci_status, status.review_status];
            assert_eq!(shown[..], case.status[..], "{case:?}");
        }
        for case in values.news {
            let watch = PullRequestWatch {
                to: Address::parse(&case.to).unwrap(),
                session_id: "s-1".into(),
                pr_id: "github.com:o/r#7".into(),
                mode: Mode::Green,
                reviewer: String::new(),
                created_at: "2026-12-25T10:00:00.5Z".into(),
                cursor: Cursor::default(),
                last_error: String::new(),
                feedback_error: String::new(),
                outage_active: false,
                readiness_state: String::new(),
                readiness_reason: String::new(),
                settling_until: String::new(),
                last_checked_at: String::new(),
            };
            let kind = action_kind(&case.kind);
            let item = mailbox_item(&watch, &case.event, String::new(), &kind, case.details);
            assert_eq!(
                (item.id, item.hint, item.text),
                (case.id, case.hint, case.text)
            );
        }
    }
}
