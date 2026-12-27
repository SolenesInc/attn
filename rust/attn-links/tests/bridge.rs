#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    clippy::print_stdout,
    clippy::print_stderr
)]

use std::collections::HashMap;
use std::future::poll_fn;
use std::pin::Pin;
use std::sync::Arc;
use std::task::Poll;

use attn_links::bridge::{
    ATTACH_CHANNEL, AttachRequest, Build, BulkStream, Conn, CourierHold, CourierRequest,
    DialConfig, Handler, Handlers, Identity, Opened, Raw, ServerConfig, dial, serve_conn,
    serve_input,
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
                answer.answer(Err(format!("input {request}")));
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
