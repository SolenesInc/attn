//! Headless tasks through real processes.
#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
#![expect(clippy::unwrap_used, reason = "integration test helpers")]

use std::io::Read;
use std::path::Path;

use attn_harness::headless::{Env, TaskCommand, TaskRun, run_command};
use attn_rt::CancelCtx;

fn script(text: &str, folder: &Path) -> TaskCommand {
    TaskCommand {
        executable: "sh".into(),
        args: vec!["-c".into(), text.into()],
        prompt: "the prompt".into(),
        work_dir: folder.to_str().unwrap().into(),
        provider: "Test".into(),
        env: Env::default(),
        user_env: vec![
            format!("PATH={}", std::env::var("PATH").unwrap()),
            "SECRET=1".into(),
        ],
    }
}

async fn run(command: TaskCommand) -> TaskRun {
    run_command(&CancelCtx::background(), command, |_| String::new()).await
}

#[tokio::test]
async fn a_task_reads_its_prompt_in_its_folder_as_the_leader_of_a_group() {
    let folder = tempfile::tempdir().unwrap();
    let program = r#"cat; echo; pwd -P; ps -o pgid= -p $$ | tr -d ' '; echo $$; echo "[$SECRET]""#;
    let ran = run(script(program, folder.path())).await;
    assert!(ran.ended.is_ok(), "{:?}", ran.ended);
    let said = String::from_utf8(ran.stdout).unwrap();
    let said: Vec<_> = said.lines().collect();
    let home = folder.path().canonicalize().unwrap();
    assert_eq!(said[..2], ["the prompt", home.to_str().unwrap()]);
    assert_eq!(said[2], said[3], "the program leads no group of its own");
    assert_eq!(said[4], "[]");
}

#[tokio::test]
async fn a_task_that_fails_says_what_its_program_wrote_and_how_it_ended() {
    let folder = tempfile::tempdir().unwrap();
    let ran = run(script(
        "echo so far; echo Not logged in >&2; exit 3",
        folder.path(),
    ))
    .await;
    let failure = ran.ended.unwrap_err();
    assert_eq!(ran.stdout, b"so far\n");
    assert_eq!(
        failure.error.to_string(),
        "headless agent authentication failed: exit status 3"
    );
    assert_eq!(
        failure.result.failure_output,
        "stderr: Not logged in\nstdout: so far"
    );

    let missing = TaskCommand {
        executable: "no-such-program".into(),
        ..script("", folder.path())
    };
    let refused = run(missing).await.ended.unwrap_err();
    let words = r#"headless agent process failed: exec: "no-such-program": executable file not found in $PATH"#;
    assert_eq!(refused.error.to_string(), words);
}

#[tokio::test]
async fn a_task_keeps_the_first_mebibyte_of_a_long_output_and_reads_the_rest() {
    let folder = tempfile::tempdir().unwrap();
    let ran = run(script("head -c 3000000 /dev/zero", folder.path())).await;
    assert!(ran.ended.is_ok(), "{:?}", ran.ended);
    assert_eq!(ran.stdout.len(), 1 << 20);
}

const WITH_A_CHILD: &str = "exec 3>up; tail -f /dev/null & echo up >&3; wait";

/// Opens for reading the pipe that the script and its child hold open, and reads that they run. The thread is nobody's, so
/// a script that never opens the pipe fails its test and does not hold it.
async fn up(pipe: &Path) -> std::fs::File {
    let pipe = pipe.to_path_buf();
    let (hand_over, opened) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut pipe = std::fs::File::open(pipe).unwrap();
        pipe.read_exact(&mut [0; 3]).unwrap();
        let _ = hand_over.send(pipe);
    });
    opened.await.unwrap()
}

/// Returns once no process holds the pipe any more.
async fn all_gone(mut pipe: std::fs::File) {
    let read = tokio::task::spawn_blocking(move || pipe.read_to_end(&mut Vec::new()));
    read.await.unwrap().unwrap();
}

fn pipe_in(folder: &Path) -> std::path::PathBuf {
    let pipe = folder.join("up");
    let made = std::process::Command::new("mkfifo")
        .arg(&pipe)
        .status()
        .unwrap();
    assert!(made.success());
    pipe
}

#[tokio::test]
async fn ending_the_context_ends_the_program_and_all_that_it_started() {
    let folder = tempfile::tempdir().unwrap();
    let pipe = pipe_in(folder.path());
    let (ctx, guard) = CancelCtx::background().with_cancel();
    let task = script(WITH_A_CHILD, folder.path());
    let mut task = std::pin::pin!(run_command(&ctx, task, |_| String::new()));
    let held = tokio::select! {
        ran = &mut task => panic!("it ended: {ran:?}"),
        held = up(&pipe) => held,
    };
    ctx.cancel();
    let ran = task.await;
    all_gone(held).await;
    let failure = ran.ended.unwrap_err();
    assert_eq!(
        failure.error.to_string(),
        "headless agent process failed: signal: killed"
    );
    drop(guard);
}

#[tokio::test]
async fn a_task_that_is_dropped_leaves_no_process_behind() {
    let folder = tempfile::tempdir().unwrap();
    let pipe = pipe_in(folder.path());
    let held = tokio::select! {
        ran = run(script(WITH_A_CHILD, folder.path())) => panic!("it ended: {ran:?}"),
        held = up(&pipe) => held,
    };
    all_gone(held).await;
}
