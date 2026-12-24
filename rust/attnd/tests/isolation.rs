//! This daemon runs only a part of attn, so it must never open the data of an instance.

#![allow(clippy::disallowed_methods)]

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

/// What the daemon says on its readiness pipe. It is stopped once it has spoken.
fn start(home: &Path, env: &[(&str, String)]) -> String {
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
    let _ = daemon.kill();
    daemon.wait().unwrap();
    said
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

#[test]
fn a_daemon_subcommand_does_not_start_a_daemon() {
    let home = tempfile::tempdir().unwrap();
    for words in [["daemon", "ensure"], ["daemon", "stop"]] {
        let ran = Command::new(env!("CARGO_BIN_EXE_attnd"))
            .args(words)
            .env_clear()
            .env("HOME", home.path())
            .env("ATTN_DATA_DIR", home.path().join("own"))
            .env("ATTN_WS_PORT", "1")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&ran.stderr);
        assert_eq!(ran.status.code(), Some(2), "{said}");
        assert!(said.contains("is not converted"), "{said}");
        assert_eq!(files_in(home.path()), Vec::<String>::new());
    }
}
