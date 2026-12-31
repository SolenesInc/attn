//! What this machine answers, on Linux and on macOS, about processes that the test started.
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

use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_machine::diag::{self, ROLE_DAEMON, RoleMemories, Stats, boot_time, read_process};
use attn_machine::machinevitals::{
    PROCESS_WINDOW_TIMER, Processes, Sampler, WINDOW_TIMER, read_process_command,
    read_process_paths, signal,
};
use attn_rt::files::here;
use attn_rt::{CancelCtx, Lifetime};
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use world::{soon, step_clock};

const OPEN: &str = "MACHINE_CHILD_OPENS";
const WINDOW: Duration = Duration::from_millis(250);

#[test]
fn as_another_process() {
    if let Ok(path) = std::env::var(OPEN) {
        let _open = File::open(path).unwrap();
        println!("ready");
        std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
    }
}

/// This program again, in a folder of its own with a file of it open. Its input ends with the test, and so does it.
struct Other {
    child: Child,
    dir: TempDir,
}

fn other(args: &[&str]) -> Other {
    let dir = tempfile::tempdir().unwrap();
    let open = dir.path().join("open");
    fs::write(&open, "").unwrap();
    let mut child = Command::new(this())
        .args(["as_another_process", "--exact", "--nocapture", "--"])
        .args(args)
        .env(OPEN, open)
        .current_dir(dir.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let said = BufReader::new(child.stdout.as_mut().unwrap()).lines();
    assert!(
        said.map_while(Result::ok)
            .any(|line| line.ends_with("ready"))
    );
    Other { child, dir }
}

impl Other {
    fn pid(&self) -> i32 {
        self.child.id() as i32
    }

    fn folder(&self) -> PathBuf {
        self.dir.path().canonicalize().unwrap()
    }
}

impl Drop for Other {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        self.child.wait().unwrap();
    }
}

fn this() -> PathBuf {
    std::env::current_exe().unwrap()
}

fn own_pid() -> i32 {
    std::process::id() as i32
}

#[tokio::test(flavor = "multi_thread")]
async fn the_vitals_of_this_machine_cover_the_time_since_the_last_request() {
    let mut clock = step_clock().await;
    let sampler = Arc::new(Sampler::new(clock.clock()));
    let read = |at_once| {
        let sampler = sampler.clone();
        tokio::spawn(async move {
            let folders = ["/".to_string(), "/".into(), "/no/such/folder".into()];
            let ctx = CancelCtx::background();
            sampler.read(&ctx, &folders, at_once).await.unwrap()
        })
    };
    let first = read(false);
    assert_eq!(clock.armed(WINDOW_TIMER).await, "250ms");
    clock.advance(WINDOW).await;
    let first = soon("the vitals", first).await.unwrap();
    assert_eq!(first.window, WINDOW);
    let cores = std::thread::available_parallelism().unwrap().get() as i64;
    assert!(first.capacity.cores >= cores, "{first:?}");
    assert!(first.capacity.memory > 1 << 28, "{first:?}");
    assert!((1..=first.capacity.memory).contains(&first.memory_available));
    assert!((0.0..=first.capacity.cores as f64).contains(&first.busy_cores));
    assert_eq!(first.disks.len(), 1);
    assert_eq!(first.disks[0].folders, ["/", "/"]);
    assert!((1..=first.disks[0].total).contains(&first.disks[0].free));

    clock.advance(Duration::from_secs(10)).await;
    let second = soon("the vitals", read(false)).await.unwrap();
    assert_eq!(second.window, Duration::from_secs(10));
    assert_eq!(
        soon("the vitals", read(true)).await.unwrap().window,
        Duration::ZERO
    );

    clock.advance(Duration::from_secs(21)).await;
    let stale = read(false);
    assert_eq!(clock.armed(WINDOW_TIMER).await, "250ms");
    clock.advance(WINDOW).await;
    assert_eq!(soon("the vitals", stale).await.unwrap().window, WINDOW);

    clock.advance(Duration::from_secs(21)).await;
    let (ctx, cancel) = CancelCtx::background().with_cancel();
    let given_up = sampler.read(&ctx, &[], false);
    let cancelled = async {
        clock.armed(WINDOW_TIMER).await;
        drop(cancel);
    };
    let (given_up, ()) = tokio::join!(given_up, cancelled);
    assert_eq!(given_up.unwrap_err(), "context canceled");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_is_listed_with_who_started_it_and_ends_only_by_its_own_start() {
    let mut clock = step_clock().await;
    let mut child = other(&[]);
    let pid = child.pid();
    let processes = Processes::new(clock.clock());
    let ctx = CancelCtx::background();
    let window = async {
        assert_eq!(clock.armed(PROCESS_WINDOW_TIMER).await, "250ms");
        clock.advance(WINDOW).await;
    };
    let (table, ()) = tokio::join!(processes.read(&ctx), window);
    let table = table.unwrap();
    assert_eq!(table.window, WINDOW);
    let process = table.processes.iter().find(|p| p.pid == pid).unwrap();
    assert_eq!(process.parent, own_pid());
    assert!(!process.unreadable && process.memory > 0, "{process:?}");
    assert!(!process.name.is_empty());
    assert!(
        process.command.contains("as_another_process"),
        "{process:?}"
    );
    let user = Command::new("id").arg("-un").output().unwrap().stdout;
    assert_eq!(process.user, String::from_utf8(user).unwrap().trim());
    let boot = here(|fs| boot_time(fs)).unwrap();
    assert!(process.started > boot && process.started < SystemTime::now());

    let another = process.started - Duration::from_secs(1);
    let refused = signal(pid, another, libc::SIGKILL).await.unwrap_err();
    assert!(refused.ends_with("it is another process"), "{refused}");
    assert!(child.child.try_wait().unwrap().is_none());
    signal(pid, process.started, libc::SIGKILL).await.unwrap();
    child.child.wait().unwrap();
    let gone = signal(pid, process.started, libc::SIGKILL).await;
    assert!(
        gone.unwrap_err()
            .starts_with(&format!("no process {pid}: "))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_shows_its_arguments_its_folder_and_its_open_files() {
    let child = other(&["", "two words"]);
    let command = read_process_command(child.pid()).await.unwrap();
    assert_eq!(Path::new(&command[0]), this());
    assert_eq!(
        command[1..],
        [
            "as_another_process",
            "--exact",
            "--nocapture",
            "--",
            "",
            "two words"
        ]
    );
    let all = read_process_paths().await.unwrap();
    let paths = &all.iter().find(|p| p.pid == child.pid()).unwrap().paths;
    for path in [child.folder(), child.folder().join("open")] {
        let path = path.to_str().unwrap().to_string();
        assert!(paths.contains(&path), "{path} is not in {paths:?}");
    }
}

#[test]
fn memory_is_summed_by_role() {
    let child = other(&["--type=renderer"]);
    let own = here(|fs| read_process(fs, own_pid())).unwrap();
    assert!(own.resident_bytes > 0 && !own.name.is_empty());
    assert_eq!(own.footprint_bytes > 0, cfg!(target_os = "macos"));
    let mut roles = RoleMemories::default();
    roles.add(ROLE_DAEMON, &own);
    roles.add(ROLE_DAEMON, &own);
    here(|fs| roles.add_chromium_helpers(fs, own_pid()));
    let roles = roles.sorted();
    let counts: Vec<_> = roles.iter().map(|role| (role.role, role.count)).collect();
    if cfg!(target_os = "macos") {
        assert_eq!(
            counts,
            [
                (attn_processes::ROLE_CHROMIUM_RENDERER, 1),
                (ROLE_DAEMON, 2)
            ]
        );
    } else {
        assert_eq!(counts, [(ROLE_DAEMON, 2)]);
    }
    assert_eq!(roles.last().unwrap().resident_bytes, 2 * own.resident_bytes);
    let gone = child.pid();
    drop(child);
    assert!(here(|fs| read_process(fs, gone)).is_none());
}

async fn get(address: &str, path: &str) -> (String, String) {
    let mut conn = TcpStream::connect(address).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\n\r\n");
    conn.write_all(request.as_bytes()).await.unwrap();
    let mut answer = String::new();
    conn.read_to_string(&mut answer).await.unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    (head.lines().next().unwrap().into(), body.into())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_diagnostics_server_shows_the_process_until_its_lifetime_ends() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let life = Lifetime::new();
    let stats = Stats {
        sessions: 3,
        pty_backend: "shared".into(),
        worker_pids: Some([("t1".to_string(), 812)].into()),
        ..Stats::default()
    };
    let stats =
        move || -> attn_rt::BoxFuture<Stats> { Box::pin(std::future::ready(stats.clone())) };
    diag::serve(
        &life,
        listener,
        Arc::new(stats),
        Arc::new(|line| panic!("{line}")),
    );

    let (status, body) = soon("the vars", get(&address, "/debug/vars")).await;
    assert_eq!(status, "HTTP/1.1 200 OK");
    let vars: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(vars["pid"], own_pid());
    assert_eq!(vars["sessions"], 3);
    assert_eq!(vars["worker_pids"], json!({"t1": 812}));
    for measured in ["resident_bytes", "open_fds", "tasks", "workers", "num_cpu"] {
        assert!(vars[measured].as_u64().unwrap() > 0, "{measured}");
    }
    for (path, want) in [
        ("/", "HTTP/1.1 200 OK"),
        ("/debug/pprof/heap", "HTTP/1.1 501 Not Implemented"),
        ("/other", "HTTP/1.1 404 Not Found"),
    ] {
        assert_eq!(soon("the answer", get(&address, path)).await.0, want);
    }
    life.end();
    soon("the server", life.wait(|_| {})).await;
    let asked = async {
        let mut conn = TcpStream::connect(&address).await?;
        conn.write_all(b"GET / HTTP/1.1\r\n\r\n").await?;
        let mut answer = Vec::new();
        conn.read_to_end(&mut answer).await.map(|_| answer)
    };
    let answered = soon("the refusal", asked).await;
    assert!(answered.is_err() || answered.unwrap().is_empty());
}
