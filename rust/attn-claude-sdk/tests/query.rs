//! What the query driver promises around a CLI that no recording can stage: a caller that gives up, a callback that
//! blocks and a lifetime that has ended. The CLI is a pair of pipes handed to the spawn hook.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use attn_claude_sdk::claudesdk::query::{self, Params, Prompt, StartupParams};
use attn_claude_sdk::claudesdk::*;
use attn_rt::{CancelCtx, Lifetime};
use parking_lot::Mutex;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::sync::{mpsc, oneshot};

struct Cli {
    stdin: BufReader<DuplexStream>,
    stderr: DuplexStream,
    _stdout: DuplexStream,
    _alive: oneshot::Sender<()>,
}

impl Cli {
    async fn first_line(&mut self) -> String {
        let mut line = String::new();
        self.stdin.read_line(&mut line).await.expect("stdin");
        line
    }

    async fn stdin_ends(&mut self) {
        let mut rest = Vec::new();
        self.stdin.read_to_end(&mut rest).await.expect("stdin");
    }
}

/// A spawn hook and the CLI ends of each process it started. A started process exits when it is signalled, or when
/// its ends are dropped.
fn fake_cli() -> (SpawnClaudeCodeProcess, mpsc::UnboundedReceiver<Cli>) {
    let (started, processes) = mpsc::unbounded_channel();
    let spawn: SpawnClaudeCodeProcess = Arc::new(move |_| {
        let (theirs_in, ours_in) = tokio::io::duplex(1 << 20);
        let (theirs_out, ours_out) = tokio::io::duplex(1 << 20);
        let (theirs_err, ours_err) = tokio::io::duplex(1 << 20);
        let (exit, exited) = oneshot::channel::<()>();
        let exit = Mutex::new(Some(exit));
        let (alive, gone) = oneshot::channel::<()>();
        let cli = Cli {
            _alive: alive,
            stdin: BufReader::new(theirs_in),
            stderr: theirs_err,
            _stdout: theirs_out,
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
                        _ = gone => {}
                    }
                    Exit::default()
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
