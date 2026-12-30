//! The answers recorded in internal/github/testdata, with a stand-in for GitHub that says the same.
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "corpus test runner drives local stand-in server directly"
)]

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use attn_protocol::PR;
use attn_rt::CancelCtx;
use attn_rt::golang::{duration_string, parse_rfc3339, rfc3339_local};
use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde::Deserialize;
use serde_json::{Value, json};

use super::client::{only_reads, repo_from_url};
use super::discovery::{map_host_to_api_url, parse_auth_status_hosts};
use super::limiter::Limiter;
use super::spend::endpoint_of;
use super::version::{compare_versions, parse_gh_version_output};
use super::*;
use crate::error::{Cause, Error};

const CORPUS: &str = include_str!("../../../../internal/github/testdata/corpus.jsonl");

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Answer {
    status: u16,
    headers: BTreeMap<String, String>,
    body: String,
    gzipped: String,
    queue: bool,
    cut: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Scenario {
    name: String,
    base: String,
    counted: bool,
    steps: Vec<Vec<String>>,
    answers: Vec<Answer>,
    requests: Vec<Value>,
    results: Vec<Value>,
    log: Vec<String>,
}

#[derive(Default)]
struct Script {
    connections: usize,
    answers: std::vec::IntoIter<Answer>,
    requests: Vec<Value>,
}

struct Server {
    address: String,
    script: Arc<Mutex<Script>>,
}

impl Server {
    fn start(answers: Vec<Answer>) -> Server {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let script = Arc::new(Mutex::new(Script {
            answers: answers.into_iter(),
            ..Script::default()
        }));
        let server = Server {
            address: address.clone(),
            script: script.clone(),
        };
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let (conn, script, address) = (conn.unwrap(), script.clone(), address.clone());
                let number = {
                    let mut script = script.lock().unwrap();
                    script.connections += 1;
                    script.connections
                };
                std::thread::spawn(move || serve(conn, number, &script, &address));
            }
        });
        server
    }
}

const HEADERS: [&str; 6] = [
    "Authorization",
    "Accept",
    "X-Github-Api-Version",
    "Content-Type",
    "If-None-Match",
    "Accept-Encoding",
];

fn serve(conn: TcpStream, number: usize, script: &Mutex<Script>, address: &str) -> Option<()> {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    loop {
        let (request, body) = request(&mut reader, number)?;
        let query = body["query"].as_str().unwrap_or_default().to_string();
        let answer = {
            let mut script = script.lock().unwrap();
            script.requests.push(request);
            script.answers.next()?
        };
        if !answer.cut.is_empty() && answer.cut != "half" {
            if answer.cut == "reset" {
                reset_on_close(&conn);
            } else {
                conn.shutdown(Shutdown::Both).unwrap();
            }
            return None;
        }
        send(&conn, &answer, &query, address)?;
    }
}

fn request(reader: &mut impl BufRead, connection: usize) -> Option<(Value, Value)> {
    let mut line = String::new();
    let mut next = || {
        line.clear();
        reader.read_line(&mut line).ok().filter(|read| *read > 0)?;
        Some(line.trim_end().to_string())
    };
    let first = next()?;
    let mut first = first.split(' ');
    let (method, target) = (first.next()?.to_string(), first.next()?.to_string());
    let mut headers = serde_json::Map::new();
    let mut length = 0;
    loop {
        let line = next()?;
        let Some((name, value)) = line.split_once(": ") else {
            break;
        };
        if name.eq_ignore_ascii_case("content-length") {
            length = value.parse().unwrap();
        }
        if let Some(name) = HEADERS
            .iter()
            .find(|known| known.eq_ignore_ascii_case(name))
        {
            headers.insert(name.to_string(), value.into());
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).ok()?;
    let body = match length {
        0 => Value::Null,
        _ => serde_json::from_slice(&body).unwrap(),
    };
    let query = body["query"].as_str().unwrap_or_default();
    let shown = match query.matches("mergeQueueEntry").count() {
        0 | 1 => body.clone(),
        _ => "a merge queue query".into(),
    };
    let request = json!({"connection": connection, "method": method, "target": target, "headers": headers, "body": shown});
    Some((request, body))
}

fn reset_on_close(conn: &TcpStream) {
    let linger = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    let size = std::mem::size_of_val(&linger) as libc::socklen_t;
    let (fd, at) = (conn.as_raw_fd(), (&raw const linger).cast());
    let set = unsafe { libc::setsockopt(fd, libc::SOL_SOCKET, libc::SO_LINGER, at, size) };
    assert_eq!(set, 0);
}

fn send(mut conn: &TcpStream, answer: &Answer, query: &str, address: &str) -> Option<()> {
    let mut head = format!("HTTP/1.1 {} Said\r\n", answer.status);
    let mut body = answer.body.clone().into_bytes();
    if answer.queue {
        body = queue_of(query).to_string().into_bytes();
    }
    if !answer.gzipped.is_empty() {
        body = BASE64_STANDARD.decode(&answer.gzipped).unwrap();
        head += "Content-Encoding: gzip\r\n";
    }
    for (name, value) in &answer.headers {
        head += &format!("{name}: {}\r\n", value.replace("{URL}", address));
    }
    if answer.status != 304 {
        head += &format!("Content-Length: {}\r\n", body.len());
    }
    let written = [head.as_bytes(), b"\r\n", &body].concat();
    conn.write_all(&written).ok()
}

fn queue_of(query: &str) -> Value {
    let entries = query.split("mergeQueueEntry").filter_map(|asked| {
        let at = asked.rfind(":repository(")?;
        let alias = &asked[asked[..at].rfind('p')?..at];
        let number = asked.rsplit_once("number:")?.1.split(')').next()?;
        let number: i64 = number.parse().ok()?;
        let entry = json!({"state": "queued", "position": number});
        let answer = json!({"pullRequest": {"mergeQueueEntry": entry}});
        Some((alias.to_string(), answer))
    });
    json!({"data": Value::Object(entries.collect())})
}

#[tokio::test]
async fn each_scenario_gets_the_answers_of_go() {
    let mut differences = Vec::new();
    for line in CORPUS.lines() {
        let scenario: Scenario = serde_json::from_str(line).unwrap();
        differences.extend(differences_of(scenario).await);
    }
    assert!(differences.is_empty(), "{}", differences.join("\n\n"));
}

async fn differences_of(scenario: Scenario) -> Vec<String> {
    let server = Server::start(scenario.answers);
    let logged = Arc::new(Mutex::new(Vec::new()));
    let lines = logged.clone();
    let logf: LogFunc = Arc::new(move |line| lines.lock().unwrap().push(line.to_string()));
    let (ctx, cancel) = CancelCtx::background().with_cancel();
    let (pacing, stop) = CancelCtx::background().with_cancel();
    let base = match &scenario.base[..] {
        "" => server.address.clone(),
        base => base.replace("{URL}", &server.address),
    };
    let client = Client::new(&pacing, logf, "github.com", &base, "ghp_token").unwrap();
    let mut differences = Vec::new();
    let mut differ = |what: String, got: Value, want: Value| {
        let (got, want) = (pruned(got), pruned(want));
        if got != want {
            let name = &scenario.name;
            differences.push(format!("{name}: {what}\n     got {got}\n    want {want}"));
        }
    };
    for (step, want) in scenario.steps.iter().zip(scenario.results) {
        let (name, cut) = match step[0].strip_prefix('!') {
            Some(name) => (name, true),
            None => (&step[0][..], false),
        };
        let args: Vec<&str> = step[1..].iter().map(String::as_str).collect();
        let got = match name {
            "cancel" => {
                cancel.cancel();
                Value::Null
            }
            "stop" => {
                stop.cancel();
                Value::Null
            }
            "drain" => {
                for _ in 0..60 {
                    client.limiter.lock().reserve(SystemTime::now());
                }
                Value::Null
            }
            _ => call(&ctx, &client, name, &args)
                .await
                .unwrap_or_else(|err| {
                    let mut text = err.to_string().replace(&server.address, "{URL}");
                    if cut {
                        let quoted = text.rfind('"').map(|at| at + 1);
                        text.truncate(quoted.or(text.rfind(": ")).unwrap());
                    }
                    json!({"error": text, "kind": kind(&err)})
                }),
        };
        differ(format!("{step:?}"), got, want);
        tokio::task::yield_now().await;
    }
    let mut script = server.script.lock().unwrap();
    if !scenario.counted {
        for request in &mut script.requests {
            request["connection"] = Value::Null;
        }
    }
    differ(
        "requests".into(),
        json!(script.requests),
        json!(scenario.requests),
    );
    let log: Vec<String> = scenario
        .log
        .iter()
        .map(|line| in_local_time(line))
        .collect();
    differ("log".into(), json!(*logged.lock().unwrap()), json!(log));
    differences
}

/// Go recorded in UTC.
fn in_local_time(line: &str) -> String {
    let Some((before, after)) = line.split_once("window_end=") else {
        return line.into();
    };
    let (end, after) = after.split_once(' ').unwrap();
    let end = rfc3339_local(parse_rfc3339(end).unwrap());
    format!("{before}window_end={end} {after}")
}

/// Without the fields that say nothing, which Go leaves out or writes as null.
fn pruned(value: Value) -> Value {
    let empty = |value: &Value| {
        matches!(value, Value::Null | Value::Bool(false))
            || value.as_str() == Some("")
            || value.as_i64() == Some(0)
            || value.as_array().is_some_and(Vec::is_empty)
            || value.as_object().is_some_and(serde_json::Map::is_empty)
    };
    match value {
        Value::Array(items) if items.is_empty() => Value::Null,
        Value::Array(items) => items.into_iter().map(pruned).collect(),
        Value::Object(fields) => {
            let fields = fields.into_iter().map(|(key, value)| (key, pruned(value)));
            Value::Object(fields.filter(|(_, value)| !empty(value)).collect())
        }
        other => other,
    }
}

fn kind(err: &Error) -> String {
    match err.cause() {
        Cause::NoToken => "no token".into(),
        Cause::RateLimited => "rate limited".into(),
        Cause::NotOnGitHub => "not found".into(),
        Cause::Stopping => "stopping".into(),
        Cause::HeadChanged => "head changed".into(),
        Cause::Ended(_) => "canceled".into(),
        Cause::Api(status) => format!("status {status}"),
        _ => String::new(),
    }
}

fn unix(at: SystemTime) -> u64 {
    let since = at.duration_since(SystemTime::UNIX_EPOCH);
    since.unwrap().as_secs()
}

async fn call(ctx: &CancelCtx, client: &Client, name: &str, a: &[&str]) -> Result<Value, Error> {
    let number = || a[1].parse::<i64>().unwrap();
    let sorted = |mut prs: Vec<PR>| {
        prs.sort_by(|a, b| a.id.cmp(&b.id));
        json!(prs)
    };
    Ok(match name {
        "authored" => sorted(client.search_authored_prs().await?),
        "requested" => sorted(client.search_review_requested_prs().await?),
        "reviewed" => sorted(client.search_reviewed_by_me_prs().await?),
        "all" => sorted(client.fetch_all().await?),
        "snapshot" => {
            let pr = client.fetch_pull_request_snapshot(a[0], number()).await?;
            json!({"Number": pr.number, "URL": pr.url, "Title": pr.title, "Body": pr.body, "Author": pr.author,
                "Draft": pr.draft, "State": pr.state, "Merged": pr.merged, "Mergeable": pr.mergeable,
                "MergeableState": pr.mergeable_state, "HeadSHA": pr.head_sha, "HeadRef": pr.head_ref,
                "HeadRepository": pr.head_repository, "BaseSHA": pr.base_sha, "BaseRef": pr.base_ref,
                "BaseRepository": pr.base_repository})
        }
        "details" => {
            let pr = client.fetch_pr_details(a[0], number()).await?;
            json!({"Mergeable": pr.mergeable, "MergeableState": pr.mergeable_state, "CIStatus": pr.ci_status,
                "ReviewStatus": pr.review_status, "HeadSHA": pr.head_sha, "HeadBranch": pr.head_branch})
        }
        "reviewStatus" => json!(
            client
                .fetch_pull_request_review_status(a[0], number())
                .await?
        ),
        "visibility" => json!(client.repo_visibility(a[0]).await?),
        "approve" => client
            .approve_pr(a[0], number())
            .await
            .map(|()| json!("done"))?,
        "merge" => client
            .merge_pr(a[0], number(), a[2])
            .await
            .map(|()| json!("done"))?,
        "merged" => {
            let merged = client.list_merged_pull_requests(ctx, a[0]).await?;
            let merged = merged.into_iter().map(|pr| {
                json!({"Number": pr.number, "URL": pr.url, "HeadRef": pr.head_ref, "HeadSHA": pr.head_sha,
                    "BaseRef": pr.base_ref, "MergedAt": pr.merged_at})
            });
            merged.collect()
        }
        "readiness" => {
            let observation = client
                .fetch_pull_request_readiness(ctx, a[0], number())
                .await?;
            json!({"observation": observation, "authored": observation.viewer_authored})
        }
        "feedback" => {
            let (feedback, threads) = client
                .fetch_pull_request_feedback(ctx, a[0], number())
                .await?;
            let items = feedback
                .iter()
                .filter(|item| item.by_viewer)
                .map(|item| &item.id);
            let own = items.chain(
                threads
                    .iter()
                    .filter(|own| own.by_viewer)
                    .map(|own| &own.id),
            );
            json!({"own": own.collect::<Vec<_>>(), "feedback": feedback, "threads": threads})
        }
        "graphql" => {
            let answer = client.graphql(ctx, a[0], Variables::new()).await?;
            json!(String::from_utf8(answer).unwrap())
        }
        "limit" => {
            let until = client.rate_limited_until(a[0]);
            match client.rate_limit(a[0]) {
                None => json!([until.is_some(), null]),
                Some(limit) => {
                    assert!(until.is_none_or(|until| until == limit.reset_at));
                    json!([
                        until.is_some(),
                        limit.resource,
                        limit.remaining,
                        unix(limit.reset_at)
                    ])
                }
            }
        }
        "new" => {
            let client = Client::new(ctx, Arc::new(|_| {}), a[0], a[1], a[2])?;
            json!([
                client.base_url,
                client.graphql_url(),
                client.git_https_authorization_header()
            ])
        }
        "hosts" => {
            let hosts = parse_auth_status_hosts(a[0])?.into_iter().map(|host| {
                json!({"Host": host.host, "APIURL": host.api_url, "Login": host.login, "Active": host.active,
                    "Usable": host.usable})
            });
            hosts.collect()
        }
        "apiURL" => json!(map_host_to_api_url(a[0], a[1])),
        "version" => json!(parse_gh_version_output(a[0])?),
        "compare" => json!(match compare_versions(a[0], a[1])? {
            Ordering::Less => -1,
            Ordering::Equal => 0,
            Ordering::Greater => 1,
        }),
        "endpoint" => json!(endpoint_of(a[0])),
        "repo" => json!(repo_from_url(a[0])),
        "ci" => json!(ci_status_from_mergeable_state(a[0])),
        "onlyReads" => json!(only_reads(a[0])),
        "limiter" => json!(paced(a)),
        _ => panic!("no call {name:?}"),
    })
}

fn paced(steps: &[&str]) -> Vec<String> {
    let mut limiter = Limiter::new(1.0, 3.0);
    let start = SystemTime::UNIX_EPOCH + Duration::from_secs(1_900_000_000);
    let at = |ms: &str| start + Duration::from_millis(ms.parse().unwrap());
    let (mut reservations, mut waits) = (Vec::new(), Vec::new());
    for step in steps {
        if let Some(when) = step.strip_prefix('r') {
            let reservation = limiter.reserve(at(when));
            reservations.push(reservation);
            waits.push(duration_string(reservation.delay_from(at(when))));
        } else {
            let (which, when) = step[1..].split_once('@').unwrap();
            limiter.cancel(reservations[which.parse::<usize>().unwrap()], at(when));
        }
    }
    waits
}
