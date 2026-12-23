use tokio::process::{Child, Command};

/// Starts a process on a thread that may block: the fork and the exec take as long as the disk and the kernel need.
#[allow(clippy::disallowed_methods)]
pub async fn spawn(mut command: Command) -> std::io::Result<Child> {
    crate::files::run(move |_| command.spawn()).await
}
