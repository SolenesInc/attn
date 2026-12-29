pub mod routine_runs;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use attn_asks::automation::DeliveryResult;
use attn_protocol::SessionID;
use attn_rt::clock::FuncTimer;
use attn_rt::keyed::KeyedLocks;
use parking_lot::Mutex;
use tokio_util::sync::CancellationToken;

/// When a bot that could not take a note yet is offered it again.
#[derive(Default)]
pub struct NoteRetries {
    pub retries: HashMap<String, FuncTimer>,
}

/// Why attn ends a command that runs for an automation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoppedFor {
    Request,
    Removal,
    HomeMove,
}

/// The command of an automation's run, until its end is saved.
#[derive(Default)]
pub struct RunningCommand {
    pub profile: String,
    pub stop: CancellationToken,
    pub stopped_for: OnceLock<StoppedFor>,
    /// Cancelled when no process of it is left.
    pub ended: CancellationToken,
}

/// What the crew keeps in memory.
#[derive(Default)]
pub struct Crew {
    /// Held while a member starts, ends, moves or changes between a session and none, so that it is never in two.
    pub starts: tokio::sync::Mutex<()>,
    /// The jobs that move a home for somebody who holds `starts` until they end.
    pub moves_under_starts: Mutex<HashSet<String>>,
    /// Held while automations are written, and what they need is read.
    pub automations: tokio::sync::Mutex<()>,
    /// What each run started, from its agent's first turn until the run is saved as delivered.
    pub launched: Mutex<HashMap<String, DeliveryResult>>,
    /// The commands that runs carry out now, by run.
    pub commands: Mutex<HashMap<String, Arc<RunningCommand>>>,
    /// The runs whose agents have still to take their first turn.
    pub confirming: Mutex<HashSet<String>>,
    /// Held while attn's own clone of a repository is made or fetched into, by the repository's identity.
    pub repository_stores: KeyedLocks<String>,
    /// Held from the read of a charter's member to the end of its write.
    pub charters: Arc<tokio::sync::Mutex<()>>,
    /// Held while the results of routines are handed to their bots, so that none is handed twice.
    pub handoffs: tokio::sync::Mutex<routine_runs::RoutineHandoffs>,
    /// Held from the read of what a bot's row shows to its write, so that the newest read is written last.
    /// It has the count of each bot's chat, by session.
    pub bot_rows: tokio::sync::Mutex<HashMap<SessionID, CountedChat>>,
    /// Held while the versions of a bot's skills are compared with their folders, by the bot's id.
    pub skills: KeyedLocks<String>,
    /// Held while a bot's memory is changed, by the bot's id.
    pub memories: KeyedLocks<String>,
    /// How often the files of a bot's skills were reported as changed, by the bot's id.
    pub skill_reports: Mutex<HashMap<String, u64>>,
    /// Held while the questions of workers are handed to their bots or passed on, so that each goes once.
    pub worker_questions: tokio::sync::Mutex<NoteRetries>,
    /// Held while what bots write to each other is handed over, so that each message goes once.
    pub bot_messages: tokio::sync::Mutex<NoteRetries>,
    /// The session of each member that ended by itself, until its next start names it.
    pub exited: Mutex<HashMap<String, SessionID>>,
}

/// What a bot's chat said since its turn was last settled, through the end of a run, so that only what came later is read
/// again.
#[derive(Default)]
pub struct CountedChat {
    /// When the turn was settled, in milliseconds.
    pub since: i64,
    /// The seq of the end.
    pub read_to: Option<i64>,
    pub messages: i64,
    /// Every ask that the chat had a card for, open or not.
    pub asks: Vec<String>,
}
