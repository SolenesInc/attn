//! The job queue, and what watches and controls processes and the machine.

pub mod agent_limits;
pub mod analytics;
pub mod courier;
pub mod daemonctl;
#[cfg(target_os = "macos")]
mod darwin;
pub mod diag;
pub mod instance_args;
pub mod jobs;
pub mod login_shell;
pub mod machine_processes;
pub mod machine_ws;
pub mod machinehealth;
pub mod machinevitals;
pub mod output;
pub mod procreap;
pub mod run;
pub mod start_picks;
pub mod statetrace;
pub mod supervise;
pub mod unattended_command;

/// The system and the processor in Go's names, which records and wire messages carry.
pub const GO_OS: &str = if cfg!(target_os = "macos") {
    "darwin"
} else {
    "linux"
};
pub const GO_ARCH: &str = if cfg!(target_arch = "aarch64") {
    "arm64"
} else {
    "amd64"
};

/// Runs work to its end even when the caller stops waiting for it.
async fn whole<T: Send + 'static>(
    life: &attn_rt::Lifetime,
    name: &str,
    work: impl Future<Output = T> + Send + 'static,
) -> T {
    let (done, outcome) = tokio::sync::oneshot::channel();
    let work = async move {
        let _ = done.send(work.await);
    };
    if let Err(refused) = life.go_or_hand_back(name, work) {
        refused.await;
    }
    match outcome.await {
        Ok(outcome) => outcome,
        Err(_) => std::future::pending().await,
    }
}
