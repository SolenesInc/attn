use std::time::Duration;

use attn_machine::procreap::{self, ReapResult};
use attn_rt::Clock;
use attn_rt::golang::filepath;

pub fn runtime_registry_dir(data_dir: &str) -> String {
    filepath::join(&[data_dir, "plugin-runtime", "registry"])
}

const RUNTIME_TERMINATION_GRACE: Duration = Duration::from_secs(3);

pub async fn reap_runtime_processes(clock: &Clock, data_dir: &str) -> Vec<ReapResult> {
    let dir = runtime_registry_dir(data_dir);
    procreap::reap_dir(clock, &dir, RUNTIME_TERMINATION_GRACE).await
}
