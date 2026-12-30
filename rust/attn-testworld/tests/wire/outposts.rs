#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use attn_harness::sessionstate::STATE_RECOVERABLE;
use attn_links::bridge::{
    ATTACH_CHANNEL, Channel, Conn, DialConfig, Handler, Handlers, Identity, NewChannel, Raw,
    RejectReason, Requests, ServerConfig, dial, serve_conn,
};
use attn_protocol::go_values::STATE_IDLE;
use attn_protocol::{
    AttachResultMessage, AttachSessionMessage, OutpostsUpdatedMessage, RoutingResultMessage,
    SessionExitedMessage, SetMachineGroupsMessage,
};
use attn_rt::{Clock, Lifetime};
use attn_testworld::{App, CLAUDE, World};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;
use uuid::Uuid;

const LIST: &str = "outposts_updated";

const PROXY_CHANNELS: [&str; 15] = [
    "call",
    "input",
    ATTACH_CHANNEL,
    "file",
    "file-ticket",
    "copy",
    "recover",
    "notebook",
    "notebook-attnsync",
    "forward",
    "attn-app",
    "brout",
    "artifact",
    "courier",
    "module-program",
];

#[test]
fn an_app_is_sent_the_outposts_list_again_only_when_it_says_something_new() {
    let mut w = World::with_fake_terminals();
    let app = w.app();

    group_home(&app, "studio");
    app.await_event(LIST, |list| shows(list, "studio"));
    group_home(&app, "studio");
    group_home(&app, "attic");
    app.await_event(LIST, |list| shows(list, "attic"));

    let lists: Vec<OutpostsUpdatedMessage> = app.take_events(LIST);
    let repeated: Vec<_> = lists.iter().filter(|list| shows(list, "studio")).collect();
    assert!(
        repeated.is_empty(),
        "the app had this list already: {repeated:?}"
    );
}

#[test]
fn remote_terminal_attach_revives_and_shows_exit_screen_with_rewritten_session_not_found_text() {
    let mut home = World::new(&[]);
    let mut outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);

    let shop = outpost.path("shop");
    let spawned_recoverable = home.try_spawn(&app, CLAUDE, &shop, |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    assert!(
        spawned_recoverable.success,
        "spawn recoverable claude: {:?}",
        spawned_recoverable.error
    );
    let recoverable_id = spawned_recoverable.id;
    let recoverable_terminal = app.terminal(&recoverable_id);
    let recoverable_run = outpost.next_launched();
    app.type_line(&recoverable_id, "prepare remote patch");
    recoverable_run.prompted();
    recoverable_run.reply("Ready. <!-- attn:state=idle -->");
    app.await_session(&recoverable_id, |s| s.state == STATE_IDLE);
    let original_conversation = recoverable_run
        .flag("--session-id")
        .expect("initial claude session id")
        .to_string();

    let blog = outpost.path("blog");
    let spawned_exited = home.try_spawn(&app, CLAUDE, &blog, |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    assert!(
        spawned_exited.success,
        "spawn exited claude: {:?}",
        spawned_exited.error
    );
    let exited_id = spawned_exited.id;
    let exited_terminal = app.terminal(&exited_id);
    let exited_run = outpost.next_launched();
    app.type_line(&exited_id, "deploy remote release");
    exited_run.prompted();
    exited_run.reply("Error: remote build failed <!-- attn:state=idle -->");
    exited_run.exit(1);
    app.await_event("session_exited", |e: &SessionExitedMessage| {
        e.session_id == exited_id
    });

    paired.disconnect(&app, &mut outpost);
    outpost.end_hosts();

    let hold_revives = home.pause_at("recoverable-agents-reviving");
    outpost.start();

    let bridge_sock = outpost.data().join("bridge.sock");
    let real_bridge_sock = outpost.data().join("real-bridge.sock");
    fs::rename(&bridge_sock, &real_bridge_sock).unwrap();
    let proxy = AttachErrorRewritingProxy::start(
        bridge_sock,
        real_bridge_sock,
        outpost.data().join("bridge_host_key"),
    );

    paired.restore_link(&app);
    let revives_held = hold_revives.held();
    app.await_session(&recoverable_id, |s| s.state == STATE_RECOVERABLE);

    let exit_attached: AttachResultMessage = app.request(
        &AttachSessionMessage {
            id: exited_terminal.clone(),
            ..AttachSessionMessage::new()
        },
        "attach_result",
        |r: &AttachResultMessage| r.id == exited_terminal,
    );
    assert!(
        exit_attached.success,
        "non-revive attach on exited remote terminal failed: {exit_attached:?}"
    );
    assert_eq!(exit_attached.running, Some(false));
    let screen_text = exit_attached
        .screen
        .as_ref()
        .map(|s| s.text.as_str())
        .unwrap_or_default();
    assert!(
        screen_text.contains("remote build failed"),
        "expected saved exit screen text, got: {exit_attached:?}"
    );
    assert_eq!(
        proxy.rewritten_count(),
        1,
        "expected proxy to rewrite SessionNotFound error text for exit-screen attach"
    );

    let revive_attached: AttachResultMessage = app.request(
        &AttachSessionMessage {
            id: recoverable_terminal.clone(),
            attach_policy: Some("revive".into()),
            cols: Some(101),
            rows: Some(37),
            ..AttachSessionMessage::new()
        },
        "attach_result",
        |r: &AttachResultMessage| r.id == recoverable_terminal,
    );
    assert!(
        revive_attached.success
            && revive_attached.revived == Some(true)
            && revive_attached.cols == Some(101)
            && revive_attached.rows == Some(37),
        "revive attach on remote terminal answered {revive_attached:?}"
    );
    let relaunched = outpost.next_launched();
    assert_eq!(
        relaunched.flag("-r"),
        Some(original_conversation.as_str()),
        "revived claude should resume the original conversation"
    );
    assert!(
        proxy.rewritten_count() >= 2,
        "expected proxy to rewrite SessionNotFound error text for revive attach too, count={}",
        proxy.rewritten_count()
    );

    revives_held.release();
    drop(proxy);
}

struct AttachErrorRewritingProxy {
    life: Lifetime,
    rewritten: Arc<AtomicUsize>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl AttachErrorRewritingProxy {
    fn start(listen_sock: PathBuf, real_sock: PathBuf, host_key: PathBuf) -> Self {
        let rewritten = Arc::new(AtomicUsize::new(0));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let run_rewritten = rewritten.clone();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap();
            rt.block_on(async move {
                let run_life = Lifetime::new();
                let listener = UnixListener::bind(&listen_sock).unwrap();
                ready_tx.send(run_life.clone()).unwrap();
                let ctx = run_life.ctx().clone();
                loop {
                    let accepted = tokio::select! {
                        res = listener.accept() => match res {
                            Ok((stream, _)) => stream,
                            Err(_) => break,
                        },
                        _ = ctx.done() => break,
                    };
                    let (life, real_sock, host_key, rewritten) = (
                        run_life.clone(),
                        real_sock.clone(),
                        host_key.clone(),
                        run_rewritten.clone(),
                    );
                    run_life.go("proxyConn", async move {
                        proxy_conn(life, accepted, real_sock, host_key, rewritten).await;
                    });
                }
                drop(listener);
                run_life.wait(|_| {}).await;
                let _ = fs::remove_file(&listen_sock);
                let _ = fs::rename(&real_sock, &listen_sock);
            });
        });
        let life = ready_rx.recv().unwrap();
        Self {
            life,
            rewritten,
            thread: Some(thread),
        }
    }

    fn rewritten_count(&self) -> usize {
        self.rewritten.load(Ordering::SeqCst)
    }
}

impl Drop for AttachErrorRewritingProxy {
    fn drop(&mut self) {
        self.life.end();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

async fn proxy_conn(
    life: Lifetime,
    accepted: UnixStream,
    real_sock: PathBuf,
    host_key: PathBuf,
    rewritten: Arc<AtomicUsize>,
) {
    let peer_identity = Arc::new(Mutex::new(Identity {
        instance: "default".into(),
        ..Identity::default()
    }));
    let outpost_slot: Arc<Mutex<Option<Conn>>> = Arc::new(Mutex::new(None));
    let (home_tx, home_rx) = watch::channel::<Option<Conn>>(None);

    let to_outpost_handlers = forward_handlers(
        life.clone(),
        Target::Ready(outpost_slot.clone()),
        Some(rewritten),
    );
    let to_home_handlers = forward_handlers(life.clone(), Target::Wait(home_rx), None);

    let own_identity = peer_identity.clone();
    let dial_life = life.clone();
    let dial_outpost_slot = outpost_slot.clone();
    let dial_identity = peer_identity.clone();
    let cfg = ServerConfig {
        life: life.clone(),
        clock: Clock::default(),
        host_key_path: host_key,
        own: Arc::new(move || {
            let id = own_identity.lock().clone();
            Box::pin(async move { id })
        }),
        admit: Some(Arc::new(move |home_identity| {
            let life = dial_life.clone();
            let real_sock = real_sock.clone();
            let handlers = to_home_handlers.clone();
            let outpost_slot = dial_outpost_slot.clone();
            let peer_identity = dial_identity.clone();
            Box::pin(async move {
                let stream = UnixStream::connect(&real_sock).await.unwrap();
                let (conn, _) = dial(
                    life.ctx(),
                    DialConfig {
                        life: life.clone(),
                        clock: Clock::default(),
                        conn: Raw::unix(stream),
                        pin: None,
                        own: home_identity,
                        check_host_key: None,
                        handlers,
                        handlers_after: None,
                        recognize: None,
                        claimed: String::new(),
                    },
                )
                .await
                .unwrap();
                *peer_identity.lock() = conn.peer().clone();
                *outpost_slot.lock() = Some(conn);
                None
            })
        })),
        before_answer: None,
        on_error: None,
        handlers: to_outpost_handlers,
    };

    let ctx = life.ctx().clone();
    let on_conn = Arc::new(move |conn: Conn| {
        let _ = home_tx.send(Some(conn));
        Box::pin(async {}) as attn_rt::BoxFuture<()>
    });
    let _ = serve_conn(&ctx, Raw::unix(accepted), cfg, on_conn).await;
    let outpost = outpost_slot.lock().take();
    if let Some(outpost) = outpost {
        outpost.close().await;
    }
}

#[derive(Clone)]
enum Target {
    Ready(Arc<Mutex<Option<Conn>>>),
    Wait(watch::Receiver<Option<Conn>>),
}

impl Target {
    async fn conn(&self) -> Option<Conn> {
        match self {
            Target::Ready(slot) => slot.lock().clone(),
            Target::Wait(rx) => {
                let mut rx = rx.clone();
                rx.wait_for(Option::is_some).await.ok()?.clone()
            }
        }
    }
}

fn forward_handlers(
    life: Lifetime,
    target: Target,
    rewrite_attach: Option<Arc<AtomicUsize>>,
) -> Handlers {
    let mut handlers: Handlers = HashMap::new();
    for kind in PROXY_CHANNELS {
        let life = life.clone();
        let target = target.clone();
        let rewrite = if kind == ATTACH_CHANNEL {
            rewrite_attach.clone()
        } else {
            None
        };
        let handler: Handler = Arc::new(move |_conn, incoming| {
            let life = life.clone();
            let target = target.clone();
            let rewrite = rewrite.clone();
            life.go("proxyChannel", async move {
                forward_channel(target, incoming, rewrite).await;
            });
            Box::pin(async {})
        });
        handlers.insert(kind.into(), handler);
    }
    handlers
}

async fn forward_channel(
    target: Target,
    incoming: NewChannel,
    rewrite_attach: Option<Arc<AtomicUsize>>,
) {
    let Some(peer) = target.conn().await else {
        incoming.reject(RejectReason::ConnectionFailed, "proxy peer gone");
        return;
    };
    let opened = peer
        .open(peer.ctx(), incoming.kind(), incoming.header())
        .await;
    let (out_ch, out_reqs) = match opened {
        Ok(opened) => opened,
        Err(err) => {
            let reason = err
                .call_rejected()
                .and_then(|r| r.code)
                .unwrap_or(RejectReason::ConnectionFailed);
            incoming.reject(reason, err.to_string());
            return;
        }
    };
    if let Some(rewritten) = rewrite_attach {
        let mut first = Vec::new();
        let mut buf = [0u8; 4096];
        let nl = loop {
            match out_ch.read(&mut buf).await {
                Ok(0) | Err(_) => break None,
                Ok(n) => {
                    first.extend_from_slice(&buf[..n]);
                    if let Some(pos) = first.iter().position(|&b| b == b'\n') {
                        break Some(pos);
                    }
                }
            }
        };
        if let Some(pos) = nl {
            let line = &first[..pos];
            if let Ok(mut val) = serde_json::from_slice::<Value>(line)
                && val.get("ErrorCode").and_then(Value::as_str) == Some("session_not_found")
            {
                val["Error"] = json!("remote pty vanished without a trace");
                rewritten.fetch_add(1, Ordering::SeqCst);
                let (in_ch, _) = incoming.accept();
                let mut payload = serde_json::to_vec(&val).unwrap();
                payload.push(b'\n');
                let _ = in_ch.write(&payload).await;
                in_ch.close_write();
                in_ch.close();
                out_ch.close();
                return;
            }
        }
        let (in_ch, in_reqs) = incoming.accept();
        if !first.is_empty() && in_ch.write(&first).await.is_err() {
            in_ch.close();
            out_ch.close();
            return;
        }
        pipe(in_ch, in_reqs, out_ch, out_reqs).await;
        return;
    }
    let (in_ch, in_reqs) = incoming.accept();
    pipe(in_ch, in_reqs, out_ch, out_reqs).await;
}

async fn pipe(a: Channel, a_reqs: Requests, b: Channel, b_reqs: Requests) {
    let a = Arc::new(a);
    let b = Arc::new(b);
    let bytes = async {
        tokio::join!(
            copy_bytes(a.clone(), b.clone()),
            copy_bytes(b.clone(), a.clone()),
        );
    };
    let reqs = async {
        tokio::join!(
            copy_requests(a_reqs, b.clone()),
            copy_requests(b_reqs, a.clone()),
        );
        std::future::pending::<()>().await;
    };
    tokio::select! {
        () = bytes => {}
        () = reqs => {}
    }
    a.close();
    b.close();
}

async fn copy_bytes(from: Arc<Channel>, to: Arc<Channel>) {
    let mut buf = [0u8; 32 * 1024];
    loop {
        match from.read(&mut buf).await {
            Ok(0) | Err(_) => {
                to.close_write();
                return;
            }
            Ok(n) => {
                if to.write(&buf[..n]).await.is_err() {
                    return;
                }
            }
        }
    }
}

async fn copy_requests(mut from: Requests, to: Arc<Channel>) {
    while let Some(req) = from.recv().await {
        if req.want_reply {
            let ok = to.ask(&req.name, &req.payload).await.unwrap_or(false);
            req.reply(ok);
        } else {
            let _ = to.notify(&req.name, &req.payload).await;
        }
    }
}

fn shows(list: &OutpostsUpdatedMessage, group: &str) -> bool {
    list.home_groups.as_deref() == Some(&[group.to_owned()])
}

fn group_home(app: &App, group: &str) {
    let request_id = Uuid::new_v4().to_string();
    let command = SetMachineGroupsMessage {
        request_id: request_id.clone(),
        machine: "home".into(),
        groups: vec![group.into()],
        ..SetMachineGroupsMessage::new()
    };
    let done: RoutingResultMessage =
        app.request(&command, "routing_result", |done: &RoutingResultMessage| {
            done.request_id == request_id
        });
    assert!(done.success, "{done:?}");
}
