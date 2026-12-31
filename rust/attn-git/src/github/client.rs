//! The daemon's client of one GitHub host.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_foundation::protocol::format_pr_id;
use attn_protocol::PR;
use attn_rt::golang::json;
use attn_rt::golang::url::{Url, query_escape};
use attn_rt::{CancelCtx, clock};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use parking_lot::Mutex;
use reqwest::Method;
use reqwest::header::{
    ACCEPT, AUTHORIZATION, CONTENT_TYPE, ETAG, HeaderMap, HeaderName, HeaderValue, IF_NONE_MATCH,
};
use serde::Deserialize;
use serde_json::{Value, json as value};

use crate::Result;
use crate::error::{Cause, Error};
use crate::github::answer;
use crate::github::discovery::map_host_to_api_url;
use crate::github::limiter::{Limiter, Reservation};
use crate::github::readiness::{QueryTransport, Variables};
use crate::github::spend::{self, SpendWindow};
use crate::github::transport::{Connection, Fault, REQUEST_LIMIT, Transport};

pub const BUDGET_TIMER: &str = "github-budget";

const REQUESTS_PER_SECOND: f64 = 1.0;
const BURST: f64 = 60.0;

const CACHED_ANSWER_UNUSED_FOR: Duration = Duration::from_secs(60 * 60);

const MERGED_PULL_REQUEST_PAGES: usize = 3;

pub type LogFunc = Arc<dyn Fn(&str) + Send + Sync>;

pub fn git_https_authorization_header(token: &str) -> String {
    if token.is_empty() {
        return String::new();
    }
    let login = BASE64_STANDARD.encode(format!("x-access-token:{token}"));
    format!("Basic {login}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateLimit {
    pub resource: String,
    pub remaining: i64,
    pub reset_at: SystemTime,
}

#[derive(Default)]
struct Budgets {
    limits: HashMap<String, RateLimit>,
    spend: HashMap<String, SpendWindow>,
}

struct Cached {
    etag: HeaderValue,
    body: Arc<Vec<u8>>,
    last_used: SystemTime,
}

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Vec<u8>,
}

pub struct Client {
    host: String,
    pub(super) base_url: String,
    token: String,
    transport: Transport,
    logf: LogFunc,
    budgets: Mutex<Budgets>,
    pub(super) limiter: Mutex<Limiter>,
    stop_pacing: CancelCtx,
    /// The last answer to each path that GitHub gave an ETag.
    answers: Mutex<HashMap<String, Cached>>,
}

pub(super) fn resolve_api_url(host: &str, api_url: &str) -> String {
    if api_url.is_empty() {
        return map_host_to_api_url(host, "");
    }
    api_url.into()
}

/// A request that waits for its token. Dropped before it has one, it gives the token back.
struct Waiting<'a> {
    limiter: &'a Mutex<Limiter>,
    reservation: Option<Reservation>,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if let Some(reservation) = self.reservation.take() {
            let now = clock::process().now();
            self.limiter.lock().cancel(reservation, now);
        }
    }
}

impl Client {
    /// An empty address is the one of the host. When the first context ends, requests that wait for their turn fail.
    pub fn new(
        stop_pacing: &CancelCtx,
        logf: LogFunc,
        host: &str,
        api_url: &str,
        token: &str,
    ) -> Result<Client> {
        let base_url = resolve_api_url(host, api_url);
        if token.is_empty() {
            let message = "no GitHub token available";
            return Err(Error::caused(message, Cause::NoToken));
        }
        if token == "test-token" && base_url == "https://api.github.com" {
            return Err(Error::new(
                "refusing to use real GitHub API with test token - use a mock server URL",
            ));
        }
        Ok(Client {
            host: host.into(),
            base_url,
            token: token.into(),
            transport: Transport::from_env(),
            logf,
            budgets: Mutex::default(),
            limiter: Mutex::new(Limiter::new(REQUESTS_PER_SECOND, BURST)),
            stop_pacing: stop_pacing.clone(),
            answers: Mutex::default(),
        })
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub(super) fn serves(&self, base_url: &str, token: &str) -> bool {
        self.base_url == base_url && self.token == token
    }

    pub fn git_https_authorization_header(&self) -> String {
        git_https_authorization_header(&self.token)
    }

    async fn request(
        &self,
        ctx: &CancelCtx,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Vec<u8>> {
        let headers = HeaderMap::new();
        let sent = self.send(ctx, Connection::Pooled, method, path, body, headers);
        Ok(sent.await?.body)
    }

    /// Asks with the ETag of the last answer. An answer that did not change costs nothing of the account's limit.
    async fn conditional_get(&self, path: &str) -> Result<Arc<Vec<u8>>> {
        let cached = self.answers.lock().get(path).map(|cached| {
            let etag = cached.etag.clone();
            (etag, cached.body.clone())
        });
        let mut headers = HeaderMap::new();
        if let Some((etag, _)) = &cached {
            headers.insert(IF_NONE_MATCH, etag.clone());
        }
        let ctx = CancelCtx::background();
        let sent = self.send(&ctx, Connection::Pooled, Method::GET, path, None, headers);
        let reply = sent.await?;
        let (etag, body) = match (reply.status, cached) {
            (304, Some((etag, body))) => (Some(etag), body),
            _ => {
                let etag = reply.headers.get(ETAG).filter(|etag| !etag.is_empty());
                (etag.cloned(), Arc::new(reply.body))
            }
        };
        let now = clock::process().wall();
        let mut answers = self.answers.lock();
        answers.remove(path);
        if let Some(etag) = etag {
            let (body, last_used) = (body.clone(), now);
            let cached = Cached {
                etag,
                body,
                last_used,
            };
            answers.insert(path.into(), cached);
        }
        answers.retain(|_, cached| {
            let unused_for = now.duration_since(cached.last_used).unwrap_or_default();
            unused_for <= CACHED_ANSWER_UNUSED_FOR
        });
        Ok(body)
    }

    async fn send(
        &self,
        ctx: &CancelCtx,
        connection: Connection,
        method: Method,
        path: &str,
        body: Option<&Value>,
        mut headers: HeaderMap,
    ) -> Result<Reply, Fault> {
        self.await_budget(ctx).await?;
        let address = match Url::parse(path) {
            Ok(url) if url.is_abs() => path.to_string(),
            _ => format!("{}{path}", self.base_url),
        };
        let body = body.map(json).transpose();
        let body = body.map_err(|err| Error::new(format!("marshal body: {err}")))?;
        let bearer = HeaderValue::from_str(&format!("Bearer {}", self.token));
        let mut bearer = bearer.map_err(|_| {
            Error::new("request failed: net/http: invalid header field value for \"Authorization\"")
        })?;
        bearer.set_sensitive(true);
        headers.insert(AUTHORIZATION, bearer);
        headers.insert(
            ACCEPT,
            HeaderValue::from_static("application/vnd.github+json"),
        );
        headers.insert(
            HeaderName::from_static("x-github-api-version"),
            HeaderValue::from_static("2022-11-28"),
        );
        if body.is_some() {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        }
        let sent = self
            .transport
            .send(ctx, connection, &method, &address, &headers, body);
        let answered = sent.await?;
        let (status, headers) = (answered.status, answered.headers.clone());
        self.record_answer(&address, status, &headers);
        let body = answered.body(ctx).await?;
        let said = || String::from_utf8_lossy(&body);
        let spent = matches!(status, 403 | 429);
        if spent && header(&headers, "x-ratelimit-remaining") == "0" {
            let message = format!("GitHub rate limit exceeded: {}", said());
            return Err(Error::caused(message, Cause::RateLimited).into());
        }
        if status >= 400 {
            let message = format!("GitHub API error {status}: {}", said());
            return Err(Error::caused(message, Cause::Api(status)).into());
        }
        Ok(Reply {
            status,
            headers,
            body,
        })
    }

    async fn await_budget(&self, ctx: &CancelCtx) -> Result<()> {
        let clock = clock::process();
        let now = clock.now();
        let reservation = self.limiter.lock().reserve(now);
        let delay = reservation.delay_from(now);
        if delay.is_zero() {
            return Ok(());
        }
        let mut waiting = Waiting {
            limiter: &self.limiter,
            reservation: Some(reservation),
        };
        let mut budget = clock.new_timer(BUDGET_TIMER, delay);
        tokio::select! {
            biased;
            _ = budget.fired() => {
                waiting.reservation = None;
                Ok(())
            }
            _ = self.stop_pacing.done() => Err(Error::caused(
                "attn is stopping, so this GitHub request was not sent",
                Cause::Stopping,
            )),
            ended = ctx.done() => Err(Error::ended(ended).within(&format!(
                "waiting for attn's budget of {REQUESTS_PER_SECOND} GitHub requests per second, burst {BURST}"
            ))),
        }
    }

    fn record_answer(&self, address: &str, status: u16, headers: &HeaderMap) {
        let number = |name| header(headers, name).parse::<i64>().ok();
        let reset = number("x-ratelimit-reset");
        let resource = match header(headers, "x-ratelimit-resource") {
            "" => "core",
            resource => resource,
        };
        let path = Url::parse(address).map(|url| url.path).unwrap_or_default();
        let closed = {
            let mut budgets = self.budgets.lock();
            if let (Some(remaining), Some(reset)) = (number("x-ratelimit-remaining"), reset) {
                let limit = RateLimit {
                    resource: resource.into(),
                    remaining,
                    reset_at: spend::at(reset),
                };
                budgets.limits.insert(resource.into(), limit);
            }
            let window = budgets.spend.entry(resource.into()).or_default();
            let mut closed = None;
            if let Some(reset) = reset.filter(|reset| *reset > window.reset) {
                if window.reset != 0 {
                    closed = Some(std::mem::take(window).line(&self.host, resource));
                }
                window.reset = reset;
            }
            window.account_used = number("x-ratelimit-used").or(window.account_used);
            window.count(&String::from_utf8_lossy(&path), status);
            closed
        };
        if let Some(line) = closed {
            (self.logf)(&line);
        }
    }

    /// Until when to leave a resource alone, once little of its limit is left.
    pub fn rate_limited_until(&self, resource: &str) -> Option<SystemTime> {
        let limit = self.rate_limit(resource)?;
        let short = limit.remaining < 5 && clock::process().wall() < limit.reset_at;
        short.then_some(limit.reset_at)
    }

    pub fn rate_limit(&self, resource: &str) -> Option<RateLimit> {
        self.budgets.lock().limits.get(resource).cloned()
    }
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> &'a str {
    let value = headers.get(name).and_then(|value| value.to_str().ok());
    value.unwrap_or_default()
}

/// GitHub runs nothing of a document with several operations when it is not told which one, and attn never says. So the
/// first word tells whether a document can change something.
pub(super) fn only_reads(document: &str) -> bool {
    let document = document.trim_start();
    let named = document.strip_prefix("query");
    document.starts_with('{')
        || named.is_some_and(|rest| !rest.starts_with(|c: char| c == '_' || c.is_alphanumeric()))
}

impl QueryTransport for Client {
    /// Sends a query once more, on a new connection, when the other side had reset the kept one it was sent on.
    async fn graphql(
        &self,
        ctx: &CancelCtx,
        document: &str,
        variables: Variables,
    ) -> Result<Vec<u8>> {
        let (ctx, _guard) = ctx.with_timeout(REQUEST_LIMIT);
        let variables = Some(variables).filter(|variables| !variables.is_empty());
        let body = value!({"query": document, "variables": variables});
        let address = self.graphql_url();
        let post = |connection| {
            let headers = HeaderMap::new();
            self.send(
                &ctx,
                connection,
                Method::POST,
                &address,
                Some(&body),
                headers,
            )
        };
        let failed = match post(Connection::Pooled).await {
            Ok(reply) => return Ok(reply.body),
            Err(failed) => failed,
        };
        let again = failed.reset_when_reused && !self.transport.has_gateway();
        if again && ctx.err().is_none() && only_reads(document) {
            return Ok(post(Connection::Fresh).await?.body);
        }
        Err(failed.error)
    }
}

impl Client {
    pub(super) fn graphql_url(&self) -> String {
        let Ok(mut url) = Url::parse(&self.base_url) else {
            return format!("{}/graphql", self.base_url);
        };
        let path = &url.path[..];
        let (path, end) = match path.strip_suffix(b"/api/v3") {
            Some(path) => (path, "/api/graphql"),
            None => (path.strip_suffix(b"/").unwrap_or(path), "/graphql"),
        };
        url.path = [path, end.as_bytes()].concat();
        url.to_string()
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Named {
    login: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SearchItem {
    number: i64,
    title: String,
    html_url: String,
    draft: bool,
    repository_url: String,
    comments: i64,
    user: Named,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SearchResult {
    items: Vec<SearchItem>,
}

pub(super) fn repo_from_url(url: &str) -> String {
    let mut parts = url.rsplitn(4, '/');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(name), Some(owner), Some("repos"), Some(_))
            if !name.is_empty() && !owner.is_empty() =>
        {
            format!("{owner}/{name}")
        }
        _ => String::new(),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Search {
    Authored,
    ReviewRequested,
    ReviewedByMe,
}

impl Search {
    fn terms(self) -> &'static str {
        match self {
            Search::Authored => "is:pr is:open author:@me",
            Search::ReviewRequested => "is:pr is:open review-requested:@me",
            Search::ReviewedByMe => "is:pr is:open reviewed-by:@me",
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrDetails {
    pub mergeable: Option<bool>,
    pub mergeable_state: String,
    pub ci_status: String,
    pub review_status: String,
    pub head_sha: String,
    pub head_branch: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PullRequestSnapshot {
    pub number: i64,
    pub url: String,
    pub title: String,
    pub body: String,
    pub author: String,
    pub draft: bool,
    pub state: String,
    pub merged: bool,
    pub mergeable: Option<bool>,
    pub mergeable_state: String,
    pub head_sha: String,
    pub head_ref: String,
    pub head_repository: String,
    pub base_sha: String,
    pub base_ref: String,
    pub base_repository: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergedPullRequest {
    pub number: i64,
    pub url: String,
    pub head_ref: String,
    pub head_sha: String,
    pub base_ref: String,
    pub merged_at: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Repository {
    full_name: String,
    private: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Side {
    sha: String,
    #[serde(rename = "ref")]
    name: String,
    repo: Repository,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PullRequest {
    number: i64,
    html_url: String,
    title: String,
    body: String,
    draft: bool,
    state: String,
    merged: bool,
    merged_at: String,
    mergeable: Option<bool>,
    mergeable_state: String,
    user: Named,
    head: Side,
    base: Side,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Review {
    state: String,
}

pub fn ci_status_from_mergeable_state(mergeable_state: &str) -> &'static str {
    match mergeable_state {
        "clean" => "success",
        "blocked" | "unstable" => "pending",
        "dirty" => "failure",
        _ => "none",
    }
}

fn review_status(reviews: &[Review]) -> &'static str {
    let any = |state| reviews.iter().any(|review| review.state == state);
    if reviews.is_empty() {
        "none"
    } else if any("CHANGES_REQUESTED") {
        "changes_requested"
    } else if any("APPROVED") {
        "approved"
    } else {
        "pending"
    }
}

impl Client {
    async fn search(&self, search: Search) -> Result<Vec<PR>> {
        let terms = query_escape(search.terms());
        let path = format!("/search/issues?q={terms}&per_page=50");
        let ctx = CancelCtx::background();
        let body = self.request(&ctx, Method::GET, &path, None).await?;
        let found: SearchResult =
            answer::parse(&body).map_err(|err| err.within("parse response"))?;
        let authored = search == Search::Authored;
        let found = found.items.into_iter().filter(|item| !item.draft);
        let found = found.map(|item| {
            let repo = repo_from_url(&item.repository_url);
            PR {
                id: format_pr_id(&self.host, &repo, item.number),
                host: self.host.clone(),
                repo,
                number: item.number,
                title: item.title,
                url: item.html_url,
                author: item.user.login,
                role: if authored {
                    attn_protocol::PRRole::Author
                } else {
                    attn_protocol::PRRole::Reviewer
                },
                state: "waiting".into(),
                reason: if authored { "" } else { "review_needed" }.into(),
                comment_count: Some(item.comments),
                approved_by_me: search == Search::ReviewedByMe,
                ..PR::default()
            }
        });
        Ok(found.collect())
    }

    pub async fn search_authored_prs(&self) -> Result<Vec<PR>> {
        self.search(Search::Authored).await
    }

    pub async fn search_review_requested_prs(&self) -> Result<Vec<PR>> {
        self.search(Search::ReviewRequested).await
    }

    pub async fn search_reviewed_by_me_prs(&self) -> Result<Vec<PR>> {
        self.search(Search::ReviewedByMe).await
    }

    /// The open pull requests of the user, each once, in the order GitHub lists them.
    pub async fn fetch_all(&self) -> Result<Vec<PR>> {
        let authored = self.search(Search::Authored).await;
        let authored = authored.map_err(|err| err.within("fetch authored"))?;
        let requested = self.search(Search::ReviewRequested).await;
        let requested = requested.map_err(|err| err.within("fetch review requests"))?;
        let reviewed = self.search(Search::ReviewedByMe).await;
        let (mut all, mut at) = (Vec::new(), HashMap::new());
        for pr in authored {
            match at.get(&pr.id) {
                Some(index) => all[*index] = pr,
                None => {
                    at.insert(pr.id.clone(), all.len());
                    all.push(pr);
                }
            }
        }
        for pr in requested.into_iter().chain(reviewed.unwrap_or_default()) {
            match at.get(&pr.id) {
                Some(index) => all[*index].comment_count = pr.comment_count,
                None => {
                    at.insert(pr.id.clone(), all.len());
                    all.push(pr);
                }
            }
        }
        if let Err(err) = self.set_merge_queue_entries(&mut all).await {
            let host = &self.host;
            (self.logf)(&format!("merge queue entries unavailable on {host}: {err}"));
        }
        Ok(all)
    }

    /// Fails with Cause::NotOnGitHub when GitHub does not know the pull request.
    pub async fn fetch_pull_request_snapshot(
        &self,
        repo: &str,
        number: i64,
    ) -> Result<PullRequestSnapshot> {
        let context = "fetch pull request snapshot";
        let body = self
            .conditional_get(&format!("/repos/{repo}/pulls/{number}"))
            .await;
        let body = body.map_err(|err| match err.cause() {
            Cause::Api(404) => {
                let message = format!("{context}: GitHub cannot find it: {err}");
                Error::caused(message, Cause::NotOnGitHub)
            }
            _ => err.within(context),
        })?;
        let pr: PullRequest =
            answer::parse(&body).map_err(|err| err.within("parse pull request snapshot"))?;
        Ok(PullRequestSnapshot {
            number: pr.number,
            url: pr.html_url,
            title: pr.title,
            body: pr.body,
            author: pr.user.login,
            draft: pr.draft,
            state: pr.state,
            merged: pr.merged,
            mergeable: pr.mergeable,
            mergeable_state: pr.mergeable_state,
            head_sha: pr.head.sha,
            head_ref: pr.head.name,
            head_repository: pr.head.repo.full_name,
            base_sha: pr.base.sha,
            base_ref: pr.base.name,
            base_repository: pr.base.repo.full_name,
        })
    }

    pub async fn repo_visibility(&self, repo: &str) -> Result<&'static str> {
        let (ctx, path) = (CancelCtx::background(), format!("/repos/{repo}"));
        let body = self.request(&ctx, Method::GET, &path, None).await;
        let body = body.map_err(|err| err.within("fetch repo visibility"))?;
        let repo: Repository =
            answer::parse(&body).map_err(|err| err.within("parse repo visibility"))?;
        Ok(if repo.private { "private" } else { "public" })
    }

    pub async fn fetch_pr_details(&self, repo: &str, number: i64) -> Result<PrDetails> {
        let body = self
            .conditional_get(&format!("/repos/{repo}/pulls/{number}"))
            .await;
        let body = body.map_err(|err| err.within("fetch PR"))?;
        let pr: PullRequest = answer::parse(&body).map_err(|err| err.within("parse PR"))?;
        let review_status = self.fetch_pull_request_review_status(repo, number).await;
        let review_status = review_status.map_err(|err| err.within("fetch reviews"))?;
        Ok(PrDetails {
            ci_status: ci_status_from_mergeable_state(&pr.mergeable_state).into(),
            mergeable: pr.mergeable,
            mergeable_state: pr.mergeable_state,
            review_status: review_status.into(),
            head_sha: pr.head.sha,
            head_branch: pr.head.name,
        })
    }

    pub async fn fetch_pull_request_review_status(
        &self,
        repo: &str,
        number: i64,
    ) -> Result<&'static str> {
        let path = format!("/repos/{repo}/pulls/{number}/reviews");
        let body = self.conditional_get(&path).await;
        let body = body.map_err(|err| err.within("fetch PR reviews"))?;
        let reviews: Vec<Review> =
            answer::parse(&body).map_err(|err| err.within("parse PR reviews"))?;
        Ok(review_status(&reviews))
    }

    pub async fn approve_pr(&self, repo: &str, number: i64) -> Result<()> {
        let path = format!("/repos/{repo}/pulls/{number}/reviews");
        let (ctx, body) = (CancelCtx::background(), value!({"event": "APPROVE"}));
        let approved = self.request(&ctx, Method::POST, &path, Some(&body)).await;
        approved.map(|_| ()).map_err(|err| err.within("approve PR"))
    }

    pub async fn merge_pr(&self, repo: &str, number: i64, method: &str) -> Result<()> {
        if !["squash", "merge", "rebase"].contains(&method) {
            return Err(Error::new(format!(
                "invalid merge method {}, must be squash, merge, or rebase",
                attn_rt::golang::quote(method)
            )));
        }
        let path = format!("/repos/{repo}/pulls/{number}/merge");
        let (ctx, body) = (CancelCtx::background(), value!({"merge_method": method}));
        let merged = self.request(&ctx, Method::PUT, &path, Some(&body)).await;
        merged.map(|_| ()).map_err(|err| err.within("merge PR"))
    }

    /// The last merged ones: at most three pages of a hundred closed pull requests are read.
    pub async fn list_merged_pull_requests(
        &self,
        ctx: &CancelCtx,
        repo: &str,
    ) -> Result<Vec<MergedPullRequest>> {
        let mut merged = Vec::new();
        for page in 1..=MERGED_PULL_REQUEST_PAGES {
            let path = format!(
                "/repos/{repo}/pulls?state=closed&sort=updated&direction=desc&per_page=100&page={page}"
            );
            let body = self.request(ctx, Method::GET, &path, None).await;
            let body = body.map_err(|err| err.within("list merged pull requests"))?;
            let closed: Vec<PullRequest> =
                answer::parse(&body).map_err(|err| err.within("parse merged pull requests"))?;
            let last = closed.len() < 100;
            let closed = closed.into_iter().filter(|pr| !pr.merged_at.is_empty());
            merged.extend(closed.map(|pr| MergedPullRequest {
                number: pr.number,
                url: pr.html_url,
                head_ref: pr.head.name,
                head_sha: pr.head.sha,
                base_ref: pr.base.name,
                merged_at: pr.merged_at,
            }));
            if last {
                break;
            }
        }
        Ok(merged)
    }
}
