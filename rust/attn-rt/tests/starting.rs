#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::time::Duration;

use attn_rt::process::{self, Command};

/// Healthy waits take milliseconds. No test needs it to pass: it turns a wait for nothing into a failure that says so.
const STUCK: Duration = Duration::from_secs(20);

#[tokio::test(flavor = "multi_thread")]
async fn a_process_whose_starter_has_left_is_killed() {
    let command = process::command("sh");
    assert_eq!(
        said_after_leaving(command, "echo started; exec sleep 3600").await,
        ""
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_group_whose_starter_has_left_is_killed_with_its_leader() {
    let mut command = process::command("sh");
    command.process_group(0);
    let child_outlives_a_killed_shell = "(echo started; sleep 1; echo late) & wait";
    assert_eq!(
        said_after_leaving(command, child_outlives_a_killed_shell).await,
        ""
    );
}

#[tokio::test]
async fn what_joins_the_group_after_its_first_kill_ends_with_the_leader() {
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    let (said, to) = std::io::pipe().unwrap();
    let mut leader = process::command("sh");
    leader.args(["-c", "echo $$; exec sleep 3600"]).stdout(to);
    leader.process_group(0);
    let mut starting = Box::pin(process::spawn(Duration::from_secs(60), leader));
    polled_once(&mut starting).await;
    let mut said = BufReader::new(said);
    let mut group = String::new();
    said.read_line(&mut group).unwrap();
    drop(starting);
    said.read_to_string(&mut String::new()).unwrap();
    let mut joined = std::process::Command::new("sleep")
        .arg("3600")
        .process_group(group.trim().parse().unwrap())
        .spawn()
        .unwrap();
    let joiner = joined.id() as i32;
    let (tell, ended) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || tell.send(joined.wait().unwrap().signal()));
    let ended = tokio::time::timeout(STUCK, ended).await;
    if ended.is_err() {
        unsafe { libc::kill(joiner, libc::SIGKILL) };
    }
    assert_eq!(ended.expect("the group lives on"), Ok(Some(libc::SIGKILL)));
}

#[test]
fn starts_that_never_end_leave_the_shared_file_threads_alone() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .max_blocking_threads(1)
        .build()
        .unwrap();
    runtime.block_on(async {
        let (never, answer) = std::io::pipe().unwrap();
        let (mut begun, begins) = std::io::pipe().unwrap();
        let mut stuck = process::command("true");
        unsafe {
            stuck.pre_exec(move || {
                let mut byte = 0u8;
                libc::write(begins.as_raw_fd(), (&raw const byte).cast(), 1);
                libc::read(never.as_raw_fd(), (&raw mut byte).cast(), 1);
                Ok(())
            });
        }
        let starting = tokio::spawn(process::spawn(Duration::from_secs(60), stuck));
        begun.read_exact(&mut [0]).unwrap();
        let own = tokio::time::timeout(STUCK, attn_rt::files::run(|_| "own")).await;
        (&answer).write_all(b"x").unwrap();
        assert_eq!(own.expect("a start holds the file threads"), "own");
        starting.await.unwrap().unwrap().wait().await.unwrap();
    });
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_program_is_refused_also_when_it_is_handed_many_descriptors() {
    let (_from, handed) = std::io::pipe().unwrap();
    let mut missing = process::command("/nonexistent/attn-rt-starting");
    hand_over_copies(&mut missing, handed);
    let refused = process::spawn(Duration::from_secs(60), missing).await;
    assert_eq!(refused.unwrap_err().raw_os_error(), Some(libc::ENOENT));
}

/// Puts the pipe at each of the numbers from 3 on, more of them than the test has files open.
fn hand_over_copies(command: &mut Command, handed: std::io::PipeWriter) {
    const COPIES: i32 = 200;
    let above = unsafe { libc::fcntl(handed.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 3 + COPIES) };
    assert!(above > 0);
    command.hands_over(COPIES);
    let into_place = move || {
        for at in 3..3 + COPIES {
            if unsafe { libc::dup2(above, at) } == -1 {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    };
    unsafe { command.pre_exec(into_place) };
}

/// Polls a start once while nothing can start, so that it cannot be over already.
async fn polled_once(starting: &mut (impl Future + Unpin)) {
    let _held = process::hold_starts();
    tokio::select! {
        biased;
        _ = starting => panic!("it started while it was polled once"),
        () = std::future::ready(()) => {}
    }
}

/// What a script says after its first line, when who starts it leaves at that line and before it was handed over.
async fn said_after_leaving(mut command: Command, script: &str) -> String {
    let (said, to) = std::io::pipe().unwrap();
    command.args(["-c", script]).stdout(to);
    let mut starting = Box::pin(process::spawn(Duration::from_secs(60), command));
    polled_once(&mut starting).await;
    let mut said = BufReader::new(said);
    said.read_line(&mut String::new()).unwrap();
    drop(starting);
    let mut rest = String::new();
    said.read_to_string(&mut rest).unwrap();
    rest
}
