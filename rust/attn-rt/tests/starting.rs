#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::io::{BufRead, BufReader, Read};
use std::time::Duration;

use attn_rt::process;

#[tokio::test(flavor = "multi_thread")]
async fn a_process_whose_starter_has_left_is_killed() {
    let (said, to) = std::io::pipe().unwrap();
    let mut command = process::command("sh");
    command
        .args(["-c", "echo started; exec sleep 3600"])
        .stdout(to);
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
    assert_eq!(rest, "");
}
