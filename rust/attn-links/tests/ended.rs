#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use attn_links::bridge::{Build, Conn, DialConfig, Identity, Raw, ServerConfig, dial, serve_conn};
use attn_rt::{BoxFuture, Clock, Lifetime, pausepoint};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};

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

/// The daemon has heard of the end of a bridge only a moment after the connection under it has gone. A test that holds that
/// moment needs a process of its own.
#[tokio::test]
async fn a_channel_opened_on_a_connection_that_has_just_gone_fails_with_its_error() {
    let (life, dir) = (Lifetime::new(), tempfile::tempdir().unwrap());
    let held = dir.path().join("held");
    unsafe {
        std::env::set_var(pausepoint::ENV_POINTS, "bridge-connection-closed*");
        std::env::set_var(pausepoint::ENV_SOCKET, &held);
    }
    let held = UnixListener::bind(held).unwrap();
    let (near, far) = UnixStream::pair().unwrap();
    let cfg = ServerConfig {
        life: life.clone(),
        clock: Clock::default(),
        host_key_path: dir.path().join("key"),
        own: Arc::new(|| Box::pin(async { machine("outpost") })),
        admit: None,
        before_answer: None,
        on_error: Some(Arc::new(|err| eprintln!("not served: {err}"))),
        handlers: HashMap::new(),
    };
    let ctx = life.ctx().clone();
    life.go("testServe", async move {
        let took = Arc::new(|_: Conn| -> BoxFuture<()> { Box::pin(async {}) });
        let _ = serve_conn(&ctx, Raw::unix(far), cfg, took).await;
    });
    let near = Raw::unix(near);
    let cut = near.control();
    let dialed = DialConfig {
        life: life.clone(),
        clock: Clock::default(),
        conn: near,
        pin: None,
        own: machine("home"),
        check_host_key: None,
        handlers: HashMap::new(),
        handlers_after: None,
        recognize: None,
        claimed: String::new(),
    };
    let (home, _) = dial(life.ctx(), dialed).await.unwrap();
    cut.close();
    let mut paused = Vec::new();
    for _ in 0..2 {
        let mut side = BufReader::new(held.accept().await.unwrap().0);
        side.read_line(&mut String::new()).await.unwrap();
        paused.push(side);
    }
    assert!(home.ctx().err().is_none());
    let opened = tokio::select! {
        opened = home.open(home.ctx(), "call", b"") => opened,
        () = tokio::time::sleep(Duration::from_secs(20)) => panic!("the open waits for ever"),
    };
    let Err(err) = opened else {
        panic!("a channel opened on a connection that has gone");
    };
    assert_eq!(err.error_kind(), "connection closed");
    for mut side in paused {
        side.write_all(b"go\n").await.unwrap();
    }
    home.done().await;
    life.end();
    life.wait(|_| {}).await;
}
