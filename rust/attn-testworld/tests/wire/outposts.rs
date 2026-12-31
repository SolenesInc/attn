#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use attn_links::bridge::{
    ATTACH_CHANNEL, CallErrorCode, Channel, Conn, DialConfig, Error as BridgeError, Handler,
    Handlers, Identity, NewChannel, Raw, RejectReason, Requests, Route, ServerConfig, dial,
    serve_conn,
};
use attn_protocol::{
    AttachResultMessage, AttachSessionMessage, GetScreenSnapshotMessage, OutpostsUpdatedMessage,
    ProfileID, RoutingResultMessage, RunCommandMessage, SeedPlantResult, Session,
    SessionExitedMessage, SetMachineGroupsMessage,
};
use attn_rt::{Clock, Lifetime};
use attn_testworld::{App, CLAUDE, CODEX, World, queried_session, settle_turn};
use jiff::Timestamp;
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
    let recoverable_terminal = app.terminal(recoverable_id.as_str());
    let recoverable_run = outpost.next_launched();
    app.type_line(recoverable_id.as_str(), "prepare remote patch");
    recoverable_run.prompted();
    recoverable_run.reply("Ready. <!-- attn:state=idle -->");
    app.await_session(recoverable_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Idle
    });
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
    let exited_terminal = app.terminal(exited_id.as_str());
    let exited_run = outpost.next_launched();
    app.type_line(exited_id.as_str(), "deploy remote release");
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
    app.await_session(recoverable_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Recoverable
    });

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
            attach_policy: Some(attn_protocol::AttachPolicy::Revive),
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

    let relayed_snapshot = GetScreenSnapshotMessage {
        id: exited_terminal.clone(),
        ..GetScreenSnapshotMessage::new()
    };
    let relayed_err = proxy
        .call_home(&relayed_snapshot)
        .expect_err("relayed screen snapshot for missing remote terminal should fail");
    let relayed = relayed_err
        .call_rejected()
        .expect("relayed error should be CallRejected");
    assert_eq!(
        relayed.error_code,
        Some(CallErrorCode::SessionNotFound),
        "home relay must preserve CallErrorCode::SessionNotFound: {relayed:?}"
    );
    assert!(
        relayed.is_session_not_found(),
        "home relay must keep is_session_not_found() true with rewritten text: {relayed:?}"
    );
    assert!(
        !relayed.reason.to_string().contains("session not found"),
        "expected rewritten non-matching text from proxy, got: {relayed:?}"
    );
    assert_eq!(
        proxy.call_rewritten_count(),
        1,
        "expected proxy to rewrite call SessionNotFound response"
    );

    proxy.set_strip_call_error_code(true);
    let legacy_err = proxy
        .call_home(&relayed_snapshot)
        .expect_err("relayed legacy screen snapshot should fail");
    let legacy = legacy_err
        .call_rejected()
        .expect("legacy relayed error should be CallRejected");
    assert_eq!(
        legacy.error_code,
        Some(CallErrorCode::SessionNotFound),
        "home relay should upgrade older outpost text-only answer to SessionNotFound: {legacy:?}"
    );
    assert!(legacy.is_session_not_found());

    revives_held.release();
    drop(proxy);
}

#[test]
fn idle_revived_outpost_session_revives_across_repeated_outpost_restarts() {
    let mut home = World::new(&[]);
    let mut outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);

    let shop = outpost.path("shop");
    let spawned = home.try_spawn(&app, CLAUDE, &shop, |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    assert!(spawned.success, "spawn claude: {:?}", spawned.error);
    let session_id = spawned.id;
    let terminal_id = app.terminal(session_id.as_str());
    let first = outpost.next_launched();
    let boot_idle = app.await_session(session_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Idle
    });
    app.type_line(session_id.as_str(), "start conversation");
    first.prompted();
    let working = app.await_state_after(&boot_idle, |s| {
        s.state == attn_protocol::SessionState::Working
    });
    first.reply("Ready. <!-- attn:state=idle -->");
    let idle = app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
    let original_conversation = first
        .flag("--session-id")
        .expect("initial claude session id")
        .to_string();

    paired.disconnect(&app, &mut outpost);
    outpost.end_hosts();
    paired.reconnect(&app, &mut outpost);
    let revived_once = outpost.next_launched();
    assert_eq!(
        revived_once.flag("-r"),
        Some(original_conversation.as_str()),
        "first automatic revival should resume the original conversation"
    );
    let recoverable = app.await_session(session_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Recoverable && updated_after(s, &idle)
    });
    let idle = app.await_session(session_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Idle && updated_after(s, &recoverable)
    });

    paired.disconnect(&app, &mut outpost);
    outpost.end_hosts();
    paired.reconnect(&app, &mut outpost);
    let revived_twice = outpost.next_launched();
    assert_eq!(
        revived_twice.flag("-r"),
        Some(original_conversation.as_str()),
        "second automatic revival should resume the original conversation"
    );
    let recoverable = app.await_session(session_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Recoverable && updated_after(s, &idle)
    });
    let idle = app.await_session(session_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Idle && updated_after(s, &recoverable)
    });

    paired.disconnect(&app, &mut outpost);
    outpost.end_hosts();
    let hold_revives = home.pause_at("recoverable-agents-reviving");
    paired.reconnect(&app, &mut outpost);
    let revives_held = hold_revives.held();
    let recoverable = app.await_session(session_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Recoverable && updated_after(s, &idle)
    });

    let attached: AttachResultMessage = app.request(
        &AttachSessionMessage {
            id: terminal_id.clone(),
            attach_policy: Some(attn_protocol::AttachPolicy::Revive),
            cols: Some(100),
            rows: Some(30),
            ..AttachSessionMessage::new()
        },
        "attach_result",
        |r: &AttachResultMessage| r.id == terminal_id,
    );
    assert!(
        attached.success && attached.revived == Some(true),
        "third-restart revive attach answered {attached:?}"
    );
    let revived_thrice = outpost.next_launched();
    assert_eq!(
        revived_thrice.flag("-r"),
        Some(original_conversation.as_str()),
        "third revival should resume the original conversation"
    );
    revives_held.release();
    app.await_session(session_id.as_str(), |s| {
        s.state == attn_protocol::SessionState::Idle && updated_after(s, &recoverable)
    });
}

fn updated_after(session: &Session, previous: &Session) -> bool {
    let at = |s: &Session| s.state_updated_at.parse::<Timestamp>().unwrap();
    at(session) > at(previous)
}

#[test]
fn an_outpost_agent_keeps_waiting_input_and_turn_dismissal_after_outpost_reboot() {
    for harness in [CLAUDE, CODEX] {
        let mut home = World::new(&[]);
        let mut outpost = World::new(&[harness]);
        let app = home.app();
        let cli = home.client();
        let paired = home.pair_outpost(&app, "studio", &outpost);
        let shop = outpost.path("shop");
        outpost.set_codex_folder_trust(&shop, "trusted");

        let mut before: Vec<(String, attn_protocol::TerminalID, Session, bool)> = Vec::new();
        for dismissed in [false, true] {
            let id = home.spawn(&app, harness, &shop, |spawn| {
                spawn.host = Some(paired.id.clone());
            });
            let terminal = app.terminal(&id);
            let run = outpost.launched_in(terminal.as_str());
            app.type_line(&id, "should we deploy now?");
            run.prompted();
            run.reply("Deploy to staging or prod? <!-- attn:state=waiting_input -->");
            let mut waiting = app.await_session(&id, |s| {
                s.state == attn_protocol::SessionState::WaitingInput
                    && s.state_reason.as_deref() == Some("classifier_verdict")
                    && s.turn_owed == Some(true)
            });
            if dismissed {
                settle_turn(&app, &id);
                waiting = app.await_session(&id, |s| {
                    s.state == attn_protocol::SessionState::WaitingInput
                        && s.state_since == waiting.state_since
                        && !s.turn_owed.unwrap_or(false)
                });
            }
            before.push((id, terminal, waiting, dismissed));
        }

        paired.disconnect(&app, &mut outpost);
        outpost.end_hosts();
        home.elapse(std::time::Duration::from_secs(5));
        outpost.elapse(std::time::Duration::from_secs(5));
        let after = home.app();
        paired.reconnect(&app, &mut outpost);

        let mut revived = Vec::new();
        let mut failures = Vec::new();
        for (id, terminal, want, dismissed) in &before {
            let recoverable =
                after.await_session(id, |s| s.state == attn_protocol::SessionState::Recoverable);
            let run = outpost.launched_in(terminal.as_str());
            let settled = after.await_session(id, |s| {
                (s.state == attn_protocol::SessionState::WaitingInput
                    || s.state == attn_protocol::SessionState::Idle)
                    && updated_after(s, &recoverable)
            });
            let shown = queried_session(&cli, id);
            let want_owed = !*dismissed;
            let settled_owed = settled.turn_owed.unwrap_or(false);
            let shown_owed = shown.turn_owed.unwrap_or(false);
            if settled.state != attn_protocol::SessionState::WaitingInput
                || settled.state_since != want.state_since
                || settled_owed != want_owed
                || shown.state != attn_protocol::SessionState::WaitingInput
                || shown.state_since != want.state_since
                || shown_owed != want_owed
            {
                failures.push(format!(
                    "{harness} dismissed={dismissed}: settled=(state={}, reason={:?}, since={}, owed={settled_owed}) shown=(state={}, since={}, owed={shown_owed}), want=(state=waiting_input, since={}, owed={want_owed})",
                    settled.state,
                    settled.state_reason,
                    settled.state_since,
                    shown.state,
                    shown.state_since,
                    want.state_since,
                ));
            }
            revived.push((id.clone(), run));
        }
        assert!(
            failures.is_empty(),
            "outpost reboot did not preserve waiting_input:\n{}",
            failures.join("\n")
        );

        for (id, run) in revived {
            after.type_line(&id, "deploy to staging");
            run.prompted();
            after.await_session(&id, |s| s.state == attn_protocol::SessionState::Working);
            run.reply("Deployed to staging. <!-- attn:state=idle -->");
            after.await_session(&id, |s| {
                s.state == attn_protocol::SessionState::Idle
                    && s.state_reason.as_deref() == Some("classifier_verdict")
            });
        }
    }
}

struct ProxyState {
    attach_rewritten: AtomicUsize,
    call_rewritten: AtomicUsize,
    strip_call_error_code: AtomicBool,
    home_conn: watch::Sender<Option<Conn>>,
}

struct AttachErrorRewritingProxy {
    life: Lifetime,
    state: Arc<ProxyState>,
    rt_handle: tokio::runtime::Handle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl AttachErrorRewritingProxy {
    fn start(listen_sock: PathBuf, real_sock: PathBuf, host_key: PathBuf) -> Self {
        let (home_tx, _) = watch::channel(None);
        let state = Arc::new(ProxyState {
            attach_rewritten: AtomicUsize::new(0),
            call_rewritten: AtomicUsize::new(0),
            strip_call_error_code: AtomicBool::new(false),
            home_conn: home_tx,
        });
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let run_state = state.clone();
        let thread = std::thread::spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap();
            let handle = rt.handle().clone();
            rt.block_on(async move {
                let run_life = Lifetime::new();
                let listener = UnixListener::bind(&listen_sock).unwrap();
                ready_tx.send((run_life.clone(), handle)).unwrap();
                let ctx = run_life.ctx().clone();
                loop {
                    let accepted = tokio::select! {
                        res = listener.accept() => match res {
                            Ok((stream, _)) => stream,
                            Err(_) => break,
                        },
                        _ = ctx.done() => break,
                    };
                    let (life, real_sock, host_key, state) = (
                        run_life.clone(),
                        real_sock.clone(),
                        host_key.clone(),
                        run_state.clone(),
                    );
                    run_life.go("proxyConn", async move {
                        proxy_conn(life, accepted, real_sock, host_key, state).await;
                    });
                }
                drop(listener);
                run_life.wait(|_| {}).await;
                let _ = fs::remove_file(&listen_sock);
                let _ = fs::rename(&real_sock, &listen_sock);
            });
        });
        let (life, rt_handle) = ready_rx.recv().unwrap();
        Self {
            life,
            state,
            rt_handle,
            thread: Some(thread),
        }
    }

    fn rewritten_count(&self) -> usize {
        self.state.attach_rewritten.load(Ordering::SeqCst)
    }

    fn call_rewritten_count(&self) -> usize {
        self.state.call_rewritten.load(Ordering::SeqCst)
    }

    fn set_strip_call_error_code(&self, strip: bool) {
        self.state
            .strip_call_error_code
            .store(strip, Ordering::SeqCst);
    }

    fn call_home(&self, request: &impl serde::Serialize) -> Result<String, BridgeError> {
        let mut rx = self.state.home_conn.subscribe();
        self.rt_handle.block_on(async move {
            let conn = rx.wait_for(Option::is_some).await.unwrap().clone().unwrap();
            let raw = conn
                .call(conn.ctx(), "call", request, &Route::default())
                .await?;
            Ok(raw.text().to_string())
        })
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
    state: Arc<ProxyState>,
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
        Some(state.clone()),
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
    let state_for_home = state.clone();
    let on_conn = Arc::new(move |conn: Conn| {
        let _ = home_tx.send(Some(conn.clone()));
        state_for_home.home_conn.send_replace(Some(conn));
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

type LineRewriter = Arc<dyn Fn(Value) -> Option<Value> + Send + Sync>;

fn forward_handlers(
    life: Lifetime,
    target: Target,
    rewrite_state: Option<Arc<ProxyState>>,
) -> Handlers {
    let mut handlers: Handlers = HashMap::new();
    for kind in PROXY_CHANNELS {
        let life = life.clone();
        let target = target.clone();
        let rewriter: Option<LineRewriter> = rewrite_state.as_ref().and_then(|state| {
            let state = state.clone();
            match kind {
                ATTACH_CHANNEL => Some(Arc::new(move |mut val: Value| {
                    if val.get("ErrorCode").and_then(Value::as_str) == Some("session_not_found") {
                        val["Error"] = json!("remote pty vanished without a trace");
                        state.attach_rewritten.fetch_add(1, Ordering::SeqCst);
                        Some(val)
                    } else {
                        None
                    }
                }) as LineRewriter),
                "call" => Some(Arc::new(move |mut val: Value| {
                    if val.get("error_code").and_then(Value::as_str) == Some("session_not_found") {
                        if state.strip_call_error_code.load(Ordering::SeqCst) {
                            if let Some(obj) = val.as_object_mut() {
                                obj.remove("error_code");
                            }
                        } else {
                            val["error"] = json!("remote pty vanished without a trace");
                            state.call_rewritten.fetch_add(1, Ordering::SeqCst);
                        }
                        Some(val)
                    } else {
                        None
                    }
                }) as LineRewriter),
                _ => None,
            }
        });
        let handler: Handler = Arc::new(move |_conn, incoming| {
            let life = life.clone();
            let target = target.clone();
            let rewriter = rewriter.clone();
            life.go("proxyChannel", async move {
                forward_channel(target, incoming, rewriter).await;
            });
            Box::pin(async {})
        });
        handlers.insert(kind.into(), handler);
    }
    handlers
}

async fn forward_channel(target: Target, incoming: NewChannel, rewriter: Option<LineRewriter>) {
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
    let (in_ch, in_reqs) = incoming.accept();
    pipe(in_ch, in_reqs, out_ch, out_reqs, rewriter).await;
}

async fn pipe(
    a: Channel,
    a_reqs: Requests,
    b: Channel,
    b_reqs: Requests,
    rewrite_b_to_a: Option<LineRewriter>,
) {
    let a = Arc::new(a);
    let b = Arc::new(b);
    let bytes = async {
        let ba = async {
            match rewrite_b_to_a {
                Some(rewriter) => copy_rewriting_first_line(b.clone(), a.clone(), rewriter).await,
                None => copy_bytes(b.clone(), a.clone()).await,
            }
        };
        tokio::join!(copy_bytes(a.clone(), b.clone()), ba);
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

async fn copy_rewriting_first_line(from: Arc<Channel>, to: Arc<Channel>, rewrite: LineRewriter) {
    let mut first = Vec::new();
    let mut buf = [0u8; 32 * 1024];
    loop {
        match from.read(&mut buf).await {
            Ok(0) | Err(_) => {
                if !first.is_empty() {
                    let _ = to.write(&first).await;
                }
                to.close_write();
                return;
            }
            Ok(n) => {
                first.extend_from_slice(&buf[..n]);
                if let Some(pos) = first.iter().position(|&b| b == b'\n') {
                    let line = &first[..pos];
                    let rest = &first[pos + 1..];
                    let wrote = if let Ok(val) = serde_json::from_slice::<Value>(line)
                        && let Some(rewritten) = rewrite(val)
                    {
                        let mut out = serde_json::to_vec(&rewritten).unwrap();
                        out.push(b'\n');
                        out.extend_from_slice(rest);
                        to.write(&out).await
                    } else {
                        to.write(&first).await
                    };
                    if wrote.is_err() {
                        return;
                    }
                    break;
                }
            }
        }
    }
    copy_bytes(from, to).await;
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

#[test]
fn home_caller_naming_outpost_session_without_folder_refuses_ask_instead_of_reading_home_disk() {
    let mut home = World::new(&[]);
    let outpost = World::new(&[]);
    let app = home.trusted_app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let profile_id = app.selected_profile();

    let shop = outpost.path("shop");
    fs::create_dir_all(&shop).unwrap();
    const ONE_BY_ONE_PNG: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, b'I',
        b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
    ];
    fs::write(shop.join("shot.png"), ONE_BY_ONE_PNG).unwrap();

    let cli = home.client();
    cli.inject_session(Session {
        id: attn_protocol::SessionID::new("s-outpost-ask"),
        label: "s-outpost-ask".into(),
        directory: shop.to_str().unwrap().into(),
        agent: "claude".into(),
        state: attn_protocol::SessionState::Idle,
        host: Some(paired.id.clone()),
        profile_id: ProfileID::new(profile_id),
        ..Session::default()
    });

    let refused = cli.refusal_as(
        "s-outpost-ask",
        "ask",
        json!({
            "markdown": "![shot](shot.png)\n\n:::question\nProceed?\n- [ ] Yes\n:::"
        }),
    );
    assert!(
        refused.message.contains("no session folder") && refused.message.contains("absolute path"),
        "expected refusal asking for absolute paths, got: {refused:?}"
    );
}

#[test]
fn home_caller_naming_outpost_session_without_folder_routes_caller_paths_to_outpost() {
    let mut home = World::new(&[]);
    let mut outpost = World::new(&[]);
    let app = home.trusted_app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let profile_id = app.selected_profile();

    let shop = outpost.path("shop");
    fs::create_dir_all(&shop).unwrap();
    fs::write(shop.join("proof.txt"), "home disk at outpost path\n").unwrap();

    let home_dir = home.path("home-work");
    fs::create_dir_all(&home_dir).unwrap();
    fs::write(home_dir.join("local.txt"), "caller's own folder on home\n").unwrap();

    let cli = home.client();
    cli.inject_session(Session {
        id: attn_protocol::SessionID::new("s-outpost-paths"),
        label: "s-outpost-paths".into(),
        directory: shop.to_str().unwrap().into(),
        agent: "claude".into(),
        state: attn_protocol::SessionState::Idle,
        host: Some(paired.id.clone()),
        profile_id: ProfileID::new(profile_id),
        ..Session::default()
    });
    let planted: SeedPlantResult = cli.run(
        "seed plant",
        json!({
            "title": "Check caller paths",
            "checks": ["Proof check"]
        }),
    );

    paired.disconnect(&app, &mut outpost);

    let refused = cli.refusal_as(
        "s-outpost-paths",
        "seed check report",
        json!({
            "seed": planted.id,
            "id": "C1",
            "summary": "proved from outpost path",
            "evidence": ["./proof.txt"]
        }),
    );
    assert!(
        !refused.message.is_empty(),
        "expected disconnected outpost failure instead of reading home disk: {refused:?}"
    );

    let explicit: Value = cli
        .try_run_command(&RunCommandMessage {
            session_id: Some(attn_protocol::SessionID::new("s-outpost-paths")),
            directory: Some(home_dir.to_str().unwrap().into()),
            command: "seed check report".into(),
            args: Some(
                serde_json::from_value(json!({
                    "seed": planted.id,
                    "id": "C1",
                    "summary": "proved from explicit caller folder",
                    "evidence": ["./local.txt"]
                }))
                .unwrap(),
            ),
            ..RunCommandMessage::new()
        })
        .expect("caller naming its own folder on home should still succeed");
    assert!(!explicit.is_null());
}
