use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::File;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::sync::{Arc, OnceLock};
use std::time::SystemTime;

use attn_machine::supervise::{Exit, Supervisor};
use attn_modules::modules::{Program, Source};
use attn_rt::clock::FuncTimer;
use parking_lot::Mutex;
use tokio::net::unix::pipe;
use tokio::process::Child;
use tokio::sync::{Notify, mpsc, oneshot, watch};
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
    /// The home's name for this start.
    pub token: String,
    pub program: OnceLock<Arc<HeldProgram>>,
    /// Cancelled when the process is to end, or the start when it has none yet.
    pub ends: CancellationToken,
    /// Cancelled when nothing is left of either.
    pub gone: CancellationToken,
}

/// Lines numbered from 1 that one end of a program's channel keeps until the other end has them.
#[derive(Default)]
pub struct Kept {
    pub taken: u64,
    pub lines: VecDeque<Arc<str>>,
}

/// A process that this machine runs for its home. It outlives the channels on which the home reads it.
pub struct HeldProgram {
    pub stdin: mpsc::UnboundedSender<String>,
    /// The file that holds its stderr.
    pub errors: String,
    pub now: watch::Sender<HeldNow>,
}

#[derive(Default)]
pub struct HeldNow {
    /// Counts the channels that the home attached. Only the latest one carries lines.
    pub channel: u64,
    pub lines: Kept,
    /// The last line told on the attached channel. None while there is none.
    pub told: Option<u64>,
    pub errors_told: u64,
    pub errors_taken: u64,
    /// The last line of the home that came.
    pub arrived: u64,
    pub is_reaped: bool,
    /// The process is reaped and its last line is kept.
    pub is_over: bool,
    /// Its end, under the number after the last line's.
    pub end: Option<(u64, Exit)>,
    /// Nobody needs anything of it any more.
    pub is_let_go: bool,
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
    /// The starts on outposts that this home still wants, from before it sends each one.
    pub tokens: HashSet<String>,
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

/// A process that an outpost started for this home and holds, also while the link to it is away.
pub struct OutpostProcess {
    pub token: String,
    pub pid: i32,
    pub now: watch::Sender<OutpostProcessNow>,
    pub ends: CancellationToken,
    /// How it ended, once the home has handled its last line.
    pub ended: Mutex<Option<oneshot::Receiver<Exit>>>,
}

#[derive(Default)]
pub struct OutpostProcessNow {
    /// What the home wrote to the program's stdin.
    pub lines: Kept,
    /// The program's last line that the home has handled.
    pub heard: u64,
    /// The home has the program's stderr up to this place.
    pub errors: u64,
    /// Its channel has closed, and the home has not attached to it again or has found that it ended meanwhile. It takes no
    /// run.
    pub is_away: bool,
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
