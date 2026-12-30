//! Which way a request to GitHub takes in the environment that attn runs in.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::process::Stdio;
use std::sync::Arc;

use attn_git::github::Client;
use attn_rt::CancelCtx;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::process::Command;

const ADDRESS: &str = "ATTN_TEST_GITHUB_ADDRESS";

const PROXY_NAMES: [&str; 8] = [
    "HTTP_PROXY",
    "http_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "ALL_PROXY",
    "all_proxy",
    "NO_PROXY",
    "no_proxy",
];

/// What a process of its own asks. The environment is read once, by the process that sends the request.
#[tokio::test]
#[ignore = "the other tests start it"]
async fn asks_in_its_environment() {
    let address = std::env::var(ADDRESS).unwrap();
    let ctx = CancelCtx::background();
    let client = Client::new(&ctx, Arc::new(|_| {}), "github.com", &address, "ghp_x").unwrap();
    let visibility = client.repo_visibility("o/r").await;
    println!("ASKED {visibility:?}");
}

async fn asked(address: &str, environment: &[(&str, &str)]) -> String {
    let mut asks = Command::new(std::env::current_exe().unwrap());
    asks.args([
        "asks_in_its_environment",
        "--exact",
        "--ignored",
        "--nocapture",
    ]);
    for name in PROXY_NAMES {
        asks.env_remove(name);
    }
    asks.env(ADDRESS, address).envs(environment.iter().copied());
    let ended = asks.stderr(Stdio::inherit()).output().await.unwrap();
    let said = String::from_utf8(ended.stdout).unwrap();
    let asked = said.lines().find_map(|line| line.split_once("ASKED "));
    asked.unwrap_or_else(|| panic!("{said}")).1.into()
}

/// Reads a request, answers it, and gives its first line.
async fn answers(mut conn: TcpStream) -> String {
    let mut request = Vec::new();
    while !request.ends_with(b"\r\n\r\n") {
        request.push(conn.read_u8().await.unwrap());
    }
    let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 23\r\nConnection: close\r\n\r\n{\"visibility\":\"public\"}";
    conn.write_all(answer).await.unwrap();
    let request = String::from_utf8(request).unwrap();
    request.lines().next().unwrap().into()
}

async fn listening() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    (listener, address)
}

async fn first_line(listener: &TcpListener) -> String {
    answers(listener.accept().await.unwrap().0).await
}

#[tokio::test]
async fn a_socks_proxy_is_asked_for_github_by_its_name() {
    let (listener, address) = listening().await;
    let proxying = async {
        let (mut conn, _) = listener.accept().await.unwrap();
        let mut greeting = [0; 3];
        conn.read_exact(&mut greeting).await.unwrap();
        conn.write_all(&[5, 0]).await.unwrap();
        let mut named = [0; 18];
        conn.read_exact(&mut named).await.unwrap();
        assert_eq!(&named, b"\x05\x01\x00\x03\x0bgithub.test\x00\x50");
        conn.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
        answers(conn).await
    };
    let proxy = format!("socks5://{address}");
    let environment = [("HTTP_PROXY", proxy.as_str())];
    let asking = asked("http://github.test", &environment);
    tokio::select! {
        said = asking => panic!("the proxy was not used: {said}"),
        line = proxying => assert_eq!(line, "GET /repos/o/r HTTP/1.1"),
    }
}

#[tokio::test]
async fn a_server_on_this_machine_is_asked_without_a_proxy() {
    let ((server, address), (proxying, proxy)) = (listening().await, listening().await);
    let (address, proxy) = (format!("http://{address}"), format!("http://{proxy}"));
    let environment = [("HTTP_PROXY", proxy.as_str())];
    tokio::select! {
        said = asked(&address, &environment) => panic!("the server was not asked: {said}"),
        line = first_line(&server) => assert_eq!(line, "GET /repos/o/r HTTP/1.1"),
        line = first_line(&proxying) => panic!("the proxy was asked: {line}"),
    }
}

#[tokio::test]
async fn all_proxy_is_not_read() {
    let (proxy, address) = listening().await;
    let address = format!("http://{address}");
    let environment = [("ALL_PROXY", address.as_str())];
    tokio::select! {
        said = asked("http://github.test", &environment) => assert!(said.starts_with("Err("), "{said}"),
        line = first_line(&proxy) => panic!("the proxy was asked: {line}"),
    }
}

#[tokio::test]
async fn a_name_in_no_proxy_that_begins_with_a_dot_leaves_out_only_what_is_under_it() {
    let (proxy, address) = listening().await;
    let address = format!("http://{address}");
    let environment = [
        ("HTTP_PROXY", address.as_str()),
        ("NO_PROXY", ".github.test"),
    ];
    tokio::select! {
        said = asked("http://github.test", &environment) => panic!("the proxy was not asked: {said}"),
        line = first_line(&proxy) => assert_eq!(line, "GET http://github.test/repos/o/r HTTP/1.1"),
    }
}

#[tokio::test]
async fn a_machine_without_certificates_can_ask_without_tls() {
    let (server, address) = listening().await;
    let nothing = [
        ("SSL_CERT_FILE", "/nonexistent"),
        ("SSL_CERT_DIR", "/nonexistent"),
    ];
    let address = format!("http://{address}");
    tokio::select! {
        said = asked(&address, &nothing) => panic!("the server was not asked: {said}"),
        line = first_line(&server) => assert_eq!(line, "GET /repos/o/r HTTP/1.1"),
    }
}
