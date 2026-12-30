//! Each call runs in a process of its own, whose environment names a keychain of the test's.
#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::process::Command;

use attn_foundation::keychain::Keychain;

const CALL: &str = "KEYCHAIN_CALL";

fn wait<T>(work: impl Future<Output = T>) -> T {
    let runtime = tokio::runtime::Builder::new_current_thread().build();
    runtime.unwrap().block_on(work)
}

/// The other process. Under `cargo test` nobody names a call, and it does nothing.
#[test]
fn a_process_calls_the_keychain() {
    let Ok(call) = std::env::var(CALL) else {
        return;
    };
    let words: Vec<&str> = call.splitn(3, ' ').collect();
    let answer = wait(async {
        let Some(keychain) = Keychain::find("d-1").await else {
            return "no keychain".to_string();
        };
        let answer = match words[..] {
            ["get", key] => keychain.get(key).await,
            ["set", key, value] => keychain.set(key, value).await.map(|()| "set".into()),
            ["delete", key] => keychain.delete(key).await.map(|()| "deleted".into()),
            _ => panic!("{call}"),
        };
        answer.unwrap_or_else(|err| format!("error: {err}"))
    });
    println!("answer={}", serde_json::to_string(&answer).unwrap());
}

struct Caller<'a>(&'a [(&'a str, &'a str)]);

impl Caller<'_> {
    fn asks(&self, call: &str, want: &str) {
        let mut process = Command::new(std::env::current_exe().unwrap());
        process
            .args(["a_process_calls_the_keychain", "--exact", "--nocapture"])
            .env_remove("ATTN_TEST_KEYCHAIN")
            .env(CALL, call)
            .envs(self.0.iter().copied());
        let ran = process.output().unwrap();
        let said = String::from_utf8_lossy(&ran.stdout);
        let answer = said.lines().find_map(|line| line.split_once("answer="));
        let (_, answer) = answer.unwrap_or_else(|| panic!("{ran:?}"));
        let answer: String = serde_json::from_str(answer).unwrap();
        assert_eq!(answer, want, "{call}");
    }
}

#[test]
fn a_test_serves_a_keychain_or_none() {
    Caller(&[("ATTN_TEST_KEYCHAIN", "none")]).asks("get one", "no keychain");

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let serving = std::thread::spawn(move || {
        let mut asked = Vec::new();
        for answer in ["200 OK\r\n\r\n", "200 OK\r\n\r\nkept", "200 OK\r\n\r\n"]
            .into_iter()
            .chain(["200 OK\r\n\r\n", "200 OK\r\n\r\n", "404 Not Found\r\n\r\n"])
            .chain([
                "200 OK\r\n\r\n",
                "500 Error\r\n\r\nthe login keyring is locked",
            ])
        {
            let (conn, _) = listener.accept().unwrap();
            let mut request = BufReader::new(&conn);
            let mut head = String::new();
            while !head.ends_with("\r\n\r\n") {
                request.read_line(&mut head).unwrap();
            }
            let length = head
                .lines()
                .find_map(|line| line.strip_prefix("Content-Length: "));
            let mut body = vec![0; length.unwrap().parse().unwrap()];
            request.read_exact(&mut body).unwrap();
            let line = head.lines().next().unwrap().trim_end_matches(" HTTP/1.0");
            asked.push(format!("{line} {}", String::from_utf8(body).unwrap()));
            write!(&conn, "HTTP/1.0 {answer}").unwrap();
        }
        asked
    });
    let env = [("ATTN_TEST_KEYCHAIN", &url[..])];
    let caller = Caller(&env);
    caller.asks("get one", "kept");
    caller.asks("set a+b two words", "set");
    caller.asks("delete one", "deleted");
    caller.asks("get one", "error: the login keyring is locked");
    let item = "/item?service=attn&user=d-1%2F";
    let want = [
        "GET / ".to_string(),
        format!("GET {item}one "),
        "GET / ".into(),
        format!("PUT {item}a%2Bb two words"),
        "GET / ".into(),
        format!("DELETE {item}one "),
        "GET / ".into(),
        format!("GET {item}one "),
    ];
    assert_eq!(serving.join().unwrap(), want);
}

#[cfg(target_os = "macos")]
#[test]
fn an_item_is_kept_in_the_form_that_go_reads() {
    let home = tempfile::tempdir().unwrap();
    let home = std::fs::canonicalize(home.path()).unwrap();
    let home = home.to_str().unwrap();
    std::fs::create_dir_all(format!("{home}/Library/Preferences")).unwrap();
    let security = |args: &[&str]| {
        let mut security = Command::new("/usr/bin/security");
        security.args(args).env("HOME", home).output().unwrap()
    };
    let listed = security(&["list-keychains"]);
    let named = String::from_utf8(listed.stdout).unwrap();
    let anyones = |path: &str| path.starts_with(home) || path.starts_with("/Library/Keychains/");
    let named: Vec<&str> = named
        .lines()
        .map(|line| line.trim().trim_matches('"'))
        .collect();
    assert!(
        listed.status.success() && named.iter().all(|path| anyones(path)),
        "security does not follow HOME, so this would change the keychain of a person: {named:?}"
    );
    let chain = format!("{home}/test.keychain-db");
    for args in [
        &["create-keychain", "-p", "pw", &chain][..],
        &["list-keychains", "-s", &chain],
        &["default-keychain", "-s", &chain],
        &["unlock-keychain", "-p", "pw", &chain],
    ] {
        let ran = security(args);
        assert!(ran.status.success(), "{args:?}: {ran:?}");
    }
    let env = [("HOME", home)];
    let caller = Caller(&env);
    caller.asks("get one", "error: the keychain has no item for one");
    caller.asks("set one two words é", "set");
    let raw = security(&["find-generic-password", "-s", "attn", "-wa", "d-1/one"]);
    assert_eq!(
        String::from_utf8(raw.stdout).unwrap(),
        "go-keyring-base64:dHdvIHdvcmRzIMOp\n"
    );
    caller.asks("get one", "two words é");
    caller.asks("delete one", "deleted");
    caller.asks("delete one", "deleted");
    caller.asks("get one", "error: the keychain has no item for one");
}

#[cfg(target_os = "linux")]
#[path = "keychain/secret_service.rs"]
mod secret_service;
