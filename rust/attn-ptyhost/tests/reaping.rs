#![expect(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

#[expect(
    dead_code,
    reason = "shared test world includes helpers used by other integration tests"
)]
mod world;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::process::{Child, Command, Stdio};

use attn_machine::procreap;
use attn_ptyhost::harnesshost;
use attn_ptyhost::ptyhost::{self, HostRegistry};
use attn_ptyhost::ptyworker::{
    HelloParams, ReapOutcome, ReapResult, RegistryEntry, reap_data_dir, write_registry_atomic,
};
use attn_rt::files::here;
use attn_rt::golang::json_indent;
use serde_json::{Value, json};
use tempfile::TempDir;
use world::soon;

fn temp() -> TempDir {
    tempfile::Builder::new()
        .prefix("reap")
        .tempdir_in("/tmp")
        .unwrap()
}

fn text(dir: &TempDir) -> &str {
    dir.path().to_str().unwrap()
}

/// A process that runs until its input ends, with the marker among its arguments.
struct Running(Child);

impl Running {
    fn new(marker: &str) -> Running {
        let mut child = Command::new("sh")
            .args(["-c", "echo ready; read x", marker])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = String::new();
        let mut from = BufReader::new(child.stdout.take().unwrap());
        from.read_line(&mut said).unwrap();
        Running(child)
    }

    fn pid(&self) -> i32 {
        self.0.id() as i32
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn alive(pid: i32) -> bool {
    here(|fs| procreap::process_alive(fs, pid))
}

/// Answers every connection, one request at a time, with what the function says. It says nothing for None.
fn serve(path: &str, mut answer: impl FnMut(&str, &Value) -> Option<Value> + Send + 'static) {
    let listener = UnixListener::bind(path).unwrap();
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let mut conn = conn.unwrap();
            let requests = BufReader::new(conn.try_clone().unwrap());
            for request in requests.lines().map_while(Result::ok) {
                let request: Value = serde_json::from_str(&request).unwrap();
                let method = request["method"].as_str().unwrap();
                let Some(mut answer) = answer(method, &request["params"]) else {
                    break;
                };
                answer["type"] = "res".into();
                answer["id"] = request["id"].clone();
                let event = r#"{"type":"evt","event":"output"}"#;
                if writeln!(conn, "{event}\n{answer}").is_err() {
                    break;
                }
            }
        }
    });
}

fn record(dir: &TempDir, folder: &str, name: &str, entry: &RegistryEntry) -> String {
    let path = format!("{}/workers/d-1/{folder}/{name}", text(dir));
    here(|fs| write_registry_atomic(fs, &path, entry)).unwrap();
    path
}

async fn reaped(dir: &TempDir) -> Vec<ReapResult> {
    soon("the reaping", reap_data_dir(text(dir))).await
}

async fn outcome(dir: &TempDir) -> (ReapOutcome, Option<String>) {
    let mut results = reaped(dir).await;
    assert_eq!(results.len(), 1, "{results:?}");
    let result = results.remove(0);
    (result.outcome, result.err)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_is_asked_to_remove_its_terminal() {
    let dir = temp();
    let worker = Running::new("worker");
    let pid = worker.pid();
    let mut worker = Some(worker);
    let socket = format!("{}/w.sock", text(&dir));
    serve(&socket, move |method, params| {
        if method == "hello" {
            let hello: HelloParams = serde_json::from_value(params.clone()).unwrap();
            assert_eq!(
                (&hello.control_token[..], &hello.daemon_instance_id[..]),
                ("tok", "d-1")
            );
        } else {
            assert_eq!((method, params), ("remove", &json!({})));
            worker.take();
        }
        Some(json!({"ok": true}))
    });
    let entry = RegistryEntry {
        daemon_instance_id: "d-1".into(),
        worker_pid: pid,
        socket_path: socket,
        control_token: "tok".into(),
        ..RegistryEntry::starting_now()
    };
    record(&dir, "registry", "s-1.json", &entry);
    assert_eq!(outcome(&dir).await, (ReapOutcome::Removed, None));
    assert!(!alive(pid));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_ends_instead_of_answering_is_gone() {
    let dir = temp();
    let worker = Running::new("worker");
    let mut entry = RegistryEntry {
        worker_pid: worker.pid(),
        socket_path: format!("{}/w.sock", text(&dir)),
        ..RegistryEntry::starting_now()
    };
    let mut worker = Some(worker);
    serve(&entry.socket_path, move |method, _| {
        if method == "hello" {
            return Some(json!({"ok": true}));
        }
        worker.take();
        None
    });
    let child = Running::new("child");
    entry.child_pid = child.pid();
    record(&dir, "registry", "s-1.json", &entry);
    let (left, why) = outcome(&dir).await;
    assert_eq!(left, ReapOutcome::Failed);
    let still = format!(
        "worker exited but its child pid {} is still running",
        child.pid()
    );
    assert_eq!(why, Some(still));
    drop(child);
    assert_eq!(outcome(&dir).await, (ReapOutcome::AlreadyGone, None));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worker_that_cannot_be_asked_is_left_alone() {
    let dir = temp();
    let started_with = format!("{}/workers/d-1/registry/s-1.json", text(&dir));
    let worker = Running::new(&started_with);
    let mut entry = RegistryEntry {
        worker_pid: worker.pid(),
        socket_path: format!("{}/nobody.sock", text(&dir)),
        ..RegistryEntry::starting_now()
    };
    let path = record(&dir, "registry", "s-1.json", &entry);
    assert_eq!(outcome(&dir).await.0, ReapOutcome::Failed);
    fs::remove_file(&path).unwrap();
    let quarantined = record(&dir, "quarantine", "s-1.json.20261224", &entry);
    assert_eq!(outcome(&dir).await.0, ReapOutcome::Failed);
    fs::remove_file(quarantined).unwrap();

    record(&dir, "registry", "other.json", &entry);
    assert_eq!(outcome(&dir).await.0, ReapOutcome::Unidentified);

    let refusing = format!("{}/refusing.sock", text(&dir));
    serve(&refusing, |_, _| {
        Some(json!({"ok": false, "error": {"code": "unauthorized", "message": "bad token"}}))
    });
    entry.socket_path = refusing;
    record(&dir, "registry", "other.json", &entry);
    let (left, why) = outcome(&dir).await;
    assert_eq!(left, ReapOutcome::Unidentified);
    assert_eq!(why, Some("worker unauthorized: bad token".into()));
    assert!(alive(worker.pid()));
}

#[tokio::test(flavor = "multi_thread")]
async fn every_record_is_visited_and_a_damaged_one_is_reported() {
    let dir = temp();
    for daemon in ["d-new", "d-old"] {
        let path = format!("{}/workers/{daemon}/registry/s.json", text(&dir));
        let entry = RegistryEntry {
            session_id: daemon.into(),
            worker_pid: -1,
            ..RegistryEntry::default()
        };
        here(|fs| write_registry_atomic(fs, &path, &entry)).unwrap();
    }
    fs::write(
        format!("{}/workers/d-old/registry/broken.json", text(&dir)),
        "{",
    )
    .unwrap();
    let results = reaped(&dir).await;
    let seen: Vec<_> = results
        .iter()
        .map(|result| (&result.session_id[..], result.outcome))
        .collect();
    let gone = ReapOutcome::AlreadyGone;
    assert_eq!(
        seen,
        [
            ("d-new", gone),
            ("broken", ReapOutcome::Failed),
            ("d-old", gone)
        ]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_terminal_host_that_does_not_prove_itself_is_left_alone() {
    let dir = temp();
    let host = Running::new("host");
    let socket = format!("{}/pty-hosts/d-1/sock/h.sock", text(&dir));
    fs::create_dir_all(format!("{}/pty-hosts/d-1/sock", text(&dir))).unwrap();
    let pid = host.pid();
    serve(&socket, move |method, _| match method {
        "hello" => Some(json!({"ok": true})),
        "host_info" => Some(json!({"ok": true, "result": {"host_pid": pid + 1}})),
        method => panic!("a process that is not the host was asked to {method}"),
    });
    let entry = HostRegistry {
        daemon_instance_id: "d-1".into(),
        host_pid: pid,
        control_token: "tok".into(),
        socket_path: socket,
        ..HostRegistry::default()
    };
    let keep = |daemon: &str, entry: &HostRegistry| {
        let path = ptyhost::host_registry_path(text(&dir), daemon, "h");
        fs::create_dir_all(ptyhost::host_registry_dir(text(&dir), daemon)).unwrap();
        fs::write(path, json_indent(entry).unwrap()).unwrap();
    };
    keep("d-1", &entry);
    keep("d-2", &entry);
    let results = soon("the reaping", ptyhost::reap_data_dir(text(&dir))).await;
    let seen: Vec<_> = results
        .iter()
        .map(|result| (result.outcome, result.err.as_deref().unwrap()))
        .collect();
    let unproven = procreap::ReapOutcome::Unidentified;
    assert_eq!(
        seen,
        [
            (unproven, "host PID does not match its registry"),
            (unproven, "invalid host registry identity")
        ]
    );
    assert!(alive(pid));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_host_that_ends_instead_of_answering_is_gone() {
    let dir = temp();
    let ends_when_asked = |kind: &str| {
        let root = format!("{}/{kind}/d-1", text(&dir));
        for folder in ["hosts", "sock"] {
            fs::create_dir_all(format!("{root}/{folder}")).unwrap();
        }
        let host = Running::new("host");
        let entry = HostRegistry {
            daemon_instance_id: "d-1".into(),
            host_pid: host.pid(),
            control_token: "tok".into(),
            socket_path: format!("{root}/sock/h.sock"),
            ..HostRegistry::default()
        };
        let mut host = Some(host);
        serve(&entry.socket_path, move |_, _| {
            host.take();
            None
        });
        fs::write(format!("{root}/hosts/h.json"), json_indent(&entry).unwrap()).unwrap();
    };
    ends_when_asked("pty-hosts");
    ends_when_asked("harness-hosts");
    let of_terminals = soon("the reaping", ptyhost::reap_data_dir(text(&dir))).await;
    let of_agents = soon("the reaping", harnesshost::reap_data_dir(text(&dir))).await;
    let seen = [of_terminals, of_agents].map(|results| {
        let results = results.into_iter();
        let seen = results.map(|result| (result.outcome, result.err));
        seen.collect::<Vec<_>>()
    });
    let gone = vec![(procreap::ReapOutcome::AlreadyGone, None)];
    assert_eq!(seen, [gone.clone(), gone]);
}
