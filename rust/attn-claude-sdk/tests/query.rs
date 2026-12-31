//! What the query driver promises around a CLI that no recording can stage: a caller that gives up, a callback that
//! blocks and a lifetime that has ended. The CLI is a pair of pipes handed to the spawn hook.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_claude_sdk::claudesdk::query::{self, Params, Prompt, StartupParams};
use attn_claude_sdk::claudesdk::*;
use attn_rt::{CancelCtx, Lifetime};
use parking_lot::Mutex;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::sync::{mpsc, oneshot};

struct Cli {
    stdin: BufReader<DuplexStream>,
    stderr: DuplexStream,
    stdout: DuplexStream,
    exit_code: Arc<Mutex<Option<i64>>>,
    exit_now: Option<oneshot::Sender<()>>,
    _alive: oneshot::Sender<()>,
}

impl Cli {
    async fn first_line(&mut self) -> String {
        let mut line = String::new();
        self.stdin.read_line(&mut line).await.expect("stdin");
        line
    }

    async fn read_json(&mut self) -> Value {
        let line = self.first_line().await;
        serde_json::from_str(&line).expect("json line from stdin")
    }

    async fn write_stdout(&mut self, value: &Value) {
        let line = format!("{}\n", value);
        self.stdout
            .write_all(line.as_bytes())
            .await
            .expect("stdout");
    }

    async fn answer_initialize(&mut self) {
        let init = self.read_json().await;
        assert_eq!(init["type"], "control_request");
        assert_eq!(init["request"]["subtype"], "initialize");
        self.write_stdout(&json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "request_id": init["request_id"],
                "response": {}
            }
        }))
        .await;
    }

    fn finish_with_code(&mut self, code: i64) {
        *self.exit_code.lock() = Some(code);
        if let Some(exit) = self.exit_now.take() {
            let _ = exit.send(());
        }
    }

    async fn stdin_ends(&mut self) {
        let mut rest = Vec::new();
        self.stdin.read_to_end(&mut rest).await.expect("stdin");
    }
}

/// A spawn hook and the CLI ends of each process it started. A started process exits when it is signalled, when
/// finish_with_code is called, or when its ends are dropped.
fn fake_cli() -> (SpawnClaudeCodeProcess, mpsc::UnboundedReceiver<Cli>) {
    let (started, processes) = mpsc::unbounded_channel();
    let spawn: SpawnClaudeCodeProcess = Arc::new(move |_| {
        let (theirs_in, ours_in) = tokio::io::duplex(1 << 20);
        let (theirs_out, ours_out) = tokio::io::duplex(1 << 20);
        let (theirs_err, ours_err) = tokio::io::duplex(1 << 20);
        let (exit, exited) = oneshot::channel::<()>();
        let exit = Arc::new(Mutex::new(Some(exit)));
        let (manual_exit, manual_exited) = oneshot::channel::<()>();
        let exit_code = Arc::new(Mutex::new(None));
        let (alive, gone) = oneshot::channel::<()>();
        let cli = Cli {
            _alive: alive,
            stdin: BufReader::new(theirs_in),
            stderr: theirs_err,
            stdout: theirs_out,
            exit_code: exit_code.clone(),
            exit_now: Some(manual_exit),
        };
        let _ = started.send(cli);
        Box::pin(async move {
            Ok(Spawned {
                stdin: Box::new(ours_in),
                stdout: Box::new(ours_out),
                stderr: Box::new(ours_err),
                signal: Box::new(move |_| {
                    if let Some(exit) = exit.lock().take() {
                        let _ = exit.send(());
                    }
                    Ok(())
                }),
                exit: Box::pin(async move {
                    tokio::select! {
                        _ = exited => {}
                        _ = manual_exited => {}
                        _ = gone => {}
                    }
                    let code = *exit_code.lock();
                    Exit {
                        code,
                        ..Exit::default()
                    }
                }),
            })
        })
    });
    (spawn, processes)
}

fn params(spawn: SpawnClaudeCodeProcess, options: Options) -> Params {
    Params {
        prompt: Prompt::channel(1).1,
        options,
        host_env: Some(vec!["HOME=/nowhere".to_string()]),
        spawn: Some(spawn),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_startup_that_is_dropped_closes_its_cli() {
    let (spawn, mut processes) = fake_cli();
    let life = Lifetime::new();
    let ctx = CancelCtx::background();
    let startup = query::startup(
        &life,
        &ctx,
        StartupParams {
            options: Options::default(),
            initialize_timeout: None,
            host_env: Some(vec!["HOME=/nowhere".to_string()]),
            spawn: Some(spawn),
        },
    );
    let mut cli = {
        tokio::pin!(startup);
        let initialized = async {
            let mut cli = processes.recv().await.expect("a process");
            assert!(cli.first_line().await.contains("\"initialize\""));
            cli
        };
        tokio::select! {
            _ = &mut startup => panic!("startup ended without an answer"),
            cli = initialized => cli,
        }
    };
    cli.stdin_ends().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stderr_callback_that_blocks_does_not_stop_the_close() {
    let (spawn, mut processes) = fake_cli();
    let life = Lifetime::new();
    let (entered, mut in_callback) = mpsc::unbounded_channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Mutex::new(released);
    let blocked = AtomicBool::new(false);
    let mut options = Options::default();
    options.stderr = Some(Arc::new(move |_| {
        if !blocked.swap(true, Ordering::SeqCst) {
            let _ = entered.send(());
            let _ = released.lock().recv();
        }
    }));
    let q = query::start(&life, &CancelCtx::background(), params(spawn, options))
        .await
        .expect("a query");
    let mut cli = processes.recv().await.expect("a process");
    cli.stderr.write_all(b"warning\n").await.expect("stderr");
    in_callback.recv().await.expect("the callback");
    q.begin_close();
    cli.stdin_ends().await;
    drop(release);
    drop(cli);
    q.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_query_still_closes_after_its_lifetime_has_ended() {
    let (spawn, mut processes) = fake_cli();
    let life = Lifetime::new();
    let q = query::start(
        &life,
        &CancelCtx::background(),
        params(spawn, Options::default()),
    )
    .await
    .expect("a query");
    let mut cli = processes.recv().await.expect("a process");
    life.end();
    q.begin_close();
    cli.stdin_ends().await;
    drop(cli);
    q.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_line_the_cli_has_already_written_does_not_drop_a_string_prompt() {
    let life = Lifetime::new();
    // The line and the prompt race, so one run proves little. With the prompt sent after the reader starts, five
    // measurements lost it in 119 to 419 of 500 runs.
    for _ in 0..500 {
        let (theirs, ours) = tokio::io::duplex(1 << 20);
        let (exit, exited) = oneshot::channel::<()>();
        let ends = Mutex::new(Some((ours, exited)));
        let spawn: SpawnClaudeCodeProcess = Arc::new(move |_| {
            let (stdin, exited) = ends.lock().take().expect("one process");
            Box::pin(async move {
                Ok(Spawned {
                    stdin: Box::new(stdin),
                    stdout: Box::new(&b"42\n"[..]),
                    stderr: Box::new(tokio::io::empty()),
                    signal: Box::new(|_| Ok(())),
                    exit: Box::pin(async move {
                        let _ = exited.await;
                        Exit::default()
                    }),
                })
            })
        });
        let mut params = params(spawn, Options::default());
        params.prompt = Prompt::Text("hello".to_string());
        let q = query::start(&life, &CancelCtx::background(), params)
            .await
            .expect("a query");
        let mut written = String::new();
        BufReader::new(theirs)
            .read_to_string(&mut written)
            .await
            .expect("stdin");
        assert!(written.contains("hello"), "the CLI read only {written}");
        drop(exit);
        q.settled().await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn retained_stderr_pipe_does_not_block_completion_past_drain_limit() {
    let (spawn, mut processes) = fake_cli();
    let life = Lifetime::new();
    let mut p = params(spawn, Options::default());
    p.prompt = Prompt::Text("done".into());
    let q = query::start(&life, &CancelCtx::background(), p)
        .await
        .expect("a query");
    let mut cli = processes.recv().await.expect("a process");
    cli.answer_initialize().await;
    let _user = cli.read_json().await;
    cli.stderr
        .write_all(b"initial warning\n")
        .await
        .expect("stderr");
    cli.write_stdout(&json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "result": "ok",
        "num_turns": 1,
        "session_id": "s1"
    }))
    .await;
    let Cli {
        mut stderr,
        stdout,
        stdin,
        exit_code,
        exit_now,
        _alive,
    } = cli;
    drop(stdout);
    drop(stdin);
    *exit_code.lock() = Some(0);
    if let Some(exit) = exit_now {
        let _ = exit.send(());
    }

    let mut messages = q.messages();
    while let Some(item) = messages.next().await {
        item.expect("message");
    }
    q.settled().await;

    assert!(
        stderr.write_all(b"after exit\n").await.is_err(),
        "SDK should have released stderr after the post-exit drain limit"
    );
    drop(_alive);
}

#[tokio::test(flavor = "multi_thread")]
async fn stderr_streams_partial_chunks_with_split_utf8_and_populates_bounded_exit_tail() {
    let (spawn, mut processes) = fake_cli();
    let life = Lifetime::new();
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let mut options = Options::default();
    options.stderr = Some(Arc::new(move |chunk| {
        let _ = tx.send(chunk.to_string());
    }));
    let mut p = params(spawn, options);
    p.prompt = Prompt::Text("stderr test".into());
    let q = query::start(&life, &CancelCtx::background(), p)
        .await
        .expect("a query");
    let mut cli = processes.recv().await.expect("a process");
    cli.answer_initialize().await;
    let _user = cli.read_json().await;

    let mut first_write = b"partial ".to_vec();
    first_write.extend_from_slice(&[0xF0, 0x9F]);
    cli.stderr.write_all(&first_write).await.expect("stderr");
    cli.stderr.flush().await.expect("flush");
    let chunk1 = rx.recv().await.expect("first partial chunk");
    assert_eq!(chunk1, "partial ");

    let mut second_write = vec![0x9A, 0x80];
    second_write.extend_from_slice(b" done\n");
    cli.stderr.write_all(&second_write).await.expect("stderr");
    cli.stderr.flush().await.expect("flush");
    let chunk2 = rx.recv().await.expect("second chunk with rocket");
    assert_eq!(chunk2, "🚀 done\n");

    let bulk = format!(
        "{}\ncli_exit_cause=internal_reason\nAUDIT diagnostic: CLI option failed\n",
        "x".repeat(5000)
    );
    cli.stderr.write_all(bulk.as_bytes()).await.expect("stderr");
    cli.finish_with_code(7);
    drop(cli);

    let mut messages = q.messages();
    let mut got_err = None;
    while let Some(item) = messages.next().await {
        if let Err(err) = item {
            got_err = Some(err);
        }
    }
    q.settled().await;

    match got_err {
        Some(Error::Exit(exit)) => {
            assert_eq!(exit.code, Some(7));
            assert!(!exit.from_result);
            assert!(
                exit.stderr.contains("AUDIT diagnostic: CLI option failed"),
                "stderr tail was {:?}",
                exit.stderr
            );
            assert!(!exit.stderr.contains("cli_exit_cause="));
            assert!(exit.stderr.len() <= STDERR_TAIL_LIMIT);
        }
        other => panic!("expected Error::Exit, got {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn error_result_survives_undeclared_informational_frames() {
    let (spawn, mut processes) = fake_cli();
    let life = Lifetime::new();
    let mut p = params(spawn, Options::default());
    p.prompt = Prompt::Text("error tail".into());
    let q = query::start(&life, &CancelCtx::background(), p)
        .await
        .expect("a query");
    let mut cli = processes.recv().await.expect("a process");
    cli.answer_initialize().await;
    let _user = cli.read_json().await;
    cli.write_stdout(&json!({
        "type": "result",
        "subtype": "error_during_execution",
        "is_error": true,
        "errors": ["AUDIT business failure"],
        "num_turns": 1,
        "session_id": "s1"
    }))
    .await;
    for frame in [
        json!({"type": "system", "subtype": "post_turn_summary", "summary": "done"}),
        json!({"type": "system", "subtype": "task_summary", "summary": "task"}),
        json!({"type": "system", "subtype": "session_metadata", "session_id": "s1"}),
        json!({"type": "autocompact_state", "enabled": true}),
        json!({"type": "system", "subtype": "ui_panel", "op": "show"}),
    ] {
        cli.write_stdout(&frame).await;
    }
    cli.finish_with_code(1);
    drop(cli);

    let mut messages = q.messages();
    let mut err = None;
    while let Some(item) = messages.next().await {
        if let Err(e) = item {
            err = Some(e);
        }
    }
    q.settled().await;

    let err = err.expect("expected exit error");
    let kind = err.kind().expect("error kind");
    assert_eq!(
        kind.fields.get("errorClass").map(|r| r.get()),
        Some("\"error_result\""),
        "undeclared informational frames erased error_result: {err:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn empty_env_values_fall_back_like_upstream() {
    let mut o = Options::default();
    o.path_to_claude_code_executable = Some("claude".into());
    o.env = Some(vec![
        "CLAUDE_CODE_ENTRYPOINT=".into(),
        "CLAUDE_AGENT_SDK_VERSION=".into(),
        "BUN_ENABLE_CRASH_REPORTING=".into(),
    ]);
    let launch = prepare(o, &[]).await.expect("prepare");
    assert!(
        launch
            .env
            .iter()
            .any(|kv| kv == &format!("CLAUDE_CODE_ENTRYPOINT={ENTRYPOINT_SDK}")),
        "env was {:?}",
        launch.env
    );
    assert!(
        launch
            .env
            .iter()
            .any(|kv| kv == &format!("CLAUDE_AGENT_SDK_VERSION={}", PINNED.sdk)),
        "env was {:?}",
        launch.env
    );
    assert!(
        launch
            .env
            .iter()
            .any(|kv| kv == "BUN_ENABLE_CRASH_REPORTING=0"),
        "env was {:?}",
        launch.env
    );

    let mut crash_url = Options::default();
    crash_url.path_to_claude_code_executable = Some("claude".into());
    crash_url.env = Some(vec![
        "BUN_CRASH_REPORT_URL=https://example.invalid/crash".into(),
    ]);
    let crash_launch = prepare(crash_url, &[]).await.expect("prepare crash url");
    assert!(
        !crash_launch
            .env
            .iter()
            .any(|kv| kv.starts_with("BUN_ENABLE_CRASH_REPORTING=")),
        "BUN_CRASH_REPORT_URL should prevent overriding BUN_ENABLE_CRASH_REPORTING: {:?}",
        crash_launch.env
    );
}
