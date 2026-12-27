use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::protocol::{PrId, timestamp};
use attn_git::Cause;
use attn_git::github::Client;
use attn_protocol::{
    ApprovePRMessage, CollapseRepoMessage, FetchPRDetailsMessage, FetchPRDetailsResultMessage,
    InjectTestPRMessage, MergePRMessage, MuteAuthorMessage, MutePRMessage, MuteRepoMessage, PR,
    PRActionResultMessage, PRVisitedMessage, QueryAuthorsMessage, QueryPRsMessage,
    QueryReposMessage, RefreshPRsMessage, RefreshPRsResultMessage, WebSocketEvent,
};
use attn_rt::bus::Event;
use attn_rt::golang::rfc3339;
use attn_rt::receive::{Beside, From, Holds, Recovery, Rules, SocketCaller, everyone};
use attn_rt::socket::Conn;
use attn_rt::{CancelCtx, golang, pausepoint};
use attn_store::PRChanges;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::github_hosts::NOT_AVAILABLE;
use crate::outcome;
use crate::pr_details::fetch_pr_details;
use crate::prelude::*;
use attnd_base::pausepoints;
use attnd_base::repositories::ws_pr::{AUTHOR_MUTE_CHANGED, REPO_MUTE_CHANGED};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub const PR_APPEARED: &str = "pr.appeared";

pub const PR_UPDATED: &str = "pr.updated";

pub const PR_DISAPPEARED: &str = "pr.disappeared";

pub const PR_MUTE_CHANGED: &str = "pr.mute.changed";

pub const PR_VISITED: &str = "pr.visited";

pub const PR_HEAT_CHANGED: &str = "pr.heat.changed";

pub const PR_DETAILS_CHANGED: &str = "pr.details.changed";

pub const RATE_LIMITED: &str = "ratelimit.hit";

const PRS_UPDATED: &str = "prs_updated";

const REPOS_UPDATED: &str = "repos_updated";

const AUTHORS_UPDATED: &str = "authors_updated";

const POLL_TIMER: &str = "daemon-pr-poll";

// Go's own number.
const POLL_EVERY: Duration = Duration::from_secs(90);

const WAITING: &str = "waiting";

const STOPPING: &str = "the daemon is stopping; retry once it is back";

/// What a limit without a known end is taken to last.
pub const UNKNOWN_LIMIT: Duration = Duration::from_mins(1);

pub fn register(f: &mut Features) {
    const PRS: &str = "GitHub PRs are home-wide";
    const REPOS: &str = "GitHub repos are home-wide";
    const AUTHORS: &str = "GitHub authors are home-wide";
    const SERVED: Recovery = Recovery::Served;
    let c = &mut f.commands;
    c.app(
        Daemon::answer_approve_pr,
        Beside,
        everyone(PRS),
        SERVED,
        Rules::default(),
    );
    c.app(
        Daemon::answer_merge_pr,
        Beside,
        everyone(PRS),
        SERVED,
        Rules::default(),
    );
    c.app(
        Daemon::answer_refresh_prs,
        Beside,
        everyone(PRS),
        SERVED,
        Rules::default(),
    );
    c.app(
        Daemon::answer_fetch_pr_details,
        Beside,
        everyone(PRS),
        SERVED,
        Rules::default(),
    );
    c.app(
        Daemon::mute_pr,
        Holds,
        everyone(PRS),
        SERVED,
        Rules::default(),
    );
    c.app(
        Daemon::mute_repo,
        Holds,
        everyone(REPOS),
        SERVED,
        Rules::default(),
    );
    c.app(
        Daemon::mute_author,
        Holds,
        everyone(AUTHORS),
        SERVED,
        Rules::default(),
    );
    c.app(
        Daemon::pr_visited,
        Holds,
        everyone(PRS),
        SERVED,
        Rules::default(),
    );
    c.socket(Daemon::query_prs, everyone(PRS), SERVED);
    c.socket(Daemon::query_repos, everyone(REPOS), SERVED);
    c.socket(Daemon::query_authors, everyone(AUTHORS), SERVED);
    c.socket(Daemon::mute_pr_unannounced, everyone(PRS), SERVED);
    c.socket(Daemon::mute_repo_unannounced, everyone(REPOS), SERVED);
    c.socket(Daemon::collapse_repo, everyone(REPOS), SERVED);
    c.socket(Daemon::query_pr_details, everyone(PRS), SERVED);
    c.socket_conn(Daemon::inject_test_pr, everyone(PRS), SERVED);

    f.snapshot_for_all(PRS_UPDATED, prs_of);
    f.snapshot_for_all(REPOS_UPDATED, repos_of);
    f.snapshot_for_all(AUTHORS_UPDATED, authors_of);
    f.first_screen(|d, _| prs_of(d));
    f.first_screen(|d, _| repos_of(d));
    f.first_screen(|d, _| authors_of(d));
    f.projections.on(["pr.*"], |d, _| async move {
        d.project_snapshot(PRS_UPDATED).await
    });
    f.projections.on([REPO_MUTE_CHANGED], |d, _| async move {
        d.project_snapshot(REPOS_UPDATED).await
    });
    f.projections.on([AUTHOR_MUTE_CHANGED], |d, _| async move {
        d.project_snapshot(AUTHORS_UPDATED).await
    });
    f.projections.on([RATE_LIMITED], |d, event| async move {
        let Some(window) = d.decode_fact::<RateLimitWindow>(&event) else {
            return;
        };
        let limited = WebSocketEvent {
            event: "rate_limited".into(),
            rate_limit_resource: Some(event.subject.clone()),
            rate_limit_reset_at: Some(window.reset_at),
            ..WebSocketEvent::default()
        };
        #[expect(
            clippy::disallowed_methods,
            reason = "GitHub's limit is the whole home's, so every client gets it"
        )]
        let clients = d.hub.clients();
        for client in clients {
            d.send_to_client(&client, &limited);
        }
    });
}

/// The field is left out when there is none.
fn listed<T: Serialize>(field: &str, all: Vec<T>) -> Map<String, Value> {
    let shown = (!all.is_empty()).then(|| (field.into(), json!(all)));
    shown.into_iter().collect()
}

async fn prs_of(d: Arc<Daemon>) -> Result<Map<String, Value>, String> {
    Ok(listed("prs", d.store.prs("").await))
}

async fn repos_of(d: Arc<Daemon>) -> Result<Map<String, Value>, String> {
    Ok(listed("repos", d.store.repo_states().await))
}

async fn authors_of(d: Arc<Daemon>) -> Result<Map<String, Value>, String> {
    Ok(listed("authors", d.store.author_states().await))
}

fn answered(mut fields: Map<String, Value>) -> Value {
    fields.insert("ok".into(), json!(true));
    Value::Object(fields)
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RateLimitWindow {
    pub reset_at: String,
}

/// The pull requests that each host answered with, and when it was asked.
#[derive(Default)]
struct Observed {
    prs: BTreeMap<String, Vec<PR>>,
    at: BTreeMap<String, SystemTime>,
}

#[derive(Clone, Copy, PartialEq)]
enum DetailsFor {
    Refresh,
    AppLaunch,
}

impl DetailsFor {
    pub fn name(self) -> &'static str {
        match self {
            DetailsFor::Refresh => "Detail refresh",
            DetailsFor::AppLaunch => "App launch",
        }
    }
}

fn host_of(pr: &PR) -> Option<String> {
    if !pr.host.is_empty() {
        return Some(pr.host.clone());
    }
    PrId::parse(&pr.id).ok().map(|id| id.host)
}

/// The earliest that is a time at all.
pub fn earliest(resets: impl IntoIterator<Item = SystemTime>) -> Option<SystemTime> {
    let known = resets.into_iter().filter(|at| *at != golang::zero_time());
    known.min()
}

#[methods]
impl Daemon {
    async fn query_prs(self: Arc<Self>, _: SocketCaller, m: QueryPRsMessage) -> Value {
        let state = m.filter.unwrap_or_default();
        answered(listed("prs", self.store.prs(&state).await))
    }

    async fn query_repos(self: Arc<Self>, _: SocketCaller, _: QueryReposMessage) -> Value {
        answered(listed("repos", self.store.repo_states().await))
    }

    async fn query_authors(self: Arc<Self>, _: SocketCaller, _: QueryAuthorsMessage) -> Value {
        answered(listed("authors", self.store.author_states().await))
    }

    /// As in Go, the app learns of it with its next list.
    async fn mute_pr_unannounced(self: Arc<Self>, _: SocketCaller, m: MutePRMessage) -> Value {
        self.store.toggle_mute_pr(&m.id, Vec::new()).await;
        outcome(Ok(()))
    }

    async fn mute_repo_unannounced(self: Arc<Self>, _: SocketCaller, m: MuteRepoMessage) -> Value {
        self.store.toggle_mute_repo(&m.repo, Vec::new()).await;
        outcome(Ok(()))
    }

    async fn collapse_repo(self: Arc<Self>, _: SocketCaller, m: CollapseRepoMessage) -> Value {
        self.store.set_repo_collapsed(&m.repo, m.collapsed).await;
        outcome(Ok(()))
    }

    async fn query_pr_details(self: Arc<Self>, _: SocketCaller, m: FetchPRDetailsMessage) -> Value {
        match self.fetch_pr_details_for(&m.id).await {
            Ok(prs) => answered(listed("prs", prs)),
            Err(err) => outcome(Err(err)),
        }
    }

    async fn inject_test_pr(
        self: Arc<Self>,
        _: SocketCaller,
        mut m: InjectTestPRMessage,
        mut conn: Conn,
    ) {
        if m.pr.id.is_empty() {
            let refused = outcome(Err("PR ID cannot be empty".into()));
            let _ = conn.send(&refused).await;
            return;
        }
        let known = self.store.pr(&m.pr.id).await.is_some();
        let fact = if known { PR_UPDATED } else { PR_APPEARED };
        let facts = vec![Event::new(fact, &m.pr.id)];
        self.store.add_pr(&mut m.pr, facts).await;
        let _ = conn.send(&outcome(Ok(()))).await;
        drop(conn);
        self.announce_committed().await;
    }

    async fn answer_pr_action(
        self: &Arc<Self>,
        from: &From<Self>,
        action: &str,
        id: String,
        done: Result<(), String>,
    ) {
        let result = PRActionResultMessage {
            action: action.into(),
            id,
            success: done.is_ok(),
            error: done.err(),
            ..PRActionResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
        self.poll_prs().await;
    }

    async fn answer_approve_pr(self: Arc<Self>, from: From<Self>, m: ApprovePRMessage) {
        let approved = self.approve_pr(&m.id).await;
        self.answer_pr_action(&from, "approve", m.id, approved)
            .await;
    }

    async fn answer_merge_pr(self: Arc<Self>, from: From<Self>, m: MergePRMessage) {
        let merged = self.merge_pr(&m.id, &m.method).await;
        self.answer_pr_action(&from, "merge", m.id, merged).await;
    }

    async fn answer_refresh_prs(self: Arc<Self>, from: From<Self>, _: RefreshPRsMessage) {
        self.logf("Refreshing PRs on request");
        let refreshed = self.refresh_prs().await;
        match &refreshed {
            Ok(()) => self.logf("Refresh PRs succeeded"),
            Err(err) => self.logf(&format!("Refresh PRs failed: {err}")),
        }
        let result = RefreshPRsResultMessage {
            success: refreshed.is_ok(),
            error: refreshed.err(),
            ..RefreshPRsResultMessage::new()
        };
        self.send_to_client(&from.client, &result);
    }

    async fn answer_fetch_pr_details(self: Arc<Self>, from: From<Self>, m: FetchPRDetailsMessage) {
        self.logf("Fetching PR details");
        let fetched = self.fetch_pr_details_for(&m.id).await;
        match &fetched {
            Ok(_) => self.logf("Fetch PR details succeeded"),
            Err(err) => self.logf(&format!("Fetch PR details failed: {err}")),
        }
        let mut result = FetchPRDetailsResultMessage {
            success: fetched.is_ok(),
            ..FetchPRDetailsResultMessage::new()
        };
        match fetched {
            Ok(prs) => result.prs = Some(prs).filter(|prs| !prs.is_empty()),
            Err(err) => result.error = Some(err),
        }
        self.send_to_client(&from.client, &result);
    }

    async fn approve_pr(self: &Arc<Self>, id: &str) -> Result<(), String> {
        self.logf(&format!("Processing approve for {id}"));
        let approved = async {
            let (client, pr) = self.repositories.github.client_of_pr(id)?;
            let approved = client.approve_pr(&pr.repo, pr.number).await;
            approved.map_err(|err| err.to_string())
        };
        if let Err(err) = approved.await {
            self.logf(&format!("Approve failed for {id}: {err}"));
            return Err(err);
        }
        self.logf(&format!("Approve succeeded for {id}"));
        self.store.mark_pr_approved(id).await;
        self.heat_pr(id).await;
        Ok(())
    }

    async fn merge_pr(&self, id: &str, method: &str) -> Result<(), String> {
        let (client, pr) = self.repositories.github.client_of_pr(id)?;
        let merged = client.merge_pr(&pr.repo, pr.number, method).await;
        merged.map_err(|err| err.to_string())
    }

    async fn heat_pr(self: &Arc<Self>, id: &str) {
        let facts = vec![Event::new(PR_HEAT_CHANGED, id)];
        self.store.set_pr_hot(id, facts).await;
        let (d, id) = (self.clone(), id.to_string());
        self.life.go("fetchPRDetailsImmediate", async move {
            d.fetch_pr_details_immediate(&id).await;
        });
    }

    async fn mute_pr(self: Arc<Self>, _: From<Self>, m: MutePRMessage) {
        let id = &m.id;
        let was_muted = self.store.pr(id).await.is_some_and(|pr| pr.muted);
        let facts = vec![Event::new(PR_MUTE_CHANGED, id)];
        self.store.toggle_mute_pr(id, facts).await;
        if was_muted {
            self.heat_pr(id).await;
        }
        self.announce_committed().await;
    }

    async fn mute_repo(self: Arc<Self>, _: From<Self>, m: MuteRepoMessage) {
        let repo = &m.repo;
        let was_muted = self.repo_muted(repo).await;
        let facts = vec![Event::new(REPO_MUTE_CHANGED, repo)];
        self.store.toggle_mute_repo(repo, facts).await;
        if was_muted {
            for pr in self.store.prs_of_repo(repo).await {
                self.heat_pr(&pr.id).await;
            }
        }
        self.announce_committed().await;
    }

    async fn mute_author(self: Arc<Self>, _: From<Self>, m: MuteAuthorMessage) {
        let facts = vec![Event::new(AUTHOR_MUTE_CHANGED, &m.author)];
        self.store.toggle_mute_author(&m.author, facts).await;
        self.announce_committed().await;
    }

    async fn repo_muted(&self, repo: &str) -> bool {
        self.store
            .repo_state(repo)
            .await
            .is_some_and(|repo| repo.muted)
    }

    /// Heats every pull request of the visited one's repository.
    async fn pr_visited(self: Arc<Self>, _: From<Self>, m: PRVisitedMessage) {
        let id = &m.id[..];
        self.logf(&format!("Marking PR {id} as visited"));
        let facts = vec![Event::new(PR_VISITED, id)];
        self.store.mark_pr_visited(id, facts).await;
        let heated = match PrId::parse(id) {
            Ok(visited) => {
                let prs = self.store.prs("").await.into_iter();
                let same = prs.filter(|pr| pr.repo == visited.repo);
                same.map(|pr| pr.id).collect()
            }
            Err(_) => vec![id.to_string()],
        };
        for id in heated {
            self.heat_pr(&id).await;
        }
        self.announce_committed().await;
    }

    pub async fn publish_rate_limited(&self, resource: &str, reset_at: SystemTime) {
        let window = RateLimitWindow {
            reset_at: timestamp(reset_at),
        };
        #[expect(clippy::disallowed_methods, reason = "it follows no store write")]
        self.publish_fact_with(RATE_LIMITED, resource, &window)
            .await;
    }

    pub async fn keep_polling_prs(self: &Arc<Self>) {
        self.logf("PR polling loop started (90s interval)");
        self.poll_prs().await;
        self.every(POLL_TIMER, POLL_EVERY, || self.poll_prs()).await;
    }

    /// Reads the pull requests of every host that is not limited, then the details that are due.
    pub async fn poll_prs(self: &Arc<Self>) {
        let github = &self.repositories.github;
        let Some(home) = self.role.context() else {
            return;
        };
        if !github.available() {
            return;
        }
        let refreshing = github.refreshing.lock().await;
        let mut observed = Observed::default();
        let mut resets = Vec::new();
        for host in github.clients.hosts() {
            if home.err().is_some() {
                break;
            }
            let Some(client) = github.clients.get(&host) else {
                continue;
            };
            if let Some(reset_at) = client.rate_limited_until("search") {
                let until = rfc3339(reset_at);
                self.logf(&format!(
                    "PR poll skipped for {host}: search API rate limited until {until}"
                ));
                resets.push(reset_at);
                continue;
            }
            let at = self.clock.now();
            match client.fetch_all().await {
                Ok(prs) => {
                    observed.prs.insert(host.clone(), prs);
                    observed.at.insert(host, at);
                }
                Err(err) if *err.cause() == Cause::RateLimited => {
                    resets.push(match client.rate_limit("search") {
                        Some(limit) => {
                            let until = rfc3339(limit.reset_at);
                            self.logf(&format!("PR poll rate limited for {host} until {until}"));
                            limit.reset_at
                        }
                        None => {
                            self.logf(&format!(
                                "PR poll rate limited for {host} (unknown reset time)"
                            ));
                            self.clock.wall() + UNKNOWN_LIMIT
                        }
                    });
                }
                Err(err) => self.logf(&format!("PR poll error for {host}: {err}")),
            }
        }
        if let Some(reset_at) = earliest(resets) {
            self.publish_rate_limited("search", reset_at).await;
        }
        if home.err().is_some() {
            return;
        }
        let stored = self
            .life
            .run("doPRPoll", self.store_pr_poll(observed))
            .await;
        drop(refreshing);
        if stored.is_some() && home.err().is_none() {
            self.refresh_due_details(&home).await;
        }
    }

    async fn save_observed_prs(&self, observed: &mut Observed) -> Result<Vec<PR>, String> {
        pausepoint::at(pausepoints::PR_POLL_SAVING).await;
        let replaced = self
            .store
            .replace_prs_of_hosts(&mut observed.prs, pr_changes);
        replaced.await.map_err(|err| err.to_string())?;
        self.announce_committed().await;
        Ok(self.store.prs("").await)
    }

    async fn store_pr_poll(self: &Arc<Self>, mut observed: Observed) {
        match self.save_observed_prs(&mut observed).await {
            Err(err) => self.logf(&format!("PR poll: saving results: {err}")),
            Ok(prs) => {
                let waiting = prs.iter().filter(|pr| pr.state == WAITING && !pr.muted);
                let (all, waiting) = (prs.len(), waiting.count());
                self.logf(&format!("PR poll: {all} PRs ({waiting} waiting)"));
            }
        }
        self.observe_review_requests(&observed).await;
    }

    async fn observe_review_requests(self: &Arc<Self>, observed: &Observed) {
        for (host, prs) in &observed.prs {
            let at = observed.at[host];
            self.observe_github_review_requests(host, prs, at).await;
        }
    }

    /// The refresh that somebody asked for: every host, also one that is limited, and the first error if none answered.
    pub async fn refresh_prs(self: &Arc<Self>) -> Result<(), String> {
        let github = &self.repositories.github;
        if !github.available() {
            return Err(NOT_AVAILABLE.into());
        }
        let Some(home) = self.role.context() else {
            let refusal = self.role.refusal("this daemon is not running as home");
            return Err(refusal.unwrap_or_default());
        };
        let _refreshing = github.refreshing.lock().await;
        let mut observed = Observed::default();
        let mut failed = None;
        for host in github.clients.hosts() {
            if home.err().is_some() {
                break;
            }
            let Some(client) = github.clients.get(&host) else {
                continue;
            };
            let at = self.clock.now();
            match client.fetch_all().await {
                Ok(prs) => {
                    observed.prs.insert(host.clone(), prs);
                    observed.at.insert(host, at);
                }
                Err(err) => {
                    self.logf(&format!("PR refresh error for {host}: {err}"));
                    failed = failed.or(Some(err));
                }
            }
        }
        let save = self.save_observed_prs(&mut observed);
        let saved = self.life.run("doRefreshPRs", save).await.ok_or(STOPPING)?;
        if let Ok(prs) = &saved {
            self.logf(&format!("PR refresh: {} PRs fetched", prs.len()));
        }
        self.observe_review_requests(&observed).await;
        saved.map_err(|err| format!("saving PR refresh: {err}"))?;
        match failed {
            Some(err) if observed.prs.is_empty() => Err(format!("failed to fetch PRs: {err}")),
            _ => Ok(()),
        }
    }

    async fn refresh_due_details(&self, home: &CancelCtx) {
        if !self.repositories.github.available() || home.err().is_some() {
            return;
        }
        let decay = self.store.decay_heat_states();
        if self.life.run("doDetailRefresh", decay).await.is_none() {
            return;
        }
        let prs = self.store.prs_needing_detail_refresh().await;
        if !prs.is_empty() {
            self.logf(&format!("Detail refresh: {} PRs need refresh", prs.len()));
            self.fetch_details_of(home, prs, DetailsFor::Refresh).await;
        }
    }

    /// Reads the details of every pull request that is not muted, once the hosts are known.
    pub async fn fetch_pr_details_on_connect(&self) {
        let github = &self.repositories.github;
        let Some(home) = self.role.context() else {
            return;
        };
        if home.wait(github.hosts_known.cancelled()).await.is_err() || home.err().is_some() {
            return;
        }
        let Some(reading) = github.launch_fetch.begin(self.clock.wall()) else {
            return;
        };
        if self.fetch_all_details(&home).await {
            reading.asked_every_pr(self.clock.wall());
        }
    }

    async fn fetch_all_details(&self, home: &CancelCtx) -> bool {
        if !self.repositories.github.available() || home.err().is_some() {
            return false;
        }
        let prs = self.store.prs("").await;
        if prs.is_empty() {
            return false;
        }
        self.logf(&format!(
            "App launch: fetching details for {} PRs",
            prs.len()
        ));
        self.fetch_details_of(home, prs, DetailsFor::AppLaunch)
            .await
    }

    /// Whether no host was limited and the home did not end.
    async fn fetch_details_of(&self, home: &CancelCtx, prs: Vec<PR>, why: DetailsFor) -> bool {
        let (github, origin) = (&self.repositories.github, why.name());
        let mut changed = Vec::new();
        let mut limited: BTreeMap<String, SystemTime> = BTreeMap::new();
        for pr in prs {
            if home.err().is_some() {
                break;
            }
            let launch = why == DetailsFor::AppLaunch;
            if launch && (pr.muted || self.repo_muted(&pr.repo).await) {
                continue;
            }
            let Some(host) = host_of(&pr).filter(|host| !limited.contains_key(host)) else {
                continue;
            };
            let Some(client) = github.clients.get(&host) else {
                if launch {
                    self.logf(&format!("App launch: no client for host {host}"));
                }
                continue;
            };
            if let Some(reset_at) = client.rate_limited_until("core") {
                let until = rfc3339(reset_at);
                self.logf(&format!("{origin}: {host} rate limited until {until}"));
                limited.insert(host, reset_at);
                continue;
            }
            match self
                .fetch_details(&client, &pr.id, &pr.repo, pr.number)
                .await
            {
                Ok(true) => changed.push(pr.id),
                Ok(false) => {}
                Err(err) if *err.cause() == Cause::RateLimited => {
                    if let Some(limit) = client.rate_limit("core") {
                        self.logf(&format!("{origin}: {host} rate limited, stopping there"));
                        limited.insert(host, limit.reset_at);
                    }
                }
                Err(err) => {
                    self.logf(&format!("{origin}: failed to fetch {}: {err}", pr.id));
                }
            }
        }
        if let Some(reset_at) = earliest(limited.values().copied()) {
            self.publish_rate_limited("core", reset_at).await;
        }
        if !changed.is_empty() {
            self.logf(&format!(
                "{origin}: details changed on {} PRs",
                changed.len()
            ));
            self.announce_committed().await;
        }
        limited.is_empty() && home.err().is_none()
    }

    async fn fetch_details(
        &self,
        client: &Client,
        id: &str,
        repo: &str,
        number: i64,
    ) -> attn_git::Result<bool> {
        let fetches = &self.repositories.github.detail_fetches;
        fetch_pr_details(fetches, &self.store, client, id, repo, number).await
    }

    /// Reads the details of one pull request, and returns every one of its repository.
    pub async fn fetch_pr_details_for(&self, id: &str) -> Result<Vec<PR>, String> {
        let github = &self.repositories.github;
        if !github.available() {
            return Err(NOT_AVAILABLE.into());
        }
        let (client, pr) = github.client_of_pr(id)?;
        let fetched = self.fetch_details(&client, id, &pr.repo, pr.number).await;
        if fetched.map_err(|err| format!("fetch details for {id}: {err}"))? {
            self.announce_committed().await;
        }
        Ok(self.store.prs_of_repo_on(&pr.repo, &pr.host).await)
    }

    async fn fetch_pr_details_immediate(&self, id: &str) {
        let github = &self.repositories.github;
        if !github.available() {
            return;
        }
        let Some(pr) = self.store.pr(id).await else {
            return;
        };
        if pr.muted || self.repo_muted(&pr.repo).await {
            return;
        }
        let Some(host) = host_of(&pr) else {
            return;
        };
        let Some(client) = github.clients.get(&host) else {
            return self.logf(&format!("Immediate fetch: no client for host {host}"));
        };
        if let Some(reset_at) = client.rate_limited_until("core") {
            let until = rfc3339(reset_at);
            return self.logf(&format!(
                "Immediate fetch skipped for {id}: rate limited until {until}"
            ));
        }
        self.store.set_pr_hot(id, Vec::new()).await;
        match self.fetch_details(&client, id, &pr.repo, pr.number).await {
            Ok(changed) => {
                if changed {
                    self.announce_committed().await;
                }
                self.logf(&format!("Immediate fetch complete for {id} (heat=hot)"));
            }
            Err(err) if *err.cause() == Cause::RateLimited => {
                self.logf(&format!("Immediate fetch for {id}: rate limited"));
                if let Some(limit) = client.rate_limit("core") {
                    self.publish_rate_limited("core", limit.reset_at).await;
                }
            }
            Err(err) => self.logf(&format!("Immediate fetch failed for {id}: {err}")),
        }
    }
}

fn pr_changes(changes: &PRChanges) -> Vec<Event> {
    let named = |name: &'static str, ids: &[String]| -> Vec<Event> {
        ids.iter().map(|id| Event::new(name, id)).collect()
    };
    [
        named(PR_APPEARED, &changes.appeared),
        named(PR_UPDATED, &changes.updated),
        named(PR_DISAPPEARED, &changes.disappeared),
    ]
    .concat()
}
