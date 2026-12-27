use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::time::SystemTime;

use attn_machine::supervise::{Exit, Supervisor};
use attn_modules::modules::{Program, Source};
use attn_rt::clock::FuncTimer;
use parking_lot::Mutex;
use tokio::net::unix::pipe;
use tokio::process::Child;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio_util::sync::CancellationToken;

use crate::modules::module_commands::{CommandRun, RunKey};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProgramKey {
    pub profile: String,
    pub module: String,
    pub program: String,
    pub machine: String,
}

pub const AT_HOME: &str = "";

/// The programs of the modules, and the runs of their commands. A program is somebody's code: it may flood attn, hang, or
/// leave children behind.
pub struct Programs {
    pub sup: Supervisor,
    pub state: Mutex<State>,
    pub for_home: ProgramsForHome,
}

/// The programs that this machine runs as an outpost, with one place for each.
#[derive(Default)]
pub struct ProgramsForHome {
    pub places: Mutex<HashMap<ProgramKey, Arc<Place>>>,
    /// Counts the channels that the home opened, because their starts can arrive in another order.
    pub opened: AtomicU64,
}

/// A start, and then its process, that no other process of the program may run beside.
pub struct Place {
    pub opened: u64,
    /// Cancelled when the process is to end, or the start when it has none yet.
    pub ends: CancellationToken,
    /// Cancelled when nothing is left of either.
    pub gone: CancellationToken,
}

/// Held for a look or a change, and taken before the lock of a program or of a run.
#[derive(Default)]
pub struct State {
    pub keys: BTreeMap<String, ProgramKey>,
    pub processes: HashMap<ProgramKey, Arc<ProgramProcess>>,
    pub every: HashMap<ProgramKey, Arc<Mutex<EveryProgram>>>,
    /// The programs that a call starts: at the home those that say so, and on an outpost each one that was called there.
    pub on_call: HashMap<ProgramKey, Arc<Mutex<OnCallProgram>>>,
    pub runs: HashMap<RunKey, Arc<CommandRun>>,
}

pub struct OnCallProgram {
    pub source: Arc<Source>,
    pub program: Program,
    pub stopped: CancellationToken,
    pub process: Option<Arc<ProgramProcess>>,
    /// Ends when the start that is going on has.
    pub starting: Option<CancellationToken>,
}

pub struct EveryProgram {
    pub source: Arc<Source>,
    pub program: Program,
    pub stopped: bool,
    pub starting: bool,
    pub process: Option<Arc<ProgramProcess>>,
    pub timer: Option<FuncTimer>,
    pub next: Option<SystemTime>,
    pub last_exit: Option<Exit>,
}

/// The program's stdin. Closing it ends a write that the program does not read.
pub struct Stdin {
    pub turn: tokio::sync::Mutex<()>,
    pub pipe: Mutex<Option<Arc<pipe::Sender>>>,
    pub closed: CancellationToken,
}

/// A process that this machine started and whose pipes it holds.
pub struct LocalProcess {
    pub child: Mutex<Option<Child>>,
    pub pid: i32,
    pub record: String,
    pub stdin: Stdin,
    pub kill: Arc<Notify>,
}

/// A process that an outpost started for this home and holds at the other end of a channel.
pub struct OutpostProcess {
    pub pid: i32,
    pub to: mpsc::UnboundedSender<ToOutpost>,
    pub ends: CancellationToken,
    /// How it ended, once the home has handled its last line.
    pub ended: Mutex<Option<oneshot::Receiver<Exit>>>,
}

/// What the home tells the process of an outpost, in order. Nothing follows a stop.
pub enum ToOutpost {
    In(String),
    /// The home has the program's stderr up to this place.
    HasErrors(u64),
    Stop,
}

pub enum Process {
    Here(Box<LocalProcess>),
    OnOutpost(OutpostProcess),
}

pub struct ProgramProcess {
    pub key: ProgramKey,
    /// The version whose module.toml the program's lines are read by.
    pub source: Mutex<Arc<Source>>,
    pub process: Process,
    pub started: SystemTime,
    pub log: Option<File>,
    pub stopped: AtomicBool,
    pub read: CancellationToken,
    pub exited: CancellationToken,
    pub logged_undeclared: Mutex<HashSet<String>>,
}
