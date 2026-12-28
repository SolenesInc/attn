//! The queue of work that outlives a restart: one entry for each kind and key, retries with a longer and longer wait, and
//! kinds that run again and again.

mod commit_guard;
mod cron;
mod cron_panics;
mod failure;
mod job;
mod lock;
mod runner;
mod store;
mod transitions;

pub use commit_guard::{CommitGuard, Committing};
pub use cron::CRON_KEY;
pub use failure::Failure;
pub use job::{Job, State, encode};
pub use lock::DirLock;
pub use runner::*;
pub use store::{Change, Store, Which};
pub use transitions::NewJob;

/// Why the runner refused or failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// It has no store.
    Disabled,
    UnknownKind(String),
    /// It has one entry, which only the runner enqueues.
    CronKind(String),
    NotCron(String),
    Failed(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Disabled => to.write_str("jobs: runner is disabled (no store)"),
            Error::UnknownKind(kind) => {
                write!(to, "jobs: no handler registered for kind: {kind}")
            }
            Error::CronKind(kind) => write!(
                to,
                "jobs: kind is a cron entry and cannot be enqueued directly: {kind} (use RegisterCron; a cron kind has one entry)"
            ),
            Error::NotCron(kind) => write!(to, "jobs: kind is not a cron entry: {kind}"),
            Error::Failed(why) => to.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(why: String) -> Error {
        Error::Failed(why)
    }
}
