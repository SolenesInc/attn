//! A missing language server must stay missing while another search runs, instead of showing as starting without a follow-up update.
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
    self, Config, Definitions, Host, Key, Manager, Question, State, Worktree,
};
use attn_rt::clock::{self, FuncTimer};
use attn_rt::{BoxFuture, CancelCtx, Lifetime, pausepoint};
use serde_json::json;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc;

struct Repository {
    definitions: Definitions,
    life: Lifetime,
    changed: mpsc::UnboundedSender<Vec<String>>,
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
        self.life
            .after_func(&clock, "idle", Duration::from_secs(300), work)
    }

    fn changed(&self, _: &Key, documents: Vec<String>) {
        let _ = self.changed.send(documents);
    }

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
async fn a_missing_language_server_stays_missing_while_a_second_search_runs() {
    let dir = tempfile::tempdir().unwrap();
    let held_path = dir.path().join("held");
    unsafe {
        std::env::set_var(pausepoint::ENV_POINTS, "codenav-locating*");
        std::env::set_var(pausepoint::ENV_SOCKET, &held_path);
    }
    let held = UnixListener::bind(&held_path).unwrap();

    for folder in ["repo", "bin", "answers"] {
        fs::create_dir(dir.path().join(folder)).unwrap();
    }
    fs::write(dir.path().join("repo/a.go"), "package main\n").unwrap();
    fs::write(dir.path().join("answers/hover"), r#"{"contents":"func A"}"#).unwrap();

    let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
    let definition = json!({
        "command": ["no-such-gopls"],
        "extensions": [".go"],
    });
    let definition = codenav::parse_definition(&definition.to_string()).unwrap();

    let (change, mut changed) = mpsc::unbounded_channel();
    let manager = Manager::new(Config {
        bin_dir: at("bin"),
        reap_dir: at("servers"),
        host: Arc::new(Repository {
            definitions: Definitions([("go".into(), definition)].into()),
            life: Lifetime::new(),
            changed: change,
        }),
    });

    let repo = at("repo");
    let a = at("repo/a.go");
    let bg = CancelCtx::background();

    let (needed, ()) = tokio::join!(
        manager.need(&bg, "review", &repo, std::slice::from_ref(&a)),
        async { release_pause(accept_pause(&held).await).await },
    );
    assert_eq!(needed.len(), 1);
    let key = needed[0].key.clone();
    let first = manager.state(&key);
    assert_eq!(first.state, State::Missing);
    assert!(first.detail.contains("no-such-gopls"), "{}", first.detail);
    assert_eq!(first.started_at, None);
    assert!(changed.try_recv().is_err());

    let warm = {
        let (manager, repo, a) = (manager.clone(), repo.clone(), a.clone());
        tokio::spawn(async move {
            manager
                .need(&CancelCtx::background(), "", &repo, &[a])
                .await;
        })
    };
    let paused = accept_pause(&held).await;

    let during = manager.state(&key);
    assert_eq!(during.state, State::Missing);
    assert!(during.detail.contains("no-such-gopls"), "{}", during.detail);
    assert_eq!(during.started_at, None);

    release_pause(paused).await;
    warm.await.unwrap();

    let after = manager.state(&key);
    assert_eq!(after.state, State::Missing);
    assert!(after.detail.contains("no-such-gopls"), "{}", after.detail);
    assert_eq!(after.started_at, None);
    assert!(changed.try_recv().is_err());

    let script = format!(
        "{}/testdata/language_server.sh",
        std::env::var("CARGO_MANIFEST_DIR")
            .unwrap_or_else(|_| env!("CARGO_MANIFEST_DIR").to_string())
    );
    let installed = dir.path().join("bin/no-such-gopls");
    attn_test_programs::write_program(
        &installed,
        format!(
            "#!/bin/sh\nexec /bin/sh '{}' '{}' '{}'\n",
            script,
            at("log"),
            at("answers")
        ),
        0o755,
    );

    let ((answer, asked), ()) = tokio::join!(
        manager.ask(&bg, "", &repo, &a, 1, 0, Question::Hover),
        async { release_pause(accept_pause(&held).await).await },
    );
    assert_eq!(asked, Ok(()));
    assert_eq!(answer.text, "func A");
    assert_eq!(changed.recv().await.unwrap(), ["review"]);
    let ready = manager.state(&key);
    assert_eq!(ready.state, State::Ready);
    assert_eq!(ready.started_at, None);

    manager.stop().await;
}
