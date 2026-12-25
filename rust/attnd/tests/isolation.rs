//! This daemon runs only a part of attn, so it must never open the data of an instance.

#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fs::Permissions;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// What the daemon says on its readiness pipe. It is stopped once it has spoken.
fn start(home: &Path, env: &[(&str, String)]) -> String {
    start_then(home, env, || ()).0
}

fn start_then<T>(
    home: &Path,
    env: &[(&str, String)],
    while_running: impl FnOnce() -> T,
) -> (String, T) {
    let mut daemon = Command::new("/bin/sh")
        .args(["-c", "exec \"$ATTND\" daemon 3>&1 >/dev/null 2>&1"])
        .env_clear()
        .env("ATTND", env!("CARGO_BIN_EXE_attnd"))
        .env("ATTN_DAEMON_READY_FD", "3")
        .env("HOME", home)
        .envs(env.iter().map(|(name, value)| (name, value)))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut said = String::new();
    BufReader::new(daemon.stdout.take().unwrap())
        .read_line(&mut said)
        .unwrap();
    let seen = while_running();
    let _ = daemon.kill();
    daemon.wait().unwrap();
    (said, seen)
}

fn files_in(home: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(home).unwrap();
    entries
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect()
}

#[test]
fn an_instance_never_opens_the_default_data() {
    let home = tempfile::tempdir().unwrap();
    let at = |path: &str| home.path().join(path).display().to_string();
    let port = || ("ATTN_WS_PORT", "1".to_string());
    let refused = [
        (vec![], "ATTN_DATA_DIR is not set"),
        (
            vec![("ATTN_INSTANCE", "dev".into()), port()],
            "ATTN_DATA_DIR is not set",
        ),
        (
            vec![("ATTN_DATA_DIR", at("own"))],
            "ATTN_WS_PORT is not set",
        ),
        (
            vec![("ATTN_DATA_DIR", at(".attn")), port()],
            "where an attn instance keeps its data",
        ),
        (
            vec![("ATTN_DATA_DIR", at("own/../.attn-dev/below")), port()],
            "where an attn instance keeps its data",
        ),
        (
            vec![
                ("ATTN_DATA_DIR", at("own")),
                ("ATTN_SOCKET_PATH", at(".attn/attn.sock")),
                port(),
            ],
            "where an attn instance keeps its data",
        ),
        (
            vec![
                ("ATTN_DATA_DIR", at("own")),
                ("ATTN_DB_PATH", at(".attn/home.db")),
                port(),
            ],
            "this daemon opens only",
        ),
        (
            vec![
                ("HOME", String::new()),
                ("ATTN_DATA_DIR", at(".attn")),
                port(),
            ],
            "HOME is not set",
        ),
        (
            vec![
                ("HOME", "/".into()),
                ("ATTN_DATA_DIR", "/.attn".into()),
                port(),
            ],
            "where an attn instance keeps its data",
        ),
    ];
    for (env, why) in refused {
        let said = start(home.path(), &env);
        assert!(
            said.starts_with("error:refusing to start: ") && said.contains(why),
            "with {env:?} the daemon said {said:?}, want a refusal that says {why:?}"
        );
        assert_eq!(files_in(home.path()), Vec::<String>::new(), "with {env:?}");
    }
}

#[test]
fn only_a_build_for_an_instance_starts_as_it() {
    let home = tempfile::tempdir().unwrap();
    let production = home.path().join(".attn");
    std::fs::create_dir(&production).unwrap();
    std::fs::write(production.join("home.db"), "production").unwrap();
    let own = own_instance(home.path());
    let env = rust_env();
    let built_for_it = option_env!("ATTND_BUILT_FOR_INSTANCE") == Some("rust");
    let staged = home.path().display().to_string();
    let updates = [
        vec!["update", "start", "--staged", &staged],
        vec!["update", "request"],
    ];
    let (said, answers) = start_then(home.path(), &env, || {
        if built_for_it {
            join_a_machine(home.path());
        }
        let asked = updates.iter().filter(|_| built_for_it);
        asked
            .map(|update| attnd(home.path(), &env, update))
            .collect::<Vec<_>>()
    });
    for answer in answers {
        let why = String::from_utf8_lossy(&answer.stderr);
        assert!(
            !answer.status.success() && why.contains("make rust-app"),
            "{:?} {why:?}",
            answer.status
        );
    }
    if built_for_it {
        assert!(!said.starts_with("error:"), "{said:?}");
        assert!(own.join("home.db").exists(), "{:?}", files_in(&own));
    } else {
        assert!(said.contains("ATTN_DATA_DIR is not set"), "{said:?}");
        assert_eq!(files_in(&own), ["ws-port"]);
    }
    assert_eq!(files_in(&production), ["home.db"]);
    assert_eq!(
        std::fs::read_to_string(production.join("home.db")).unwrap(),
        "production"
    );
}

fn rust_env() -> [(&'static str, String); 2] {
    [
        ("ATTN_INSTANCE", "rust".into()),
        ("ATTN_TEST_KEYCHAIN", "none".into()),
    ]
}

fn own_instance(home: &Path) -> PathBuf {
    let own = home.join(".attn-rust");
    std::fs::create_dir(&own).unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    std::fs::write(own.join("ws-port"), port.to_string()).unwrap();
    own
}

/// Has a second daemon dial `home` and stay one of its machines, over an `ssh` that runs the home's end of the bridge.
fn join_a_machine(home: &Path) {
    let machine = tempfile::tempdir().unwrap();
    own_instance(machine.path());
    let ssh = machine.path().join("ssh");
    let script = format!(
        "#!/bin/sh\nHOME='{}' ATTN_INSTANCE=rust ATTN_TEST_KEYCHAIN=none exec '{}' _reverse-bridge\n",
        home.display(),
        env!("CARGO_BIN_EXE_attnd")
    );
    std::fs::write(&ssh, script).unwrap();
    std::fs::set_permissions(&ssh, Permissions::from_mode(0o755)).unwrap();
    let mut env = rust_env().to_vec();
    env.push((
        "PATH",
        format!("{}:/usr/bin:/bin", machine.path().display()),
    ));
    let (_, joined) = start_then(machine.path(), &env, || {
        let socket = machine.path().join(".attn-rust/attn.sock");
        let mut socket = UnixStream::connect(socket).unwrap();
        socket
            .write_all(br#"{"cmd":"join_home","destination":"home","name":"laptop"}"#)
            .unwrap();
        let mut answer = String::new();
        socket.read_to_string(&mut answer).unwrap();
        answer
    });
    assert!(joined.contains("\"state\":\"bridged\""), "{joined}");
}

fn attnd(home: &Path, env: &[(&str, String)], args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_attnd"))
        .args(args)
        .env_clear()
        .env("HOME", home)
        .envs(env.iter().map(|(name, value)| (name, value)))
        .output()
        .unwrap()
}

#[test]
fn a_link_to_the_default_data_is_refused_too() {
    let home = tempfile::tempdir().unwrap();
    let data = home.path().join(".attn");
    std::fs::create_dir(&data).unwrap();
    let link = home.path().join("own");
    std::os::unix::fs::symlink(&data, &link).unwrap();
    let env = [
        ("ATTN_DATA_DIR", link.display().to_string()),
        ("ATTN_WS_PORT", "1".into()),
    ];
    let said = start(home.path(), &env);
    assert!(
        said.contains("where an attn instance keeps its data"),
        "{said:?}"
    );
    assert_eq!(files_in(&data), Vec::<String>::new());
}
