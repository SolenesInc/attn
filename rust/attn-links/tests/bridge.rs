#![expect(
    clippy::print_stderr,
    reason = "bridge test logs diagnostic output to stderr"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::collections::HashMap;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;

use attn_harness::chatlog::{Failure, FailureKind};
use attn_links::bridge::{
    ATTACH_CHANNEL, AttachRequest, Build, BulkStream, CallErrorCode, Conn, CourierHold,
    CourierRequest, DialConfig, Handler, Handlers, INPUT_CHANNEL, Identity, Opened, Raw, Refusal,
    RejectReason, Route, ServerConfig, Unanswerable, answer, dial, serve_conn, serve_input,
};
use attn_machine::courier::{Message, Screen};
use attn_rt::{Clock, Lifetime};
use attn_terminals::ptybackend::{AttachInfo, OutputEvent};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::UnixStream;
use tokio::sync::{mpsc, oneshot};

fn machine(name: &str) -> Identity {
    Identity {
        daemon_id: format!("d-{name}"),
        name: name.into(),
        instance: "test".into(),
        build: Build {
            version: "1.0.0".into(),
            source_fingerprint: "same".into(),
            protocol_version: "1".into(),
        },
        ..Identity::default()
    }
}

struct Pair {
    life: Lifetime,
    home: Conn,
    _outpost: Conn,
    _dir: tempfile::TempDir,
}

impl Pair {
    async fn end(self) {
        self.home.close().await;
        self.life.end();
        self.life.wait(|_| {}).await;
    }
}

/// A home and an outpost that serves the channels of one kind.
async fn joined(kind: &str, handler: Handler) -> Pair {
    let (life, dir) = (Lifetime::new(), tempfile::tempdir().unwrap());
    let (near, far) = UnixStream::pair().unwrap();
    let handlers: Handlers = HashMap::from([(kind.into(), handler)]);
    let cfg = ServerConfig {
        life: life.clone(),
        clock: Clock::default(),
        host_key_path: dir.path().join("key"),
        own: Arc::new(|| Box::pin(async { machine("outpost") })),
        admit: None,
        before_answer: None,
        on_error: Some(Arc::new(|err| eprintln!("not served: {err}"))),
        handlers,
    };
    let (tell, joined) = oneshot::channel();
    let tell = Mutex::new(Some(tell));
    let ctx = life.ctx().clone();
    life.go("testServe", async move {
        let took = Arc::new(move |conn: Conn| -> attn_rt::BoxFuture<()> {
            let _ = tell.lock().take().unwrap().send(conn);
            Box::pin(async {})
        });
        let _ = serve_conn(&ctx, Raw::unix(far), cfg, took).await;
    });
    let dialed = DialConfig {
        life: life.clone(),
        clock: Clock::default(),
        conn: Raw::unix(near),
        pin: None,
        own: machine("home"),
        check_host_key: None,
        handlers: HashMap::new(),
        handlers_after: None,
        recognize: None,
        claimed: String::new(),
    };
    let (home, _) = dial(life.ctx(), dialed).await.unwrap();
    Pair {
        _outpost: joined.await.unwrap(),
        life,
        home,
        _dir: dir,
    }
}

/// The two ends of a file that goes from the home to the outpost.
async fn file() -> (Pair, BulkStream, BulkStream) {
    let (tell, mut opened) = mpsc::unbounded_channel();
    let handler: Handler = Arc::new(move |conn, incoming| {
        let (channel, requests) = incoming.accept();
        let _ = tell.send(conn.bulk(conn.ctx(), channel, requests));
        Box::pin(async {})
    });
    let pair = joined("file", handler).await;
    let ctx = pair.home.ctx();
    let (channel, requests) = pair.home.open(ctx, "file", b"").await.unwrap();
    let near = pair.home.bulk(ctx, channel, requests);
    (pair, near, opened.recv().await.unwrap())
}

fn made_up(bytes: usize) -> Vec<u8> {
    (0..bytes).map(|at| (at % 251) as u8).collect()
}

/// More than one chunk, the last of which is not full.
const BYTES: usize = 10_000;

#[tokio::test]
async fn a_file_written_whole_and_then_ended_arrives_whole() {
    let (pair, mut near, mut far) = file().await;
    near.write_all(&made_up(BYTES)).await.unwrap();
    near.close_write();
    let mut arrived = Vec::new();
    far.read_to_end(&mut arrived).await.unwrap();
    assert_eq!(arrived.len(), BYTES);
    assert_eq!(arrived, made_up(BYTES));
    pair.end().await;
}

#[tokio::test]
async fn a_peer_answers_what_was_written_without_a_flush() {
    let (pair, mut near, mut far) = file().await;
    let answers = async {
        let mut asked = vec![0; BYTES];
        far.read_exact(&mut asked).await.unwrap();
        far.write_all(&asked[..5]).await.unwrap();
    };
    let asks = async {
        near.write_all(&made_up(BYTES)).await.unwrap();
        let mut answer = [0; 5];
        near.read_exact(&mut answer).await.unwrap();
        answer
    };
    let ((), answer) = tokio::join!(answers, asks);
    assert_eq!(answer.as_slice(), &made_up(5));
    pair.end().await;
}

#[tokio::test]
async fn both_ways_to_write_a_file_follow_each_other() {
    let (pair, mut near, mut far) = file().await;
    near.write_all(&made_up(BYTES)).await.unwrap();
    assert_eq!(AsyncWriteExt::write(&mut near, b"").await.unwrap(), 0);
    near.write(b"then this").await.unwrap();
    near.write_all(b", and this").await.unwrap();
    near.close_write();
    let mut arrived = Vec::new();
    far.read_to_end(&mut arrived).await.unwrap();
    assert_eq!(
        arrived,
        [&made_up(BYTES)[..], b"then this, and this"].concat()
    );
    pair.end().await;
}

/// Asks a writer once, as a caller does that stops waiting.
async fn asked_once(to: &mut BulkStream, data: &[u8]) -> Poll<std::io::Result<usize>> {
    poll_fn(|cx| Poll::Ready(Pin::new(&mut *to).poll_write(cx, data))).await
}

#[tokio::test]
async fn a_write_that_was_given_up_neither_counts_for_the_next_nor_goes_twice() {
    let (pair, mut near, mut far) = file().await;
    assert!(asked_once(&mut near, b"given up, ").await.is_pending());
    assert_eq!(near.write(b"then ").await.unwrap(), ());
    assert!(asked_once(&mut near, b"one ").await.is_pending());
    assert_eq!(
        AsyncWriteExt::write(&mut near, b"one two").await.unwrap(),
        4
    );
    assert!(asked_once(&mut near, b"three ").await.is_pending());
    assert_eq!(AsyncWriteExt::write(&mut near, b"end").await.unwrap(), 3);
    near.shutdown().await.unwrap();
    let mut arrived = String::new();
    far.read_to_string(&mut arrived).await.unwrap();
    assert_eq!(arrived, "given up, then one three end");
    pair.end().await;
}

#[tokio::test]
async fn a_terminal_that_ended_before_its_reader_caught_up_arrives_whole() {
    let (tell, mut ended) = mpsc::unbounded_channel();
    let handler: Handler = Arc::new(move |conn, incoming| {
        let tell = tell.clone();
        Box::pin(async move {
            let ctx = conn.ctx().clone();
            let shown = conn.serve_attach(&ctx, incoming, async |_| {
                let (events, received) = mpsc::channel(3);
                for seq in 1..=3 {
                    let data = b"last words".to_vec();
                    events
                        .send(OutputEvent::Output { data, seq })
                        .await
                        .unwrap();
                }
                Ok(Opened {
                    info: AttachInfo::default(),
                    events: received,
                    close: Box::pin(async move { tell.send(()).unwrap() }),
                })
            });
            shown.await.unwrap();
        })
    });
    let pair = joined(ATTACH_CHANNEL, handler).await;
    let ctx = pair.home.ctx();
    let attached = pair.home.attach(ctx, AttachRequest::default()).await;
    let mut attached = attached.unwrap();
    ended.recv().await.unwrap();
    let after_the_end = pair.home.open(ctx, "nobody serves this", b"").await;
    assert!(after_the_end.is_err());
    let mut seen = Vec::new();
    while let Some(event) = attached.events.recv().await {
        seen.push(event.seq());
        attached.stream.acknowledge();
    }
    assert_eq!(seen, [1, 2, 3]);
    pair.end().await;
}

/// Holds the screen as a courier does, whose messages end when it is dropped.
struct Hold {
    tell: mpsc::UnboundedSender<String>,
    _screen: Screen,
}

impl CourierHold for Hold {
    fn ack(&self, applied: i64) {
        let _ = self.tell.send(format!("applied {applied}"));
    }

    fn leave(&self) {
        let _ = self.tell.send("left".into());
    }

    fn close(&self) {
        let _ = self.tell.send("closed".into());
    }
}

#[tokio::test]
async fn a_courier_hears_what_a_screen_applied_before_it_left() {
    for leaves in ["leave", "drop", "close"] {
        let (tell, mut told) = mpsc::unbounded_channel();
        let life = Lifetime::new();
        let serving = life.clone();
        let handler: Handler = Arc::new(move |conn, incoming| {
            let tell = tell.clone();
            serving.go("testCourier", async move {
                let ctx = conn.ctx().clone();
                let carried = conn.serve_courier(&ctx, incoming, async |_, screen: Screen| {
                    (screen.send)(Message {
                        n: 1,
                        fresh: true,
                        deflated: b"load".to_vec().into(),
                    });
                    Ok(Hold {
                        tell,
                        _screen: screen,
                    })
                });
                carried.await.unwrap();
            });
            Box::pin(async {})
        });
        let pair = joined("courier", handler).await;
        let (sends, mut sent) = mpsc::unbounded_channel();
        let screen = Screen {
            send: Box::new(move |message| {
                let _ = sends.send(message.n);
            }),
            end: Box::new(|_| {}),
            lost: Box::new(|_| {}),
        };
        let request = CourierRequest {
            session: "chat".into(),
            courier: "one".into(),
            resume: None,
        };
        let stream = pair.home.courier(pair.home.ctx(), &request, screen).await;
        let stream = stream.unwrap();
        stream.ack(sent.recv().await.unwrap());
        match leaves {
            "leave" => stream.leave(),
            "close" => stream.close(),
            _ => drop(stream),
        }
        let last = if leaves == "close" { "closed" } else { "left" };
        let mut heard = Vec::new();
        while heard.last().is_none_or(|heard| heard != last) {
            heard.push(told.recv().await.unwrap());
        }
        assert_eq!(heard, ["applied 1", last], "{leaves}");
        pair.end().await;
        life.end();
        life.wait(|_| {}).await;
    }
}

#[tokio::test]
async fn inputs_are_answered_though_nothing_readable_follows_them() {
    for last in ["", "no JSON\n"] {
        let handler: Handler = Arc::new(|_, incoming| {
            Box::pin(serve_input(incoming, |request, answer| {
                let request: Value = serde_json::from_str(request.text()).unwrap();
                answer.answer(Err(format!("input {request}").into()));
                Box::pin(async {})
            }))
        });
        let pair = joined("input", handler).await;
        let opened = pair.home.open(pair.home.ctx(), "input", b"").await;
        let (channel, _requests) = opened.unwrap();
        let typed = |id: u64| format!("{}\n", json!({"id": id, "request": id * 10}));
        let typed = [typed(1), typed(2), last.to_string()].concat();
        channel.write(typed.as_bytes()).await.unwrap();
        channel.close_write();
        let (mut answers, mut chunk) = (Vec::new(), [0; 256]);
        while let count @ 1.. = channel.read(&mut chunk).await.unwrap() {
            answers.extend_from_slice(&chunk[..count]);
        }
        let answers = String::from_utf8(answers).unwrap();
        assert_eq!(
            answers,
            "{\"id\":1,\"error\":\"input 10\"}\n{\"id\":2,\"error\":\"input 20\"}\n"
        );
        pair.end().await;
    }
}

#[tokio::test]
async fn call_carries_typed_error_codes_legacy_compat_and_chat_failure() {
    let expected_failure = Failure {
        kind: FailureKind::RateLimited,
        details: "429 too many requests".into(),
        model: "claude-opus".into(),
        limit: "daily".into(),
        resets_at: 1_700_000_000,
        no_model: false,
        not_sent: false,
    };
    let failure_for_handler = expected_failure.clone();
    let handler: Handler = Arc::new(move |conn, incoming| {
        let failure = failure_for_handler.clone();
        Box::pin(async move {
            let ctx = conn.ctx().clone();
            let raw_case = serde_json::from_slice::<Value>(incoming.header())
                .ok()
                .and_then(|v| v["case"].as_str().map(String::from));
            if raw_case.as_deref() == Some("unknown_code") {
                let (channel, _) = incoming.accept();
                let line =
                    b"{\"error\":\"session not found: future\",\"error_code\":\"future_code\"}\n";
                channel.write(line).await.unwrap();
                channel.close_write();
                return;
            }
            if raw_case.as_deref() == Some("prohibited_reject") {
                incoming.reject(RejectReason::Prohibited, "session not found: rejected");
                return;
            }
            answer(&ctx, incoming, async move |_, frame| {
                let request: Value = serde_json::from_slice(&frame).unwrap();
                match request["case"].as_str().unwrap() {
                    "rewritten_not_found" => Err(Unanswerable {
                        reason: "remote pty vanished completely".into(),
                        error_code: Some(CallErrorCode::SessionNotFound),
                        failure: None,
                    }),
                    "other_with_phrase" => Err(Unanswerable {
                        reason: "session not found in database".into(),
                        error_code: Some(CallErrorCode::Other),
                        failure: None,
                    }),
                    "legacy_omitted_match" => {
                        Err(Unanswerable::from("session not found: t-old".to_string()))
                    }
                    "legacy_omitted_other" => {
                        Err(Unanswerable::from("permission denied".to_string()))
                    }
                    "chat_failure" => Err(Unanswerable {
                        reason: "session not found in provider log".into(),
                        error_code: Some(CallErrorCode::Other),
                        failure: Some(failure),
                    }),
                    other => Ok::<Value, Unanswerable>(json!({"echo": other})),
                }
            })
            .await;
        })
    });
    let pair = joined("call", handler).await;
    let ctx = pair.home.ctx();
    let route = Route::default();

    let call_err = |case: &'static str| {
        let home = pair.home.clone();
        let route = route.clone();
        async move {
            home.call(home.ctx(), "call", &json!({"case": case}), &route)
                .await
                .unwrap_err()
        }
    };

    let err = call_err("rewritten_not_found").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(
        rejected.reason.to_string(),
        "remote pty vanished completely"
    );
    assert_eq!(rejected.error_code, Some(CallErrorCode::SessionNotFound));
    assert!(rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = call_err("other_with_phrase").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.error_code, Some(CallErrorCode::Other));
    assert!(!rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = call_err("unknown_code").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.error_code, Some(CallErrorCode::Other));
    assert!(!rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = call_err("legacy_omitted_match").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.error_code, Some(CallErrorCode::SessionNotFound));
    assert!(rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = call_err("legacy_omitted_other").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.error_code, None);
    assert!(!rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = call_err("prohibited_reject").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.code, Some(RejectReason::Prohibited));
    assert_eq!(rejected.error_code, Some(CallErrorCode::SessionNotFound));
    assert!(rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = call_err("chat_failure").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.error_code, Some(CallErrorCode::Other));
    assert!(!rejected.is_session_not_found());
    assert_eq!(rejected.failure, Some(expected_failure));

    let ok = pair
        .home
        .call(ctx, "call", &json!({"case": "ok"}), &route)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(ok.text()).unwrap()["echo"],
        "ok"
    );
    pair.end().await;
}

#[tokio::test]
async fn input_carries_typed_error_codes_and_legacy_compat() {
    let handler: Handler = Arc::new(|_, incoming| {
        Box::pin(serve_input(incoming, |request, answer| {
            let request: Value = serde_json::from_str(request.text()).unwrap();
            let done = match request["case"].as_str().unwrap() {
                "rewritten_not_found" => Err(Unanswerable {
                    reason: "terminal vanished on remote host".into(),
                    error_code: Some(CallErrorCode::SessionNotFound),
                    failure: None,
                }),
                "other_with_phrase" => Err(Unanswerable {
                    reason: "session not found in audit log".into(),
                    error_code: Some(CallErrorCode::Other),
                    failure: None,
                }),
                "legacy_omitted_match" => {
                    Err(Unanswerable::from("session not found: t-old".to_string()))
                }
                "legacy_omitted_other" => Err(Unanswerable::from("queue full".to_string())),
                _ => Ok(()),
            };
            answer.answer(done);
            Box::pin(async {})
        }))
    });
    let pair = joined(INPUT_CHANNEL, handler).await;

    let send = |case: &str| {
        let (tell, told) = oneshot::channel();
        pair.home.send(
            &json!({"case": case}),
            Box::new(move |done| {
                let _ = tell.send(done);
            }),
        );
        told
    };

    let err = send("rewritten_not_found").await.unwrap().unwrap_err();
    let rejected = err.call_rejected().unwrap();
    assert_eq!(
        rejected.reason.to_string(),
        "terminal vanished on remote host"
    );
    assert_eq!(rejected.error_code, Some(CallErrorCode::SessionNotFound));
    assert!(rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = send("other_with_phrase").await.unwrap().unwrap_err();
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.error_code, Some(CallErrorCode::Other));
    assert!(!rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = send("legacy_omitted_match").await.unwrap().unwrap_err();
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.error_code, Some(CallErrorCode::SessionNotFound));
    assert!(rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = send("legacy_omitted_other").await.unwrap().unwrap_err();
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.error_code, None);
    assert!(!rejected.is_session_not_found());
    assert!(!rejected.transient());

    send("ok").await.unwrap().unwrap();
    pair.end().await;
}

#[tokio::test]
async fn attach_carries_structured_error_codes_and_rolling_upgrade_compat() {
    let handler: Handler = Arc::new(|conn, incoming| {
        Box::pin(async move {
            let ctx = conn.ctx().clone();
            let terminal = serde_json::from_slice::<Value>(incoming.header())
                .ok()
                .and_then(|v| v["Terminal"].as_str().map(String::from));
            if terminal.as_deref() == Some("legacy_server_match") {
                incoming.reject(RejectReason::Prohibited, "session not found: legacy");
                return;
            }
            if terminal.as_deref() == Some("legacy_server_other") {
                incoming.reject(RejectReason::Prohibited, "permission denied");
                return;
            }
            if terminal.as_deref() == Some("structured_unknown_code") {
                let (channel, _) = incoming.accept();
                let line =
                    b"{\"Error\":\"session not found: future\",\"ErrorCode\":\"future_code\"}\n";
                channel.write(line).await.unwrap();
                channel.close_write();
                return;
            }
            let _ = conn
                .serve_attach(&ctx, incoming, async |asked| {
                    match asked.terminal.as_str() {
                        "rewritten_not_found" => Err(Unanswerable {
                            reason: "pty disappeared on remote host".into(),
                            error_code: Some(CallErrorCode::SessionNotFound),
                            failure: None,
                        }),
                        "other_with_phrase" => Err(Unanswerable {
                            reason: "session not found in workspace".into(),
                            error_code: Some(CallErrorCode::Other),
                            failure: None,
                        }),
                        "omitted_code_match" => {
                            Err(Unanswerable::from("session not found: omitted".to_string()))
                        }
                        "legacy_client_not_found" => Err(Unanswerable {
                            reason: "session not found: old-peer".into(),
                            error_code: Some(CallErrorCode::SessionNotFound),
                            failure: None,
                        }),
                        _ => {
                            let (_events, received) = mpsc::channel(1);
                            Ok(Opened {
                                info: AttachInfo::default(),
                                events: received,
                                close: Box::pin(async {}),
                            })
                        }
                    }
                })
                .await;
        })
    });
    let pair = joined(ATTACH_CHANNEL, handler).await;
    let ctx = pair.home.ctx();

    let attach_err = |terminal: &str| {
        let home = pair.home.clone();
        let req = AttachRequest {
            terminal: terminal.into(),
            ..AttachRequest::default()
        };
        async move { home.attach(home.ctx(), req).await.err().unwrap() }
    };

    let err = attach_err("rewritten_not_found").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(
        rejected.reason.to_string(),
        "pty disappeared on remote host"
    );
    assert_eq!(rejected.code, None);
    assert_eq!(rejected.error_code, Some(CallErrorCode::SessionNotFound));
    assert!(rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = attach_err("other_with_phrase").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.code, None);
    assert_eq!(rejected.error_code, Some(CallErrorCode::Other));
    assert!(!rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = attach_err("structured_unknown_code").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.code, None);
    assert_eq!(rejected.error_code, Some(CallErrorCode::Other));
    assert!(!rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = attach_err("omitted_code_match").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.code, None);
    assert_eq!(rejected.error_code, Some(CallErrorCode::SessionNotFound));
    assert!(rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = attach_err("legacy_server_match").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.code, Some(RejectReason::Prohibited));
    assert_eq!(rejected.error_code, Some(CallErrorCode::SessionNotFound));
    assert!(rejected.is_session_not_found());
    assert!(!rejected.transient());

    let err = attach_err("legacy_server_other").await;
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.code, Some(RejectReason::Prohibited));
    assert_eq!(rejected.error_code, None);
    assert!(!rejected.is_session_not_found());
    assert!(!rejected.transient());

    let legacy_header =
        b"{\"Terminal\":\"legacy_client_not_found\",\"Subscriber\":\"\",\"Options\":{\"OmitReplay\":false}}\n";
    let err = pair
        .home
        .open(ctx, ATTACH_CHANNEL, legacy_header)
        .await
        .err()
        .unwrap();
    let rejected = err.call_rejected().unwrap();
    assert_eq!(rejected.code, Some(RejectReason::Prohibited));
    assert_eq!(rejected.error_code, Some(CallErrorCode::SessionNotFound));
    assert_eq!(rejected.reason.to_string(), "session not found: old-peer");
    assert!(rejected.is_session_not_found());
    assert!(!rejected.transient());

    let attached = pair
        .home
        .attach(
            ctx,
            AttachRequest {
                terminal: "ok".into(),
                ..AttachRequest::default()
            },
        )
        .await
        .unwrap();
    attached.stream.close();
    pair.end().await;
}

#[tokio::test]
async fn refusal_carries_move_id_independent_of_detail_wording() {
    let (life, dir) = (Lifetime::new(), tempfile::tempdir().unwrap());
    let (near, far) = UnixStream::pair().unwrap();
    let cfg = ServerConfig {
        life: life.clone(),
        clock: Clock::default(),
        host_key_path: dir.path().join("key"),
        own: Arc::new(|| Box::pin(async { machine("outpost") })),
        admit: Some(Arc::new(|_| {
            Box::pin(async {
                Some(
                    Refusal::new("moved", "completely rewritten prose without any identifier")
                        .for_move("mv-42"),
                )
            })
        })),
        before_answer: None,
        on_error: None,
        handlers: Handlers::new(),
    };
    let ctx = life.ctx().clone();
    life.go("testServeRefusal", async move {
        let took = Arc::new(|_: Conn| -> attn_rt::BoxFuture<()> { Box::pin(async {}) });
        let _ = serve_conn(&ctx, Raw::unix(far), cfg, took).await;
    });
    let dialed = dial(
        life.ctx(),
        DialConfig {
            life: life.clone(),
            clock: Clock::default(),
            conn: Raw::unix(near),
            pin: None,
            own: machine("home"),
            check_host_key: None,
            handlers: Handlers::new(),
            handlers_after: None,
            recognize: None,
            claimed: String::new(),
        },
    )
    .await
    .err()
    .unwrap();
    let refusal = dialed.err.refusal().unwrap();
    assert_eq!(refusal.reason, "moved");
    assert_eq!(refusal.move_id.as_deref(), Some("mv-42"));
    assert_eq!(
        refusal.detail.to_string(),
        "completely rewritten prose without any identifier"
    );
    life.end();
    life.wait(|_| {}).await;
}
