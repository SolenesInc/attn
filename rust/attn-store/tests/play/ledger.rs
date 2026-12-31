use attn_foundation::who::{Actor, Address, or_nobody};
use attn_protocol::ProfileID;
use attn_store::{
    Result, SessionClose, SessionDirectoryUse, SessionLedgerPage, SessionLedgerQuery,
    SessionLedgerScope, SessionPullRequestRecord, SessionPullRequestStatus, Store,
};
use serde_json::{Value, json};

use super::{Given, time, told};

fn part(given: &Value, name: &str) -> String {
    given[name].as_str().unwrap_or_default().into()
}

/// Go's variadic name of a fact.
fn optional_text(given: &mut Given<'_>) -> String {
    let next = given.0.next().and_then(Value::as_str);
    next.unwrap_or_default().into()
}

fn number(given: &Value, name: &str) -> i64 {
    given[name].as_i64().unwrap_or_default()
}

fn given_close(given: &Value) -> SessionClose {
    SessionClose {
        by: or_nobody(given["By"].as_str(), Actor::parse).unwrap(),
        reason: part(given, "Reason"),
        fallback_label: part(given, "FallbackLabel"),
        bot_removed: part(given, "BotRemoved"),
        ..SessionClose::default()
    }
}

pub fn given_query(given: &Value) -> SessionLedgerQuery {
    let at = |name| attn_rt::golang::parse_rfc3339(&part(given, name));
    SessionLedgerQuery {
        scope: match given["Scope"].as_str() {
            Some("closed") => SessionLedgerScope::Closed,
            Some("all") => SessionLedgerScope::All,
            _ => SessionLedgerScope::Live,
        },
        limit: number(given, "Limit"),
        before: part(given, "Before"),
        profile_id: ProfileID::new(part(given, "ProfileID")),
        repository: part(given, "Repository"),
        since: at("Since"),
        until: at("Until"),
        facets: given["Facets"].as_bool().unwrap_or_default(),
    }
}

fn given_record(given: &Value) -> SessionPullRequestRecord {
    SessionPullRequestRecord {
        session_id: attn_protocol::SessionID::new(part(given, "SessionID")),
        pr_id: part(given, "PRID"),
        repository: part(given, "Repository"),
        number: number(given, "Number"),
        url: part(given, "URL"),
        ..SessionPullRequestRecord::default()
    }
}

fn given_status(given: &Value) -> SessionPullRequestStatus {
    SessionPullRequestStatus {
        title: part(given, "Title"),
        draft: given["Draft"].as_bool().unwrap_or_default(),
        state: part(given, "State"),
        ci_status: part(given, "CIStatus"),
        review_status: part(given, "ReviewStatus"),
        mergeable_state: part(given, "MergeableState"),
        head_sha: part(given, "HeadSHA"),
        head_branch: part(given, "HeadBranch"),
    }
}

pub fn page(page: SessionLedgerPage) -> Value {
    json!({
        "entries": page.entries, "omitted": page.omitted, "next_before": page.next_before,
        "facets": page.facets,
    })
}

fn used(used: SessionDirectoryUse) -> Value {
    json!({
        "directory": used.directory, "host": used.host, "profile": used.profile,
        "last_at": time(used.last_at),
    })
}

fn record(rec: SessionPullRequestRecord) -> Value {
    let status = rec.status;
    json!({
        "session_id": rec.session_id, "prid": rec.pr_id, "repository": rec.repository,
        "number": rec.number, "url": rec.url, "created_at": rec.created_at, "title": status.title,
        "draft": status.draft, "state": status.state, "ci_status": status.ci_status,
        "review_status": status.review_status, "mergeable_state": status.mergeable_state,
        "head_sha": status.head_sha, "head_branch": status.head_branch,
        "status_fetched_at": rec.status_fetched_at, "last_activity_at": rec.last_activity_at,
        "status_checked_at": rec.status_checked_at,
    })
}

fn records(all: Vec<SessionPullRequestRecord>) -> Value {
    all.into_iter().map(record).collect()
}

pub async fn answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    match sessions(store, op, given).await {
        None => pull_requests(store, op, given).await,
        answer => answer,
    }
}

async fn sessions(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "CloseSession" => {
            let (id, closed) = (given.text(), given_close(&given.take()));
            let now = given.time().expect("a time");
            let fact = optional_text(given);
            let closed = store.close_session(&id, closed, now, &fact).await;
            closed.map(|closed| {
                let recorded = closed.is_some();
                let closed = closed.unwrap_or_default();
                json!({
                    "recorded": recorded, "asks": closed.asks,
                    "released_conversation": closed.released_conversation,
                })
            })
        }
        "ReopenSession" => store.reopen_session(&given.text()).await.and_then(told),
        "Remove" => {
            let id = given.text();
            let fact = optional_text(given);
            told(store.remove_session(&id, &fact).await)
        }
        "SessionClosed" => told(store.session_closed(&given.text()).await),
        "SessionLedgerEntry" => told(
            store
                .across_profiles("play")
                .session_ledger_entry(&given.text())
                .await,
        ),
        "ClosedSessionsNamed" => {
            let (reference, profile) = (given.text(), given.text());
            let named = store.across_profiles("play").closed_sessions_named(
                &reference,
                &profile,
                given.take(),
            );
            named.await.and_then(told)
        }
        "SessionLedger" => {
            let query = given_query(&given.take());
            store
                .across_profiles("play")
                .session_ledger(query)
                .await
                .map(page)
        }
        "SessionDirectoryUses" => {
            let uses = store.session_directory_uses().await;
            uses.map(|uses| uses.into_iter().map(used).collect())
        }
        "SessionClaims" => store.session_claims().await.map(|claims| {
            let claims = claims.into_iter().map(|claim| {
                json!({
                    "id": claim.id, "kind": claim.kind, "state": claim.state, "open": claim.open,
                    "reserved": claim.reserved, "has_launch": claim.has_launch,
                    "launch_intent": claim.launch_intent, "host": claim.host,
                    "runtime_live": claim.runtime_live, "label": claim.label, "title": "",
                })
            });
            claims.collect()
        }),
        _ => return None,
    })
}

async fn pull_requests(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    let now = |given: &mut Given<'_>| given.time().expect("a time");
    Some(match op {
        "RecordSessionPullRequest" => {
            let (rec, now) = (given_record(&given.take()), now(given));
            let recorded = store.record_session_pull_request(rec, now, given.facts());
            recorded.await.and_then(told)
        }
        "ListSessionPullRequests" => Ok(records(store.session_pull_requests(&given.text()).await)),
        "SessionPullRequestsOf" => {
            let of = store.session_pull_requests_of(given.take()).await;
            Ok(of
                .into_iter()
                .map(|(id, of)| (id.into_inner(), records(of)))
                .collect())
        }
        "OpenSessionPullRequests" => Ok(records(store.open_session_pull_requests().await)),
        "OpenSessionPullRequestsReferencedBy" => {
            let schema: Value = given.take();
            let (namespace, collection) = (part(&schema, "namespace"), part(&schema, "collection"));
            let documents = store.documents();
            let documents = documents.collection(&namespace, &collection).await.unwrap();
            let field = given.text();
            let open = store.open_session_pull_requests_referenced_by(&documents, &field);
            open.await.map(records)
        }
        "SessionPullRequestByID" => {
            let found = store.session_pull_request(&given.text()).await;
            let known = found.is_some();
            Ok(json!([record(found.unwrap_or_default()), known]))
        }
        "UpdateSessionPullRequestStatus" => {
            let (id, status) = (given.text(), given_status(&given.take()));
            let updated = store.update_session_pull_request_status(&id, status, now(given));
            updated.await.and_then(told)
        }
        "UpdateUnwatchedSessionPullRequestStatus" => {
            let (id, status) = (given.text(), given_status(&given.take()));
            let updated =
                store.update_unwatched_session_pull_request_status(&id, status, now(given));
            updated.await.and_then(told)
        }
        "MarkSessionPullRequestChecked" => {
            let (id, at) = (given.text(), now(given));
            let marked = store.mark_session_pull_request_checked(&id, at);
            marked.await.and_then(told)
        }
        "TouchSessionPullRequestActivity" => {
            let (id, at) = (given.text(), now(given));
            let touched = store.touch_session_pull_request_activity(&id, at);
            touched.await.and_then(told)
        }
        "ForgetSessionPullRequest" => {
            let (session, to) = (given.text(), Address::parse(&given.text()).unwrap());
            let id = given.text();
            let forgotten = store.forget_session_pull_request(&session, &to, &id);
            forgotten.await.map(|forgotten| {
                let removed = forgotten.is_some();
                json!([removed, forgotten.unwrap_or_default()])
            })
        }
        _ => return None,
    })
}
