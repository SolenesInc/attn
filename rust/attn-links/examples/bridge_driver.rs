//! A daemon of made-up machines behind Go's tests of the bridge. internal/bridge writes one order a line, and reads what
//! came of it and what the bridge does by itself.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use attn_links::bridge::{
    self, AttachRequest, Build, BulkStream, Conn, CourierRequest, DialConfig, Handler, Handlers,
    Identity, NewChannel, Opened, Pin, Raw, Route, ServerConfig,
};
use attn_machine::courier::{Couriers, Load, Message, Screen, Source};
use attn_rt::{BoxFuture, CancelCtx, Clock, Lifetime};
use attn_terminals::pty::{AttachBlock, KittyPlacement};
use attn_terminals::ptybackend::{AttachInfo, OutputEvent};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};

/// How many loads the made-up chat has before it waits for more, which never come.
const LOADS: i64 = 40;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Order {
    id: u64,
    op: String,
    /// The bridge it is for, by the name that its dialing side gives itself.
    bridge: String,
    socket: String,
    host_key: PathBuf,
    build: String,
    instance: String,
    pin: Option<(String, String)>,
    request: Value,
    count: usize,
    bytes: usize,
    resume: Option<i64>,
}

#[expect(clippy::print_stdout, reason = "the answers go to Go on it")]
fn say(line: &Value) {
    println!("{line}");
}

struct Driver {
    life: Lifetime,
    couriers: Arc<Couriers>,
    bridges: Mutex<HashMap<String, watch::Sender<Bridged>>>,
}

/// Nothing while it may still come up, and then the bridge, or none when a later one came up first.
type Bridged = Option<Option<Conn>>;

fn identity(order: &Order) -> Identity {
    Identity {
        daemon_id: "rust-daemon".into(),
        name: "rust box".into(),
        instance: order.instance.clone(),
        home: "/home/rust".into(),
        build: Build {
            version: order.build.clone(),
            source_fingerprint: "same".into(),
            protocol_version: "1".into(),
        },
        ..Identity::default()
    }
}

fn digest(data: &[u8]) -> String {
    let sum = Sha256::digest(data);
    sum.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The bytes that both languages make up for one terminal or file.
fn made_up(bytes: usize) -> Vec<u8> {
    (0..bytes).map(|at| (at * 7 + at / 251) as u8).collect()
}

fn wanted(terminal: &str) -> usize {
    terminal.parse().unwrap_or(0)
}

async fn terminal(bytes: usize, events: mpsc::Sender<OutputEvent>) {
    let output = made_up(bytes);
    let resize = OutputEvent::Resize {
        cols: 100,
        rows: 30,
        xpixel: 9,
        ypixel: 18,
    };
    let placements = OutputEvent::Placements {
        seq: 2,
        placements: vec![KittyPlacement {
            image_id: 5,
            z: -1,
            image_generation: u64::MAX,
            ..KittyPlacement::default()
        }],
    };
    let mut seq = 0;
    for event in [resize, placements] {
        if events.send(event).await.is_err() {
            return;
        }
    }
    for chunk in output.chunks(48 << 10) {
        seq += 1;
        let data = chunk.to_vec();
        if events
            .send(OutputEvent::Output { data, seq })
            .await
            .is_err()
        {
            return;
        }
    }
    let reason = "subscriber overflow".into();
    let _ = events.send(OutputEvent::Desync { reason }).await;
}

fn made_up_info() -> AttachInfo {
    AttachInfo {
        last_seq: 7,
        cols: 80,
        rows: 24,
        pid: 4242,
        running: true,
        exit_code: None,
        exit_signal: Some("SIGHUP".into()),
        ghostty_snapshot: vec![0, 255, 10],
        ghostty_snapshot_format: "vt".into(),
        ghostty_blocks: vec![AttachBlock {
            id: 3,
            prompt_row: -4,
            input_row: Some(1),
            command: Some("ls <&> \u{2028}".into()),
            exit_code: Some(2),
            ..AttachBlock::default()
        }],
        ghostty_placements: Vec::new(),
        ghostty_scrollback_truncated: true,
    }
}

fn chat() -> Source {
    let mut next = 0;
    Box::new(move |ctx: CancelCtx| {
        next += 1;
        let n = next;
        Box::pin(async move {
            if n > LOADS {
                ctx.done().await;
                return Err("the chat ended".into());
            }
            Ok(Load {
                bytes: format!("load {n} {}", "x".repeat(400)).into_bytes(),
                fresh: n == 1,
            })
        })
    })
}

async fn copy_back(stream: BulkStream) {
    let (mut read, mut write) = tokio::io::split(stream);
    let _ = tokio::io::copy(&mut read, &mut write).await;
    let _ = write.shutdown().await;
    let mut rest = [0; 64];
    while matches!(read.read(&mut rest).await, Ok(count) if count > 0) {}
}

impl Driver {
    fn handlers(self: &Arc<Self>) -> Handlers {
        let serves = |serve: fn(Arc<Driver>, Conn, NewChannel) -> BoxFuture<()>| -> Handler {
            let driver = self.clone();
            Arc::new(move |conn, incoming| {
                let work = serve(driver.clone(), conn, incoming);
                driver.life.go("driverChannel", work);
                Box::pin(async {})
            })
        };
        HashMap::from([
            (
                "call".into(),
                serves(|_, conn, incoming| {
                    Box::pin(async move {
                        let header = String::from_utf8(bridge::call_header(&incoming)).unwrap();
                        let ctx = conn.ctx().clone();
                        bridge::answer(&ctx, incoming, async |ctx, request| {
                            let request: Value = serde_json::from_slice(&request).unwrap();
                            match request["cmd"].as_str() {
                                Some("fail") => Err("this call <fails>".to_string()),
                                Some("wait") => {
                                    ctx.done().await;
                                    say(&json!({"event": "call_canceled"}));
                                    Ok(Value::Null)
                                }
                                _ => {
                                    let bytes = request["text"].as_str().unwrap_or("").len();
                                    Ok(json!({"header": header.len(), "bytes": bytes, "cmd": request["cmd"]}))
                                }
                            }
                        })
                        .await;
                    })
                }),
            ),
            (
                "input".into(),
                serves(|_, _, incoming| {
                    Box::pin(bridge::serve_input(incoming, |request, answer| {
                        let request: Value = serde_json::from_str(request.text()).unwrap();
                        answer.answer(match request["n"].as_u64() {
                            Some(n) if n % 3 == 2 => Err(format!("input {n}").into()),
                            _ => Ok(()),
                        });
                        Box::pin(async {})
                    }))
                }),
            ),
            (
                "attach".into(),
                serves(|driver, conn, incoming| {
                    Box::pin(async move {
                        let ctx = conn.ctx().clone();
                        let served = conn.serve_attach(&ctx, incoming, async |request| {
                            if request.terminal == "gone" {
                                return Err(String::from("session not found: gone").into());
                            }
                            let (events, received) = mpsc::channel(4);
                            let bytes = wanted(&request.terminal);
                            driver.life.go("driverTerminal", terminal(bytes, events));
                            Ok(Opened {
                                info: made_up_info(),
                                events: received,
                                close: Box::pin(async {
                                    say(&json!({"event": "terminal_closed"}))
                                }),
                            })
                        });
                        let _ = served.await;
                    })
                }),
            ),
            (
                "file".into(),
                serves(|_, conn, incoming| {
                    Box::pin(async move {
                        let ctx = conn.ctx().clone();
                        let (channel, requests) = incoming.accept();
                        copy_back(conn.bulk(&ctx, channel, requests)).await;
                    })
                }),
            ),
            (
                "courier".into(),
                serves(|driver, conn, incoming| {
                    Box::pin(async move {
                        let ctx = conn.ctx().clone();
                        let couriers = driver.couriers.clone();
                        let served = conn.serve_courier(&ctx, incoming, async |request, screen| {
                            let opens = async |_| Ok(chat());
                            couriers
                                .carry(&request.courier, request.resume, screen, opens)
                                .await
                        });
                        let _ = served.await;
                    })
                }),
            ),
        ])
    }

    fn took(&self, name: &str, conn: Conn) {
        let mut bridges = self.bridges.lock();
        for (other, bridge) in &*bridges {
            if other != name && bridge.borrow().is_none() {
                bridge.send_replace(Some(None));
            }
        }
        bridges
            .entry(name.into())
            .or_default()
            .send_replace(Some(Some(conn)));
    }

    async fn bridge(&self, name: &str) -> Result<Conn, String> {
        let mut bridge = self
            .bridges
            .lock()
            .entry(name.into())
            .or_default()
            .subscribe();
        let came = bridge
            .wait_for(Option::is_some)
            .await
            .map_err(|err| err.to_string())?;
        let came: Bridged = came.clone();
        came.flatten().ok_or_else(|| "no bridge".to_string())
    }

    async fn serve(self: Arc<Self>, order: Order) -> Result<Value, String> {
        let listener = UnixListener::bind(&order.socket).map_err(|err| err.to_string())?;
        let own = identity(&order);
        let taking = self.clone();
        let cfg = ServerConfig {
            life: self.life.clone(),
            clock: Clock::default(),
            host_key_path: order.host_key,
            own: Arc::new(move || {
                let own = own.clone();
                Box::pin(async move { own })
            }),
            admit: None,
            before_answer: None,
            on_error: Some(Arc::new(|err| {
                say(
                    &json!({"event": "not_bridged", "error": err.to_string(), "kind": err.error_kind()}),
                );
            })),
            handlers: self.handlers(),
        };
        let ctx = self.life.ctx().clone();
        self.life.go("driverServe", async move {
            let took = Arc::new(move |conn: Conn| -> BoxFuture<()> {
                let name = conn.peer().name.clone();
                taking.took(&name, conn);
                Box::pin(async {})
            });
            let _ = bridge::serve(&ctx, listener, cfg, took).await;
        });
        Ok(Value::Null)
    }

    async fn dial(self: Arc<Self>, order: Order) -> Result<Value, String> {
        let own = Identity {
            name: order.bridge.clone(),
            ..identity(&order)
        };
        let stream = UnixStream::connect(&order.socket)
            .await
            .map_err(|err| err.to_string())?;
        let pin = order.pin.map(|(host_key, daemon_id)| Pin {
            host_key,
            daemon_id,
        });
        let dialed = bridge::dial(
            self.life.ctx(),
            DialConfig {
                life: self.life.clone(),
                clock: Clock::default(),
                conn: Raw::unix(stream),
                pin,
                own,
                check_host_key: None,
                handlers: self.handlers(),
                handlers_after: None,
                recognize: None,
                claimed: String::new(),
            },
        );
        let (conn, seen) = dialed.await.map_err(|failed| failed.err.to_string())?;
        self.took(&order.bridge, conn.clone());
        Ok(json!({
            "host_key": seen.host_key, "daemon_id": seen.daemon_id, "fingerprint": seen.fingerprint(),
            "peer": conn.peer(),
        }))
    }

    async fn call(conn: Conn, order: Order) -> Result<Value, String> {
        let route = ["cmd", "terminal_id"].into_iter().filter_map(|field| {
            let value = order.request[field].as_str()?;
            Some((field.to_string(), value.to_string()))
        });
        let route: Route = route.collect();
        let answered = conn.call(conn.ctx(), "call", &order.request, &route).await;
        let answered = answered.map_err(|err| err.to_string())?;
        serde_json::from_str(answered.text()).map_err(|err| err.to_string())
    }

    async fn input(conn: Conn, order: Order) -> Value {
        let (tell, mut told) = mpsc::unbounded_channel();
        for n in 0..order.count {
            let tell = tell.clone();
            let heard = move |done: Result<(), bridge::Error>| {
                let _ = tell.send(done.err().map(|err| err.to_string()).unwrap_or_default());
            };
            conn.send(&json!({"n": n}), Box::new(heard));
        }
        drop(tell);
        let mut answers = Vec::new();
        while let Some(answer) = told.recv().await {
            answers.push(answer);
        }
        json!(answers)
    }

    async fn attach(conn: Conn, order: Order) -> Result<Value, String> {
        let request = AttachRequest {
            terminal: order.request.as_str().unwrap_or_default().into(),
            ..AttachRequest::default()
        };
        let attached = conn.attach(conn.ctx(), request).await;
        let mut attached = attached.map_err(|err| err.to_string())?;
        let (mut output, mut kinds) = (Vec::new(), Vec::new());
        while let Some(event) = attached.events.recv().await {
            if kinds.last() != Some(&event.kind()) {
                kinds.push(event.kind());
            }
            if let OutputEvent::Output { data, .. } = event {
                output.extend(data);
            }
            attached.stream.acknowledge();
        }
        let right = attached.info == made_up_info();
        Ok(json!({"info": right, "kinds": kinds, "bytes": output.len(), "digest": digest(&output)}))
    }

    async fn file(conn: Conn, order: Order) -> Result<Value, String> {
        let words = |err: bridge::Error| err.to_string();
        let ctx = conn.ctx();
        let (channel, requests) = conn.open(ctx, "file", b"{}").await.map_err(words)?;
        let stream = conn.bulk(ctx, channel, requests);
        let writes = async {
            stream.write(&made_up(order.bytes)).await.map_err(words)?;
            stream.close_write();
            Ok::<_, String>(())
        };
        let reads = async {
            let (mut held, mut chunk) = (Vec::new(), vec![0; 64 << 10]);
            loop {
                match stream.read(&mut chunk).await.map_err(words)? {
                    0 => return Ok(held),
                    count => held.extend_from_slice(&chunk[..count]),
                }
            }
        };
        let ((), back) = tokio::try_join!(writes, reads)?;
        Ok(json!({"bytes": back.len(), "digest": digest(&back)}))
    }

    /// Takes messages until it has as many as asked, or the bridge is gone, and leaves.
    async fn courier(conn: Conn, order: Order) -> Result<Value, String> {
        let (tell, mut told) = mpsc::unbounded_channel::<Result<Message, String>>();
        let (sends, ends, loses) = (tell.clone(), tell.clone(), tell);
        let screen = Screen {
            send: Box::new(move |message| drop(sends.send(Ok(message)))),
            end: Box::new(move |why| drop(ends.send(Err(format!("ended: {why}"))))),
            lost: Box::new(move |why| drop(loses.send(Err(format!("lost: {why}"))))),
        };
        let request = CourierRequest {
            session: "chat".into(),
            courier: "one".into(),
            resume: order.resume,
        };
        let stream = conn.courier(conn.ctx(), &request, screen).await;
        let stream = stream.map_err(|err| err.to_string())?;
        let (mut messages, mut last) = (Vec::new(), String::new());
        while messages.len() < order.count {
            match told.recv().await {
                Some(Ok(message)) => {
                    stream.ack(message.n);
                    messages.push(json!({"n": message.n, "fresh": message.fresh, "deflated": STANDARD.encode(&message.deflated)}));
                }
                Some(Err(why)) => {
                    last = why;
                    break;
                }
                None => break,
            }
        }
        if order.op == "courier_close" {
            stream.close();
        }
        Ok(json!({"messages": messages, "end": last}))
    }

    async fn obey(self: Arc<Self>, order: Order) -> Result<Value, String> {
        match order.op.as_str() {
            "serve" => return self.serve(order).await,
            "dial" => return self.dial(order).await,
            _ => {}
        }
        let conn = self.bridge(&order.bridge).await?;
        match order.op.as_str() {
            "call" => Driver::call(conn, order).await,
            "input" => Ok(Driver::input(conn, order).await),
            "attach" => Driver::attach(conn, order).await,
            "file" => Driver::file(conn, order).await,
            "courier" | "courier_close" => Driver::courier(conn, order).await,
            "close" => {
                conn.close().await;
                Ok(Value::Null)
            }
            "ended" => Ok(json!(conn.err().await.to_string())),
            other => Err(format!("driver: no order {other}")),
        }
    }
}

#[tokio::main]
async fn main() {
    let life = Lifetime::new();
    let driver = Arc::new(Driver {
        couriers: Arc::new(Couriers::new(life.clone(), Clock::default())),
        life: life.clone(),
        bridges: Mutex::default(),
    });
    let mut orders = BufReader::new(tokio::io::stdin()).lines();
    while let Ok(Some(line)) = orders.next_line().await {
        let order: Order = serde_json::from_str(&line).expect("an order is JSON");
        let (id, driver) = (order.id, driver.clone());
        life.go("driverOrder", async move {
            let done = driver.obey(order).await;
            let (result, error) = match done {
                Ok(result) => (result, String::new()),
                Err(error) => (Value::Null, error),
            };
            say(&json!({"id": id, "result": result, "error": error}));
        });
    }
    life.end();
    #[expect(
        clippy::disallowed_methods,
        reason = "it guards the example against a hang"
    )]
    let stopped = tokio::time::timeout(Duration::from_secs(20), life.wait(|_| {})).await;
    say(&json!({"event": "stopped", "clean": stopped.is_ok(), "left": life.stragglers()}));
}
