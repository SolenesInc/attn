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
use std::io::{BufRead, BufReader, Read};
use std::os::unix::process::CommandExt;
use std::process::{ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use attn_machine::procreap::{Entry, ReapOutcome, ReapResult, process_alive, reap_dir};
use attn_machine::supervise::{Exit, Process, start_command};
use attn_rt::Clock;
use attn_rt::files::here;
use tempfile::TempDir;
use world::{soon, step_clock};

/// Healthy processes here end within milliseconds of their signal.
const GRACE: Duration = Duration::from_secs(30);

/// A shell that said one line. It waits for its input to end, which it does when the test ends.
struct Shell {
    pid: i32,
    said: String,
    output: BufReader<ChildStdout>,
    _input: ChildStdin,
}

#[expect(
    clippy::zombie_processes,
    reason = "test intentionally leaves child unwaited until reap verifies cleanup"
)]
fn shell(script: &str, own_group: bool, collected: bool) -> Shell {
    let mut command = Command::new("sh");
    command.args(["-c", script]);
    command.stdin(Stdio::piped()).stdout(Stdio::piped());
    if own_group {
        command.process_group(0);
    }
    let mut child = command.spawn().unwrap();
    let mut output = BufReader::new(child.stdout.take().unwrap());
    let mut said = String::new();
    output.read_line(&mut said).unwrap();
    let shell = Shell {
        pid: child.id() as i32,
        said: said.trim().into(),
        output,
        _input: child.stdin.take().unwrap(),
    };
    if collected {
        std::thread::spawn(move || drop(child.wait()));
    }
    shell
}

impl Shell {
    /// Every process that the shell started holds its output, so the end of it is the end of them all.
    async fn all_gone(self) {
        let Shell {
            mut output, _input, ..
        } = self;
        let ended = tokio::task::spawn_blocking(move || {
            output.read_to_end(&mut Vec::new()).unwrap();
            drop(_input);
        });
        soon("every process of the group to end", ended)
            .await
            .unwrap();
    }
}

fn record(shell: &Shell, group: i32) -> (TempDir, Entry) {
    let dir = tempfile::tempdir().unwrap();
    let entry = here(|fs| Entry::new(fs, "e1", shell.pid, group, &["sh".into()]));
    keep(&dir, &entry);
    (dir, entry)
}

fn keep(dir: &TempDir, entry: &Entry) {
    let path = format!("{}/{}.json", dir.path().to_str().unwrap(), entry.id);
    here(|fs| entry.write(fs, &path)).unwrap();
}

async fn reaped(clock: &Clock, dir: &TempDir) -> Vec<ReapResult> {
    let dir = dir.path().to_str().unwrap();
    soon("the reaping", reap_dir(clock, dir, GRACE)).await
}

async fn outcome(dir: &TempDir) -> ReapOutcome {
    let results = reaped(&Clock::default(), dir).await;
    assert_eq!(results.len(), 1, "{results:?}");
    results[0].outcome
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_that_took_a_recorded_number_is_left_alone() {
    let shell = shell("echo ready; read x", true, true);
    let (dir, mut entry) = record(&shell, shell.pid);
    for recorded in ["not-this-process", ""] {
        entry.process_start_time = recorded.into();
        keep(&dir, &entry);
        assert_eq!(outcome(&dir).await, ReapOutcome::Unidentified);
        assert!(here(|fs| process_alive(fs, shell.pid)));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_record_that_cannot_be_read_is_reported_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("e1.json"), "{not json").unwrap();
    let newer = Entry {
        version: 2,
        id: "e2".into(),
        pid: 1,
        ..Entry::default()
    };
    keep(&dir, &newer);
    let results = reaped(&Clock::default(), &dir).await;
    let ids: Vec<&str> = results.iter().map(|result| &result.id[..]).collect();
    assert_eq!(ids, ["e1.json", "e2.json"]);
    for result in &results {
        assert_eq!(result.outcome, ReapOutcome::Unreadable);
        assert!(result.err.is_some());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_process_is_asked_to_end_so_that_it_can_end_what_it_detached() {
    let detached = shell("echo ready; exec cat", true, true);
    let script = format!(
        "trap 'kill {}; exit 0' TERM
         exec 3<&0; cat <&3 & echo ready; wait $!",
        detached.pid
    );
    let shell = shell(&script, true, true);
    let (dir, _) = record(&shell, shell.pid);
    assert_eq!(outcome(&dir).await, ReapOutcome::Terminated);
    shell.all_gone().await;
    detached.all_gone().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_group_of_a_leader_that_ended_uncollected_is_swept() {
    let shell = shell("sleep 300 & echo $!", true, false);
    let child: i32 = shell.said.parse().unwrap();
    let leader = shell.pid;
    let exited = tokio::task::spawn_blocking(move || unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let how = libc::WEXITED | libc::WNOWAIT;
        libc::waitid(libc::P_PID, leader as libc::id_t, &raw mut info, how)
    });
    assert_eq!(soon("the leader", exited).await.unwrap(), 0);
    assert!(here(
        |fs| process_alive(fs, child) && !process_alive(fs, leader)
    ));
    let (dir, _) = record(&shell, leader);
    assert_eq!(outcome(&dir).await, ReapOutcome::AlreadyGone);
    shell.all_gone().await;
    unsafe { libc::waitpid(leader, std::ptr::null_mut(), 0) };
}

/// The group is the test's own, so a signal to the group would end the test.
#[tokio::test(flavor = "multi_thread")]
async fn a_process_in_a_shared_group_is_killed_alone_after_the_grace() {
    let mut clock = step_clock().await;
    let shell = shell("trap '' TERM; echo ready; read x", false, true);
    let group = unsafe { libc::getpgid(shell.pid) };
    assert_ne!(group, shell.pid);
    let (dir, _) = record(&shell, group);
    let on = clock.clock();
    let reaping = tokio::spawn(async move { reaped(&on, &dir).await });
    assert_eq!(clock.armed("procreap-gone-deadline").await, "30s");
    clock.advance(GRACE).await;
    let results = soon("the reaping", reaping).await.unwrap();
    assert_eq!(results[0].outcome, ReapOutcome::Killed);
    assert!(!here(|fs| process_alive(fs, shell.pid)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_supervised_command_writes_to_its_log_and_tells_how_it_ended() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("log");
    let command = |script: &str| {
        let mut command = attn_rt::process::command("/bin/sh");
        command.args(["-c", script]);
        command
    };
    let log = fs::File::create(&path).unwrap();
    let ended = start_command(command("read x; echo out; echo err >&2; exit 7"), Some(log));
    let ended = ended.await.unwrap();
    let failed = Exit {
        exit_code: Some(7),
        error: "exit status 7".into(),
        ..Exit::default()
    };
    assert_eq!(soon("the exit", ended.wait()).await, failed);
    assert_eq!(fs::read_to_string(&path).unwrap(), "out\nerr\n");
    assert_eq!(ended.kill(), Err("os: process already finished".into()));

    let runs = start_command(command("exec sleep 300"), None);
    let runs = runs.await.unwrap();
    let waiting = tokio::spawn({
        let runs = Arc::clone(&runs);
        async move { runs.wait().await }
    });
    runs.kill().unwrap();
    let killed = Exit {
        signal: "killed".into(),
        error: "signal: killed".into(),
        ..Exit::default()
    };
    assert_eq!(soon("the exit", waiting).await.unwrap(), killed);

    let missing = attn_rt::process::command("/no/such/program");
    let refused = start_command(missing, None).await.err().unwrap();
    assert_eq!(
        refused,
        "fork/exec /no/such/program: no such file or directory"
    );
}
