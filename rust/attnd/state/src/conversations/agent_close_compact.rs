use std::collections::HashMap;
use std::sync::Arc;

use attn_protocol::SessionID;
use attn_rt::clock::FuncTimer;
use attn_session_monitor::Monitor;
use parking_lot::Mutex;

/// How a compact ended.
#[derive(Default)]
pub struct CompactOutcome {
    /// Why it did not run, or the empty string.
    pub failed: String,
    /// Whether the harness could not tell if the turn had ended.
    pub turn_unknown: bool,
}

/// The conversation of a plugin's run that a compact went to.
#[derive(Clone, PartialEq, Eq)]
pub struct PluginCompactTarget {
    pub plugin: String,
    pub run: String,
    pub conversation: String,
}

/// The sessions of this machine that close once they are compacted.
#[derive(Default)]
pub struct Compactions(pub Mutex<HashMap<SessionID, Pending>>);

/// What was asked. It is the identity of the close: a later one of the same session has its own.
pub struct Asked {
    pub session: SessionID,
    pub monitor: Arc<Monitor>,
    pub reason: String,
    pub waiting: Option<Vec<String>>,
    pub key: String,
}

pub struct Pending {
    pub asked: Arc<Asked>,
    /// Counts the returns to Waiting. It is a part of the compact's id, so a late report of an earlier one names another.
    pub retries: u32,
    pub state: State,
    /// The harness said that a turn runs, before the placing ended.
    pub busy: bool,
    pub outcome: Option<CompactOutcome>,
    pub plugin_target: Option<PluginCompactTarget>,
}

pub enum State {
    /// Until the session's turn changes.
    Waiting,
    Placing {
        /// The turn changed meanwhile.
        again: bool,
    },
    /// Until the harness reports, or the timer fires.
    Placed(#[allow(dead_code, reason = "dropping it stops the timer")] FuncTimer),
}
