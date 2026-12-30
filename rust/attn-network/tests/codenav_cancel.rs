//! Canceling a code-nav question while its document notification is queued must not desynchronize the language server.
//! A test that arms a pausepoint needs a process of its own.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use attn_network::codenav::{
    self, AskError, Config, Definitions, Host, Key, Manager, Question, Worktree,
};
use attn_rt::clock::{self, FuncTimer};
use attn_rt::{BoxFuture, CancelCtx, CtxError, Lifetime, pausepoint};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

struct Repository {
    definitions: Definitions,
    life: Lifetime,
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

    fn worktree(&self, _: &CancelCtx, _: &str, _: &str) -> BoxFuture<Result<Worktree, String>> {
        Box::pin(async { Ok(Worktree::default()) })
    }

    fn idle_stop(&self, work: Box<dyn FnOnce() -> BoxFuture<()> + Send>) -> FuncTimer {
        let clock = clock::process();
        self.life.after_func(&clock, "idle", Duration::ZERO, work)
    }

    fn changed(&self, _: &Key, _: Vec<String>) {}

    fn logf(&self, _: &str) {}
}

async fn accept_pause(held: &UnixListener) -> BufReader<UnixStream> {
    let mut side = BufReader::new(held.accept().await.unwrap().0);
    side.read_line(&mut String::new()).await.unwrap();
    side
}

async fn release_pause(mut side: BufReader<UnixStream>) {
    side.write_all(b"go\n").await.unwrap();
}

#[tokio::test]
async fn a_canceled_question_still_delivers_its_queued_document_notification() {
    let dir = tempfile::tempdir().unwrap();
    let held_path = dir.path().join("held");
    unsafe {
        std::env::set_var(pausepoint::ENV_POINTS, "codenav-outbox-writing*");
        std::env::set_var(pausepoint::ENV_SOCKET, &held_path);
    }
    let held = Arc::new(UnixListener::bind(&held_path).unwrap());

    for folder in ["repo", "answers"] {
        fs::create_dir(dir.path().join(folder)).unwrap();
    }
    for file in ["repo/a.go", "repo/b.go"] {
        fs::write(dir.path().join(file), "package main\n").unwrap();
    }
    fs::write(dir.path().join("answers/hover"), r#"{"contents":"func A"}"#).unwrap();

    let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    let script = format!(
        "{}/testdata/language_server.sh",
        std::env::var("CARGO_MANIFEST_DIR")
            .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string())
    );
    let definition = json!({
        "command": ["/bin/sh", script, at("log"), at("answers")],
        "extensions": [".go"],
    });
    let definition = codenav::parse_definition(&definition.to_string()).unwrap();

    let life = Lifetime::new();
    let manager = Manager::new(Config {
        bin_dir: at("bin"),
        reap_dir: at("servers"),
        host: Arc::new(Repository {
            definitions: Definitions([("go".into(), definition)].into()),
            life: life.clone(),
        }),
    });

    let repo = at("repo");
    let a = at("repo/a.go");
    let b = at("repo/b.go");

    let bg = CancelCtx::background();
    let (answer, asked) = {
        let warming = manager.ask(&bg, "review", &repo, &a, 1, 0, Question::Hover);
        let passing = async {
            loop {
                release_pause(accept_pause(&held).await).await;
            }
        };
        tokio::select! {
            done = warming => done,
            () = passing => unreachable!(),
        }
    };
    assert_eq!(asked, Ok(()));
    assert_eq!(answer.text, "func A");

    let (ctx, guard) = CancelCtx::background().with_cancel();
    let asking = manager.ask(&ctx, "review", &repo, &b, 1, 0, Question::Hover);
    let (paused, (_, ended)) = tokio::join!(
        async {
            let paused = accept_pause(&held).await;
            drop(guard);
            paused
        },
        asking,
    );
    assert_eq!(ended, Err(AskError::Ended(CtxError::Canceled)));

    release_pause(paused).await;
    let (answer, asked) = {
        let followup = manager.ask(&bg, "review", &repo, &b, 1, 0, Question::Hover);
        let passing = async {
            loop {
                release_pause(accept_pause(&held).await).await;
            }
        };
        tokio::select! {
            done = followup => done,
            () = passing => unreachable!(),
        }
    };
    assert_eq!(asked, Ok(()));
    assert_eq!(answer.text, "func A");

    let stop = manager.stop();
    let passing = async {
        loop {
            release_pause(accept_pause(&held).await).await;
        }
    };
    tokio::select! {
        () = stop => {}
        () = passing => unreachable!(),
    }

    let log = fs::read_to_string(at("log")).unwrap();
    let opened_b = log
        .lines()
        .filter(|line| {
            line.contains(r#""method":"textDocument/didOpen""#) && line.contains("repo/b.go")
        })
        .count();
    assert_eq!(
        opened_b, 1,
        "language server log missing didOpen for b.go:\n{log}"
    );
}
