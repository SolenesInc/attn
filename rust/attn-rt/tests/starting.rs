#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::io::{BufRead, BufReader, Read};
use std::time::Duration;

use attn_rt::process::{self, Command};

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

/// What a script says after its first line, when who starts it leaves at that line and before it was handed over.
async fn said_after_leaving(mut command: Command, script: &str) -> String {
    let (said, to) = std::io::pipe().unwrap();
    command.args(["-c", script]).stdout(to);
    let mut starting = Box::pin(process::spawn(Duration::from_secs(60), command));
    tokio::select! {
        biased;
        _ = &mut starting => panic!("it started while it was polled once"),
        () = std::future::ready(()) => {}
    }
    let mut said = BufReader::new(said);
    said.read_line(&mut String::new()).unwrap();
    drop(starting);
    let mut rest = String::new();
    said.read_to_string(&mut rest).unwrap();
    rest
}
