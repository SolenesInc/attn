//! What the corpus of internal/github cannot hold: the environment, the gh command, and requests that nobody waits for.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::sync::Arc;

use attn_git::Cause;
use attn_git::github::{
    Client, HostInfo, LogFunc, MOCK_GATEWAY_ENV, check_gh_version, discover_hosts,
    get_token_for_host, require_gh_version,
};
use attn_rt::CancelCtx;
use attn_test_programs::write_program;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const GH: &str = r#"#!/bin/sh
case "$*" in
"--version") echo "gh version 2.80.1 (2026-01-01)" ;;
"auth status --json hosts") echo '{"hosts":{"github.com":[{"state":"success","active":true,"login":"octo"}],"git.corp.com":[{"state":"success","login":"me"}],"old.corp.com":[{"state":"error","login":"me"}],"b.ghe.com":[{"state":"success","login":"me"}]}}' ;;
"config get api_host -h git.corp.com") echo " api.corp.com" ;;
"config get api_host -h b.ghe.com") exit 1 ;;
"config get api_host -h github.com") ;;
"auth token -h github.com") echo " ghp_x " ;;
"auth token -h slow.com") exec cat "$PIPE" ;;
*) echo "no: $*" >&2; exit 4 ;;
esac
"#;

fn quiet() -> LogFunc {
    Arc::new(|_| {})
}

fn client(address: &str) -> Client {
    let ctx = CancelCtx::background();
    Client::new(&ctx, quiet(), "github.com", address, "ghp_x").unwrap()
}

async fn head(conn: &mut TcpStream) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(conn.read_u8().await.unwrap());
    }
    String::from_utf8(head).unwrap().to_lowercase()
}

/// One test, because the environment belongs to the whole process.
#[tokio::test]
async fn gh_and_the_gateway_come_from_the_environment() {
    let folder = tempfile::tempdir().unwrap();
    let path = std::env::var("PATH").unwrap();
    unsafe { std::env::set_var("PATH", folder.path()) };
    let missing = check_gh_version().await.unwrap_err();
    assert_eq!(missing.cause(), &Cause::ProgramMissing);
    unsafe { std::env::set_var("PATH", &path) };
    let gh = folder.path().join("gh");
    write_program(&gh, GH, 0o755);
    let pipe = folder.path().join("pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gateway = listener.local_addr().unwrap().to_string();
    unsafe {
        std::env::set_var("PATH", format!("{}:{path}", folder.path().display()));
        std::env::set_var("PIPE", &pipe);
        std::env::set_var(MOCK_GATEWAY_ENV, &gateway);
    }
    hosts_of_gh().await;
    versions_of_gh().await;
    a_context_that_ends_stops_gh(&pipe).await;
    every_host_is_behind_the_gateway(&listener).await;
}

async fn hosts_of_gh() {
    let ctx = CancelCtx::background();
    let host = |host: &str, api_url: &str, login: &str, active, usable| HostInfo {
        host: host.into(),
        api_url: api_url.into(),
        login: login.into(),
        active,
        usable,
    };
    let want = [
        host("b.ghe.com", "https://api.b.ghe.com", "me", false, true),
        host(
            "git.corp.com",
            "https://api.corp.com/api/v3",
            "me",
            false,
            true,
        ),
        host("github.com", "https://api.github.com", "octo", true, true),
        host(
            "old.corp.com",
            "https://old.corp.com/api/v3",
            "",
            false,
            false,
        ),
    ];
    assert_eq!(discover_hosts(&ctx).await.unwrap(), want);
    let token = get_token_for_host(&ctx, "github.com").await;
    assert_eq!(token.unwrap(), "ghp_x");
    let refused = get_token_for_host(&ctx, "x.com").await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "gh auth token -h x.com failed: exit status 4"
    );
}

async fn versions_of_gh() {
    assert_eq!(check_gh_version().await.unwrap(), "2.80.1");
    require_gh_version("2.80.0").await.unwrap();
    let old = require_gh_version("2.81.0").await.unwrap_err();
    let have = "2.80.1".to_string();
    assert_eq!(old.cause(), &Cause::GhTooOld { have });
    let said = "gh CLI v2.80.1 is too old (need v2.81.0+). ";
    assert!(old.to_string().starts_with(said), "{old}");
}

async fn a_context_that_ends_stops_gh(pipe: &std::path::Path) {
    let (ctx, stop) = CancelCtx::background().with_cancel();
    let pipe = pipe.to_path_buf();
    let reading = tokio::task::spawn_blocking(move || {
        let opened = std::fs::File::options().write(true).open(pipe);
        stop.cancel();
        opened.unwrap()
    });
    let stopped = get_token_for_host(&ctx, "slow.com").await.unwrap_err();
    let killed = "gh auth token -h slow.com failed: signal: killed";
    assert_eq!(stopped.to_string(), killed);
    drop(reading.await.unwrap());
}

async fn every_host_is_behind_the_gateway(listener: &TcpListener) {
    let client = client("https://git.corp.com:8443/api/v3");
    let answer = async {
        let (mut conn, _) = listener.accept().await.unwrap();
        let head = head(&mut conn).await;
        let said = b"HTTP/1.1 200 OK\r\nContent-Length: 16\r\n\r\n{\"private\":true}";
        conn.write_all(said).await.unwrap();
        head
    };
    let (visibility, head) = tokio::join!(client.repo_visibility("o/r"), answer);
    assert_eq!(visibility.unwrap(), "private");
    assert!(
        head.starts_with("get /api/v3/repos/o/r http/1.1\r\n"),
        "{head}"
    );
    assert!(head.contains("host: git.corp.com:8443\r\n"), "{head}");
    assert!(head.contains("x-forwarded-proto: https\r\n"), "{head}");
}
