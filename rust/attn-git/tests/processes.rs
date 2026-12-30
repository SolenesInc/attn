//! What a corpus of answers cannot hold: when a git process ends that its caller no longer wants.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::io::{ErrorKind, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_git::Cause;
use attn_git::git::{Client, Operation, set_log_func};
use attn_rt::{CancelCtx, CtxError};

/// A pipe that git reads until the test closes its end.
struct Held {
    folder: tempfile::TempDir,
}

impl Held {
    fn new() -> Held {
        let folder = tempfile::tempdir().unwrap();
        let made = std::process::Command::new("mkfifo")
            .arg(folder.path().join("pipe"))
            .status();
        assert!(made.unwrap().success());
        Held { folder }
    }

    fn dir(&self) -> &str {
        self.folder.path().to_str().unwrap()
    }

    /// Waits until git reads the pipe.
    async fn started(&self) -> std::fs::File {
        let pipe = self.folder.path().join("pipe");
        tokio::task::spawn_blocking(move || opened(&pipe))
            .await
            .unwrap()
    }
}

fn opened(pipe: &Path) -> std::fs::File {
    std::fs::File::options().write(true).open(pipe).unwrap()
}

/// Waits until no process reads the pipe.
async fn ended(mut pipe: std::fs::File) {
    let ended = tokio::task::spawn_blocking(move || {
        loop {
            if let Err(err) = pipe.write_all(&[0; 4096]) {
                return err.kind();
            }
        }
    });
    assert_eq!(ended.await.unwrap(), ErrorKind::BrokenPipe);
}

#[tokio::test]
async fn a_context_that_ends_stops_git() {
    let held = Held::new();
    let (ctx, stop) = CancelCtx::background().with_cancel();
    let hash = Client.output(&ctx, Operation::Diff, held.dir(), &["hash-object", "pipe"]);
    let cancel = async {
        let pipe = held.started().await;
        stop.cancel();
        pipe
    };
    let (answer, pipe) = tokio::join!(hash, cancel);
    let error = answer.unwrap_err().error;
    assert_eq!(error.cause(), &Cause::Ended(CtxError::Canceled));
    assert_eq!(error.to_string(), "context canceled");
    ended(pipe).await;
}

#[tokio::test]
async fn a_process_that_holds_the_pipes_of_a_git_that_ended_does_not_hold_the_call() {
    let held = Held::new();
    let ctx = CancelCtx::background();
    let after_git = "(while kill -0 $PPID; do sleep 0.01; done; exec cat pipe) 2>/dev/null &";
    let alias = format!("alias.held=!echo done; {after_git}");
    let args = ["-c", &alias, "held"];
    let call = Client.output(&ctx, Operation::Metadata, held.dir(), &args);
    let started = async {
        let pipe = held.started().await;
        tokio::time::pause();
        pipe
    };
    let (answer, _pipe) = tokio::join!(call, started);
    assert_eq!(answer.unwrap(), b"done\n");
}

#[tokio::test]
async fn a_process_that_holds_the_pipes_of_a_git_that_was_stopped_does_not_hold_the_call() {
    let held = Held::new();
    let (ctx, stop) = CancelCtx::background().with_cancel();
    let args = ["-c", "alias.held=!cat pipe", "held"];
    let call = Client.output(&ctx, Operation::Metadata, held.dir(), &args);
    let started = async {
        let pipe = held.started().await;
        tokio::time::pause();
        stop.cancel();
        pipe
    };
    let (answer, _pipe) = tokio::join!(call, started);
    let error = answer.unwrap_err().error;
    assert_eq!(error.cause(), &Cause::Ended(CtxError::Canceled));
}

#[tokio::test]
async fn a_call_that_is_dropped_stops_git() {
    let held = Held::new();
    let ctx = CancelCtx::background();
    let pipe = tokio::select! {
        answer = Client.output(&ctx, Operation::Diff, held.dir(), &["hash-object", "pipe"]) => panic!("{answer:?}"),
        pipe = held.started() => pipe,
    };
    ended(pipe).await;
}

#[tokio::test]
async fn a_git_past_its_limit_is_stopped_and_logged_without_secrets() {
    let logged = Arc::new(Mutex::new(Vec::new()));
    let lines = logged.clone();
    set_log_func(Some(Arc::new(move |line: &str| {
        lines.lock().unwrap().push(line.to_string());
    })));
    let held = Held::new();
    let ctx = CancelCtx::background();
    let args = ["hash-object", "pipe", "https://me:secret@example.com/x"];
    let limit = Duration::from_millis(100);
    let hash = Client.output_with_timeout(&ctx, Operation::Diff, limit, held.dir(), &args);
    let error = hash.await.unwrap_err().error;
    set_log_func(None);
    assert_eq!(error.cause(), &Cause::Ended(CtxError::DeadlineExceeded));
    assert_eq!(
        error.to_string(),
        "git diff timed out after 100ms: git hash-object pipe https://REDACTED@example.com/x"
    );
    let logged = logged.lock().unwrap();
    let line = logged
        .iter()
        .find(|line| line.starts_with("git command timeout: op=diff duration="))
        .unwrap();
    let rest = format!(
        " dir={} args=[\"hash-object\" \"pipe\" \"https://REDACTED@example.com/x\"]",
        held.dir()
    );
    assert!(line.ends_with(&rest), "{line}");
}
