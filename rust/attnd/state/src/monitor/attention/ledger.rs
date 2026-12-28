use std::collections::HashMap;
use std::time::SystemTime;

use attn_harness::attention;
use attn_harness::attention::{Checkpoint, Failure, LogEntry};
use attn_protocol::{SessionAttention, SessionID};
use attn_rt::clock::FuncTimer;
use parking_lot::Mutex;

use crate::monitor::attention::outposts::Outposts;

#[derive(Default)]
pub struct Ledger {
    pub kept: Mutex<Kept>,
    pub judging: attn_rt::KeyedLocks<SessionID>,
    pub log: tokio::sync::Mutex<()>,
}

#[derive(Default)]
pub struct Kept {
    pub last_fact_at: Option<SystemTime>,
    pub started_at: Option<SystemTime>,
    pub loaded: bool,
    pub stops: HashMap<SessionID, Armed>,
    /// For each agent that read of finished workers, when the first of them may close.
    pub read_rests: HashMap<SessionID, ReadRest>,
    pub elapsed: HashMap<SessionID, ElapsedCheckpoint>,
    pub judged: HashMap<SessionID, Judged>,
    pub surfaced: HashMap<SessionID, SurfacedTurn>,
    pub follow_ups: HashMap<SessionID, Vec<FollowUp>>,
    pub deferred: HashMap<SessionID, Checkpoint>,
    pub waits: HashMap<SessionID, Wait>,
    pub dispatcher_asks: HashMap<SessionID, DispatcherNotice>,
    pub finished: HashMap<SessionID, FinishedAgent>,
    pub outposts: Outposts,
    pub last_id: u64,
}

/// Tells an entry from a later one of the same session, where Go compares pointers.
pub type EntryId = u64;

pub struct Armed {
    pub id: EntryId,
    #[allow(dead_code, reason = "dropping it stops the timer")]
    pub timer: FuncTimer,
}

pub struct ReadRest {
    #[allow(dead_code, reason = "dropping it stops the timer")]
    pub timer: FuncTimer,
    pub due: SystemTime,
}

pub struct ElapsedCheckpoint {
    #[allow(dead_code, reason = "dropping it stops the timer")]
    pub timer: FuncTimer,
    pub due: SystemTime,
    pub silent: Option<SystemTime>,
}

#[derive(Clone, Debug)]
pub struct Judged {
    pub key: String,
    pub stop: Option<SystemTime>,
    pub subjects: Vec<String>,
    pub failure: Option<Failure>,
    pub verdict: SessionAttention,
}

#[derive(Clone, Debug)]
pub struct SurfacedTurn {
    pub opened_at: Option<SystemTime>,
    pub attention: SessionAttention,
}

pub struct FollowUp {
    pub id: EntryId,
    pub verdict_at: Option<SystemTime>,
    pub checkpoint: Option<Checkpoint>,
    pub verdict: attention::Verdict,
    pub timer: FuncTimer,
}

/// A background wait that the supervisor asked its agent about.
#[derive(Default)]
pub struct Wait {
    pub id: EntryId,
    pub since: Option<SystemTime>,
    pub notice: Option<Checkpoint>,
    pub noticed_at: Option<SystemTime>,
    pub silent: Option<SystemTime>,
    pub answered: bool,
    pub kept_waiting: bool,
    pub deadline: Option<FuncTimer>,
}

pub struct DispatcherNotice {
    pub id: EntryId,
    pub notice: LogEntry,
    pub timer: Option<FuncTimer>,
}

#[derive(Default)]
pub struct FinishedAgent {
    pub id: EntryId,
    pub verdict: LogEntry,
    pub noticed_at: Option<SystemTime>,
    pub silent: Option<SystemTime>,
    pub deadline: Option<FuncTimer>,
    /// A deadline was set once, so a restart of a link sets no other.
    pub asked: bool,
    pub mark: Option<SessionAttention>,
}
