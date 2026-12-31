use std::time::{Duration, SystemTime};

use attn_protocol::{SessionID, SessionState};
use attn_rt::golang;
use serde::{Serialize, Serializer};

use crate::digest;
use crate::names::{names, or_empty};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Facts {
    #[serde(serialize_with = "or_empty")]
    pub checkpoint: Option<Checkpoint>,
    pub state: SessionState,
    pub in_state_for: Age,
    #[serde(serialize_with = "or_empty")]
    pub run_started_by: Option<RunStarter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since_model_request: Option<Age>,
    pub turn_owed: bool,
    pub report_unread: bool,
    pub user_focused_after_stop: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_tool: Option<Tool>,
    pub background: Background,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub wakes: Vec<Wake>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub delegates: Vec<Delegate>,
    pub launch: Launch,
    pub result_goes_to: Recipient,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub automation: Option<Automation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stake: Option<Seed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub done_worker: Option<DoneWorker>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tended: Vec<Seed>,
    #[serde(rename = "watched_prs", skip_serializing_if = "Vec::is_empty")]
    pub watched_prs: Vec<Pr>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub daemon_down_for: Option<Age>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub last_message: String,
}

names! {
    pub enum Checkpoint {
        Stop = "stop",
        FactChange = "fact_change",
        Elapsed20m = "elapsed_20m",
        Elapsed60m = "elapsed_60m",
        Elapsed4h = "elapsed_4h",
        DaemonStart = "daemon_start",
    }
}

impl Checkpoint {
    pub fn elapsed(self) -> bool {
        use Checkpoint::{Elapsed4h, Elapsed20m, Elapsed60m};

        matches!(self, Elapsed20m | Elapsed60m | Elapsed4h)
    }
}

/// The background tasks that the agent left running, as its harness reports them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Background {
    #[default]
    Unknown,
    Reported(Vec<Task>),
}

impl Serialize for Background {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        match self {
            Background::Unknown => to.serialize_str("unknown"),
            Background::Reported(tasks) => tasks.serialize(to),
        }
    }
}

impl Background {
    pub fn none(&self) -> bool {
        matches!(self, Background::Reported(tasks) if tasks.is_empty())
    }
}

impl Facts {
    /// The same for facts that differ only in what passes with time.
    pub fn fingerprint(&self) -> String {
        let mut facts = Facts {
            checkpoint: None,
            in_state_for: Age::default(),
            since_model_request: None,
            daemon_down_for: None,
            run_started_by: None,
            background: Background::Unknown,
            ..self.clone()
        };
        if let Some(tool) = &mut facts.open_tool {
            tool.open_for = Age::default();
        }
        if let Some(automation) = &mut facts.automation {
            automation.next_run_in = None;
        }
        if let Some(worker) = &mut facts.done_worker {
            worker.read_for = None;
        }
        for wake in &mut facts.wakes {
            (wake.due_in, wake.waited) = (None, None);
        }
        digest(&golang::json(&facts).unwrap_or_default(), 12)
    }
}

// 99% of 4,357 assistant messages across the 300 newest real transcripts fit in 3,575 characters, and 99% of
// the 710 answers to attn inbox rings in them fit in 3,044 (scripts on s-vn2wp7).
pub const LAST_MESSAGE_MAX_CHARS: usize = 4000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Age(pub Duration);

impl Serialize for Age {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let seconds = golang::round(self.0, Duration::from_secs(1));
        to.serialize_str(&golang::duration_string(seconds))
    }
}

pub fn age_of(from: SystemTime, now: SystemTime) -> Age {
    Age(now.duration_since(from).unwrap_or_default())
}

names! {
    pub enum RunStarter {
        User = "user",
        Notification = "notification",
    }

    #[derive(Default)]
    pub enum Launch {
        #[default]
        ByUser = "user",
        ByDelegation = "delegation",
    }

    #[derive(Default)]
    pub enum Recipient {
        #[default]
        User = "user",
        Dispatcher = "dispatcher",
        Nobody = "nobody",
    }
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Automation {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_run_in: Option<Age>,
    #[serde(skip_serializing_if = "is_false")]
    pub replaced: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Tool {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
    pub open_for: Age,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Task {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agent_type: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub server: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub tool: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub wakes_agent: String,
    pub age: Age,
}

names! {
    pub enum WakeKind {
        WatchedSeed = "watched_seed",
        Ask = "ask",
        Wait = "wait",
        Snooze = "snooze",
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Wake {
    pub kind: WakeKind,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub seed: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub seed_status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tender_live: Option<bool>,
    #[serde(skip_serializing_if = "SessionState::is_empty")]
    pub tender_state: SessionState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tender_active: Option<bool>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subject: String,
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    pub due_in: Option<Age>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waited: Option<Age>,
    /// An ask that a bot's worker opened. Its bot and the user have it already, and the answer wakes the worker.
    #[serde(skip)]
    pub through_bot: bool,
}

impl Wake {
    pub fn of(kind: WakeKind) -> Wake {
        Wake {
            kind,
            seed: String::new(),
            seed_status: String::new(),
            tender_live: None,
            tender_state: SessionState::default(),
            tender_active: None,
            subject: String::new(),
            due_in: None,
            through_bot: false,
            waited: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Delegate {
    pub session: SessionID,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stake: String,
    pub live: bool,
    pub state: SessionState,
    pub active: bool,
    pub owes_user_turn: bool,
    pub reports_here: bool,
}

/// A bot's worker whose stake is done.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct DoneWorker {
    /// The agent above it, which hears what came of the work.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reader: Option<SessionID>,
    /// The reader has yet to read some of it.
    pub unread: bool,
    /// How long ago the reader read the last of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_for: Option<Age>,
    /// The worker has mail that it did not read.
    pub mail_waits: bool,
    /// Its harness never tells what the agent left running.
    pub background_untold: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Seed {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub slug: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title: String,
    pub status: String,
    pub checks_done: usize,
    pub checks_total: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Pr {
    pub url: String,
    pub state: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub ci: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub checked_at: String,
}
