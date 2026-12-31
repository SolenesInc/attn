#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

mod agrees;

use std::collections::VecDeque;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::task::{Context, Poll};
use std::time::Duration;

use attn_harness::harness::{
    Adapter, CallerResolver, CompactionResult, ConversationRef, ConversationStore, Exited, Input,
    Kind, Lifetime, McpServer, Outcome, PLUGIN_CONFIG_CHANGED_KEY, RecoverPoint, ServerCaller,
    SessionFacts, TerminalEvent,
};
use attn_harness::{RawJson, cause};
use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_protocol::{ProfileID, Session};
use attn_rt::{CancelCtx, CtxError};
use attn_test_programs::write_program;
use attn_transcript::transcript::PageOptions;
use bytes::Bytes;
use http_body_util::BodyExt;
use hyper::body::{Body, Frame, Incoming};
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UnixStream};
use tokio::sync::Semaphore;

use super::Known;
use super::api::{Endpoint, ServerEvent};
use super::caller::{CONVERSATION_ENV, tool_subject};
use super::conversation::PendingCompaction;
use super::events::{Call, Follower, Queued};
use super::harness::{ID, OpenCode, server_terminal};
use super::server::{ProfileServer, replaced, set};
use crate::server::{Spec, digest, drift_pending};
use crate::testhost::TestHost;

/// Passed only when what a test waits for never comes.
const HANG_GUARD: Duration = Duration::from_mins(1);

async fn soon<T>(what: &str, wait: impl Future<Output = T>) -> T {
    match tokio::time::timeout(HANG_GUARD, wait).await {
        Ok(got) => got,
        Err(_) => panic!("{what} did not happen"),
    }
}

async fn permit(what: &str, of: &Semaphore) {
    soon(what, of.acquire()).await.unwrap().forget();
}

type Answering = Box<dyn Fn(&str) -> Option<(u16, String)> + Send + Sync>;

/// OpenCode's server: it answers each request line, or says that there is no such thing. Its event stream says nothing.
struct StandIn {
    url: String,
    answering: Answering,
    asked: Mutex<Vec<String>>,
    streams_opened: Semaphore,
    streams_closed: Semaphore,
}

enum Reply {
    Whole(Option<Bytes>),
    Stream(Arc<StandIn>),
}

impl Body for Reply {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, Infallible>>> {
        match self.get_mut() {
            Reply::Whole(data) => Poll::Ready(data.take().map(|data| Ok(Frame::data(data)))),
            Reply::Stream(_) => Poll::Pending,
        }
    }
}

impl Drop for Reply {
    fn drop(&mut self) {
        if let Reply::Stream(from) = self {
            from.streams_closed.add_permits(1);
        }
    }
}

fn without_call_id(text: &str) -> String {
    let Some((before, after)) = text.split_once("ses_attncall") else {
        return text.into();
    };
    let random = |id: &str| id.bytes().all(|byte| byte.is_ascii_hexdigit());
    match after.get(..18).filter(|id| random(id)) {
        Some(id) => format!("{before}ses_attncallID{}", &after[id.len()..]),
        None => text.into(),
    }
}

impl StandIn {
    async fn open(
        answering: impl Fn(&str) -> Option<(u16, String)> + Send + Sync + 'static,
    ) -> Arc<StandIn> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stand_in = Arc::new(StandIn {
            url: format!("http://{}", listener.local_addr().unwrap()),
            answering: Box::new(answering),
            asked: Mutex::default(),
            streams_opened: Semaphore::new(0),
            streams_closed: Semaphore::new(0),
        });
        let answers = stand_in.clone();
        tokio::spawn(async move {
            while let Ok((conn, _)) = listener.accept().await {
                let answers = answers.clone();
                let service = hyper::service::service_fn(move |request| {
                    let answers = answers.clone();
                    async move { Ok::<_, Infallible>(answers.answer(request).await) }
                });
                tokio::spawn(
                    hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(conn), service),
                );
            }
        });
        stand_in
    }

    /// Answers each request with an answer of its kind, and with nothing where there is none.
    async fn says(answers: &'static [(&'static str, &'static str)]) -> Arc<StandIn> {
        StandIn::open(|line| {
            let mut answers = answers.iter();
            let (_, body) = answers.find(|(asked, _)| *asked == line)?;
            Some((200, body.to_string()))
        })
        .await
    }

    async fn answer(self: Arc<Self>, request: Request<Incoming>) -> Response<Reply> {
        if request.uri().path() == "/api/event" {
            self.streams_opened.add_permits(1);
            return Response::new(Reply::Stream(self));
        }
        let line = without_call_id(&format!("{} {}", request.method(), request.uri()));
        let kind = request.headers().get("content-type").cloned();
        let body = request.into_body().collect().await.unwrap().to_bytes();
        let mut asked = line.clone();
        if let Some(kind) = kind {
            let body = without_call_id(str::from_utf8(&body).unwrap());
            asked = format!("{line} {} {body}", kind.to_str().unwrap());
        }
        self.asked.lock().push(asked);
        let answer = (self.answering)(&line);
        let (status, said) = answer.unwrap_or((404, "404 page not found\n".into()));
        let mut answer = Response::new(Reply::Whole(Some(said.into())));
        *answer.status_mut() = status.try_into().unwrap();
        answer
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().clone()
    }

    fn at(&self) -> Endpoint {
        Endpoint {
            url: self.url.clone(),
            password: "secret".into(),
            ..Endpoint::default()
        }
    }
}

struct Stage {
    host: Arc<TestHost>,
    opencode: OpenCode,
    ctx: CancelCtx,
}

fn session(id: &str, profile: &str, state: &str) -> Session {
    Session {
        id: attn_harness::harness::SessionID::new(id),
        profile_id: ProfileID::new(profile),
        agent: ID.into(),
        state: attn_protocol::SessionState::from_wire(state),
        directory: "/work".into(),
        ..Session::default()
    }
}

fn stage(state: &str) -> Stage {
    let host = TestHost::new();
    let sessions = &host.sessions;
    *sessions.lifetime.lock() = Some((ID.into(), Kind::Terminal, Lifetime::InServer));
    *sessions.all.lock() = vec![session("sess_1", "prof1", state)];
    let root = "ses_root".to_string();
    let holder = (
        ("prof1".into(), root.clone()),
        attn_harness::harness::SessionID::new("sess_1"),
    );
    sessions.holders.lock().extend([holder]);
    let conversation = (attn_harness::harness::SessionID::new("sess_1"), root);
    sessions.conversations.lock().extend([conversation]);
    let on = ("opencode_terminal_enabled".into(), "true".into());
    host.settings.lock().extend([on]);
    *host.executable.lock() = "/bin/opencode".into();
    Stage {
        opencode: OpenCode::new(host.clone()),
        host,
        ctx: CancelCtx::background(),
    }
}

impl Stage {
    /// A server that already answers.
    async fn attach(&self, profile: &str, to: &StandIn, binary: &str) -> ProfileServer {
        let r = &self.opencode.0;
        let server = r.server(profile);
        self.host.terminals.put(server.terminal.as_str(), true, 0);
        let at = Endpoint {
            binary: binary.into(),
            config: digest(&r.server_env(profile).await),
            ..to.at()
        };
        let applied = Spec {
            binary: at.binary.clone(),
            config_hash: at.config.clone(),
            ..Spec::default()
        };
        set(&server, at);
        server.connect(replaced(), applied);
        server
    }

    /// The profile's database, so that no server starts to make one.
    fn has_database(&self, profile: &str) -> String {
        let dir = self.opencode.0.profile_dir(profile);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/opencode.db"), "existing").unwrap();
        dir
    }

    /// A server that starts answers at the stand-in.
    fn starts_at(&self, profile: &str, url: &str) {
        let address = format!("{}/address.json", self.has_database(profile));
        let written = json!({ "url": url }).to_string();
        *self.host.terminals.on_start.lock() = Some(Box::new(move |_| {
            std::fs::write(&address, &written).unwrap()
        }));
    }

    fn follower(&self, server: &ProfileServer, at: Endpoint) -> Follower {
        let generation = server.generation();
        Follower::new(self.opencode.0.clone(), server.clone(), at, generation)
    }

    fn compacting(&self, conversation: &str, session: &str, input: &str) {
        let pending = PendingCompaction {
            profile: "prof1".into(),
            session: attn_harness::harness::SessionID::new(session),
            input: input.into(),
        };
        self.opencode.0.compacting(conversation, pending);
    }

    fn conversation(&self) -> Box<dyn attn_harness::harness::Conversation> {
        self.opencode.conversation(&SessionFacts {
            profile: "prof1".into(),
            lifetime: Some(Lifetime::InServer),
            conversation: "ses_root".into(),
            ..SessionFacts::new(
                attn_harness::harness::SessionID::new("sess_1"),
                ID,
                Kind::Terminal,
            )
        })
    }
}

fn reference(id: &str) -> ConversationRef {
    ConversationRef {
        profile: "prof1".into(),
        id: id.into(),
        ..ConversationRef::default()
    }
}

fn event(kind: &str, data: &Value) -> ServerEvent {
    attn_rt::gojson::parse(json!({ "type": kind, "data": data }).to_string().as_bytes()).unwrap()
}

/// Pages of messages as OpenCode gives them. Its cursor holds the order and the place.
fn page_of(messages: &[Value], line: &str) -> Option<(u16, String)> {
    let url = reqwest::Url::parse(&format!("http://server{}", line.strip_prefix("GET ")?)).unwrap();
    let asked = |name: &str| {
        let mut pairs = url.query_pairs();
        let found = pairs.find(|(key, _)| key == name);
        found.map_or(String::new(), |(_, value)| value.into_owned())
    };
    let (order, offset) = match asked("cursor").split_once(':') {
        Some((order, offset)) => (order.to_string(), offset.parse().unwrap()),
        None => (asked("order"), 0),
    };
    let mut ordered = messages.to_vec();
    if order == "desc" {
        ordered.reverse();
    }
    let end = ordered
        .len()
        .min(offset + asked("limit").parse::<usize>().unwrap());
    let next = match end < ordered.len() {
        true => format!("{order}:{end}"),
        false => String::new(),
    };
    let page = json!({ "data": ordered[offset..end], "cursor": { "next": next } });
    Some((200, page.to_string()))
}

fn answer_of(id: &str, content: &Value, at: usize) -> Value {
    let time = json!({ "created": at, "completed": at });
    json!({ "id": id, "type": "assistant", "content": [content], "time": time })
}

fn said(id: &str, text: &str, at: usize) -> Value {
    answer_of(id, &json!({ "type": "text", "text": text }), at)
}

fn used_tool(id: &str, at: usize) -> Value {
    let done = json!({ "status": "completed" });
    let tool = json!({ "type": "tool", "id": "call1", "name": "shell", "state": done });
    answer_of(id, &tool, at)
}

#[tokio::test]
async fn a_history_of_exactly_whole_pages_ends() {
    let stage = stage(STATE_IDLE);
    let tools: Vec<Value> = (0..50)
        .map(|i| used_tool(&format!("t{i}"), i + 9))
        .collect();
    let mut two_pages = tools.clone();
    two_pages.insert(0, said("found", "found across tool page", 1));
    let server = StandIn::open(move |line| match line.contains("ses_two_pages") {
        true => page_of(&two_pages, line),
        false => page_of(&tools, line),
    })
    .await;
    stage.attach("prof1", &server, "opencode").await;
    let (ctx, of) = (&stage.ctx, reference("ses_exact"));
    let forward = PageOptions {
        forward: true,
        limit: 50,
        ..PageOptions::default()
    };
    let page = stage.opencode.page(ctx, &of, forward).await.unwrap();
    assert!(page.at_end);
    assert_eq!(page.events.len(), 100);
    assert_eq!(server.asked().len(), 1);

    let reply = stage.opencode.last_reply(ctx, &of, 1000).await.unwrap();
    assert_eq!(reply, "");
    assert_eq!(server.asked().len(), 2);

    let of = reference("ses_two_pages");
    let reply = stage.opencode.last_reply(ctx, &of, 1000).await.unwrap();
    assert_eq!(reply, "found across tool page");
    assert_eq!(server.asked().len(), 4);
    let cut = stage.opencode.last_reply(ctx, &of, 4).await.unwrap();
    assert_eq!(cut, "page");
}

#[tokio::test]
async fn what_was_said_is_read_on_from_its_end_without_the_tools() {
    let stage = stage(STATE_IDLE);
    let mut history = vec![said("m1", "one", 1)];
    history.extend((2..6).map(|i| used_tool(&format!("m{i}"), i)));
    let by_attn = json!({ "id": "m5b", "type": "synthetic", "text": "Read your inbox.", "time": { "created": 5 } });
    history.push(by_attn);
    history.push(said("m6", "two", 6));
    let messages = Arc::new(Mutex::new(history));
    let served = messages.clone();
    let server = StandIn::open(move |line| page_of(&served.lock(), line)).await;
    stage.attach("prof1", &server, "opencode").await;
    let of = reference("ses_said");
    let read_on = async |mut cursor: String| {
        let mut texts = Vec::new();
        loop {
            let options = PageOptions {
                forward: true,
                cursor: &cursor,
                limit: 2,
                said: true,
                ..PageOptions::default()
            };
            let page = stage.opencode.page(&stage.ctx, &of, options).await.unwrap();
            texts.extend(page.events.into_iter().map(|event| event.text));
            cursor = page.next_cursor;
            if page.at_end {
                return (cursor, texts);
            }
        }
    };
    let (end, texts) = read_on(String::new()).await;
    assert_eq!(texts, ["one", "two"]);
    let (same, texts) = read_on(end.clone()).await;
    assert_eq!((same, texts), (end.clone(), vec![]));

    let writing = json!({ "id": "m7", "type": "assistant", "time": { "created": 7 } });
    messages.lock().push(writing);
    assert_eq!(read_on(end.clone()).await, (end.clone(), vec![]));
    messages.lock()[7] = said("m7", "three", 7);
    assert_eq!(read_on(end).await.1, ["three"]);
}

#[tokio::test]
async fn a_history_is_read_back_searched_and_taken_up_from_its_end() {
    let stage = stage(STATE_IDLE);
    let texts = [
        "EarlyNeedle msg 1",
        "msg 2",
        "msg 3",
        "msg 4",
        "LateNeedle msg 5",
    ];
    let messages = texts.iter().enumerate();
    let messages = messages.map(|(i, text)| said(&format!("m{}", i + 1), text, 10 * (i + 1)));
    let messages = Arc::new(Mutex::new(messages.collect::<Vec<_>>()));
    let served = messages.clone();
    let server = StandIn::open(move |line| page_of(&served.lock(), line)).await;
    stage.attach("prof1", &server, "opencode").await;
    let of = reference("ses_paged");
    let page = async |forward, cursor: &str, query| {
        let options = PageOptions {
            forward,
            cursor,
            query,
            limit: 2,
            ..PageOptions::default()
        };
        let page = stage.opencode.page(&stage.ctx, &of, options).await.unwrap();
        let texts: Vec<String> = page.events.iter().map(|event| event.text.clone()).collect();
        (page, texts)
    };
    let (first, texts) = page(false, "", "").await;
    assert_eq!(texts, ["LateNeedle msg 5", "msg 4"]);
    assert!(first.at_end && !first.at_start);
    let (second, texts) = page(false, &first.before_cursor, "").await;
    assert_eq!(texts, ["msg 3", "msg 2"]);
    assert!(!second.at_start);
    let (third, texts) = page(false, &second.before_cursor, "").await;
    assert_eq!(texts, ["EarlyNeedle msg 1"]);
    assert!(third.at_start && third.before_cursor.is_empty());

    let (found, texts) = page(false, "", "needle").await;
    assert_eq!(texts, ["LateNeedle msg 5", "EarlyNeedle msg 1"]);
    assert!(found.at_start);

    messages.lock().push(said("m6", "after default read", 60));
    let (resumed, texts) = page(true, &first.next_cursor, "").await;
    assert_eq!(texts, ["after default read"]);
    assert!(resumed.at_end);

    let writing = json!({ "id": "m8", "type": "assistant", "time": { "created": 80 } });
    messages.lock().extend([said("m7", "before", 70), writing]);
    let (open, texts) = page(true, "asc:6", "").await;
    assert_eq!(texts, ["before"]);
    assert!(open.at_end);
    let (_, texts) = page(true, &open.next_cursor, "").await;
    assert_eq!(texts, [""; 0]);
    messages.lock()[7] = said("m8", "written", 80);
    let (_, texts) = page(true, &open.next_cursor, "").await;
    assert_eq!(texts, ["written"]);
}

#[tokio::test]
async fn a_window_holds_the_last_answers_however_many_tools_lie_between() {
    let stage = stage(STATE_IDLE);
    let server = StandIn::open(|line| {
        let answers =
            |count: usize| (1..=count).map(|i| said(&format!("m{i}"), &format!("reply {i}"), i));
        let tools = |count: usize| (0..count).map(|i| used_tool(&format!("t{i}"), i + 2));
        let messages: Vec<Value> = match line.split('/').nth(3)? {
            "tools" => {
                let first = [said("old", "first reply", 1)].into_iter();
                let last = [said("new", "second reply", 99)];
                first.chain(tools(60)).chain(last).collect()
            }
            "exact" => tools(10).chain(answers(32)).collect(),
            "over" => answers(33).collect(),
            _ => {
                let chunk = "a".repeat(60 * 1024);
                let big = |i| said(&format!("m{i}"), &format!("{i}:{chunk}"), i);
                (1..=5).map(big).collect()
            }
        };
        assert!(line.contains("type=assistant"));
        page_of(&messages, line)
    })
    .await;
    stage.attach("prof1", &server, "opencode").await;
    let window = async |id| {
        let (window, there) = stage.opencode.window(&stage.ctx, &reference(id)).await;
        assert!(there);
        let said: Vec<String> = window.messages.iter().map(|m| m.content.clone()).collect();
        (said, window.report)
    };
    let (said, report) = window("tools").await;
    assert_eq!(said, ["first reply", "second reply"]);
    assert!(!report.truncated());
    let (said, report) = window("exact").await;
    assert_eq!((said.len(), report.omitted_prefix), (32, false));
    let (said, report) = window("over").await;
    assert_eq!((said.len(), report.omitted_prefix), (32, true));
    assert_eq!((&said[0][..], &said[31][..]), ("reply 2", "reply 33"));
    let (said, report) = window("big").await;
    assert_eq!((said.len(), report.omitted_prefix), (4, true));
}

#[tokio::test]
async fn a_follower_of_a_replaced_server_says_nothing_of_the_next_one() {
    let stage = stage(STATE_IDLE);
    let (first, second) = (StandIn::says(&[]).await, StandIn::says(&[]).await);
    let r = &stage.opencode.0;
    let server = r.server("prof1");
    r.connected(&server, first.at());
    permit("the first stream", &first.streams_opened).await;
    let mut stale = stage.follower(&server, first.at());
    stale.turn("ses_root").running = true;

    stage.compacting("ses_root", "sess_1", "cmp_1");
    r.connected(&server, second.at());
    permit("the end of the first stream", &first.streams_closed).await;
    stale.server_gone().await;
    assert_eq!(stage.host.told(), [""; 0]);

    let mut current = stage.follower(&server, second.at());
    current.turn("ses_root").running = true;
    current.server_gone().await;
    let stopped = "OpenCode's server stopped during the turn; nothing it was doing was run again";
    let told = [
        format!("turn sess_1 6 inferred=true status=false \"{stopped}\" said nothing"),
        "turn sess_1 4 inferred=false status=true \"\" said nothing".into(),
        "compaction sess_1 \"\" 3 \"\"".into(),
        "compacting sess_1 false \"\"".into(),
        "compaction sess_1 \"cmp_1\" 1 \"OpenCode's server stopped during compaction\"".into(),
    ];
    assert_eq!(stage.host.told(), told);
}

#[tokio::test]
async fn a_server_of_another_binary_is_replaced_when_only_sessions_elsewhere_use_it() {
    let stage = stage(STATE_IDLE);
    stage
        .host
        .sessions
        .remote
        .lock()
        .insert(attn_harness::harness::SessionID::new("sess_1"));
    let empty = &[("GET /api/session", r#"{"data":[]}"#)];
    let old = StandIn::says(empty).await;
    let new = StandIn::says(&[
        ("GET /api/session", r#"{"data":[]}"#),
        ("GET /api/session?archived=true", r#"{"data":[]}"#),
        (
            "GET /api/model",
            r#"{"data":[{"id":"m2","providerID":"p","name":"Model V2"}]}"#,
        ),
    ])
    .await;
    let r = &stage.opencode.0;
    let server = stage.attach("prof1", &old, "/bin/opencode-v1").await;
    assert!(!r.has_session("prof1").await);
    assert!(!r.used_besides(&server, "").await);
    stage.starts_at("prof1", &new.url);
    let models = stage.opencode.models(&stage.ctx, "prof1", false).await;
    let models = models.unwrap().list;
    assert_eq!(stage.host.terminals.started.lock().len(), 1);
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "p/m2");
}

#[tokio::test]
async fn an_answer_that_trails_a_turn_does_not_revive_it() {
    let stage = stage(STATE_IDLE);
    let server = StandIn::says(&[]).await;
    let attached = stage.attach("prof1", &server, "opencode").await;
    let mut follower = stage.follower(&attached, server.at());
    let of_root = |more: &[(&str, &str)]| {
        let mut data = json!({ "sessionID": "ses_root" });
        for (name, value) in more {
            data[*name] = json!(value);
        }
        data
    };
    let events = [
        event("session.created", &of_root(&[("parentID", "")])),
        event(
            "session.created",
            &json!({ "sessionID": "ses_child", "parentID": "ses_root" }),
        ),
    ];
    for event in events {
        follower.handle(&stage.ctx, event).await;
    }
    assert_eq!(server.asked(), [""; 0]);
    assert!(follower.turns.is_empty());

    let asked = of_root(&[("id", "per_1"), ("action", "shell")]);
    for (kind, data) in [
        ("session.execution.started", of_root(&[])),
        ("permission.asked", asked),
        ("session.execution.succeeded", of_root(&[])),
    ] {
        follower.handle(&stage.ctx, event(kind, &data)).await;
    }
    stage.host.told();
    for (kind, data) in [
        ("permission.replied", of_root(&[("requestID", "per_1")])),
        ("form.replied", of_root(&[("id", "frm_ghost")])),
    ] {
        follower.handle(&stage.ctx, event(kind, &data)).await;
    }
    assert_eq!(stage.host.told(), [""; 0]);

    let before = server.asked();
    let deleted = event("session.deleted", &of_root(&[]));
    follower.handle(&stage.ctx, deleted).await;
    assert_eq!(server.asked(), before);
    assert!(follower.parents.is_empty() && follower.turns.is_empty());
}

#[tokio::test]
async fn an_opencode_that_makes_no_database_is_refused() {
    let stage = stage(STATE_IDLE);
    let dir = stage.has_database("other");
    std::fs::create_dir(format!("{dir}/empty")).unwrap();
    let script = format!("{dir}/fake-opencode");
    let body = "#!/bin/sh\nprintf '{\"url\":\"http://127.0.0.1:1\"}\\n'\ncat >/dev/null\nexit 0\n";
    write_program(&script, body, 0o755);
    let empty = format!("{dir}/empty");
    let made = stage.opencode.0.bootstrap(&stage.ctx, &empty, &script);
    let refused = made.await.unwrap_err().to_string();
    assert!(
        refused.contains("without creating its database"),
        "{refused}"
    );
    assert!(!std::fs::exists(format!("{empty}/bootstrap")).unwrap());
}

#[tokio::test]
async fn an_opencode_makes_its_database_in_a_folder_of_its_own() {
    let stage = stage(STATE_IDLE);
    let dir = stage.has_database("other");
    let script = format!("{dir}/fake-opencode");
    let body = "#!/bin/sh\necho \"$@\" > \"$OPENCODE_DB\"\necho wal > \"$OPENCODE_DB-wal\"\necho '{}'\ncat >/dev/null\n";
    write_program(&script, body, 0o755);
    let made = stage.opencode.0.bootstrap(&stage.ctx, &dir, &script);
    made.await.unwrap();
    assert_eq!(
        std::fs::read_to_string(format!("{dir}/opencode.db")).unwrap(),
        "existing"
    );
    let empty = format!("{dir}/empty");
    std::fs::create_dir(&empty).unwrap();
    let made = stage.opencode.0.bootstrap(&stage.ctx, &empty, &script);
    made.await.unwrap();
    let read = |name: &str| std::fs::read_to_string(format!("{empty}/{name}")).unwrap();
    assert_eq!(
        read("opencode.db"),
        "serve --stdio --hostname 127.0.0.1 --port 0\n"
    );
    assert_eq!(read("opencode.db-wal"), "wal\n");
    assert!(!std::fs::exists(format!("{empty}/bootstrap")).unwrap());
}

#[tokio::test]
async fn a_follower_that_connects_again_asks_after_subagents_and_forgets_what_is_gone() {
    let stage = stage(STATE_WORKING);
    let server = StandIn::says(&[
        (
            "GET /api/session/active",
            r#"{"data":{"ses_root":{"type":"running"}}}"#,
        ),
        (
            "GET /api/session?parentID=ses_root",
            r#"{"data":[{"id":"ses_sub","parentID":"ses_root"}]}"#,
        ),
        (
            "GET /api/session?parentID=ses_sub",
            r#"{"data":[{"id":"ses_root","parentID":"ses_sub"}]}"#,
        ),
        (
            "GET /api/session/ses_sub/form",
            r#"{"data":[{"id":"frm_sub","sessionID":"ses_sub","title":"Pick one"}]}"#,
        ),
        ("GET /api/session/ses_root/form", r#"{"data":[]}"#),
        ("GET /api/session/ses_sub/permission", r#"{"data":[]}"#),
        ("GET /api/session/ses_root/permission", r#"{"data":[]}"#),
        (
            "GET /api/session/ses_other/message?limit=1&order=desc&type=compaction",
            r#"{"data":[]}"#,
        ),
    ])
    .await;
    let attached = stage.attach("prof1", &server, "opencode").await;
    stage.compacting("ses_other", "sess_other", "cmp_1");
    let mut follower = stage.follower(&attached, server.at());
    for (id, root) in [("stale", "ses_gone"), ("live", "ses_root")] {
        let call = Call {
            root: root.into(),
            conversation: root.into(),
            path: "/tmp/file.go".into(),
        };
        follower.calls.insert(id.into(), call);
        let queued = Queued {
            root: root.into(),
            conversation: root.into(),
            ..Queued::default()
        };
        follower.queued.insert(id.into(), queued);
    }
    follower.reconcile(&stage.ctx).await;
    assert_eq!(follower.calls.keys().collect::<Vec<_>>(), ["live"]);
    assert_eq!(follower.queued.keys().collect::<Vec<_>>(), ["live"]);
    let lost = "OpenCode's event stream reconnected after compaction without reporting its outcome";
    let told = [
        "turn sess_1 3 inferred=false status=true \"\" said nothing".into(),
        "compacting sess_other false \"\"".into(),
        format!("compaction sess_other \"cmp_1\" 1 \"{lost}\""),
    ];
    assert_eq!(stage.host.told(), told);
    assert_eq!(stage.opencode.0.compacted("ses_other"), None);

    let compact = async |id: &str| {
        let input = Input {
            id: id.into(),
            ..Input::default()
        };
        stage
            .conversation()
            .compact(&stage.ctx, input)
            .await
            .outcome
    };
    assert_eq!(compact("cmp_busy").await, Outcome::Taken);
    stage.host.sessions.holders.lock().clear();
    assert_eq!(compact("cmp_no_holder").await, Outcome::Deferred);

    stage.compacting("ses_root", "sess_1", "cmp_2");
    let ended = json!({ "sessionID": "ses_root", "reason": "manual" });
    let ended = event("session.compaction.ended", &ended);
    follower.handle(&stage.ctx, ended).await;
    assert_eq!(stage.opencode.0.compacted("ses_root"), None);
}

/// What the interface in a terminal says to its view, and what it is answered.
async fn report(socket: &str, request: &str, launch: &str, body: &str) -> (u16, String) {
    let mut view = UnixStream::connect(socket).await.unwrap();
    let length = body.len();
    let request = format!(
        "{request} HTTP/1.1\r\nHost: attn\r\nX-Attn-Launch: {launch}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
    );
    view.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    soon("the view's answer", view.read_to_string(&mut answer))
        .await
        .unwrap();
    let (head, said) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    (status, said.into())
}

const SHOWS_2: &str = r#"{"type":"session","sessionID":"ses_2"}"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_view_can_be_told_again_while_it_opens_again() {
    let stage = stage(STATE_IDLE);
    let r = &stage.opencode.0;
    let open = || r.open_view("term_1", "prof1", "ses_1", "launch1");
    let socket = open().await.unwrap();
    let (status, _) = report(&socket, "POST /route", "launch1", SHOWS_2).await;
    assert_eq!(status, 503);
    let opening = async {
        for _ in 0..20 {
            assert_eq!(open().await.unwrap(), socket);
        }
    };
    let reporting = async {
        for _ in 0..20 {
            let (status, _) = report(&socket, "POST /route", "launch1", SHOWS_2).await;
            assert_eq!(status, 503);
        }
    };
    tokio::join!(opening, reporting);

    let relaunched = r.open_view("term_1", "prof2", "", "launch2").await.unwrap();
    assert_eq!(relaunched, socket);
    assert_eq!(stage.host.records.views.lock()[0].profile, "prof2");
    let (status, _) = report(&socket, "POST /route", "launch1", SHOWS_2).await;
    assert_eq!(status, 409);

    let mut idle = UnixStream::connect(&socket).await.unwrap();
    assert_eq!(r.close_view("term_1").await.unwrap(), "prof2");
    let ended = soon("the end of a connection", idle.read(&mut [0])).await;
    assert!(matches!(ended, Ok(0) | Err(_)));
    assert!(!std::fs::exists(&socket).unwrap());
    assert!(stage.host.records.views.lock().is_empty());
}

#[tokio::test]
async fn a_server_that_went_with_the_daemon_ends_the_turns_that_no_terminal_shows() {
    let stage = stage(STATE_WORKING);
    let more = [
        session("sess_idle", "prof1", STATE_IDLE),
        session("sess_remote", "prof1", STATE_WORKING),
        session("sess_shown", "prof1", STATE_WORKING),
    ];
    let sessions = &stage.host.sessions;
    sessions.all.lock().extend(more);
    sessions
        .remote
        .lock()
        .insert(attn_harness::harness::SessionID::new("sess_remote"));
    let r = &stage.opencode.0;
    r.open_view("term_1", "prof1", "", "launch1").await.unwrap();
    stage.host.terminals.put("term_1", true, 0);
    let showing = (
        attn_harness::harness::TerminalID::new("term_1"),
        attn_harness::harness::SessionID::new("sess_shown"),
    );
    sessions.showing.lock().extend([showing]);
    r.server_missing(&stage.ctx, "prof1").await;
    let told = stage.host.told();
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[0].starts_with("turn sess_1 6 inferred=true status=false"));
    assert!(told[1].starts_with("turn sess_1 4 inferred=true status=true"));
}

#[tokio::test]
async fn a_compaction_that_begins_as_a_turn_ends_is_not_the_one_that_was_lost() {
    let stage = stage(STATE_WORKING);
    const NONE: &str = r#"{"data":[]}"#;
    let server = StandIn::says(&[
        ("GET /api/session/active", r#"{"data":{}}"#),
        ("GET /api/session/ses_root/permission", NONE),
        ("GET /api/session/ses_root/form", NONE),
        ("GET /api/session?parentID=ses_root", NONE),
        ("GET /api/session/ses_root", r#"{"data":{"id":"ses_root"}}"#),
        ("GET /api/session/ses_root/message?limit=1&order=desc&type=idle", r#"{"data":[{"id":"idle_1","outcome":"succeeded","time":{"created":200}}]}"#),
        ("GET /api/session/ses_root/message?limit=1&order=desc&type=assistant", r#"{"data":[{"id":"m","content":[{"type":"text","text":"done"}],"time":{"created":150}}]}"#),
        ("GET /api/session/ses_root/message?limit=1&order=desc&type=user", NONE),
        ("GET /api/session/ses_root/message?limit=1&order=desc&type=synthetic", NONE),
    ])
    .await;
    let attached = stage.attach("prof1", &server, "opencode").await;
    let r = stage.opencode.0.clone();
    *stage.host.on_compaction.lock() = Some(Box::new(move |session, compaction| {
        if compaction.result == CompactionResult::Ready {
            let pending = PendingCompaction {
                profile: "prof1".into(),
                session: attn_harness::harness::SessionID::new(session),
                input: "cmp_new".into(),
            };
            r.compacting("ses_root", pending);
        }
    }));
    let mut follower = stage.follower(&attached, server.at());
    follower.reconcile(&stage.ctx).await;
    let mut told = stage.host.told();
    told.retain(|line| line.starts_with("compaction"));
    assert_eq!(told, ["compaction sess_1 \"\" 3 \"\""]);
    let pending = stage.opencode.0.compacted("ses_root").unwrap();
    assert_eq!(pending.input, "cmp_new");
    *stage.host.on_compaction.lock() = None;
}

#[tokio::test]
async fn a_start_that_is_called_off_leaves_no_server() {
    let stage = stage(STATE_IDLE);
    stage.host.sessions.all.lock().clear();
    stage.has_database("prof1");
    let (ctx, cancel) = stage.ctx.with_cancel();
    let cancel = Mutex::new(Some(cancel));
    *stage.host.terminals.on_start.lock() = Some(Box::new(move |_| drop(cancel.lock().take())));
    let held = stage.opencode.0.ensure_held(&ctx, "prof1").await;
    let err = held.err().unwrap();
    assert_eq!(cause::<CtxError>(&*err), Some(&CtxError::Canceled), "{err}");
    let terminals = &stage.host.terminals;
    assert_eq!(terminals.started.lock().len(), 1);
    let started = server_terminal("prof1");
    while terminals.live.lock().contains_key(&started) {
        permit("the removal", &terminals.removed.0).await;
    }
}

#[tokio::test]
async fn a_tool_call_is_of_the_session_that_holds_the_conversation_or_its_parent() {
    let stage = stage(STATE_IDLE);
    let child = r#"{"data":{"id":"child","parentID":"root"}}"#;
    let server = StandIn::open(move |line| {
        assert_eq!(line, "GET /api/session/child");
        Some((200, child.into()))
    })
    .await;
    stage.attach("work", &server, "opencode").await;
    let holds = |session: &str| {
        let holder = (
            ("work".into(), "root".into()),
            attn_harness::harness::SessionID::new(session),
        );
        stage.host.sessions.holders.lock().extend([holder]);
    };
    let check = async |conversation: &str, want: &str| {
        let meta = json!({ "ai.opencode/sessionID": conversation }).to_string();
        let subject = tool_subject("work");
        let meta = RawJson::new(meta);
        let called = stage.opencode.identify_call(&subject, &meta).await;
        assert_eq!((called.session.as_str(), called.refusal), (want, None));
        let caller = ServerCaller {
            variable: CONVERSATION_ENV.into(),
            scope: "work".into(),
            conversation: conversation.into(),
        };
        let resolved = stage
            .opencode
            .resolve_caller(caller.terminal().as_str())
            .await;
        assert_eq!(resolved.unwrap().session.as_str(), want);
    };
    holds("session");
    check("root", "session").await;
    assert_eq!(server.asked(), [""; 0]);
    check("child", "session").await;
    assert_eq!(server.asked().len(), 2);
    holds("next");
    check("child", "next").await;
}

#[tokio::test]
async fn only_a_list_of_models_waits_until_a_new_server_knows_them() {
    let stage = stage(STATE_IDLE);
    let polls = Arc::new((AtomicUsize::new(0), Semaphore::new(0)));
    let polled = polls.clone();
    let server = StandIn::open(move |line| {
        let answer = match line {
            "GET /api/model" => {
                polled.0.fetch_add(1, SeqCst);
                polled.1.add_permits(1);
                r#"{"data":[{"id":"model","providerID":"provider"}]}"#
            }
            _ => r#"{"data":[]}"#,
        };
        Some((200, answer.into()))
    })
    .await;
    stage.starts_at("prof1", &server.url);
    let of = reference("root");
    let reply = stage.opencode.last_reply(&stage.ctx, &of, 9);
    assert_eq!(reply.await.unwrap(), "");
    assert_eq!(polls.0.load(SeqCst), 0);

    let r = &stage.opencode.0;
    let models = || stage.opencode.models(&stage.ctx, "prof1", false);
    for generation in 0..2 {
        let connected = r.server("prof1");
        if generation > 0 {
            r.connected(&connected, connected.state.endpoint().unwrap());
        }
        let before = polls.0.load(SeqCst);
        let mut listing = models();
        let meanwhile = async {
            permit("a poll", &polls.1).await;
            r.ensure(&stage.ctx, "prof1", "", "").await.unwrap();
        };
        tokio::select! {
            _ = &mut listing => panic!("the list came before another caller got the server"),
            () = meanwhile => {}
        }
        assert_eq!(listing.await.unwrap().list.len(), 1);
        assert!(polls.0.load(SeqCst) - before > 1);
        let before = polls.0.load(SeqCst);
        assert_eq!(models().await.unwrap().list.len(), 1);
        assert_eq!(polls.0.load(SeqCst) - before, 1);
        while let Ok(permit) = polls.1.try_acquire() {
            permit.forget();
        }
    }
}

#[tokio::test]
async fn a_server_of_another_configuration_stops_once_nothing_uses_it() {
    let stage = stage(STATE_IDLE);
    stage.host.sessions.all.lock().clear();
    let server = StandIn::says(&[]).await;
    let first = stage.attach("prof1", &server, "/bin/opencode").await;
    let r = &stage.opencode.0;
    let lease = crate::server::acquire_lease_on(r, &first).await;
    let acme = McpServer {
        name: "acme".into(),
        url: "https://mcp.acme.example/v1".into(),
        ..McpServer::default()
    };
    *stage.host.mcp_servers.lock() = vec![acme];
    let changed = || stage.opencode.setting_changed(PLUGIN_CONFIG_CHANGED_KEY);
    changed().await;
    assert!(drift_pending(&**r, "prof1").await);
    let live = |terminal: &str| stage.host.terminals.live.lock().contains_key(terminal);
    assert!(live(first.terminal.as_str()));
    drop(lease);
    permit("the removal", &stage.host.terminals.removed.0).await;
    assert!(!live(first.terminal.as_str()));

    let second = stage.attach("prof2", &server, "/bin/opencode").await;
    stage.host.mcp_servers.lock().clear();
    changed().await;
    permit("the removal", &stage.host.terminals.removed.0).await;
    assert!(!live(second.terminal.as_str()));
}

#[tokio::test]
async fn a_server_that_exits_takes_its_terminals_to_a_new_one() {
    let stage = stage(STATE_WORKING);
    let server = StandIn::says(&[]).await;
    let attached = stage.attach("prof1", &server, "opencode").await;
    let r = &stage.opencode.0;
    let opened = r.open_view("term_1", "prof1", "ses_root", "launch1").await;
    opened.unwrap();
    stage.host.terminals.put("term_1", true, 0);
    let shown = (
        attn_harness::harness::TerminalID::new("term_1"),
        attn_harness::harness::SessionID::new("sess_1"),
    );
    stage.host.sessions.showing.lock().extend([shown]);
    stage
        .host
        .terminals
        .drop_terminal(attached.terminal.as_str());
    let exited = TerminalEvent::Exited(Exited::default());
    stage
        .opencode
        .terminal(attached.terminal.as_str(), exited)
        .await;
    assert!(attached.state.endpoint().is_none());
    stage.opencode.stop().await;
    let life = &stage.host.life;
    soon("the end of the tasks", async {
        while stage.host.sessions.reloaded.lock().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    life.end();
    soon("the end of the adapter", life.wait(|_| ())).await;
    assert_eq!(*stage.host.sessions.reloaded.lock(), ["sess_1 100x40"]);
}

#[tokio::test]
async fn a_daemon_that_comes_back_takes_up_the_views_of_the_one_before() {
    let stage = stage(STATE_IDLE);
    stage.has_database("prof1");
    let server = StandIn::says(&[("GET /api/session/ses_2", r#"{"data":{"id":"ses_2"}}"#)]).await;
    stage.host.terminals.put("term_1", true, 0);
    let shown = (
        attn_harness::harness::TerminalID::new("term_1"),
        attn_harness::harness::SessionID::new("sess_1"),
    );
    stage.host.sessions.showing.lock().extend([shown]);
    let before = &stage.opencode;
    let launch = before.0.new_launch("term_1").await.unwrap();
    let opened = before.0.open_view("term_1", "prof1", "ses_root", &launch);
    let socket = opened.await.unwrap();
    before.stop().await;

    let after = Stage {
        opencode: OpenCode::new(stage.host.clone()),
        host: stage.host.clone(),
        ctx: stage.ctx.clone(),
    };
    after.attach("prof1", &server, "opencode").await;
    after
        .opencode
        .recover(&after.ctx, RecoverPoint::Views)
        .await;
    assert_eq!(
        after.opencode.0.showing("prof1", "ses_root").as_str(),
        "term_1"
    );
    after.host.told();
    let (status, _) = report(&socket, "POST /route", &launch, SHOWS_2).await;
    assert_eq!(status, 204);
    let moved = "moved term_1 ses_2 confirmed=true forked=false";
    assert_eq!(after.host.told(), [moved]);

    let dropped = TerminalEvent::Dropped;
    after.opencode.terminal("term_1", dropped).await;
    assert!(after.host.records.views.lock().is_empty());
    assert!(!std::fs::exists(&socket).unwrap());
    assert_eq!(after.opencode.0.saved_launch("term_1").await, "");
}

#[tokio::test]
async fn a_conversation_can_be_resumed_unless_its_server_says_that_it_is_gone() {
    let stage = stage(STATE_IDLE);
    let server = StandIn::open(|line| match line {
        "GET /api/session/ses_there" => Some((200, r#"{"data":{"id":"ses_there"}}"#.into())),
        "GET /api/session/ses_unread" => Some((500, "no".into())),
        _ => None,
    })
    .await;
    let check = async |id: &str, profile: &str| {
        let of = ConversationRef {
            profile: profile.into(),
            ..reference(id)
        };
        let refs = std::slice::from_ref(&of);
        let mut answers = stage.opencode.check(&stage.ctx, refs).await;
        let answer = answers.remove(&of).unwrap();
        (answer.resumable, answer.check_failed, answer.reason)
    };
    let there = (true, false, String::new());
    assert_eq!(check("ses_gone", "prof1").await, there);
    stage.attach("prof1", &server, "opencode").await;
    assert_eq!(check("ses_there", "prof1").await, there);
    let gone = "OpenCode conversation ses_gone is not in profile prof1's OpenCode server";
    assert_eq!(
        check("ses_gone", "prof1").await,
        (false, false, gone.into())
    );
    let unread = "GET /api/session/ses_unread: HTTP 500: no";
    assert_eq!(
        check("ses_unread", "prof1").await,
        (false, true, unread.into())
    );
    let nowhere = Known::NoProfile.to_string();
    assert_eq!(check("ses_there", "").await, (false, true, nowhere));
}
