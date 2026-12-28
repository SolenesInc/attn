use futures_util::future::BoxFuture;

use super::{SessionFacts, SessionID, TerminalID};
use crate::names::names;

/// The optional part of a harness that gives each launch a run of its own.
pub trait Runs: Send + Sync {
    fn run_ended(&self, end: RunEnd) -> BoxFuture<'_, ()>;

    /// None for a session that the harness knows no route to.
    fn route(&self, session: &SessionFacts) -> Option<String>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunEnd {
    pub session: SessionID,
    pub terminal: TerminalID,
    pub owner: String,
    pub run: String,
    pub reason: RunEndReason,
    pub exit_code: Option<i32>,
    pub signal: String,
}

names! {
    pub enum RunEndReason {
        Killed = "killed",
        Exited = "exited",
        Reloaded = "reloaded",
        LaunchFailed = "launch_failed",
        ReloadFailed = "reload_failed",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ending {
    pub session: SessionID,
    pub profile: String,
    pub released: String,
    /// The log of a chat stays, because the chat may come back.
    pub keeps_log: bool,
}
