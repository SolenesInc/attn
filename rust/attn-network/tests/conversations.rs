//! How the conversations with Codex and with language servers begin, break off and end.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::io::BufRead;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use attn_machine::procreap::ReapOutcome;
use attn_network::codenav::{
    self, AskError, Config, Definitions, Host, Key, Manager, Question, State, Worktree,
};
use attn_network::codexshared::{CallError, Client, ClientInfo, Message, Observe};
use attn_network::enrollment;
use attn_network::json::Raw;
use attn_rt::clock::{self, FuncTimer};
use attn_rt::files::here;
use attn_rt::{BoxFuture, CancelCtx, CtxError, Lifetime};
use futures_util::{SinkExt, StreamExt};
use parking_lot::Mutex;
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::net::UnixListener;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message as Sent;
use tokio_util::sync::CancellationToken;

const DISCONNECTING_ROUNDS: usize = 20;

/// More than a socket holds, so the call is still writing when Codex answers it.
const LARGE_REQUEST: usize = 1 << 20;

#[tokio::test]
async fn a_call_keeps_the_reply_it_received_before_codex_disconnected() {
    for _ in 0..DISCONNECTING_ROUNDS {
        let result = call_while_codex_disconnects(Some(r#""result":{"accepted":true}"#)).await;
        assert_eq!(result.unwrap().text(), r#"{"accepted":true}"#);
        let refused = call_while_codex_disconnects(Some(r#""error":{"code":-32603}"#)).await;
        let refused = refused.unwrap_err();
        assert!(matches!(&refused, CallError::Refused { .. }), "{refused}");
        assert_eq!(refused.to_string(), r#"codex test/large: {"code":-32603}"#);
        let lost = call_while_codex_disconnects(None).await.unwrap_err();
        assert!(matches!(&lost, CallError::Failed(_)), "{lost}");
    }
}

async fn call_while_codex_disconnects(reply: Option<&'static str>) -> Result<Raw, CallError> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("codex.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (answered, until_answered) = oneshot::channel::<()>();
    let codex = tokio::spawn(async move {
        let mut socket = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        socket.next().await.unwrap().unwrap();
        let introduced = r#"{"id":1,"result":{"userAgent":"codex/0.0.0"}}"#;
        socket.send(Sent::text(introduced)).await.unwrap();
        socket.next().await.unwrap().unwrap();
        socket.get_ref().readable().await.unwrap();
        if let Some(reply) = reply {
            let reply = format!(r#"{{"id":2,{reply}}}"#);
            socket.send(Sent::text(reply)).await.unwrap();
        }
        socket.get_mut().shutdown().await.unwrap();
        let _ = until_answered.await;
    });
    let (ctx, life) = (CancelCtx::background(), Lifetime::new());
    let info = ClientInfo::default();
    let client = Client::connect(&ctx, &life, path.to_str().unwrap(), &info, None).await;
    let client = client.unwrap();
    assert_eq!(client.server_version(), "0.0.0");
    let params = json!({"payload": "x".repeat(LARGE_REQUEST)});
    let result = client.call(&ctx, "test/large", &params).await;
    client.done().cancelled().await;
    assert!(!client.connected());
    drop(answered);
    codex.await.unwrap();
    life.end();
    life.wait(|_| {}).await;
    result
}

#[tokio::test]
async fn a_call_whose_time_is_over_leaves_the_connection_to_others_and_a_close_ends_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("codex.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (unanswered, mut is_unanswered) = mpsc::unbounded_channel();
    let codex = tokio::spawn(async move {
        let mut socket = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let mut asked = Vec::new();
        while let Some(Ok(sent)) = socket.next().await {
            let message: Message = serde_json::from_slice(&sent.into_data()).unwrap();
            if message.method == "unanswered" {
                unanswered.send(()).unwrap();
            } else if !message.id.is_missing() {
                let reply = format!(r#"{{"id":{},"result":"ok"}}"#, message.id.text());
                socket.send(Sent::text(reply)).await.unwrap();
            }
            asked.push(message.method);
        }
        asked
    });
    let (ctx, life) = (CancelCtx::background(), Lifetime::new());
    let info = ClientInfo::default();
    let client = Client::connect(&ctx, &life, path.to_str().unwrap(), &info, None).await;
    let client = client.unwrap();
    let (over, guard) = ctx.with_cancel();
    drop(guard);
    let gave_up = Err(CallError::Ended(CtxError::Canceled));
    let too_late = client.call(&over, "too/late", &json!({})).await;
    assert_eq!(too_late, gave_up);
    let (over, _guard) = ctx.with_timeout(Duration::ZERO);
    over.done().await;
    let too_late = client.call(&over, "too/late", &json!({})).await;
    assert_eq!(too_late, Err(CallError::Ended(CtxError::DeadlineExceeded)));
    let (waited, guard) = ctx.with_cancel();
    let no_params = json!({});
    let asking = client.call(&waited, "unanswered", &no_params);
    let giving_up = async {
        is_unanswered.recv().await.unwrap();
        drop(guard);
    };
    let (unanswered, ()) = tokio::join!(asking, giving_up);
    assert_eq!(unanswered, gave_up);
    let answer = client.call(&ctx, "in/time", &json!({})).await.unwrap();
    assert_eq!(answer.text(), r#""ok""#);
    client.close();
    let asked = codex.await.unwrap();
    assert_eq!(
        asked,
        ["initialize", "initialized", "unanswered", "in/time"]
    );
    assert!(client.call(&ctx, "closed", &json!({})).await.is_err());
    life.end();
    life.wait(|_| {}).await;
}

#[tokio::test]
async fn a_close_ends_the_connection_at_once_and_waits_for_the_message_that_is_observed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("codex.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let codex = tokio::spawn(async move {
        let mut socket = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        let _asked = socket.next().await.unwrap().unwrap();
        let reply = Sent::text(r#"{"id":1,"result":{}}"#);
        socket.send(reply).await.unwrap();
        let told = Sent::text(r#"{"method":"turn/started"}"#);
        socket.send(told).await.unwrap();
        while let Some(Ok(_)) = socket.next().await {}
    });
    let (ctx, life) = (CancelCtx::background(), Lifetime::new());
    let (observing, mut observed) = mpsc::unbounded_channel();
    let release = CancellationToken::new();
    let held = release.clone();
    let observe: Observe = Box::new(move |message| {
        let (observing, held) = (observing.clone(), held.clone());
        Box::pin(async move {
            observing.send(message.method).unwrap();
            held.cancelled().await;
            observing.send("observed".into()).unwrap();
        })
    });
    let info = ClientInfo::default();
    let client = Client::connect(&ctx, &life, path.to_str().unwrap(), &info, Some(observe)).await;
    let client = client.unwrap();
    assert_eq!(observed.recv().await.unwrap(), "turn/started");
    client.close();
    codex.await.unwrap();
    assert!(client.connected());
    release.cancel();
    client.done().cancelled().await;
    assert_eq!(observed.try_recv().unwrap(), "observed");
    life.end();
    life.wait(|_| {}).await;
}

#[tokio::test]
async fn a_stop_ends_an_answer_that_codex_does_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("codex.sock");
    let listener = UnixListener::bind(&path).unwrap();
    let (stuck, is_stuck) = oneshot::channel();
    let codex = tokio::spawn(async move {
        let mut socket = accept_async(listener.accept().await.unwrap().0)
            .await
            .unwrap();
        socket.next().await.unwrap().unwrap();
        let introduced = Sent::text(r#"{"id":1,"result":{}}"#);
        socket.send(introduced).await.unwrap();
        socket.next().await.unwrap().unwrap();
        let asks = Sent::text(r#"{"id":99,"method":"approval/request"}"#);
        socket.send(asks).await.unwrap();
        socket.get_ref().readable().await.unwrap();
        stuck.send(socket).unwrap();
    });
    let (ctx, life) = (CancelCtx::background(), Lifetime::new());
    let (hand_over, client) = oneshot::channel::<Arc<Client>>();
    let mut client = Some(client);
    let observe: Observe = Box::new(move |message| {
        let client = client.take().unwrap();
        Box::pin(async move {
            let answer = "x".repeat(LARGE_REQUEST);
            let ctx = CancelCtx::background();
            let answered = client
                .await
                .unwrap()
                .respond(&ctx, &message.id, &answer)
                .await;
            assert!(answered.is_err());
        })
    });
    let info = ClientInfo::default();
    let client = Client::connect(&ctx, &life, path.to_str().unwrap(), &info, Some(observe)).await;
    let client = client.unwrap();
    assert!(hand_over.send(client.clone()).is_ok());
    let _unread = is_stuck.await.unwrap();
    life.end();
    life.wait(|_| {}).await;
    assert!(!client.connected());
    codex.await.unwrap();
}

struct Repository {
    definitions: Definitions,
    life: Lifetime,
    logged: mpsc::UnboundedSender<String>,
    changed: mpsc::UnboundedSender<Vec<String>>,
    dirty: Arc<Mutex<Vec<String>>>,
    git_hangs: Arc<AtomicBool>,
}

impl Host for Repository {
    fn definitions(&self, _: &str) -> BoxFuture<Definitions> {
        let definitions = self.definitions.clone();
        Box::pin(async { definitions })
    }

    fn inputs(
        &self,
        _: &CancelCtx,
        _: &str,
        globs: &[String],
    ) -> BoxFuture<Result<Vec<String>, String>> {
        let inputs = globs.to_vec();
        Box::pin(async { Ok(inputs) })
    }

    fn worktree(&self, ctx: &CancelCtx, _: &str, _: &str) -> BoxFuture<Result<Worktree, String>> {
        let worktree = Worktree {
            dirty: self.dirty.lock().clone(),
            ..Worktree::default()
        };
        let (ctx, hangs) = (ctx.clone(), self.git_hangs.load(Ordering::Relaxed));
        Box::pin(async move {
            if hangs {
                return Err(ctx.done().await.to_string());
            }
            Ok(worktree)
        })
    }

    fn idle_stop(&self, work: Box<dyn FnOnce() -> BoxFuture<()> + Send>) -> FuncTimer {
        let clock = clock::process();
        self.life.after_func(&clock, "idle", Duration::ZERO, work)
    }

    fn changed(&self, _: &Key, documents: Vec<String>) {
        let _ = self.changed.send(documents);
    }

    fn logf(&self, line: &str) {
        let _ = self.logged.send(line.into());
    }
}

struct World {
    dir: tempfile::TempDir,
    manager: Arc<Manager>,
    logged: mpsc::UnboundedReceiver<String>,
    changed: mpsc::UnboundedReceiver<Vec<String>>,
    dirty: Arc<Mutex<Vec<String>>>,
    git_hangs: Arc<AtomicBool>,
}

impl World {
    /// A repository of one file and one language, whose server is the stand-in and is prepared with that shell command.
    fn new(prepare: &str) -> World {
        World::served_by("", prepare)
    }

    /// As `new`, with a shell command for the server unless it is empty.
    fn served_by(server: &str, prepare: &str) -> World {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["repo", "answers"] {
            fs::create_dir(dir.path().join(folder)).unwrap();
        }
        for file in ["repo/a.go", "repo/b.go"] {
            fs::write(dir.path().join(file), "one").unwrap();
        }
        fs::write(dir.path().join("answers/hover"), r#"{"contents":"func A"}"#).unwrap();
        let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
        let script = format!(
            "{}/testdata/language_server.sh",
            std::env::var("CARGO_MANIFEST_DIR")
                .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string())
        );
        let mut definition = json!({
            "command": ["/bin/sh", script, at("log"), at("answers")], "extensions": [".go"],
        });
        if !server.is_empty() {
            definition["command"] = json!(["/bin/sh", "-c", server]);
        }
        if !prepare.is_empty() {
            let command = ["/bin/sh", "-c", prepare];
            definition["prepare"] = json!({"command": command, "inputs": ["go.mod"]});
        }
        let definition = codenav::parse_definition(&definition.to_string()).unwrap();
        let ((log, logged), (change, changed)) =
            (mpsc::unbounded_channel(), mpsc::unbounded_channel());
        let (dirty, git_hangs) = (Arc::default(), Arc::default());
        let host = Repository {
            definitions: Definitions([("go".into(), definition)].into()),
            life: Lifetime::new(),
            logged: log,
            changed: change,
            dirty: Arc::clone(&dirty),
            git_hangs: Arc::clone(&git_hangs),
        };
        let manager = Manager::new(Config {
            bin_dir: at("bin"),
            reap_dir: at("servers"),
            host: Arc::new(host),
        });
        World {
            dir,
            manager,
            logged,
            changed,
            dirty,
            git_hangs,
        }
    }

    fn at(&self, name: &str) -> String {
        self.dir.path().join(name).to_str().unwrap().into()
    }

    async fn ask(&self, ctx: &CancelCtx) -> Result<String, AskError> {
        self.ask_about(ctx, "repo/a.go").await
    }

    async fn ask_about(&self, ctx: &CancelCtx, file: &str) -> Result<String, AskError> {
        let (repository, path) = (self.at("repo"), self.at(file));
        let asking = self
            .manager
            .ask(ctx, "review", &repository, &path, 1, 0, Question::Hover);
        let (answer, asked) = asking.await;
        asked.map(|()| answer.text)
    }

    async fn answers(&self) {
        let answer = self.ask(&CancelCtx::background()).await;
        assert_eq!(answer.as_deref(), Ok("func A"));
    }

    async fn stops_once_no_review_needs_it(&mut self) {
        self.manager.release("review");
        let line = self.logged.recv().await.unwrap();
        assert!(line.ends_with("which no shown review needs"), "{line}");
        assert_eq!(self.manager.running(), []);
    }

    fn count(&self, file: &str, text: &str) -> usize {
        let content = fs::read_to_string(self.at(file)).unwrap_or_default();
        content.matches(text).count()
    }
}

#[tokio::test]
async fn a_server_starts_once_for_questions_at_the_same_time_and_stops_once_no_review_needs_it() {
    let mut world = World::new("");
    tokio::join!(world.answers(), world.answers(), world.answers());
    assert_eq!(world.count("log", r#""method":"initialize""#), 1);
    let running = world.manager.running();
    assert_eq!((running.len(), running[0].status.state), (1, State::Ready));
    assert_eq!(running[0].needers, ["review"]);
    world.stops_once_no_review_needs_it().await;
    world.manager.stop().await;
    assert_eq!(world.count("log", r#""method":"exit""#), 1);
    assert_eq!(fs::read_dir(world.at("servers")).unwrap().count(), 0);
    let refused = world.ask(&CancelCtx::background()).await;
    let refused = refused.unwrap_err().to_string();
    assert_eq!(refused, "the daemon is stopping");
}

#[tokio::test]
async fn a_prepare_runs_again_only_once_its_inputs_change() {
    let mut world = World::new("echo ran >>../prepared");
    world.answers().await;
    world.stops_once_no_review_needs_it().await;
    world.answers().await;
    assert_eq!(world.count("prepared", "ran"), 1);
    world.stops_once_no_review_needs_it().await;
    fs::write(world.at("repo/go.mod"), "module calc").unwrap();
    world.answers().await;
    assert_eq!(world.count("prepared", "ran"), 2);
    world.manager.stop().await;
}

#[tokio::test]
async fn a_question_can_end_while_the_server_it_waits_for_goes_on_starting() {
    let mut world = World::new("cat ../held");
    let mut made = std::process::Command::new("mkfifo");
    assert!(made.arg(world.at("held")).status().unwrap().success());
    let paths = [world.at("repo/a.go")];
    let needed = world
        .manager
        .need(
            &CancelCtx::background(),
            "review",
            &world.at("repo"),
            &paths,
        )
        .await;
    let status = world.manager.state(&needed[0].key);
    assert_eq!(status.state, State::Starting);
    assert_eq!(status.detail, "preparing: /bin/sh");
    assert!(status.started_at.is_some());
    let (ctx, guard) = CancelCtx::background().with_cancel();
    drop(guard);
    let ended = world.ask(&ctx).await;
    assert_eq!(ended, Err(AskError::Ended(CtxError::Canceled)));
    let held = world.at("held");
    tokio::task::spawn_blocking(move || fs::write(held, ""))
        .await
        .unwrap()
        .unwrap();
    world.answers().await;
    assert_eq!(world.changed.recv().await.unwrap(), ["review"]);
    let status = world.manager.state(&needed[0].key);
    assert_eq!((status.state, status.started_at), (State::Ready, None));
    world.manager.stop().await;
}

#[tokio::test]
async fn a_prepare_that_fails_says_what_it_wrote_and_a_stop_ends_one_that_runs() {
    let world = World::new("echo no module; exit 3");
    let failed = world.ask(&CancelCtx::background()).await;
    let failed = failed.unwrap_err().to_string();
    let wanted = "prepare [/bin/sh -c echo no module; exit 3]: exit status 3: no module";
    assert_eq!(failed, wanted);
    world.manager.stop().await;

    let world = World::new("(echo up; exec sleep 1000) >../running; true");
    let running = world.at("running");
    let mut made = std::process::Command::new("mkfifo");
    assert!(made.arg(&running).status().unwrap().success());
    let paths = [world.at("repo/a.go")];
    world
        .manager
        .need(
            &CancelCtx::background(),
            "review",
            &world.at("repo"),
            &paths,
        )
        .await;
    let (up, is_up) = tokio::sync::oneshot::channel();
    let hearing = tokio::task::spawn_blocking(move || {
        let mut from = std::io::BufReader::new(fs::File::open(running).unwrap());
        let mut line = String::new();
        from.read_line(&mut line).unwrap();
        up.send(()).unwrap();
        from.read_line(&mut line).unwrap();
    });
    is_up.await.unwrap();
    world.manager.stop().await;
    hearing.await.unwrap();
}

#[tokio::test]
async fn a_question_that_ends_while_git_is_read_says_that_it_ended() {
    let world = World::new("");
    world.answers().await;
    world.git_hangs.store(true, Ordering::Relaxed);
    let (ctx, _guard) = CancelCtx::background().with_timeout(Duration::from_millis(1));
    let ended = world.ask(&ctx).await;
    assert_eq!(ended, Err(AskError::Ended(CtxError::DeadlineExceeded)));
    world.git_hangs.store(false, Ordering::Relaxed);
    world.answers().await;
    world.manager.stop().await;
}

#[tokio::test]
async fn an_open_file_that_becomes_a_folder_fails_only_the_questions_about_it() {
    let world = World::new("");
    world.answers().await;
    let file = world.at("repo/a.go");
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    *world.dirty.lock() = vec![file.clone()];
    let ctx = CancelCtx::background();
    let answer = world.ask_about(&ctx, "repo/b.go").await;
    assert_eq!(answer.as_deref(), Ok("func A"));
    assert_eq!(world.count("log", "textDocument/didClose"), 1);
    let refused = world.ask(&ctx).await.unwrap_err().to_string();
    assert_eq!(refused, format!("read {file}: is a directory"));
    world.manager.stop().await;
}

#[tokio::test]
async fn a_stop_waits_for_nothing_that_git_does_for_a_starting_server() {
    let world = World::new("");
    world.git_hangs.store(true, Ordering::Relaxed);
    let paths = [world.at("repo/a.go")];
    world
        .manager
        .need(
            &CancelCtx::background(),
            "review",
            &world.at("repo"),
            &paths,
        )
        .await;
    world.manager.stop().await;
}

#[tokio::test]
async fn a_server_that_asks_much_before_it_reads_the_answers_is_still_answered() {
    let asks = r#"for (1..20) {
        my $asked = '{"jsonrpc":"2.0","id":"' . ("x" x 10_000) . $_ . '","method":"window/workDoneProgress/create"}';
        print "Content-Length: ", length($asked), "\r\n\r\n", $asked;
    }"#;
    let script = format!(
        "{}/testdata/language_server.sh",
        std::env::var("CARGO_MANIFEST_DIR")
            .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string())
    );
    let served = format!(
        "perl -e '{}'; exec /bin/sh '{script}' ../log ../answers",
        asks.replace('\'', "'\\''")
    );
    let world = World::served_by(&served, "");
    world.answers().await;
    world.manager.stop().await;
}

#[tokio::test]
async fn a_server_that_exits_has_failed_though_what_it_started_holds_its_pipes() {
    let world = World::served_by("sleep 1000 & exit 3", "");
    let failed = world.ask(&CancelCtx::background()).await;
    let failed = failed.unwrap_err().to_string();
    assert!(failed.starts_with("/bin/sh failed: "), "{failed}");
    world.manager.stop().await;
}

#[tokio::test]
async fn a_server_that_exits_has_failed_though_what_left_its_group_holds_its_pipes() {
    let daemonizes = "pipe my $r, my $w; if (!fork) { setpgrp; syswrite $w, 'x'; exec 'sleep', 60 } \
                      sysread $r, $_, 1; exit 3";
    let world = World::served_by(
        &format!("exec perl -e \"{}\"", daemonizes.replace('$', "\\$")),
        "",
    );
    let asked = Instant::now();
    let failed = world.ask(&CancelCtx::background()).await;
    let failed = failed.unwrap_err().to_string();
    assert_eq!(failed, "/bin/sh failed: exited: exit status 3");
    assert!(
        asked.elapsed() < Duration::from_secs(60),
        "it waited for the child"
    );
    world.manager.stop().await;
}

#[tokio::test]
async fn a_server_that_an_earlier_daemon_left_is_ended() {
    let world = World::new("");
    world.answers().await;
    let results = codenav::reap(&clock::process(), &world.at("servers")).await;
    let outcomes: Vec<_> = results.iter().map(|result| result.outcome).collect();
    assert_eq!(outcomes, [ReapOutcome::Terminated]);
    assert_eq!(fs::read_dir(world.at("servers")).unwrap().count(), 0);
    world.manager.stop().await;
}

#[test]
fn daemons_that_start_together_agree_on_the_id_of_their_folder() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().to_str().unwrap();
    let ids = std::thread::scope(|threads| {
        let start = || threads.spawn(|| here(|fs| enrollment::ensure_daemon_id(fs, dir)).unwrap());
        let starting: Vec<_> = (0..8).map(|_| start()).collect();
        let ids = starting.into_iter().map(|thread| thread.join().unwrap());
        ids.collect::<Vec<String>>()
    });
    assert!(ids.iter().all(|id| *id == ids[0]), "{ids:?}");
}
