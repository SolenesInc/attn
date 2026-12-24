//! What GitHub says of one pull request: its state, and what people wrote on it.

use std::collections::BTreeMap;
use std::time::SystemTime;

use attn_rt::CancelCtx;
use attn_rt::golang::quote;
use attn_rt::golang::text::{equal_fold, to_lower};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::Result;
use crate::error::{Cause, Error};
use crate::github::answer;
use crate::github::client::Client;
use crate::prreadiness::{
    CODEX_ACTOR, Check, FeedbackItem, Observation, ReviewOpinion, ThreadState, go_time,
};

pub type Variables = Map<String, Value>;

/// Sends one GraphQL document, and returns the answer as it came.
pub trait QueryTransport: Sync {
    fn graphql(
        &self,
        ctx: &CancelCtx,
        document: &str,
        variables: Variables,
    ) -> impl Future<Output = Result<Vec<u8>>> + Send;
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct PageInfo {
    has_next_page: bool,
    end_cursor: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Actor {
    #[serde(rename = "__typename")]
    type_name: String,
    login: String,
    slug: String,
}

impl Actor {
    fn canonical(&self) -> String {
        let login = match self.login.trim() {
            "" => self.slug.trim(),
            login => login,
        };
        if self.type_name == "Bot" && !to_lower(login).ends_with("[bot]") {
            return format!("{login}[bot]");
        }
        login.into()
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Reaction {
    content: String,
    user: Actor,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Review {
    id: String,
    state: String,
    body_text: String,
    #[serde(with = "go_time")]
    submitted_at: Option<SystemTime>,
    author: Actor,
    viewer_did_author: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ReviewRequest {
    requested_reviewer: Actor,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct CheckContext {
    #[serde(rename = "__typename")]
    type_name: String,
    id: String,
    name: String,
    context: String,
    status: String,
    conclusion: String,
    state: String,
    details_url: String,
    target_url: String,
}

#[derive(Default, Deserialize)]
#[serde(
    default,
    rename_all = "camelCase",
    bound(deserialize = "T: Default + Deserialize<'de>")
)]
struct Connection<T> {
    nodes: Vec<T>,
    page_info: PageInfo,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Rollup {
    contexts: Connection<CheckContext>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Commit {
    status_check_rollup: Option<Rollup>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CommitNode {
    commit: Commit,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Commits {
    nodes: Vec<CommitNode>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct ReadinessPage {
    number: i64,
    url: String,
    title: String,
    viewer_did_author: bool,
    state: String,
    is_draft: bool,
    merged: bool,
    head_ref_oid: String,
    head_ref_name: String,
    merge_state_status: String,
    review_decision: String,
    reactions: Connection<Reaction>,
    latest_opinionated_reviews: Connection<Review>,
    reviews: Connection<Review>,
    review_requests: Connection<ReviewRequest>,
    commits: Commits,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Comment {
    id: String,
    body_text: String,
    #[serde(with = "go_time")]
    created_at: Option<SystemTime>,
    path: String,
    line: Option<i64>,
    original_line: Option<i64>,
    author: Actor,
    viewer_did_author: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Thread {
    id: String,
    is_resolved: bool,
    comments: Connection<Comment>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct FeedbackPage {
    comments: Connection<Comment>,
    reviews: Connection<Review>,
    review_threads: Connection<Thread>,
}

const READINESS: &str = r#"
query PullRequestReadiness($owner:String!,$name:String!,$number:Int!){
  repository(owner:$owner,name:$name){pullRequest(number:$number){
    number url title viewerDidAuthor state isDraft merged headRefOid headRefName mergeStateStatus reviewDecision
    reactions(first:100){nodes{id content user{__typename login}} pageInfo{hasNextPage endCursor}}
	latestOpinionatedReviews(first:100){nodes{id state bodyText submittedAt author{__typename login}} pageInfo{hasNextPage endCursor}}
	reviews(first:100){nodes{id state bodyText submittedAt author{__typename login}} pageInfo{hasNextPage endCursor}}
	reviewRequests(first:100){nodes{requestedReviewer{__typename ... on Bot{login} ... on User{login} ... on Mannequin{login} ... on Team{slug}}} pageInfo{hasNextPage endCursor}}
    commits(last:1){nodes{commit{statusCheckRollup{contexts(first:100){
      nodes{__typename ... on CheckRun{id name status conclusion detailsUrl} ... on StatusContext{id context state targetUrl}}
      pageInfo{hasNextPage endCursor}
    }}}}}
  }}
}"#;

const REACTION_PAGE: &str = r#"
query PullRequestReactions($owner:String!,$name:String!,$number:Int!,$cursor:String!){
  repository(owner:$owner,name:$name){pullRequest(number:$number){
    headRefOid
    reactions(first:100,after:$cursor){nodes{id content user{__typename login}} pageInfo{hasNextPage endCursor}}
  }}
}"#;

const OPINION_PAGE: &str = r#"
query PullRequestOpinions($owner:String!,$name:String!,$number:Int!,$cursor:String!){
  repository(owner:$owner,name:$name){pullRequest(number:$number){
    headRefOid
    latestOpinionatedReviews(first:100,after:$cursor){nodes{id state bodyText submittedAt author{__typename login}} pageInfo{hasNextPage endCursor}}
  }}
}"#;

const REVIEW_PAGE: &str = r#"
query PullRequestReviews($owner:String!,$name:String!,$number:Int!,$cursor:String!){
  repository(owner:$owner,name:$name){pullRequest(number:$number){
    headRefOid
    reviews(first:100,after:$cursor){nodes{id state bodyText submittedAt author{__typename login}} pageInfo{hasNextPage endCursor}}
  }}
}"#;

const REVIEW_REQUEST_PAGE: &str = r#"
query PullRequestReviewRequests($owner:String!,$name:String!,$number:Int!,$cursor:String!){
  repository(owner:$owner,name:$name){pullRequest(number:$number){
    headRefOid
    reviewRequests(first:100,after:$cursor){nodes{requestedReviewer{__typename ... on Bot{login} ... on User{login} ... on Mannequin{login} ... on Team{slug}}} pageInfo{hasNextPage endCursor}}
  }}
}"#;

const CHECK_PAGE: &str = r#"
query PullRequestChecks($owner:String!,$name:String!,$number:Int!,$cursor:String!){
  repository(owner:$owner,name:$name){pullRequest(number:$number){headRefOid commits(last:1){nodes{commit{statusCheckRollup{
    contexts(first:100,after:$cursor){
      nodes{__typename ... on CheckRun{id name status conclusion detailsUrl} ... on StatusContext{id context state targetUrl}}
      pageInfo{hasNextPage endCursor}
    }
  }}}}}}
}"#;

const FEEDBACK: &str = r#"
query PullRequestFeedback($owner:String!,$name:String!,$number:Int!){
  repository(owner:$owner,name:$name){pullRequest(number:$number){
    comments(first:100){nodes{id bodyText createdAt author{__typename login} viewerDidAuthor} pageInfo{hasNextPage endCursor}}
    reviews(first:100){nodes{id state bodyText submittedAt author{__typename login} viewerDidAuthor} pageInfo{hasNextPage endCursor}}
    reviewThreads(first:100){nodes{id isResolved comments(first:100){
      nodes{id bodyText createdAt path line originalLine author{__typename login} viewerDidAuthor}
      pageInfo{hasNextPage endCursor}
    }} pageInfo{hasNextPage endCursor}}
  }}
}"#;

const REVIEW_BODY_PAGE: &str = r#"
query PullRequestReviewBodies($owner:String!,$name:String!,$number:Int!,$cursor:String!){
  repository(owner:$owner,name:$name){pullRequest(number:$number){
    reviews(first:100,after:$cursor){nodes{id state bodyText submittedAt author{__typename login} viewerDidAuthor} pageInfo{hasNextPage endCursor}}
  }}
}"#;

const COMMENT_PAGE: &str = r#"
query PullRequestComments($owner:String!,$name:String!,$number:Int!,$cursor:String!){
  repository(owner:$owner,name:$name){pullRequest(number:$number){
    comments(first:100,after:$cursor){nodes{id bodyText createdAt author{__typename login} viewerDidAuthor} pageInfo{hasNextPage endCursor}}
  }}
}"#;

const THREAD_PAGE: &str = r#"
query PullRequestThreads($owner:String!,$name:String!,$number:Int!,$cursor:String!){
  repository(owner:$owner,name:$name){pullRequest(number:$number){
    reviewThreads(first:100,after:$cursor){nodes{id isResolved comments(first:100){
      nodes{id bodyText createdAt path line originalLine author{__typename login} viewerDidAuthor}
      pageInfo{hasNextPage endCursor}
    }} pageInfo{hasNextPage endCursor}}
  }}
}"#;

const THREAD_COMMENT_PAGE: &str = r#"
query PullRequestThreadComments($id:ID!,$cursor:String!){
  node(id:$id){... on PullRequestReviewThread{comments(first:100,after:$cursor){
    nodes{id bodyText createdAt path line originalLine author{__typename login} viewerDidAuthor}
    pageInfo{hasNextPage endCursor}
  }}}
}"#;

#[derive(Default, Deserialize)]
#[serde(default)]
struct GraphQlError {
    #[serde(rename = "type")]
    kind: String,
    path: Vec<Value>,
    message: String,
}

impl GraphQlError {
    fn not_on_github(&self) -> bool {
        let path: Vec<Option<&str>> = self.path.iter().map(Value::as_str).collect();
        self.kind == "NOT_FOUND"
            && matches!(
                path[..],
                [Some("repository")] | [Some("repository"), Some("pullRequest")]
            )
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Payload<D> {
    data: D,
    errors: Vec<GraphQlError>,
}

#[derive(Deserialize)]
#[serde(
    default,
    rename_all = "camelCase",
    bound(deserialize = "P: Deserialize<'de>")
)]
struct Repository<P> {
    pull_request: Option<P>,
}

impl<P> Default for Repository<P> {
    fn default() -> Repository<P> {
        Repository { pull_request: None }
    }
}

#[derive(Deserialize)]
#[serde(default, bound(deserialize = "P: Deserialize<'de>"))]
struct InRepository<P> {
    repository: Repository<P>,
}

impl<P> Default for InRepository<P> {
    fn default() -> InRepository<P> {
        InRepository {
            repository: Repository::default(),
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct InNode {
    node: Option<Thread>,
}

/// One of the two readings of a pull request, each with its own words for what went wrong.
trait Page: DeserializeOwned + Default + Send {
    const MISSING: &str;

    fn unreadable(err: Error) -> Error;
    fn refused(err: GraphQlError) -> Error;
    /// The commit that every page of a reading must speak of.
    fn head(&self) -> &str;
}

impl Page for ReadinessPage {
    const MISSING: &str = "GitHub returned no pull request";

    fn unreadable(err: Error) -> Error {
        err.within("parse pull request readiness")
    }

    fn refused(err: GraphQlError) -> Error {
        if err.not_on_github() {
            let message = format!("GitHub cannot find it: {}", err.message);
            return Error::caused(message, Cause::NotOnGitHub);
        }
        Error::new(err.message)
    }

    fn head(&self) -> &str {
        &self.head_ref_oid
    }
}

impl Page for FeedbackPage {
    const MISSING: &str = "GitHub returned no pull request feedback";

    fn unreadable(err: Error) -> Error {
        err
    }

    fn refused(err: GraphQlError) -> Error {
        Error::new(err.message)
    }

    fn head(&self) -> &str {
        ""
    }
}

struct Reading<'a, T> {
    ctx: &'a CancelCtx,
    transport: &'a T,
    owner: &'a str,
    name: &'a str,
    number: i64,
}

fn split_repository(repo: &str) -> Result<(&str, &str)> {
    let mut parts = repo.trim_matches('/').split('/');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(owner), Some(name), None) if !owner.is_empty() && !name.is_empty() => {
            Ok((owner, name))
        }
        _ => {
            let repo = quote(repo);
            Err(Error::new(format!("repository {repo} must be owner/name")))
        }
    }
}

impl<T: QueryTransport> Reading<'_, T> {
    async fn page<P: Page>(&self, document: &str, cursor: Option<&str>) -> Result<P> {
        let mut variables = Variables::new();
        variables.insert("owner".into(), self.owner.into());
        variables.insert("name".into(), self.name.into());
        variables.insert("number".into(), self.number.into());
        if let Some(cursor) = cursor {
            variables.insert("cursor".into(), cursor.into());
        }
        let body = self.transport.graphql(self.ctx, document, variables);
        let payload = answer::parse::<Payload<InRepository<P>>>(&body.await?);
        let payload = payload.map_err(P::unreadable)?;
        if let Some(err) = payload.errors.into_iter().next() {
            return Err(P::refused(err));
        }
        let page = payload.data.repository.pull_request;
        page.ok_or_else(|| Error::new(P::MISSING))
    }

    /// Reads the pages after the first one, which came with the pull request.
    async fn rest<P: Page, N: Send>(
        &self,
        (document, what): (&str, &str),
        head: &str,
        list: &mut Connection<N>,
        pick: fn(P) -> Option<Connection<N>>,
    ) -> Result<()> {
        let within = |err: Error| err.within(&format!("fetch pull request {what}"));
        while list.page_info.has_next_page {
            if list.page_info.end_cursor.is_empty() {
                return Err(within(Error::new("GitHub pagination has no end cursor")));
            }
            let page = self.page::<P>(document, Some(&list.page_info.end_cursor));
            let page = page.await.map_err(within)?;
            if page.head() != head {
                let changed = "pull request head changed while reading readiness";
                return Err(within(Error::caused(changed, Cause::HeadChanged)));
            }
            let Some(next) = pick(page) else {
                return Err(Error::new("GitHub returned no check page"));
            };
            list.nodes.extend(next.nodes);
            list.page_info = next.page_info;
        }
        Ok(())
    }

    async fn rest_of_thread(&self, thread: &mut Thread) -> Result<()> {
        let list = &mut thread.comments;
        while list.page_info.has_next_page {
            if list.page_info.end_cursor.is_empty() {
                return Err(Error::new("GitHub thread pagination has no end cursor"));
            }
            let mut variables = Variables::new();
            variables.insert("id".into(), thread.id.clone().into());
            let cursor = std::mem::take(&mut list.page_info.end_cursor);
            variables.insert("cursor".into(), cursor.into());
            let sent = self
                .transport
                .graphql(self.ctx, THREAD_COMMENT_PAGE, variables);
            let body = sent.await;
            let body = body.map_err(|err| err.within("fetch pull request thread comments"))?;
            let payload: Payload<InNode> = answer::parse(&body)?;
            if let Some(err) = payload.errors.into_iter().next() {
                return Err(Error::new(err.message));
            }
            let Some(next) = payload.data.node else {
                return Err(Error::new("GitHub returned no review thread"));
            };
            list.nodes.extend(next.comments.nodes);
            list.page_info = next.comments.page_info;
        }
        Ok(())
    }
}

/// Fails with Cause::NotOnGitHub when GitHub does not know the pull request, and with Cause::HeadChanged when a push came
/// between two pages.
pub async fn fetch_pull_request_readiness(
    ctx: &CancelCtx,
    transport: &impl QueryTransport,
    repo: &str,
    number: i64,
) -> Result<Observation> {
    let (owner, name) = split_repository(repo)?;
    let reading = Reading {
        ctx,
        transport,
        owner,
        name,
        number,
    };
    let mut pr: ReadinessPage = reading.page(READINESS, None).await?;
    let head = pr.head_ref_oid.clone();
    let (asked, list) = ((REACTION_PAGE, "reactions"), &mut pr.reactions);
    let pick = |page: ReadinessPage| Some(page.reactions);
    reading.rest(asked, &head, list, pick).await?;
    let (asked, list) = (
        (OPINION_PAGE, "opinions"),
        &mut pr.latest_opinionated_reviews,
    );
    let pick = |page: ReadinessPage| Some(page.latest_opinionated_reviews);
    reading.rest(asked, &head, list, pick).await?;
    let (asked, list) = ((REVIEW_PAGE, "review history"), &mut pr.reviews);
    let pick = |page: ReadinessPage| Some(page.reviews);
    reading.rest(asked, &head, list, pick).await?;
    let (asked, list) = (
        (REVIEW_REQUEST_PAGE, "review requests"),
        &mut pr.review_requests,
    );
    let pick = |page: ReadinessPage| Some(page.review_requests);
    reading.rest(asked, &head, list, pick).await?;
    let mut contexts = check_contexts(std::mem::take(&mut pr.commits));
    if let Some(contexts) = &mut contexts {
        let pick = |page: ReadinessPage| check_contexts(page.commits);
        let asked = (CHECK_PAGE, "checks");
        reading.rest(asked, &head, contexts, pick).await?;
    }
    let contexts = contexts.map(|contexts| contexts.nodes);
    Ok(observation(pr, contexts.unwrap_or_default()))
}

fn check_contexts(commits: Commits) -> Option<Connection<CheckContext>> {
    let last = commits.nodes.into_iter().next()?;
    Some(last.commit.status_check_rollup?.contexts)
}

fn observation(pr: ReadinessPage, contexts: Vec<CheckContext>) -> Observation {
    let codex = |content: &str| {
        let mut reactions = pr.reactions.nodes.iter();
        reactions.any(|reaction| {
            reaction.user.canonical() == CODEX_ACTOR && reaction.content.to_uppercase() == content
        })
    };
    let opinions = &pr.latest_opinionated_reviews.nodes;
    let actors = opinions.iter().map(|review| review.author.canonical());
    let actors = actors.filter(|actor| !actor.is_empty());
    let actors: BTreeMap<String, String> = actors.map(|actor| (to_lower(&actor), actor)).collect();
    let opinion = |actor: &String| review_opinion(opinions, &pr.reviews.nodes, actor);
    let requests = pr.review_requests.nodes.iter();
    let requested = requests.map(|request| request.requested_reviewer.canonical());
    let mut requested: Vec<String> = requested.filter(|actor| !actor.is_empty()).collect();
    requested.sort();
    let mut checks: Vec<Check> = contexts.into_iter().map(check).collect();
    checks.sort_by(|a, b| a.name.cmp(&b.name));
    Observation {
        codex_thumbs_up: codex("THUMBS_UP"),
        codex_eyes: codex("EYES"),
        review_opinions: actors.values().map(opinion).collect(),
        requested_reviewers: requested,
        checks,
        number: pr.number,
        url: pr.url,
        title: pr.title,
        viewer_authored: pr.viewer_did_author,
        state: to_lower(&pr.state),
        draft: pr.is_draft,
        merged: pr.merged,
        head_sha: pr.head_ref_oid,
        head_ref: pr.head_ref_name,
        merge_state_status: pr.merge_state_status.to_uppercase(),
        review_decision: pr.review_decision.to_uppercase(),
        ..Observation::default()
    }
}

fn check(context: CheckContext) -> Check {
    if context.type_name == "CheckRun" {
        return Check {
            id: context.id,
            name: format!("check:{}", context.name),
            state: check_run_state(&context.status, &context.conclusion).into(),
            url: context.details_url,
        };
    }
    let state = match &context.state.to_uppercase()[..] {
        "SUCCESS" => "success",
        "FAILURE" | "ERROR" => "failure",
        _ => "pending",
    };
    Check {
        id: context.id,
        name: format!("status:{}", context.context),
        state: state.into(),
        url: context.target_url,
    }
}

fn check_run_state(status: &str, conclusion: &str) -> &'static str {
    if !equal_fold(status, "COMPLETED") {
        return "pending";
    }
    match &conclusion.to_uppercase()[..] {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" => "success",
        "FAILURE" | "CANCELLED" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" | "STALE" => {
            "failure"
        }
        _ => "pending",
    }
}

/// The opinion that GitHub lists, unless the history says that another one replaced it.
fn review_opinion(current: &[Review], history: &[Review], reviewer: &str) -> ReviewOpinion {
    let by_reviewer = |review: &&Review| equal_fold(&review.author.canonical(), reviewer);
    let mut candidates = current.iter().filter(by_reviewer);
    let (candidate, second) = (candidates.next(), candidates.next());
    let Some(candidate) = candidate.filter(|_| second.is_none()) else {
        return ReviewOpinion {
            actor: reviewer.into(),
            state: if second.is_some() { "UNKNOWN" } else { "" }.into(),
            body: String::new(),
        };
    };
    let replaced = history.iter().filter(by_reviewer).find_map(|review| {
        let state = review.state.to_uppercase();
        let is_opinion = matches!(&state[..], "APPROVED" | "CHANGES_REQUESTED" | "DISMISSED");
        if review.id == candidate.id || !is_opinion {
            return None;
        }
        let known = review.submitted_at.is_some() && review.submitted_at != candidate.submitted_at;
        match (known, review.submitted_at > candidate.submitted_at) {
            (false, _) => Some("UNKNOWN"),
            (true, false) => None,
            (true, true) if state == "DISMISSED" => Some("DISMISSED"),
            (true, true) => Some("UNKNOWN"),
        }
    });
    ReviewOpinion {
        actor: candidate.author.canonical(),
        state: replaced.map_or_else(|| candidate.state.to_uppercase(), str::to_string),
        body: candidate.body_text.clone(),
    }
}

/// What people wrote on the pull request, the oldest first, and its review threads.
pub async fn fetch_pull_request_feedback(
    ctx: &CancelCtx,
    transport: &impl QueryTransport,
    repo: &str,
    number: i64,
) -> Result<(Vec<FeedbackItem>, Vec<ThreadState>)> {
    let (owner, name) = split_repository(repo)?;
    let reading = Reading {
        ctx,
        transport,
        owner,
        name,
        number,
    };
    let mut pr: FeedbackPage = reading.page(FEEDBACK, None).await?;
    let (asked, list) = ((COMMENT_PAGE, "comments"), &mut pr.comments);
    let pick = |page: FeedbackPage| Some(page.comments);
    reading.rest(asked, "", list, pick).await?;
    let (asked, list) = ((REVIEW_BODY_PAGE, "review bodies"), &mut pr.reviews);
    let pick = |page: FeedbackPage| Some(page.reviews);
    reading.rest(asked, "", list, pick).await?;
    let (asked, list) = ((THREAD_PAGE, "threads"), &mut pr.review_threads);
    let pick = |page: FeedbackPage| Some(page.review_threads);
    reading.rest(asked, "", list, pick).await?;
    for thread in &mut pr.review_threads.nodes {
        reading.rest_of_thread(thread).await?;
    }
    let mut threads: Vec<ThreadState> = pr.review_threads.nodes.iter().map(thread_state).collect();
    threads.sort_by(|a, b| a.id.cmp(&b.id));
    Ok((feedback(pr), threads))
}

impl Client {
    pub async fn fetch_pull_request_readiness(
        &self,
        ctx: &CancelCtx,
        repo: &str,
        number: i64,
    ) -> Result<Observation> {
        fetch_pull_request_readiness(ctx, self, repo, number).await
    }

    pub async fn fetch_pull_request_feedback(
        &self,
        ctx: &CancelCtx,
        repo: &str,
        number: i64,
    ) -> Result<(Vec<FeedbackItem>, Vec<ThreadState>)> {
        fetch_pull_request_feedback(ctx, self, repo, number).await
    }
}

impl Comment {
    fn location(&self) -> String {
        match (&self.path[..], self.line.or(self.original_line)) {
            ("", _) => String::new(),
            (path, None) => path.into(),
            (path, Some(line)) => format!("{path}:{line}"),
        }
    }

    fn into_item(self, kind: &str) -> FeedbackItem {
        FeedbackItem {
            kind: kind.into(),
            author: self.author.canonical(),
            by_viewer: self.viewer_did_author,
            location: self.location(),
            id: self.id,
            body: self.body_text,
            created_at: self.created_at,
        }
    }
}

fn feedback(pr: FeedbackPage) -> Vec<FeedbackItem> {
    let comments = pr.comments.nodes.into_iter();
    let mut items: Vec<FeedbackItem> = comments
        .map(|comment| comment.into_item("comment"))
        .collect();
    let reviews = pr.reviews.nodes.into_iter();
    let reviews = reviews.filter(|review| !review.body_text.trim().is_empty());
    items.extend(reviews.map(|review| FeedbackItem {
        kind: "review".into(),
        author: review.author.canonical(),
        by_viewer: review.viewer_did_author,
        id: review.id,
        body: review.body_text,
        location: String::new(),
        created_at: review.submitted_at,
    }));
    for thread in pr.review_threads.nodes {
        let comments = thread.comments.nodes.into_iter().enumerate();
        items.extend(comments.map(|(at, comment)| {
            comment.into_item(if at == 0 { "inline_comment" } else { "reply" })
        }));
    }
    items.sort_by(|a, b| (a.created_at, &a.id).cmp(&(b.created_at, &b.id)));
    items
}

fn thread_state(thread: &Thread) -> ThreadState {
    let mut state = ThreadState {
        id: thread.id.clone(),
        resolved: thread.is_resolved,
        ..ThreadState::default()
    };
    if let Some(first) = thread.comments.nodes.first() {
        state.author = first.author.canonical();
        state.by_viewer = first.viewer_did_author;
        state.body = first.body_text.clone();
        state.location = first.location();
    }
    state
}
