//! What attn keeps of each chat: its entries, the inputs it owes the agent, and how far it has read the agent's journal.
//! Each chat lives in a kernel session of its own, in a folder beside attn.db.
//!
//! A read or a write that has begun runs to its end. A caller that may stop waiting for it wraps it in its context's
//! wait. Not a backup: a second one that starts beside an abandoned one spoils both.

mod backup;
mod call_input;
mod convert;
mod entry;
mod failure;
mod go_back;
mod kernel;
mod pictures;
mod requests;
mod session;
mod silence;
mod tasks;
mod texts;

pub use backup::*;
pub use call_input::CallInput;
pub use convert::{FILE_NAME, migrations};
pub use entry::*;
pub use failure::*;
pub use go_back::{
    BranchStart, CannotGoBack, CannotGoOn, CouldNot, GoBack, Leaving, Place, Ready, SessionRef,
    TreeAt, TreePlace, Way,
};
pub use kernel::{
    SESSION_CHECKPOINTED, SESSIONS_NAME, TASK_ASKED, UNUSED_SESSION_CLOSED, UNUSED_SESSION_TIMER,
    rows_in_session,
};
pub use pictures::*;
pub use requests::*;
pub(crate) use session::{EntryMeta, PageView};
pub use session::{
    KeptRow, KeptRows, STOP_UNSENT, given_back, given_up_end, handed, starts_over, stays,
    unswitched,
};
pub use silence::*;
pub use tasks::{AgentWork, Next, TaskStep};
pub use texts::*;

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use attn_foundation::launchmodel::LaunchModel;
use attn_protocol::{ApprovalRule, ChatFrom, ChatPermissionMode, ChatPicture, InboxRingRecord};
use attn_rt::CancelCtx;
use attn_rt::bus::Logf;
use attn_rt::db::DbError;
use attn_rt::files::{self, Fs};
use attn_rt::gojson::{self, is_default};
use attn_rt::golang::{filepath, json, quote};
use parking_lot::Mutex;
use rusqlite::ErrorCode;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use go_back::Side;
use kernel::Kernel;
use session::Kept;
use tasks::Asked;

use crate::error::{cause, errors};
use crate::harness::{self, BotTold, Choice, TurnUse};
use crate::names::stored_names;
use crate::{Error, RawJson};

type Result<T, E = Error> = std::result::Result<T, E>;

/// Bounds one batch of journal lines, so a catch-up never holds the writer long enough to stall another chat's stream.
// 512 lines committed in 3 to 13 ms on oma (NVMe, btrfs) beside 21k to 35k attn.db writes a second, under the 21.7 ms
// between lines of the fastest stream measured (46 a second); 1024 took up to 45 ms (2026-12-08).
pub const MAX_BATCH_LINES: usize = 512;

pub struct Log(Arc<Shared>);

struct Shared {
    kernel: Kernel,
    dir: String,
    chats: Mutex<HashMap<String, Seen>>,
}

/// How far a chat's log has come, for those that wait for more of it.
type Seen = Arc<watch::Sender<Progress>>;

#[derive(Clone, Copy, Default)]
struct Progress {
    /// None until the log was read or written.
    position: Option<i64>,
    removed: bool,
}

fn no_home_setting(_: &str) -> Result<bool, String> {
    Ok(false)
}

impl Log {
    /// Opens the chats that are kept in the folder. Blocks its thread, for longer when a chat log is there whose chats have to
    /// move to sessions first.
    pub fn open(fs: &Fs, dir: &str, logf: Logf) -> Result<Log> {
        let dir = filepath::abs(dir)?;
        Ok(Log(Arc::new(Shared {
            kernel: Kernel::start(fs, &dir, logf)?,
            dir,
            chats: Mutex::default(),
        })))
    }

    pub async fn close(&self) {
        self.0.kernel.end().await;
    }

    pub fn chat(&self, id: &str) -> Chat {
        let seen = self.0.chats.lock().entry(id.into()).or_default().clone();
        Chat {
            log: self.0.clone(),
            id: id.into(),
            seen,
            side: Side::Live,
        }
    }

    /// Something was asked of the chat, so that its storage can be tried again after it failed.
    pub fn asked(&self, chat: &str) {
        self.0.kernel.retry(chat);
    }

    /// The chats that hold the agent's session, now or for when they come back to its harness.
    pub async fn holding(&self, agent_session: &str) -> Result<Vec<String>> {
        self.0.kernel.holding(agent_session).await
    }

    /// Ends every wait for more of the chat's log, as when the log is removed. A chat that is opened after it can be waited
    /// for again.
    pub fn end_waits(&self, chat: &str) {
        if let Some(seen) = self.0.chats.lock().remove(chat) {
            seen.send_modify(|seen| seen.removed = true);
        }
    }

    pub async fn remove(&self, chat: &str) -> Result<()> {
        self.0.kernel.forget(chat).await?;
        self.end_waits(chat);
        let pictures = pictures_dir(&self.0.dir, chat);
        match files::run(move |fs| fs.remove_dir_all(pictures)).await {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        }
    }
}

/// One chat's log. A clone is the same chat.
#[derive(Clone)]
pub struct Chat {
    log: Arc<Shared>,
    id: Arc<str>,
    seen: Seen,
    side: Side,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Desired {
    #[serde(skip_serializing_if = "is_default")]
    pub harness: harness::ID,
    /// The chat's recorded model: what it launched with, was switched to, or was reported to run.
    #[serde(skip_serializing_if = "is_default")]
    pub model: LaunchModel,
    #[serde(skip_serializing_if = "is_default")]
    pub effort: String,
    #[serde(skip_serializing_if = "is_default")]
    pub instructions_version: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub tools_hash: String,
    /// The mode the person picked, empty until they pick one. It outlives a switch to a harness without it.
    #[serde(skip_serializing_if = "is_default")]
    pub permission_mode: ChatPermissionMode,
    /// Whether this is a bot's own chat.
    #[serde(skip_serializing_if = "is_default")]
    pub bot: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Applied {
    #[serde(skip_serializing_if = "is_default")]
    pub agent: String,
    #[serde(skip_serializing_if = "is_default")]
    pub harness: harness::ID,
    #[serde(skip_serializing_if = "is_default")]
    pub model: String,
    #[serde(skip_serializing_if = "is_default")]
    pub effort: String,
    #[serde(skip_serializing_if = "is_default")]
    pub instructions_version: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub instructed: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub instructions_in_session: bool,
    /// The version that the agent's session was opened with, where the model can still read an earlier one.
    #[serde(skip_serializing_if = "is_default")]
    pub instructions_loaded: i64,
    /// Whether the prompt of the running turn carried the instructions.
    #[serde(skip_serializing_if = "is_default")]
    pub instructions_sent: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub tools_hash: String,
    #[serde(skip_serializing_if = "is_default")]
    pub desired_gen: i64,
    /// The agent's own word for the mode attn last put it in.
    #[serde(skip_serializing_if = "is_default")]
    pub agent_mode: String,
    /// The mode_pick generation at which a mode attempt was refused/unoffered while no pick was open.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode_tried_gen: Option<i64>,
}

stored_names! {
    pub struct BackgroundKind {
        COMMAND = "command",
        AGENT = "agent",
        OTHER = "other",
    }

    pub struct InputState {
        STORED = "stored",
        SENT = "sent",
        WITHDRAWN = "withdrawn",
        UNSENT = "unsent",
    }
}

/// Work the chat's agent runs beside its turns. It started that many milliseconds after the epoch.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BackgroundTask {
    pub id: String,
    pub kind: BackgroundKind,
    #[serde(skip_serializing_if = "is_default")]
    pub description: String,
    #[serde(skip_serializing_if = "is_default")]
    pub started: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub can: Vec<CallAct>,
}

#[derive(Clone, Debug, Default)]
pub struct SettleModel {
    pub expected_gen: i64,
    pub harness: harness::ID,
    pub model: LaunchModel,
    pub effort: String,
    pub notice: Option<Add>,
    pub failed: Option<(i64, String)>,
}

#[derive(Clone, Debug)]
pub enum PickChange {
    OpenModel(Option<String>),
    OpenMode {
        notice: Option<String>,
        before: ChatPermissionMode,
        expected: Option<ModePick>,
    },
    ConfirmMode {
        pick_gen: i64,
        mode: ChatPermissionMode,
        final_step: bool,
    },
    RefuseMode {
        pick_gen: i64,
        actual: Option<ChatPermissionMode>,
        reason: String,
        text: String,
        at: i64,
    },
    Unswitch {
        why: String,
        at: i64,
    },
    ClearFailure,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OpenPick {
    #[serde(skip_serializing_if = "is_default")]
    pub generation: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub open: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub notice: String,
}

impl OpenPick {
    pub fn open(&mut self, notice: Option<String>) {
        self.generation += 1;
        self.open = notice.is_some();
        self.notice = notice.unwrap_or_default();
    }

    pub fn close(&mut self) -> String {
        self.open = false;
        std::mem::take(&mut self.notice)
    }

    pub fn open_notice(&self) -> Option<&str> {
        (self.open && !self.notice.is_empty()).then_some(&self.notice)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModePick {
    #[serde(skip_serializing_if = "is_default")]
    pub generation: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub open: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub notice: String,
    /// The mode confirmed before this open pick; used to revert on refusal or name the prior mode on a replacement pick.
    #[serde(skip_serializing_if = "is_default")]
    pub before: ChatPermissionMode,
}

impl ModePick {
    pub fn open(&mut self, notice: Option<String>, before: ChatPermissionMode) {
        self.generation += 1;
        let was_open = self.open;
        self.open = notice.is_some();
        self.notice = notice.unwrap_or_default();
        if !self.open {
            self.before = ChatPermissionMode::default();
        } else if !was_open || self.before.is_empty() {
            self.before = before;
        }
    }

    pub fn close(&mut self) -> String {
        self.open = false;
        self.before = ChatPermissionMode::default();
        std::mem::take(&mut self.notice)
    }

    pub fn open_notice(&self) -> Option<&str> {
        (self.open && !self.notice.is_empty()).then_some(&self.notice)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Head {
    pub position: i64,
    pub agent_session: String,
    pub agent_config: String,
    pub journal: Mark,
    pub journal_ended: String,
    pub out_seq: i64,
    pub harness: harness::ID,
    pub leaving_for: Option<Choice>,
    /// What was picked before the chat was to leave, until a harness has it.
    #[serde(skip_serializing_if = "is_default")]
    pub picked_before: Option<Desired>,
    pub owed: Option<i64>,
    pub desired: Desired,
    pub desired_gen: i64,
    pub applied: Applied,
    pub stopped_at: i64,
    pub background: Vec<BackgroundTask>,
    /// Where the next agent opens the session that the chat went back in, until that has an id.
    pub open_from: Option<SessionRef>,
    /// The position at which the chat last went back or brought turns back, 0 for never.
    pub turned_at: i64,
    /// Set while attn ends the chat's agent, until another starts.
    pub ending: Option<Ending>,
    /// A run failed, so the stored inputs wait until something is asked of the chat.
    pub waits_after_failure: bool,
    /// The highest input seq at the commit in which the run failed.
    pub failed_after_input: i64,
    /// The input whose go-back was given up in the middle. The harness's session and the files can differ from the log until
    /// they have returned, which comes before the next agent starts.
    #[serde(skip_serializing_if = "is_default")]
    pub undoes: String,
    #[serde(skip_serializing_if = "is_default")]
    pub still: Still,
    #[serde(skip_serializing_if = "is_default")]
    pub pick_failure: Option<Failure>,
    #[serde(skip_serializing_if = "is_default")]
    pub model_pick: OpenPick,
    #[serde(skip_serializing_if = "is_default")]
    pub mode_pick: ModePick,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ending {
    /// Another agent starts once this one has ended.
    pub again: bool,
    /// When the agent was first to end, 0 where no build noted it.
    pub at: i64,
}

/// What the chat's agent and attn wait for in each other, and since when.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Still {
    /// Since when the agent has nothing to do, 0 while it has.
    pub idle_since: i64,
    /// What the agent has to do soon, empty for nothing.
    pub asked: String,
    /// Which request that is, among those of the same name.
    pub request: String,
    /// Whether the agent's session is open only once it has answered that.
    pub opens: bool,
    pub asked_at: i64,
}

impl Head {
    /// The journal of the chat's agent, while the log has not read its end.
    pub fn open_journal(&self) -> Option<&str> {
        let journal = &self.journal.host;
        (!journal.is_empty() && self.journal_ended != *journal).then_some(journal)
    }

    fn applied_agent_runs(&self) -> bool {
        let agent = self
            .journal
            .host
            .split_once('/')
            .map_or("", |(_, agent)| agent);
        !agent.is_empty() && agent == self.applied.agent && self.journal_ended != self.journal.host
    }

    pub fn taken_from(&self, id: &str) -> bool {
        match &self.leaving_for {
            Some(pick) => self.harness != id && pick.harness != id,
            None => !self.harness.is_empty() && self.harness != id,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub host: String,
    pub offset: i64,
}

impl Batch {
    pub fn fails_a_run(&self) -> bool {
        let fails = |change: &Change| matches!(change, Change::Add(Add { data: Data::End(end), .. }) if end.failure.is_some());
        self.entries.iter().any(fails)
    }
}

/// A queued compaction that a commit moved to unsent, with why it did not run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DroppedCompaction {
    pub id: String,
    pub why: String,
}

/// The chat's head after a commit, with any queued compactions it dropped and whether words returned.
#[derive(Clone, Debug)]
pub struct Committed {
    pub head: Head,
    pub dropped_compactions: Vec<DroppedCompaction>,
    pub returned_words: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Batch {
    pub entries: Vec<Change>,
    pub inputs: Vec<InputChange>,
    pub journal: Option<Mark>,
    pub journal_ended: String,
    pub out: Vec<String>,
    pub passed: i64,
    pub waits: Vec<Wait>,
    pub answered: Vec<i64>,
    pub agent_session: String,
    pub forget_agent_session: bool,
    pub agent_config: String,
    pub leaving: Option<Choice>,
    pub stays: bool,
    pub caught_up: bool,
    pub state: Option<Vec<u8>>,
    pub hold: Vec<Hold>,
    pub answers: Vec<Answer>,
    pub cancel_holds: bool,
    pub released: Vec<String>,
    pub desired: Option<Desired>,
    pub desired_expected_gen: Option<i64>,
    pub applied: Option<Applied>,
    pub settle_model: Option<SettleModel>,
    pub picks: Vec<PickChange>,
    pub stopped_at: Option<i64>,
    pub background: Option<Vec<BackgroundTask>>,
    /// Commits the batch only while this entry begins the open run, or is the open compaction outside a run.
    pub running: Option<i64>,
    /// Commits the batch only while the chat is at rest at this last end entry.
    pub only_when_idle_at: Option<i64>,
    /// Withdraws any stored idle compaction in the same commit.
    pub drop_idle_compact: bool,
    pub places: Vec<Place>,
    pub ending: Option<Ending>,
    pub still: Option<Still>,
    /// The harness's session with that id can lack turns that the log has, so nothing goes on in it.
    pub lost_session: String,
    /// The sessions and the files of a go-back that was given up have returned.
    pub undone: bool,
    /// Client request admitted (and optionally settled) in this commit.
    pub request: Option<AdmitRequest>,
    /// Stored inputs currently held by the agent, when this commit speaks for it. Not persisted.
    pub holding: Option<Vec<String>>,
}

#[derive(Clone, Debug)]
pub struct Add {
    pub id: String,
    pub data: Data,
}

#[derive(Clone, Debug)]
pub enum Change {
    Add(Add),
    Append {
        id: String,
        text: String,
    },
    Set {
        id: String,
        data: Data,
    },
    /// Adds a card to the open run, if there is one.
    Place {
        id: String,
        card: Card,
    },
    /// Adds what the bot sent to the open run. With no run open it is a finished run of its own, so that it neither shows the
    /// bot as working nor joins the next run.
    Send {
        key: String,
        said: Assistant,
    },
    /// Puts the bot's emoji on the newest message that the person wrote in the open run, in place of the one it has. It is
    /// refused with NoMessage when the open run has none.
    React(String),
    /// Puts a notice on the open run, in place of the one of the same event that the run has. It is refused with NotRunning
    /// when no run is open. A hidden notice needs a run that attn's input started, and is refused with PersonWrote once the
    /// person wrote in the run.
    Note(Notice),
}

#[derive(Clone, Debug)]
pub enum InputChange {
    Take(Box<Input>),
    Move(Move),
    /// Takes back the prompt that this input began, with every input it carried.
    MarkUnsent(String),
    SettleRing(String),
    /// Notes that the person has the words of this input again.
    WordsBack(String),
    /// Takes the inputs of a failure's next step ahead of the stored ones that wait behind the failure, which have no run left to
    /// interrupt. With no failure they queue as others do.
    TakeFirst(Vec<Input>),
    /// Notes that the go-back of this input begins, and where the harness keeps the turns that it sets aside, if it does.
    Keep {
        id: String,
        kept: Option<SessionRef>,
    },
    /// Notes that the harness has the turns that this input goes on from in their session again, and where it kept them there
    /// for their own branch.
    KeepRestored {
        id: String,
        kept: Option<SessionRef>,
    },
    /// Notes that the harness's sessions and the files are ready for the chat to go on from the place.
    Ready {
        id: String,
        ready: Ready,
    },
    /// Notes that the go-back of this input failed, before anything returns.
    CouldNot {
        id: String,
        failed: CouldNot,
    },
}

/// Takes an input to its end state.
#[derive(Clone, Debug, Default)]
pub struct Move {
    pub id: String,
    pub to: InputState,
    /// The input whose prompt carried it to the agent, when that is another.
    pub prompt: String,
    /// What the agent has been told of its bot after it.
    pub bot_told: BotTold,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Input {
    pub id: String,
    pub author: Author,
    pub text: String,
    pub pictures: Vec<ChatPicture>,
    pub turn: TurnUse,
    pub state: InputState,
    pub ring: Option<InboxRingRecord>,
    pub compact: CompactTrigger,
    /// Set on what attn hands the agent, and says where it came from.
    pub from: Option<ChatFrom>,
    /// The version of its bot's instructions up to which the text tells what others changed in them, None when it tells
    /// nothing of them. Once the input is sent it is what its move said.
    pub bot_instructions: Option<i64>,
    pub ask: String,
    /// What the person wrote, when the text says more.
    pub shown: String,
    /// The chat goes back before an agent gets the input.
    pub go_back: Option<GoBack>,
    /// Set once the chat went to another place for the input.
    pub branch: Option<BranchStart>,
    /// The person wrote it, and gets it back when no agent of the chat reads it.
    pub comes_back: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wait {
    pub rpc: i64,
    pub method: String,
    pub input: String,
}

#[derive(Clone, Debug, Default)]
pub struct Hold {
    pub call: String,
    pub request: RawJson,
    pub answer: Answer,
}

#[derive(Clone, Debug, Default)]
pub struct Answer {
    pub call: String,
    pub choice: ApprovalChoice,
    pub words: String,
    pub rule: Option<ApprovalRule>,
}

/// One line attn owes the agent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Line {
    pub seq: i64,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct Read {
    pub position: i64,
    pub entries: Vec<Entry>,
    pub desired: Desired,
    pub applied: Applied,
    pub applied_agent_runs: bool,
    pub agent_config: String,
    pub background: Vec<BackgroundTask>,
    pub turned_at: i64,
    pub tree: TreeAt,
    pub pick_failure: Option<Failure>,
}

/// The batch contradicts the log. The words say how, or nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict(String);

impl fmt::Display for Conflict {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str("chatlog: batch contradicts the log")?;
        match self.0.is_empty() {
            true => Ok(()),
            false => write!(to, ": {}", self.0),
        }
    }
}

impl std::error::Error for Conflict {}

fn conflict(how: impl Into<String>) -> Error {
    Conflict(how.into()).into()
}

/// Whether the storage of the chats failed. A broken constraint is of the batch, which breaks it on
/// a healthy database too.
pub fn is_storage_failure(err: &Error) -> bool {
    if kernel::is_storage_failure(err) {
        return true;
    }
    let failed = match cause::<DbError>(&**err) {
        Some(DbError::Closed) => return true,
        Some(DbError::Sqlite(err)) => Some(err),
        None => cause::<rusqlite::Error>(&**err),
    };
    matches!(failed, Some(rusqlite::Error::SqliteFailure(failure, _)) if failure.code != ErrorCode::ConstraintViolation)
}

errors! {
    NoMessage = "chatlog: the person wrote no message in the open run";
    NotRunning = "chatlog: what the batch is for no longer runs";
    PersonWrote = "chatlog: the person wrote in the open run";
    Removed = "chatlog: the chat's log is removed";
}

impl Chat {
    pub fn id(&self) -> &str {
        &self.id
    }

    fn log_dir(&self) -> &str {
        &self.log.dir
    }

    async fn read<T: Send + 'static>(
        &self,
        read: impl AsyncFnOnce(&mut Kept) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.log.kernel.read(&self.id, read).await
    }

    /// Commits what the rules changed, if they say that they changed anything.
    async fn change<T: Send + 'static>(
        &self,
        rules: impl AsyncFnOnce(&mut Kept) -> Result<(T, bool)> + Send + 'static,
    ) -> Result<T> {
        let chat = self.clone();
        let committed = move |position| chat.committed(position);
        self.log.kernel.change(&self.id, rules, committed).await
    }

    pub async fn commit(&self, batch: Batch) -> Result<Head> {
        self.change(async move |kept| kept.commit(batch).await)
            .await
    }

    pub async fn commit_request(&self, batch: Batch) -> Result<(Head, RequestOutcome)> {
        self.change(async move |kept| {
            let (head, outcome, changed) = kept.commit_request(batch).await?;
            Ok(((head, outcome), changed))
        })
        .await
    }

    pub async fn record_request(&self, request: AdmitRequest) -> Result<StoredRequest> {
        let (_, outcome) = self
            .commit_request(Batch {
                request: Some(request),
                ..Batch::default()
            })
            .await?;
        Ok(match outcome {
            RequestOutcome::Committed(req) | RequestOutcome::Existing(req) => req,
        })
    }

    pub async fn request(&self, id: &str) -> Result<Option<StoredRequest>> {
        if id.is_empty() {
            return Ok(None);
        }
        let id = id.to_string();
        self.read(async move |kept| kept.find_request(&id).await)
            .await
    }

    /// Whether the chat is at rest: no run or compaction open, nothing stored or held, no failure standing, and no switch under way.
    pub async fn is_at_rest(&self) -> Result<bool> {
        self.read(async move |kept| kept.is_at_rest(None).await)
            .await
    }

    /// Has the work read the agent's journal from that place to its end. A drain that the last daemon left goes on instead. When
    /// a step fails, the run's end is in the log and the journal is closed, and this gives the error.
    pub async fn drain(&self, from: Mark, work: Arc<dyn AgentWork>) -> Result<()> {
        let Mark {
            host: journal,
            offset,
        } = from;
        self.run(Asked::Drain { journal, offset }, work).await
    }

    /// Has the work start the agent with that id. The id is stored first.
    pub async fn start(&self, agent: &str, work: Arc<dyn AgentWork>) -> Result<()> {
        let agent = agent.into();
        self.run(Asked::Start { agent }, work).await
    }

    /// Has the work stop the agent with that journal, which is stored first.
    pub async fn stop(&self, journal: &str, work: Arc<dyn AgentWork>) -> Result<()> {
        let journal = journal.into();
        self.run(Asked::Stop { journal }, work).await
    }

    /// Has the work take the chat to the place that the input goes on from, or return what a go-back that was given up left. When
    /// it fails, the log has why, and this gives the error.
    pub async fn go_back(&self, input: &str, work: Arc<dyn AgentWork>) -> Result<()> {
        let input = input.into();
        self.run(Asked::GoBack { input }, work).await
    }

    /// Has the work give the chat, which is set aside, from one harness to another. When it fails, the log has why, the chat waits
    /// for no harness, and this gives the error.
    pub async fn switch(&self, from: &str, to: &str, work: Arc<dyn AgentWork>) -> Result<()> {
        let (from, to) = (from.into(), to.into());
        self.run(Asked::Switch { from, to }, work).await
    }

    /// Goes on with the tasks that the last daemon left, but for a drain, and returns once they have ended, with the error of one
    /// that failed. A drain that it left goes on when the chat drains next.
    pub async fn finish(&self, work: Arc<dyn AgentWork>) -> Result<()> {
        self.run(None, work).await
    }

    async fn run(&self, asked: impl Into<Option<Asked>>, work: Arc<dyn AgentWork>) -> Result<()> {
        let asked = asked.into();
        let chat = self.clone();
        let tell = move |position| chat.committed(position);
        self.log.kernel.run(&self.id, asked, work, tell).await
    }

    pub async fn head(&self) -> Result<Head> {
        self.read(async move |kept| Ok(kept.head())).await
    }

    pub async fn state(&self) -> Result<Vec<u8>> {
        self.read(async move |kept| kept.state().await).await
    }

    /// Makes the harness the chat's own, and gives how far the journal of the one it takes the chat from was read. None when
    /// another harness holds the chat or is to have it.
    pub async fn hold(&self, harness: &str) -> Result<Option<Mark>> {
        let harness = harness.to_string();
        self.change(async move |kept| Ok(kept.hold(&harness))).await
    }

    /// Sets the chat aside for the harness that it leaves for, and gives how far the journal was read and that pick, if the
    /// chat leaves.
    pub async fn park(&self, harness: &str) -> Result<(Mark, Option<Choice>)> {
        let harness = harness.to_string();
        self.change(async move |kept| Ok(kept.park(&harness))).await
    }

    pub(crate) async fn load_selected<T: Send + 'static>(
        &self,
        plan: impl FnOnce(&PageView<'_>) -> (T, Vec<i64>) + Send + 'static,
    ) -> Result<(T, HashMap<i64, Entry>)> {
        let side = self.side;
        let (planned, entries, _) = self
            .read(async move |kept| kept.load_selected(side, false, plan).await)
            .await?;
        Ok((planned, entries))
    }

    pub(crate) async fn load_selected_with_stored<T: Send + 'static>(
        &self,
        plan: impl FnOnce(&PageView<'_>) -> (T, Vec<i64>) + Send + 'static,
    ) -> Result<(T, HashMap<i64, Entry>, Vec<Input>)> {
        let side = self.side;
        self.read(async move |kept| kept.load_selected(side, true, plan).await)
            .await
    }

    pub async fn count(&self, after: i64, before: i64, kinds: &[Kind]) -> Result<i64> {
        let side = self.side;
        let kinds = kinds.to_vec();
        self.read(async move |kept| Ok(kept.count(side, after, before, &kinds)))
            .await
    }

    pub async fn first(&self, after: i64, kind: Kind) -> Result<Option<Entry>> {
        let side = self.side;
        self.read(async move |kept| kept.first(side, after, kind).await)
            .await
    }

    pub async fn changed(&self, after: i64) -> Result<Read> {
        let side = self.side;
        self.read(async move |kept| kept.changed(side, after).await)
            .await
    }

    /// The newest entries before that one, or of all when it is 0.
    pub async fn page(&self, before: i64, limit: i64) -> Result<Read> {
        let before = if before <= 0 { NEWEST } else { before };
        let side = self.side;
        self.read(async move |kept| kept.page(side, before, limit).await)
            .await
    }

    pub async fn from(&self, from: i64, limit: i64) -> Result<Read> {
        let side = self.side;
        self.read(async move |kept| kept.from(side, from, limit).await)
            .await
    }

    /// The entry with that id, live or set aside, so that nothing is taken twice.
    pub async fn entry(&self, id: &str) -> Result<Option<Entry>> {
        let id = id.to_string();
        self.read(async move |kept| kept.entry(&id).await).await
    }

    /// The ends of every run, those that were set aside too, for what counts the chat's cost.
    pub async fn every_end(&self) -> Result<Read> {
        self.read(async move |kept| kept.every_end().await).await
    }

    pub async fn entries_with_prefix(&self, prefix: &str) -> Result<Read> {
        if prefix.is_empty() {
            return Ok(Read::default());
        }
        let side = self.side;
        let prefix = prefix.to_string();
        self.read(async move |kept| kept.entries_with_prefix(side, &prefix).await)
            .await
    }

    /// What the open run has said.
    pub async fn speech(&self) -> Result<Speech> {
        self.speech_before(NEWEST).await
    }

    pub async fn speech_before(&self, before: i64) -> Result<Speech> {
        let side = self.side;
        self.read(async move |kept| kept.speech_before(side, before).await)
            .await
    }

    pub async fn marks(&self, before: i64) -> Result<Read> {
        let side = self.side;
        self.read(async move |kept| {
            kept.between(side, 0, before, &[Kind::End, Kind::Notice])
                .await
        })
        .await
    }

    /// The ends of the runs that ended after the entry at that place.
    pub async fn ends(&self, after: i64) -> Result<Read> {
        let side = self.side;
        self.read(async move |kept| kept.between(side, after, NEWEST, &[Kind::End]).await)
            .await
    }

    /// The newest entry before that place whose id starts with the prefix.
    pub async fn entry_before(&self, before: i64, prefix: &str) -> Result<Option<Entry>> {
        let side = self.side;
        let prefix = prefix.to_string();
        self.read(async move |kept| kept.entry_before(side, before, &prefix).await)
            .await
    }

    /// The inputs whose id starts with the prefix, in every state.
    pub async fn inputs_with_prefix(&self, prefix: &str) -> Result<Vec<Input>> {
        if prefix.is_empty() {
            return Err("no input id starts with \"\"".into());
        }
        let prefix = prefix.to_string();
        self.read(async move |kept| kept.inputs_with_prefix(&prefix).await)
            .await
    }

    /// What the chat's agent had been told of its bot with the last prompt it read, None where no prompt recorded it. No
    /// prompt after the entry at that place counts, such as the owed one of the head: a harness that comes back to the chat
    /// read none after it. One that is new to the chat is told of it from the start, so the chat's first prompt counts.
    /// The bot's memory reaches an agent only with a prompt, so it counts only while the agent's conversation still has it.
    pub async fn bot_told(&self, until: Option<i64>) -> Result<BotTold> {
        self.read(async move |kept| kept.bot_told(until).await)
            .await
    }

    pub async fn ends_after(&self, after: i64) -> Result<bool> {
        let side = self.side;
        self.read(async move |kept| Ok(kept.last_end(side, NEWEST) > after))
            .await
    }

    /// The end of the newest run that ended, 0 when none has.
    pub async fn last_end(&self) -> Result<i64> {
        let side = self.side;
        self.read(async move |kept| Ok(kept.last_end(side, NEWEST)))
            .await
    }

    /// Whether a run that shows has ended after the entry at that place.
    pub async fn shown_end_after(&self, seq: i64) -> Result<bool> {
        let side = self.side;
        self.read(async move |kept| kept.shown_end_after(side, seq).await)
            .await
    }

    /// The entry that began the run open at that place, if one was.
    pub async fn run_before(&self, before: i64) -> Result<Option<Entry>> {
        let side = self.side;
        self.read(async move |kept| kept.run_before(side, before).await)
            .await
    }

    pub async fn read_step(&self) -> Result<StepState> {
        self.read(async move |kept| kept.read_step().await).await
    }

    pub async fn stored(&self) -> Result<Vec<Input>> {
        self.read(async move |kept| kept.stored().await).await
    }

    /// The stored inputs that an agent gets now: none while they wait after a failed run.
    pub async fn due(&self) -> Result<Vec<Input>> {
        self.read(async move |kept| kept.due().await).await
    }

    /// The inputs that went to the agent in the prompt that this one began.
    pub async fn carried_by(&self, id: &str) -> Result<Vec<String>> {
        let id = id.to_string();
        self.read(async move |kept| Ok(kept.carried_by(&id))).await
    }

    pub async fn unsettled_rings(&self) -> Result<Vec<Input>> {
        self.read(async move |kept| kept.unsettled_rings().await)
            .await
    }

    /// The inputs that no agent read, whose words are still to go back to the person, the oldest first.
    pub async fn owed_words(&self) -> Result<Vec<Input>> {
        self.read(async move |kept| kept.owed_words().await).await
    }

    pub async fn outbox(&self) -> Result<Vec<Line>> {
        self.read(async move |kept| Ok(kept.outbox())).await
    }

    pub async fn waiting(&self) -> Result<Vec<Wait>> {
        self.read(async move |kept| Ok(kept.waiting())).await
    }

    pub async fn held(&self) -> Result<Vec<Hold>> {
        self.read(async move |kept| kept.held()).await
    }

    /// Waits until the log is past that position, and gives the position it has come to.
    pub async fn wait(&self, ctx: &CancelCtx, after: i64) -> Result<i64> {
        let mut seen = self.seen.subscribe();
        loop {
            let progress = *seen.borrow_and_update();
            if progress.removed {
                return Err(Removed.into());
            }
            match progress.position {
                Some(position) if position > after => return Ok(position),
                Some(_) => {
                    let _ = ctx.wait(seen.changed()).await?;
                }
                None => self.committed(ctx.wait(self.head()).await??.position),
            }
        }
    }

    fn committed(&self, position: i64) {
        self.seen.send_if_modified(|seen| {
            let further = seen.position.is_none_or(|seen| position > seen);
            if further {
                seen.position = Some(position);
            }
            further
        });
    }
}

#[derive(Clone, Debug, Default)]
pub struct StepState {
    pub head: Head,
    pub stored: Vec<Input>,
    pub waiting: Vec<Wait>,
    pub held: Vec<Hold>,
    /// The chat goes back once its agent has ended.
    pub going_back: bool,
}

/// Past every entry of a chat.
pub const NEWEST: i64 = i64::MAX;

/// The value as JSON, or empty for one that says nothing.
fn text_or_empty<T: Serialize + Default + PartialEq>(value: &T) -> Result<String> {
    match is_default(value) {
        true => Ok(String::new()),
        false => Ok(json(value)?),
    }
}

fn optional_text<T: Serialize>(value: Option<&T>) -> Result<String> {
    match value {
        Some(value) => Ok(json(value)?),
        None => Ok(String::new()),
    }
}

/// The opposite of both, which names what it reads when it cannot.
fn from_text<T: DeserializeOwned>(text: &str, what: &str) -> Result<Option<T>> {
    if text.is_empty() {
        return Ok(None);
    }
    let read = gojson::parse(text.as_bytes());
    Ok(Some(read.map_err(|err| format!("chatlog: {what}: {err}"))?))
}

const TURN_NAMES: [(TurnUse, &str); 3] = [
    (TurnUse::Queue, "queue"),
    (TurnUse::Steer, "steer"),
    (TurnUse::Interrupt, "interrupt"),
];

fn turn_name(turn: TurnUse) -> &'static str {
    let mut names = TURN_NAMES.iter();
    names
        .find(|(named, _)| *named == turn)
        .map_or("", |(_, name)| name)
}

fn turn_use(name: &str) -> Result<TurnUse> {
    let known = TURN_NAMES.iter().find(|(_, known)| *known == name);
    known
        .map(|(turn, _)| *turn)
        .ok_or_else(|| format!("chatlog: unknown turn use {}", quote(name)).into())
}

/// What of the applied config the harness's session keeps while no agent runs it.
fn applied_in_session(head: &Head) -> Applied {
    Applied {
        harness: head.harness.clone(),
        instructions_version: head.applied.instructions_version,
        instructed: head.applied.instructed,
        instructions_in_session: head.applied.instructions_in_session,
        ..Applied::default()
    }
}

/// Puts the new value in place, and says whether it is another.
fn replace<T: PartialEq>(held: &mut T, next: T) -> bool {
    let other = *held != next;
    *held = next;
    other
}
