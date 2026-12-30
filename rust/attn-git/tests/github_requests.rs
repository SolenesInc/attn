//! Requests to GitHub that end before their answer.
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::sync::Arc;

use attn_git::Cause;
use attn_git::github::{Client, ClientRegistry, LogFunc};
use attn_rt::{CancelCtx, CtxError};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

fn quiet() -> LogFunc {
    Arc::new(|_| {})
}

async fn stand_in() -> (TcpListener, Client) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let ctx = CancelCtx::background();
    let client = Client::new(&ctx, quiet(), "github.com", &address, "ghp_x");
    (listener, client.unwrap())
}

async fn asked(conn: &mut TcpStream) {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(conn.read_u8().await.unwrap());
    }
}

async fn hung_up(mut conn: TcpStream) {
    assert_eq!(conn.read(&mut [0]).await.unwrap_or_default(), 0);
}

#[tokio::test]
async fn a_context_that_ends_hangs_up_before_and_in_the_middle_of_an_answer() {
    for half in [&b""[..], b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n["] {
        let (listener, client) = stand_in().await;
        let (ctx, stop) = CancelCtx::background().with_cancel();
        let answer = async {
            let (mut conn, _) = listener.accept().await.unwrap();
            asked(&mut conn).await;
            conn.write_all(half).await.unwrap();
            stop.cancel();
            conn
        };
        let (merged, conn) = tokio::join!(client.list_merged_pull_requests(&ctx, "o/r"), answer);
        let ended = merged.unwrap_err();
        assert_eq!(ended.cause(), &Cause::Ended(CtxError::Canceled), "{ended}");
        hung_up(conn).await;
    }
}

#[tokio::test]
async fn a_request_that_is_dropped_hangs_up() {
    let (listener, client) = stand_in().await;
    let taken = async {
        let (mut conn, _) = listener.accept().await.unwrap();
        asked(&mut conn).await;
        conn
    };
    let conn = tokio::select! {
        answer = client.repo_visibility("o/r") => panic!("{answer:?}"),
        conn = taken => conn,
    };
    hung_up(conn).await;
}

#[tokio::test]
async fn an_answer_cut_in_the_middle_is_an_error() {
    let (listener, client) = stand_in().await;
    let answer = async {
        let (mut conn, _) = listener.accept().await.unwrap();
        asked(&mut conn).await;
        let half = b"HTTP/1.1 200 OK\r\nContent-Length: 20\r\n\r\n{}";
        conn.write_all(half).await.unwrap();
    };
    let (visibility, ()) = tokio::join!(client.repo_visibility("o/r"), answer);
    let cut = visibility.unwrap_err().to_string();
    let said = "fetch repo visibility: read response: ";
    assert!(cut.starts_with(said), "{cut}");
}

#[test]
fn a_registry_keeps_the_client_of_a_host_until_its_address_or_token_changes() {
    let (registry, ctx, logf) = (ClientRegistry::default(), CancelCtx::background(), quiet());
    let ensure = |host, api_url, token| {
        registry.ensure(&ctx, &logf, host, api_url, token).unwrap();
        registry.get(host).unwrap()
    };
    let first = ensure("github.com", "", "a");
    let same = ensure("github.com", "https://api.github.com", "a");
    assert!(Arc::ptr_eq(&first, &same));
    assert!(!Arc::ptr_eq(&first, &ensure("github.com", "", "b")));
    ensure("a.com", "", "a");
    assert_eq!(registry.hosts(), ["a.com", "github.com"]);
    let refused = registry.ensure(&ctx, &logf, "github.com", "", "");
    assert_eq!(refused.unwrap_err().cause(), &Cause::NoToken);
    assert!(registry.get("github.com").is_some());
    registry.remove("github.com");
    assert_eq!(registry.hosts(), ["a.com"]);
}
