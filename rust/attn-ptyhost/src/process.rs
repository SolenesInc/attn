use std::time::Duration;

use attn_machine::procreap::process_alive;
use attn_machine::run::combined_output;
use attn_rt::{CancelCtx, files};
use tokio::time::{Instant, sleep};

pub async fn alive(pid: i32) -> bool {
    files::run(move |fs| process_alive(fs, pid)).await
}

#[expect(clippy::disallowed_methods, reason = "it limits a process")]
pub async fn gone_within(pid: i32, limit: Duration, poll: Duration) -> bool {
    let deadline = Instant::now() + limit;
    while Instant::now() < deadline {
        if !alive(pid).await {
            return true;
        }
        sleep(poll).await;
    }
    !alive(pid).await
}

/// The processes whose command line, as ps prints it, holds each of the texts.
pub async fn running_with(texts: &[&str]) -> Result<Vec<i32>, String> {
    let args = ["-axww", "-o", "pid=,command="];
    let ran = combined_output(&CancelCtx::background(), "ps", &args).await;
    ran.ended?;
    Ok(pids_with(&ran.output, texts))
}

pub fn pids_with(process_table: &str, texts: &[&str]) -> Vec<i32> {
    process_table
        .lines()
        .filter(|line| texts.iter().all(|text| line.contains(text)))
        .filter_map(|line| line.split_whitespace().next()?.parse().ok())
        .collect()
}
