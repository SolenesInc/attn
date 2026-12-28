//! What attn keeps of each chat: its entries, the inputs it owes the agent, and how far it has read the agent's journal.
//! They live in a database of their own beside attn.db, whose schema Go's migrations make.
//!
//! A read or a write that has begun runs to its end. A caller that may stop waiting for it wraps it in its context's
//! wait. Not a backup: a second one that starts beside an abandoned one spoils both.

mod backup;
mod call_input;
mod entry;
mod failure;
mod go_back;
mod kernel;
mod migrate;
mod pictures;
mod session;
mod silence;
mod texts;

pub use backup::*;
pub use call_input::CallInput;
pub use entry::*;
pub use failure::*;
pub use go_back::{
    BranchStart, CannotGoBack, CannotGoOn, GoBack, Leaving, Place, Point, Ready, SessionMark,
    SessionRef, TreeAt, TreePlace, Turned, Way,
};
pub use kernel::rows_in_session;
pub use migrate::migrations;
pub use pictures::*;
pub use session::{KeptRow, KeptRows};
pub use silence::*;
pub use texts::*;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;
use std::sync::Arc;

use attn_protocol::{ApprovalRule, ChatFrom, ChatPermissionMode, ChatPicture, InboxRingRecord};
use attn_rt::bus::Logf;
use attn_rt::db::{self, Database, DbError};
use attn_rt::files::{self, Fs};
use attn_rt::gojson::{self, is_default};
use attn_rt::golang::{filepath, json, quote};
use attn_rt::{CancelCtx, golang};
use parking_lot::Mutex;
use rusqlite::types::Value;
use rusqlite::{
    ErrorCode, OptionalExtension, Row, ToSql, Transaction, TransactionBehavior, params,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, watch};

use go_back::{Side, going_back, input_known, may_go_back, on_side, point, point_named, replaced};

use kernel::Kernel;
use session::Kept;

use crate::error::{cause, errors};
use crate::harness::{self, BotTold, Choice, TurnUse};
use crate::names::stored_names;
use crate::{Error, RawJson};

type Result<T, E = Error> = std::result::Result<T, E>;

/// Bounds one batch of journal lines, so a catch-up never holds the writer long enough to stall another chat's stream.
// 512 lines committed in 3 to 13 ms on oma (NVMe, btrfs) beside 21k to 35k attn.db writes a second, under the 21.7 ms
// between lines of the fastest stream measured (46 a second); 1024 took up to 45 ms (2026-12-08).
pub const MAX_BATCH_LINES: usize = 512;

// Go opens a connection for each read that finds none free. Not measured: a read past it waits for one of these.
const READERS: usize = 4;

/// Set to 1 to keep each chat in a kernel session of its own in place of the log, which is then neither made nor opened.
pub const IN_SESSIONS: &str = "ATTN_CHATS_IN_SESSIONS";

pub struct Log(Arc<Shared>);

struct Shared {
    store: Store,
    path: String,
    dir: String,
    chats: Mutex<HashMap<String, Seen>>,
}

enum Store {
    Log(Box<Database>),
    Sessions(Kernel),
}

impl Shared {
    fn db(&self) -> Result<&Database> {
        match &self.store {
            Store::Log(db) => Ok(db),
            Store::Sessions(_) => Err("chatlog: the chats are in sessions".into()),
        }
    }
}

/// Reads the chat's session and returns, when the chats are in sessions.
macro_rules! in_session {
    ($chat:expr, $($name:ident = $value:expr;)* |$kept:ident| $read:expr) => {
        if let $crate::chatlog::Store::Sessions(kernel) = &$chat.log.store {
            $(let $name = $value;)*
            let read = async move |$kept: &mut $crate::chatlog::session::Kept| $read;
            return kernel.read(&$chat.id, read).await;
        }
    };
}

/// The same for a change of the chat. The change also says whether it changed anything.
macro_rules! change_session {
    ($chat:expr, $($name:ident = $value:expr;)* |$kept:ident| $change:expr) => {
        if let $crate::chatlog::Store::Sessions(kernel) = &$chat.log.store {
            $(let $name = $value;)*
            let change = async move |$kept: &mut $crate::chatlog::session::Kept| $change;
            let chat = $chat.clone();
            let committed = move |position| chat.committed(position);
            return kernel.change(&$chat.id, change, committed).await;
        }
    };
}
use {change_session, in_session};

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

fn are_in_sessions() -> bool {
    std::env::var(IN_SESSIONS).is_ok_and(|set| set == "1")
}

impl Log {
    /// Blocks its thread while it opens the file and brings its schema up to date.
    pub fn open(fs: &Fs, path: &str, logf: Logf) -> Result<Log> {
        Log::open_with(fs, path, logf, are_in_sessions())
    }

    /// The same, with each chat in a kernel session, whatever the environment says.
    pub fn open_in_sessions(fs: &Fs, path: &str, logf: Logf) -> Result<Log> {
        Log::open_with(fs, path, logf, true)
    }

    fn open_with(fs: &Fs, path: &str, logf: Logf, in_sessions: bool) -> Result<Log> {
        let path = filepath::abs(path)?;
        let dir = filepath::dir(&path);
        filepath::mkdir_all(fs, &dir, 0o700)?;
        let store = match in_sessions {
            true => Store::Sessions(Kernel::start(fs, &dir, logf)?),
            false => {
                let mut db = db::connect(fs, Path::new(&path), no_home_setting)?;
                migrate::migrate(&mut db, &path)?;
                let db = Database::open(fs, Path::new(&path), READERS, no_home_setting)?;
                Store::Log(Box::new(db))
            }
        };
        Ok(Log(Arc::new(Shared {
            store,
            path,
            dir,
            chats: Mutex::default(),
        })))
    }

    pub async fn close(&self) {
        match &self.0.store {
            Store::Log(db) => db.close().await,
            Store::Sessions(kernel) => kernel.end().await,
        }
    }

    fn path(&self) -> &str {
        &self.0.path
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

    /// The chats that hold the agent's session, now or for when they come back to its harness.
    pub async fn holding(&self, agent_session: &str) -> Result<Vec<String>> {
        if let Store::Sessions(kernel) = &self.0.store {
            return kernel.holding(agent_session).await;
        }
        let session = agent_session.to_string();
        let find = move |tx: &Transaction| {
            let mut found = tx.prepare(
                "SELECT id FROM chat WHERE agent_session = ?1 UNION SELECT chat FROM harness_session WHERE session = ?1 UNION SELECT chat FROM aside_session WHERE session = ?1 ORDER BY 1",
            )?;
            let chats = found.query_map([session], |row| text(row, 0))?;
            Ok(chats.collect::<Result<_, _>>()?)
        };
        self.0.db()?.snapshot(find).await
    }

    pub async fn remove(&self, chat: &str) -> Result<()> {
        let (log, id) = (self.0.clone(), chat.to_string());
        let (commit, committed) = oneshot::channel();
        let pictures = pictures_dir(&self.0.dir, chat);
        let removed = files::start(move |fs| match committed.blocking_recv() {
            Ok(()) => fs.remove_dir_all(&pictures),
            Err(_) => Ok(()),
        });
        let forget = move |id: &str| {
            let _ = commit.send(());
            let removed = log.chats.lock().remove(id);
            if let Some(seen) = removed {
                seen.send_modify(|seen| seen.removed = true);
            }
        };
        match &self.0.store {
            Store::Sessions(kernel) => {
                kernel.forget(chat).await?;
                forget(chat);
            }
            Store::Log(db) => {
                let remove = move |tx: &Transaction| {
                    let tables = [
                        "entry",
                        "input",
                        "outbox",
                        "waiting",
                        "held",
                        "harness_session",
                        "session_mark",
                        "aside_session",
                    ];
                    for table in tables {
                        tx.execute(&format!("DELETE FROM {table} WHERE chat = ?"), [&id])?;
                    }
                    tx.execute("DELETE FROM chat WHERE id = ?", [&id])?;
                    Ok::<_, Error>(id)
                };
                db.write_then(remove, move |_, id: &String| forget(id))
                    .await?;
            }
        }
        match removed.await {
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
    #[serde(skip_serializing_if = "is_default")]
    pub model: String,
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
}

#[derive(Clone, Debug, Default)]
pub struct SettleModel {
    pub expected_gen: i64,
    pub harness: harness::ID,
    pub model: String,
    pub effort: String,
    pub notice: Option<Add>,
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
}

impl Head {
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
    pub stopped_at: Option<i64>,
    pub background: Option<Vec<BackgroundTask>>,
    /// Commits the batch only while this entry begins the open run, or is the open compaction outside a run.
    pub running: Option<i64>,
    pub places: Vec<Place>,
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
    pub background: Vec<BackgroundTask>,
    pub turned_at: i64,
    /// None for a chat without a tree.
    pub tree: Option<TreeAt>,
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

/// Whether the database of the log or the session of the chat failed. A broken constraint is of the batch, which breaks it on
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

    /// Runs the change in one transaction, and commits it when it gives a new position.
    async fn change<T: Send + 'static>(
        &self,
        change: impl FnOnce(&Transaction, &str) -> Result<(T, Option<i64>)> + Send + 'static,
    ) -> Result<T> {
        let chat = self.clone();
        let change = move |conn: &mut rusqlite::Connection| {
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let (value, position) = change(&tx, &chat.id)?;
            if let Some(position) = position {
                tx.commit()?;
                chat.committed(position);
            }
            Ok(value)
        };
        self.log.db()?.with_writer(change).await
    }

    async fn read<T: Send + 'static>(
        &self,
        read: impl FnOnce(&Transaction, &str) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let id = self.id.clone();
        self.log.db()?.snapshot(move |tx| read(tx, &id)).await
    }

    pub async fn commit(&self, batch: Batch) -> Result<Head> {
        change_session!(self, |kept| kept.commit(batch).await);
        self.change(|tx, chat| commit(tx, chat, batch)).await
    }

    pub async fn head(&self) -> Result<Head> {
        in_session!(self, |kept| Ok(kept.head()));
        self.read(read_head).await
    }

    pub async fn state(&self) -> Result<Vec<u8>> {
        in_session!(self, |kept| Ok(kept.state()));
        let read = |tx: &Transaction, chat: &str| Ok(journal_state(tx, chat)?);
        self.read(read).await
    }

    /// Makes the harness the chat's own, and gives how far the journal of the one it takes the chat from was read. None when
    /// another harness holds the chat or is to have it.
    pub async fn hold(&self, harness: &str) -> Result<Option<Mark>> {
        change_session!(self, harness = harness.to_string(); |kept| Ok(kept.hold(&harness)));
        let harness = harness.to_string();
        let hold = move |tx: &Transaction, chat: &str, head: &Head| {
            if head.harness == harness {
                return Ok((Some(Mark::default()), false));
            }
            if head.taken_from(&harness) {
                return Ok((None, false));
            }
            let mut left = Mark::default();
            if !head.harness.is_empty() {
                left = head.journal.clone();
                park(tx, chat, head)?;
            }
            let of_chat = "SELECT count(*) FROM harness_session WHERE chat = ?";
            let parked: i64 = tx.query_row(of_chat, [chat], |row| row.get(0))?;
            let (session, config, owed, applied) = match parked {
                0 => (
                    head.agent_session.clone(),
                    head.agent_config.clone(),
                    None,
                    text_or_empty(&head.applied)?,
                ),
                _ => tx
                    .query_row(
                        "SELECT session, config, seen, applied FROM harness_session WHERE chat = ? AND harness = ?",
                        [chat, &harness],
                        |row| Ok((text(row, 0)?, text(row, 1)?, Some(row.get(2)?), text(row, 3)?)),
                    )
                    .optional()?
                    .unwrap_or((String::new(), String::new(), Some(0), String::new())),
            };
            tx.execute(
                "DELETE FROM harness_session WHERE chat = ? AND harness = ?",
                [chat, &harness],
            )?;
            tx.execute(
                "UPDATE chat SET harness = ?, agent_session = ?, agent_config = ?, leaving_for = '', owed = ?, applied = ? WHERE id = ?",
                params![harness, session, config, owed, applied, chat],
            )?;
            Ok((Some(left), true))
        };
        self.switching(hold).await
    }

    /// Sets the chat aside for the harness that it leaves for, and gives how far the journal was read and that pick, if the
    /// chat leaves.
    pub async fn park(&self, harness: &str) -> Result<(Mark, Option<Choice>)> {
        change_session!(self, harness = harness.to_string(); |kept| Ok(kept.park(&harness)));
        let harness = harness.to_string();
        let leave = move |tx: &Transaction, chat: &str, head: &Head| {
            let stays = Ok(((Mark::default(), None), false));
            let leaving = head.leaving_for.as_ref();
            let Some(pick) = leaving.filter(|pick| pick.harness != harness) else {
                return stays;
            };
            if head.harness.is_empty() {
                let parked_by_another: bool = tx.query_row(
                    "SELECT count(*) > 0 AND sum(harness = ?) = 0 FROM harness_session WHERE chat = ?",
                    [&harness, chat],
                    |row| row.get(0),
                )?;
                let to = (!parked_by_another).then(|| pick.clone());
                return Ok(((Mark::default(), to), false));
            }
            if head.harness != harness {
                return stays;
            }
            park(tx, chat, head)?;
            Ok(((head.journal.clone(), Some(pick.clone())), true))
        };
        self.switching(leave).await
    }

    async fn switching<T: Send + 'static>(
        &self,
        change: impl FnOnce(&Transaction, &str, &Head) -> Result<(T, bool)> + Send + 'static,
    ) -> Result<T> {
        let switch = |tx: &Transaction, chat: &str| {
            let head = read_head(tx, chat)?;
            tx.execute(
                "INSERT INTO chat (id, position) VALUES (?, 0) ON CONFLICT DO NOTHING",
                [chat],
            )?;
            let (value, changed) = change(tx, chat, &head)?;
            if !changed {
                return Ok((value, None));
            }
            let position = head.position + 1;
            tx.execute(
                "UPDATE chat SET position = ? WHERE id = ?",
                params![position, chat],
            )?;
            Ok((value, Some(position)))
        };
        self.change(switch).await
    }

    pub async fn count(&self, after: i64, before: i64, kinds: &[Kind]) -> Result<i64> {
        in_session!(self, side = self.side; kinds = kinds.to_vec(); |kept| Ok(kept.count(side, after, before, &kinds)));
        let (kinds, side) = (kind_list(kinds), self.side);
        let count = move |tx: &Transaction, chat: &str| {
            Ok(tx.query_row(
                &on_side(side, "SELECT count(*) FROM @entry WHERE chat = ? AND seq > ? AND seq < ? AND kind IN (SELECT value FROM json_each(?))"),
                params![chat, after, before, kinds],
                |row| row.get(0),
            )?)
        };
        self.read(count).await
    }

    pub async fn first(&self, after: i64, kind: Kind) -> Result<Option<Entry>> {
        in_session!(self, side = self.side; |kept| kept.first(side, after, kind).await);
        self.read_entry(
            "chat = ? AND seq > ? AND kind = ? ORDER BY seq LIMIT 1",
            vec![after.into(), name(kind)],
        )
        .await
    }

    pub async fn changed(&self, after: i64) -> Result<Read> {
        in_session!(self, side = self.side; |kept| kept.changed(side, after).await);
        self.read_entries("chat = ? AND changed > ? ORDER BY seq", vec![after.into()])
            .await
    }

    /// The newest entries before that one, or of all when it is 0.
    pub async fn page(&self, before: i64, limit: i64) -> Result<Read> {
        let before = if before <= 0 { NEWEST } else { before };
        in_session!(self, side = self.side; |kept| kept.page(side, before, limit).await);
        let mut read = self
            .read_entries(
                "chat = ? AND seq < ? ORDER BY seq DESC LIMIT ?",
                vec![before.into(), limit.into()],
            )
            .await?;
        read.entries.reverse();
        Ok(read)
    }

    pub async fn from(&self, from: i64, limit: i64) -> Result<Read> {
        in_session!(self, side = self.side; |kept| kept.from(side, from, limit).await);
        self.read_entries(
            "chat = ? AND seq >= ? ORDER BY seq LIMIT ?",
            vec![from.into(), limit.into()],
        )
        .await
    }

    /// The entry with that id, live or set aside, so that nothing is taken twice.
    pub async fn entry(&self, id: &str) -> Result<Option<Entry>> {
        in_session!(self, id = id.to_string(); |kept| kept.entry(&id).await);
        let which = "entry WHERE chat = ? AND id = ?";
        let read = self.read_from(which.into(), vec![id.to_string().into()]);
        Ok(read.await?.entries.into_iter().next())
    }

    /// The ends of every run, those that were set aside too, for what counts the chat's cost.
    pub async fn every_end(&self) -> Result<Read> {
        in_session!(self, |kept| kept.every_end().await);
        let which = "entry WHERE chat = ? AND kind = ? ORDER BY seq";
        self.read_from(which.into(), vec![name(Kind::End)]).await
    }

    pub async fn entries_with_prefix(&self, prefix: &str) -> Result<Read> {
        let Some(bound) = prefix_upper_bound(prefix) else {
            return Ok(Read::default());
        };
        in_session!(self, side = self.side; prefix = prefix.to_string(); |kept| kept.entries_with_prefix(side, &prefix).await);
        self.read_entries(
            "chat = ? AND id >= ? AND id < CAST(? AS TEXT) ORDER BY seq",
            vec![prefix.to_string().into(), bound],
        )
        .await
    }

    /// What the open run has said.
    pub async fn speech(&self) -> Result<Speech> {
        self.speech_before(NEWEST).await
    }

    pub async fn speech_before(&self, before: i64) -> Result<Speech> {
        let side = self.side;
        in_session!(self, |kept| kept.speech_before(side, before).await);
        self.read(move |tx, chat| speech_before(tx, chat, side, before, &BTreeMap::new()))
            .await
    }

    pub async fn marks(&self, before: i64) -> Result<Read> {
        in_session!(self, side = self.side; |kept| kept.between(side, 0, before, &[Kind::End, Kind::Notice]).await);
        self.read_entries(
            "chat = ? AND seq < ? AND kind IN (?, ?) ORDER BY seq",
            vec![before.into(), name(Kind::End), name(Kind::Notice)],
        )
        .await
    }

    /// The ends of the runs that ended after the entry at that place.
    pub async fn ends(&self, after: i64) -> Result<Read> {
        in_session!(self, side = self.side; |kept| kept.between(side, after, NEWEST, &[Kind::End]).await);
        self.read_entries(
            "chat = ? AND seq > ? AND kind = ? ORDER BY seq",
            vec![after.into(), name(Kind::End)],
        )
        .await
    }

    /// The newest entry before that place whose id starts with the prefix.
    pub async fn entry_before(&self, before: i64, prefix: &str) -> Result<Option<Entry>> {
        in_session!(self, side = self.side; prefix = prefix.to_string(); |kept| kept.entry_before(side, before, &prefix).await);
        self.read_entry(
            "chat = ? AND seq < ? AND substr(id, 1, ?) = ? ORDER BY seq DESC LIMIT 1",
            vec![
                before.into(),
                (prefix.len() as i64).into(),
                prefix.to_string().into(),
            ],
        )
        .await
    }

    /// The inputs whose id starts with the prefix, in every state.
    pub async fn inputs_with_prefix(&self, prefix: &str) -> Result<Vec<Input>> {
        let Some(bound) = prefix_upper_bound(prefix) else {
            return Err(format!("no input id starts with {}", quote(prefix)).into());
        };
        in_session!(self, prefix = prefix.to_string(); |kept| kept.inputs_with_prefix(&prefix).await);
        self.read_inputs(
            "chat = ? AND id >= ? AND id < CAST(? AS TEXT)",
            vec![prefix.to_string().into(), bound],
        )
        .await
    }

    /// What the chat's agent had been told of its bot with the last prompt it read, None where no prompt recorded it. No
    /// prompt after the entry at that place counts, such as the owed one of the head: a harness that comes back to the chat
    /// read none after it. One that is new to the chat is told of it from the start, so the chat's first prompt counts.
    pub async fn bot_told(&self, until: Option<i64>) -> Result<BotTold> {
        in_session!(self, |kept| Ok(kept.bot_told(until)));
        let last = |column: &str| {
            let sent = format!(
                "(SELECT i.{column} FROM input i JOIN entry e ON e.chat = i.chat AND e.id = ?3 || i.id AND e.aside = 0 WHERE i.chat = ?1 AND i.state = ?2 AND i.{column} IS NOT NULL"
            );
            format!(
                "COALESCE({sent} AND (?4 IS NULL OR e.seq <= ?4) ORDER BY e.seq DESC LIMIT 1), {sent} ORDER BY e.seq LIMIT 1))"
            )
        };
        let query = format!(
            "SELECT {}, {}",
            last("bot_instructions_version"),
            last("bot_routines_entry")
        );
        let read = move |tx: &Transaction, chat: &str| {
            let sent = InputState::SENT;
            Ok(tx.query_row(
                &query,
                params![chat, sent.as_str(), HANDED_ENTRY, until],
                |row| {
                    Ok(BotTold {
                        instructions: row.get(0)?,
                        routine_changes: row.get(1)?,
                    })
                },
            )?)
        };
        self.read(read).await
    }

    pub async fn ends_after(&self, after: i64) -> Result<bool> {
        in_session!(self, side = self.side; |kept| Ok(kept.last_end(side, NEWEST) > after));
        self.exists(
            "SELECT EXISTS (SELECT 1 FROM @entry WHERE chat = ? AND seq > ? AND kind = ?)",
            vec![after.into(), name(Kind::End)],
        )
        .await
    }

    /// The end of the newest run that ended, 0 when none has.
    pub async fn last_end(&self) -> Result<i64> {
        in_session!(self, side = self.side; |kept| Ok(kept.last_end(side, NEWEST)));
        let side = self.side;
        let read = move |tx: &Transaction, chat: &str| {
            Ok(tx.query_row(
                &on_side(side, "SELECT COALESCE((SELECT seq FROM @entry WHERE chat = ? AND kind = ? ORDER BY seq DESC LIMIT 1), 0)"),
                params![chat, name(Kind::End)],
                |row| row.get(0),
            )?)
        };
        self.read(read).await
    }

    /// Whether a run that shows has ended after the entry at that place.
    pub async fn shown_end_after(&self, seq: i64) -> Result<bool> {
        in_session!(self, side = self.side; |kept| kept.shown_end_after(side, seq).await);
        self.exists(
            "SELECT EXISTS (SELECT 1 FROM @entry WHERE chat = ? AND seq > ? AND kind = ? AND json_extract(data, '$.outcome') != ?)",
            vec![
                seq.into(),
                name(Kind::End),
                Outcome::NO_REPLY.to_string().into(),
            ],
        )
        .await
    }

    async fn exists(&self, query: &'static str, args: Vec<Value>) -> Result<bool> {
        let query = on_side(self.side, query);
        let read = move |tx: &Transaction, chat: &str| {
            let args = of_chat(chat, args);
            Ok(tx.query_row(&query, rusqlite::params_from_iter(args), |row| row.get(0))?)
        };
        self.read(read).await
    }

    /// The entry that began the run open at that place, if one was.
    pub async fn run_before(&self, before: i64) -> Result<Option<Entry>> {
        in_session!(self, side = self.side; |kept| kept.run_before(side, before).await);
        self.read_entry(RUN_START, run_start_args(&self.id, before))
            .await
    }

    async fn read_entry(&self, which: &'static str, args: Vec<Value>) -> Result<Option<Entry>> {
        let read = self.read_entries(which, args).await?;
        Ok(read.entries.into_iter().next())
    }

    /// The first argument of the condition is the chat, and the others follow it.
    async fn read_entries(&self, which: &'static str, args: Vec<Value>) -> Result<Read> {
        let from = on_side(self.side, &format!("@entry WHERE {which}"));
        self.read_from(from, args).await
    }

    async fn read_from(&self, from: String, args: Vec<Value>) -> Result<Read> {
        let read = move |tx: &Transaction, chat: &str| {
            let head = read_head(tx, chat)?;
            let query = format!(
                "SELECT seq, id, kind, data, changed, {}, {} FROM {from}",
                point(),
                replaced()
            );
            let mut query = tx.prepare_cached(&query)?;
            let mut rows = query.query(rusqlite::params_from_iter(of_chat(chat, args)))?;
            let mut entries = Vec::new();
            while let Some(row) = rows.next()? {
                let id = text(row, 1)?;
                let data = Data::decode(&text(row, 2)?, &bytes(row, 3)?)
                    .map_err(|err| format!("entry {}: {err}", quote(&id)))?;
                entries.push(Entry {
                    seq: row.get(0)?,
                    id,
                    changed: row.get(4)?,
                    data: Arc::new(data),
                    point: point_named(text(row, 5)?),
                    replaced: text(row, 6)?,
                    versions: Vec::new(),
                });
            }
            Ok(Read {
                position: head.position,
                entries,
                applied_agent_runs: head.applied_agent_runs(),
                desired: head.desired,
                applied: head.applied,
                background: head.background,
                turned_at: head.turned_at,
                tree: None,
            })
        };
        self.read(read).await
    }

    async fn read_inputs(&self, which: &'static str, args: Vec<Value>) -> Result<Vec<Input>> {
        self.read(move |tx, chat| inputs_where(tx, which, of_chat(chat, args)))
            .await
    }

    pub async fn read_step(&self) -> Result<StepState> {
        in_session!(self, |kept| kept.read_step().await);
        let read = |tx: &Transaction, chat: &str| {
            Ok(StepState {
                head: read_head(tx, chat)?,
                stored: inputs_where(tx, STORED_INPUTS, of_chat(chat, stored_args()))?,
                waiting: waiting(tx, chat)?,
                held: held(tx, chat)?,
                going_back: !going_back(tx, chat)?.is_empty(),
            })
        };
        self.read(read).await
    }

    pub async fn stored(&self) -> Result<Vec<Input>> {
        in_session!(self, |kept| kept.stored().await);
        self.read_inputs(STORED_INPUTS, stored_args()).await
    }

    /// The inputs that went to the agent in the prompt that this one began.
    pub async fn carried_by(&self, id: &str) -> Result<Vec<String>> {
        in_session!(self, id = id.to_string(); |kept| Ok(kept.carried_by(&id)));
        let id = id.to_string();
        let read = move |tx: &Transaction, chat: &str| {
            let mut carried = tx.prepare(
                "SELECT id FROM input WHERE chat = ?1 AND (id = ?2 OR prompt = ?2) ORDER BY seq",
            )?;
            let ids = carried.query_map([chat, &id], |row| text(row, 0))?;
            Ok(ids.collect::<Result<_, _>>()?)
        };
        self.read(read).await
    }

    pub async fn unsettled_rings(&self) -> Result<Vec<Input>> {
        in_session!(self, |kept| kept.unsettled_rings().await);
        self.read_inputs(
            "chat = ? AND ring != '' AND ring_settled = 0 AND state IN (?, ?)",
            vec![
                InputState::WITHDRAWN.to_string().into(),
                InputState::UNSENT.to_string().into(),
            ],
        )
        .await
    }

    pub async fn outbox(&self) -> Result<Vec<Line>> {
        in_session!(self, |kept| Ok(kept.outbox()));
        let read = |tx: &Transaction, chat: &str| {
            let mut owed =
                tx.prepare("SELECT seq, line FROM outbox WHERE chat = ? ORDER BY seq")?;
            let lines = owed.query_map([chat], |row| {
                Ok(Line {
                    seq: row.get(0)?,
                    text: text(row, 1)?,
                })
            })?;
            Ok(lines.collect::<Result<_, _>>()?)
        };
        self.read(read).await
    }

    /// The chat has nothing to do. What asks for it next has it back.
    pub async fn rest(&self) -> Result<()> {
        match &self.log.store {
            Store::Sessions(kernel) => kernel.close(&self.id).await,
            Store::Log(_) => Ok(()),
        }
    }

    pub async fn waiting(&self) -> Result<Vec<Wait>> {
        in_session!(self, |kept| Ok(kept.waiting()));
        self.read(waiting).await
    }

    pub async fn held(&self) -> Result<Vec<Hold>> {
        in_session!(self, |kept| kept.held());
        self.read(held).await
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

const RUN_START: &str = "chat = ? AND seq < ? AND kind IN (SELECT value FROM json_each(?)) AND seq > COALESCE((SELECT seq FROM @entry WHERE chat = ? AND seq < ? AND kind = ? ORDER BY seq DESC LIMIT 1), 0) ORDER BY seq LIMIT 1";

/// What follows the chat among the arguments of RUN_START.
fn run_start_args(chat: &str, before: i64) -> Vec<Value> {
    vec![
        before.into(),
        kind_list(&RUN_KINDS).into(),
        chat.to_string().into(),
        before.into(),
        name(Kind::End),
    ]
}

/// Reads columns of the entry that began the run open at that place.
fn run_start<T>(
    tx: &Transaction,
    chat: &str,
    side: Side,
    before: i64,
    columns: &str,
    read: impl FnOnce(&Row) -> rusqlite::Result<T>,
) -> rusqlite::Result<Option<T>> {
    let args = of_chat(chat, run_start_args(chat, before));
    let query = format!("SELECT {columns} FROM @entry WHERE {RUN_START}");
    tx.prepare_cached(&on_side(side, &query))?
        .query_row(rusqlite::params_from_iter(args), read)
        .optional()
}

const STORED_INPUTS: &str = "chat = ? AND state = ? AND go_back = ''";

fn stored_args() -> Vec<Value> {
    vec![InputState::STORED.to_string().into()]
}

fn of_chat(chat: &str, args: Vec<Value>) -> impl Iterator<Item = Value> {
    std::iter::once(chat.to_string().into()).chain(args)
}

fn name(kind: Kind) -> Value {
    kind.to_string().into()
}

fn kind_list(kinds: &[Kind]) -> String {
    json(&kinds).expect("names are JSON")
}

/// The bytes that every longer text with the prefix comes before. None for an empty prefix.
fn prefix_upper_bound(prefix: &str) -> Option<Value> {
    let mut bound = prefix.as_bytes().to_vec();
    *bound.last_mut()? += 1;
    Some(bound.into())
}

/// Go keeps a text as the bytes it has, which need not be UTF-8.
fn text(row: &Row, column: usize) -> rusqlite::Result<String> {
    let bytes = bytes(row, column)?;
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|err| golang::tolerant_text(err.as_bytes()).into_owned()))
}

fn bytes(row: &Row, column: usize) -> rusqlite::Result<Vec<u8>> {
    Ok(row.get_ref(column)?.as_bytes()?.to_vec())
}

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

fn read_head(tx: &Transaction, chat: &str) -> Result<Head> {
    let mut query = tx.prepare_cached(
        "SELECT position, agent_session, agent_config, journal_host, journal_offset, journal_ended, out_seq, harness, leaving_for, owed, desired, desired_gen, applied, stopped_at, background, open_from, turned_at FROM chat WHERE id = ?",
    )?;
    let mut rows = query.query([chat])?;
    let Some(row) = rows.next()? else {
        return Ok(Head::default());
    };
    let leaving = format!("the pick chat {chat} leaves for");
    Ok(Head {
        position: row.get(0)?,
        agent_session: text(row, 1)?,
        agent_config: text(row, 2)?,
        journal: Mark {
            host: text(row, 3)?,
            offset: row.get(4)?,
        },
        journal_ended: text(row, 5)?,
        out_seq: row.get(6)?,
        harness: text(row, 7)?,
        leaving_for: from_text(&text(row, 8)?, &leaving)?,
        owed: row.get(9)?,
        desired: from_text(&text(row, 10)?, "a chat's desired config")?.unwrap_or_default(),
        desired_gen: row.get(11)?,
        applied: from_text(&text(row, 12)?, "a chat's applied config")?.unwrap_or_default(),
        stopped_at: row.get(13)?,
        background: from_text(&text(row, 14)?, "a chat's background tasks")?.unwrap_or_default(),
        open_from: from_text(&text(row, 15)?, "where a chat opens its session")?,
        turned_at: row.get(16)?,
    })
}

fn journal_state(tx: &Transaction, chat: &str) -> rusqlite::Result<Vec<u8>> {
    let stored = tx
        .query_row(
            "SELECT journal_state FROM chat WHERE id = ?",
            [chat],
            |row| bytes(row, 0),
        )
        .optional()?;
    Ok(stored.unwrap_or_default())
}

/// What the run open at that place had said by then, with the touched entries in place of those stored. It holds nothing
/// said when a person's message or the agent started the run.
fn speech_before(
    tx: &Transaction,
    chat: &str,
    side: Side,
    before: i64,
    touched: &BTreeMap<String, Data>,
) -> Result<Speech> {
    let opener = run_start(tx, chat, side, before, "kind", |row| text(row, 0))?;
    if let Some(kind) = opener
        && kind != Kind::Attn.to_string()
    {
        return Ok(Speech::begun(kind == Kind::User.to_string()));
    }
    let mut query = tx.prepare_cached(&on_side(
        side,
        "SELECT id, kind, data FROM @entry WHERE chat = ?1 AND seq < ?2 AND kind IN ('notice', 'attn', 'user', 'assistant') AND seq > COALESCE((SELECT seq FROM @entry WHERE chat = ?1 AND seq < ?2 AND kind = 'end' ORDER BY seq DESC LIMIT 1), 0) ORDER BY seq",
    ))?;
    let mut rows = query.query(params![chat, before])?;
    let mut speech = Speech::default();
    while let Some(row) = rows.next()? {
        match touched.get(&text(row, 0)?) {
            Some(data) => speech.hear(data),
            None => speech.hear(&Data::decode(&text(row, 1)?, &bytes(row, 2)?)?),
        }
    }
    Ok(speech)
}

fn inputs_where(
    tx: &Transaction,
    which: &str,
    args: impl Iterator<Item = Value>,
) -> Result<Vec<Input>> {
    let mut query = tx.prepare_cached(&format!("SELECT id, author_id, author_name, text, pictures, turn, state, ring, compact, origin, ask, shown, bot_instructions_version, go_back FROM input WHERE {which} ORDER BY seq"))?;
    let mut rows = query.query(rusqlite::params_from_iter(args))?;
    let mut inputs = Vec::new();
    while let Some(row) = rows.next()? {
        inputs.push(Input {
            id: text(row, 0)?,
            author: Author {
                id: text(row, 1)?,
                name: text(row, 2)?,
            },
            text: text(row, 3)?,
            pictures: from_text(&text(row, 4)?, "an input's pictures")?.unwrap_or_default(),
            turn: turn_use(&text(row, 5)?)?,
            state: text(row, 6)?.into(),
            ring: from_text(&text(row, 7)?, "an input's ring")?,
            compact: text(row, 8)?.into(),
            from: from_text(&text(row, 9)?, "where an input came from")?,
            ask: text(row, 10)?,
            shown: text(row, 11)?,
            bot_instructions: row.get(12)?,
            go_back: from_text(&text(row, 13)?, "where an input goes back to")?,
            branch: None,
        });
    }
    Ok(inputs)
}

fn waiting(tx: &Transaction, chat: &str) -> Result<Vec<Wait>> {
    let mut query = tx.prepare_cached(
        "SELECT rpc_id, method, input FROM waiting WHERE chat = ? ORDER BY rpc_id",
    )?;
    let waits = query.query_map([chat], |row| {
        Ok(Wait {
            rpc: row.get(0)?,
            method: text(row, 1)?,
            input: text(row, 2)?,
        })
    })?;
    Ok(waits.collect::<Result<_, _>>()?)
}

fn held(tx: &Transaction, chat: &str) -> Result<Vec<Hold>> {
    let mut query = tx.prepare_cached(
        "SELECT call, request, choice, words, rule FROM held WHERE chat = ? ORDER BY rowid",
    )?;
    let mut rows = query.query([chat])?;
    let mut held = Vec::new();
    while let Some(row) = rows.next()? {
        let call = text(row, 0)?;
        held.push(Hold {
            call: call.clone(),
            request: RawJson::new(text(row, 1)?),
            answer: Answer {
                call,
                choice: text(row, 2)?.into(),
                words: text(row, 3)?,
                rule: from_text(&text(row, 4)?, "a held call's rule")?,
            },
        });
    }
    Ok(held)
}

/// Sets the harness that holds the chat aside, with what it needs to come back to it. A session that it has not opened yet
/// is kept only whole, not when it opens from a place in it.
fn park(tx: &Transaction, chat: &str, head: &Head) -> Result<()> {
    let session = match &head.open_from {
        Some(from) if from.at.is_empty() => &from.session,
        _ => &head.agent_session,
    };
    let seen = match (session.is_empty() && head.open_from.is_some(), head.owed) {
        (true, _) => 0,
        (false, Some(owed)) => owed,
        (false, None) => last_seq(tx, chat)?,
    };
    let applied = text_or_empty(&applied_in_session(head))?;
    tx.execute(
        "INSERT INTO harness_session (chat, harness, session, config, seen, applied) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (chat, harness) DO UPDATE SET session = excluded.session, config = excluded.config, seen = excluded.seen, applied = excluded.applied",
        params![chat, head.harness, session, head.agent_config, seen, applied],
    )?;
    for table in ["outbox", "waiting"] {
        tx.execute(&format!("DELETE FROM {table} WHERE chat = ?"), [chat])?;
    }
    tx.execute(
        "UPDATE chat SET harness = '', agent_session = '', agent_config = '', open_from = '', journal_host = '', journal_offset = 0, journal_ended = '', journal_state = X'', owed = NULL, applied = '', background = '' WHERE id = ?",
        [chat],
    )?;
    Ok(())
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

/// Counts the entries that were set aside too, so that no place is given twice.
fn last_seq(tx: &Transaction, chat: &str) -> rusqlite::Result<i64> {
    let last = "SELECT COALESCE(MAX(seq), 0) FROM entry WHERE chat = ?";
    tx.query_row(last, [chat], |row| row.get(0))
}

/// Gives the chat's head after the batch, and its new position if the batch changed anything.
fn commit(tx: &Transaction, chat: &str, batch: Batch) -> Result<(Head, Option<i64>)> {
    let mut head = read_head(tx, chat)?;
    let mut writer = Writer {
        tx,
        chat,
        at: head.position + 1,
        last_seq: None,
        touched: BTreeMap::new(),
        state: None,
    };
    if !writer.apply(&mut head, batch)? {
        return Ok((head, None));
    }
    head.position = writer.at;
    let background = Some(&head.background).filter(|tasks| !tasks.is_empty());
    tx.prepare_cached(
        "INSERT INTO chat (id, position, agent_session, agent_config, journal_host, journal_offset, journal_ended, out_seq, leaving_for, owed, desired, desired_gen, applied, stopped_at, background, open_from)
        VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
        ON CONFLICT (id) DO UPDATE SET position = excluded.position, agent_session = excluded.agent_session,
            agent_config = excluded.agent_config, journal_host = excluded.journal_host, journal_offset = excluded.journal_offset,
            journal_ended = excluded.journal_ended, out_seq = excluded.out_seq, leaving_for = excluded.leaving_for, owed = excluded.owed,
            desired = excluded.desired, desired_gen = excluded.desired_gen, applied = excluded.applied, stopped_at = excluded.stopped_at,
            background = excluded.background, open_from = excluded.open_from",
    )?
    .execute(params![
        chat,
        head.position,
        head.agent_session,
        head.agent_config,
        head.journal.host,
        head.journal.offset,
        head.journal_ended,
        head.out_seq,
        optional_text(head.leaving_for.as_ref())?,
        head.owed,
        text_or_empty(&head.desired)?,
        head.desired_gen,
        text_or_empty(&head.applied)?,
        head.stopped_at,
        optional_text(background)?,
        optional_text(head.open_from.as_ref())?,
    ])?;
    if let Some(state) = writer.state {
        tx.execute(
            "UPDATE chat SET journal_state = ? WHERE id = ?",
            params![state, chat],
        )?;
    }
    let position = head.position;
    Ok((head, Some(position)))
}

/// Puts one batch into the log. Its head changes in memory, and is stored after it.
struct Writer<'a> {
    tx: &'a Transaction<'a>,
    chat: &'a str,
    at: i64,
    last_seq: Option<i64>,
    touched: BTreeMap<String, Data>,
    state: Option<Vec<u8>>,
}

/// Puts the new value in place, and says whether it is another.
fn replace<T: PartialEq>(held: &mut T, next: T) -> bool {
    let other = *held != next;
    *held = next;
    other
}

impl Writer<'_> {
    /// Whether the batch changed anything.
    fn apply(&mut self, head: &mut Head, batch: Batch) -> Result<bool> {
        let mut changed = false;
        if let Some(entry) = batch.running {
            self.running(entry)?;
        }
        if let Some(desired) = batch.desired {
            let expected = batch.desired_expected_gen;
            if expected.is_some_and(|expected| head.desired_gen != expected) {
                return Err(conflict(""));
            }
            if replace(&mut head.desired, desired) {
                head.desired_gen += 1;
                changed = true;
            }
        }
        let applies = batch.applied.is_some();
        let mut settled = None;
        if let Some(settle) = batch.settle_model
            && head.leaving_for.is_none()
            && head.desired_gen == settle.expected_gen
            && (head.desired.harness.is_empty() || head.desired.harness == settle.harness)
        {
            let next = Desired {
                harness: settle.harness.clone(),
                model: settle.model,
                effort: settle.effort,
                ..head.desired.clone()
            };
            if replace(&mut head.desired, next) {
                head.desired_gen += 1;
                settled = Some((settle.expected_gen, settle.harness));
                changed = true;
            }
            if let Some(notice) = settle.notice {
                self.add(notice)?;
                changed = true;
            }
        }
        changed |= !batch.entries.is_empty();
        for change in batch.entries {
            self.entry(change, &head.applied)?;
        }
        for (id, data) in &self.touched {
            self.store(id, data)?;
        }
        for change in batch.inputs {
            changed |= self.input(head, change)?;
        }
        if let Some(journal) = batch.journal {
            if journal.host != head.journal.host {
                self.state = Some(Vec::new());
                head.journal_ended.clear();
            }
            changed |= replace(&mut head.journal, journal);
        }
        if !batch.journal_ended.is_empty() {
            changed |= replace(&mut head.journal_ended, batch.journal_ended);
        }
        if let Some(state) = batch.state {
            let stored = match &self.state {
                Some(state) => state.clone(),
                None => journal_state(self.tx, self.chat)?,
            };
            if stored != state {
                self.state = Some(state);
                changed = true;
            }
        }
        changed |= self.calls(head, batch.out, batch.passed, batch.waits, &batch.answered)?;
        changed |= self.holds(
            batch.hold,
            batch.answers,
            batch.cancel_holds,
            &batch.released,
        )?;
        if batch.forget_agent_session {
            self.forget_marks(&head.agent_session)?;
            if let Some(from) = &head.open_from {
                self.forget_marks(&from.session)?;
            }
            changed |= replace(&mut head.agent_session, String::new());
            changed |= replace(&mut head.open_from, None);
        }
        if !batch.agent_session.is_empty() {
            changed |= replace(&mut head.agent_session, batch.agent_session);
            changed |= replace(&mut head.open_from, None);
        }
        for place in batch.places {
            changed |= self.mark(head, &place)?;
        }
        if !batch.agent_config.is_empty() {
            changed |= replace(&mut head.agent_config, batch.agent_config);
        }
        if batch.leaving.is_some() {
            changed |= replace(&mut head.leaving_for, batch.leaving);
        }
        if batch.stays {
            changed |= replace(&mut head.leaving_for, None);
        }
        if batch.caught_up {
            changed |= replace(&mut head.owed, None);
        }
        if let Some(applied) = batch.applied {
            changed |= replace(&mut head.applied, applied);
        }
        if let Some(background) = batch.background {
            changed |= replace(&mut head.background, background);
        }
        if let Some(stopped_at) = batch.stopped_at {
            changed |= replace(&mut head.stopped_at, stopped_at);
        }
        if let Some((expected, harness)) = settled
            && head.applied.harness == harness
            && (applies || head.applied.desired_gen == expected)
        {
            head.applied.desired_gen = head.desired_gen;
        }
        Ok(changed)
    }

    /// The lines attn owes the agent, and the calls it waits for the agent to answer.
    fn calls(
        &self,
        head: &mut Head,
        out: Vec<String>,
        passed: i64,
        waits: Vec<Wait>,
        answered: &[i64],
    ) -> Result<bool> {
        let mut changed = !(out.is_empty() && waits.is_empty() && answered.is_empty());
        for line in out {
            head.out_seq += 1;
            self.execute(
                "INSERT INTO outbox (chat, seq, line) VALUES (?, ?, ?)",
                &[&self.chat, &head.out_seq, &line],
            )?;
        }
        if passed > 0 {
            let gone = self.execute(
                "DELETE FROM outbox WHERE chat = ? AND seq <= ?",
                &[&self.chat, &passed],
            )?;
            changed |= gone > 0;
        }
        for wait in waits {
            self.one(
                "INSERT INTO waiting (chat, rpc_id, method, input) VALUES (?, ?, ?, ?) ON CONFLICT DO NOTHING",
                &[&self.chat, &wait.rpc, &wait.method, &wait.input],
                || format!("call {} is already waited on", wait.rpc),
            )?;
        }
        for rpc in answered {
            self.one(
                "DELETE FROM waiting WHERE chat = ? AND rpc_id = ?",
                &[&self.chat, rpc],
                || format!("call {rpc} is not waited on"),
            )?;
        }
        Ok(changed)
    }

    /// The agent's calls that wait for the person's approval.
    fn holds(
        &self,
        hold: Vec<Hold>,
        answers: Vec<Answer>,
        cancel: bool,
        released: &[String],
    ) -> Result<bool> {
        let mut changed = !(hold.is_empty() && answers.is_empty() && released.is_empty());
        for hold in hold {
            self.one(
                "INSERT INTO held (chat, call, request) VALUES (?, ?, ?) ON CONFLICT DO NOTHING",
                &[&self.chat, &hold.call, &hold.request.text().as_bytes()],
                || format!("call {} is already held", hold.call),
            )?;
        }
        for answer in answers {
            let rule = optional_text(answer.rule.as_ref())?;
            self.one(
                "UPDATE held SET choice = ?, words = ?, rule = ? WHERE chat = ? AND call = ? AND choice = ''",
                &[&answer.choice.as_str(), &answer.words, &rule, &self.chat, &answer.call],
                || format!("call {} waits on no answer", answer.call),
            )?;
        }
        if cancel {
            let cancelled = self.execute(
                "UPDATE held SET choice = ? WHERE chat = ? AND choice = ''",
                &[&ApprovalChoice::CANCELLED.as_str(), &self.chat],
            )?;
            changed |= cancelled > 0;
        }
        for call in released {
            self.one(
                "DELETE FROM held WHERE chat = ? AND call = ?",
                &[&self.chat, call],
                || format!("call {call} is not held"),
            )?;
        }
        Ok(changed)
    }

    fn add(&mut self, add: Add) -> Result<()> {
        let seq = match self.last_seq {
            Some(last) => last + 1,
            None => last_seq(self.tx, self.chat)? + 1,
        };
        self.last_seq = Some(seq);
        self.one(
            "INSERT INTO entry (chat, seq, id, kind, data, changed) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT DO NOTHING",
            &[&self.chat, &seq, &add.id, &name(add.data.kind()), &add.data.text()?, &self.at],
            || format!("entry {} exists", quote(&add.id)),
        )
    }

    fn entry(&mut self, change: Change, applied: &Applied) -> Result<()> {
        match change {
            Change::Send { key, said } => self.send(&key, said, applied),
            Change::Place { id, card } => {
                let run = run_start(self.tx, self.chat, Side::Live, NEWEST, "id", |row| {
                    text(row, 0)
                })?;
                let run = run.unwrap_or_default();
                self.add(Add {
                    id,
                    data: Data::Card(Card { run, ..card }),
                })
            }
            Change::Add(mut add) => {
                if let Data::End(end) = &mut add.data
                    && end.outcome == Outcome::ANSWERED
                    && speech_before(self.tx, self.chat, Side::Live, NEWEST, &self.touched)?
                        .silent()
                {
                    end.outcome = Outcome::NO_REPLY;
                }
                self.add(add)
            }
            Change::Append { id, text } => {
                let mut data = self.load(&id)?;
                if !data.append(&text) {
                    let (id, kind) = (quote(&id), data.kind());
                    return Err(conflict(format!(
                        "entry {id} is a {kind}, which has no text to append to"
                    )));
                }
                self.touched.insert(id, data);
                Ok(())
            }
            Change::Set { id, data } => {
                let (held, next) = (self.load(&id)?.kind(), data.kind());
                if held != next {
                    let id = quote(&id);
                    return Err(conflict(format!("entry {id} is a {held}, not a {next}")));
                }
                self.touched.insert(id, data);
                Ok(())
            }
            Change::Note(notice) => self.note(notice, applied),
        }
    }

    fn send(&mut self, key: &str, said: Assistant, applied: &Applied) -> Result<()> {
        let open = run_start(self.tx, self.chat, Side::Live, NEWEST, "id", |row| {
            text(row, 0)
        })?;
        if open.is_some() {
            return self.add(Add {
                id: format!("say/{key}"),
                data: Data::Assistant(said),
            });
        }
        let end = End {
            outcome: Outcome::ANSWERED,
            harness: applied.harness.clone(),
            at: said.at,
            ..End::default()
        };
        self.add(Add {
            id: format!("{SENT_ALONE}{key}"),
            data: Data::Assistant(said),
        })?;
        self.add(Add {
            id: sent_alone_end(key),
            data: Data::End(end),
        })
    }

    fn note(&mut self, notice: Notice, applied: &Applied) -> Result<()> {
        let Some(run) = run_start(self.tx, self.chat, Side::Live, NEWEST, "id", |row| {
            text(row, 0)
        })?
        else {
            return Err(NotRunning.into());
        };
        if notice.event == NoticeEvent::HIDDEN {
            let speech = speech_before(self.tx, self.chat, Side::Live, NEWEST, &self.touched)?;
            if speech.wrote {
                return Err(PersonWrote.into());
            }
            if !speech.by_attn() {
                return Err(NotRunning.into());
            }
        }
        let id = format!("{}/{run}", notice.event);
        let data = Data::Notice(notice);
        match self.load(&id) {
            Ok(_) => self.entry(Change::Set { id, data }, applied),
            Err(err) if crate::cause::<Conflict>(&*err).is_some() => self.add(Add { id, data }),
            Err(err) => Err(err),
        }
    }

    fn running(&self, entry: i64) -> Result<()> {
        match run_start(self.tx, self.chat, Side::Live, NEWEST, "seq", |row| {
            row.get::<_, i64>(0)
        })? {
            Some(open) if open == entry => return Ok(()),
            Some(_) => return Err(NotRunning.into()),
            None => {}
        }
        let found = self
            .tx
            .query_row(
                "SELECT kind, data FROM entry WHERE chat = ? AND seq = ?",
                params![self.chat, entry],
                |row| Ok((text(row, 0)?, bytes(row, 1)?)),
            )
            .optional()?;
        let Some((kind, raw)) = found else {
            return Err(NotRunning.into());
        };
        match Data::decode(&kind, &raw)? {
            Data::Notice(notice) if notice.compacting() => Ok(()),
            _ => Err(NotRunning.into()),
        }
    }

    fn load(&self, id: &str) -> Result<Data> {
        if let Some(data) = self.touched.get(id) {
            return Ok(data.clone());
        }
        let found = self
            .tx
            .prepare_cached("SELECT kind, data FROM entry WHERE chat = ? AND id = ?")?
            .query_row([self.chat, id], |row| Ok((text(row, 0)?, bytes(row, 1)?)))
            .optional()?;
        match found {
            Some((kind, raw)) => Data::decode(&kind, &raw),
            None => Err(conflict(format!("no entry {}", quote(id)))),
        }
    }

    fn store(&self, id: &str, data: &Data) -> Result<()> {
        self.execute(
            "UPDATE entry SET data = ?, changed = ? WHERE chat = ? AND id = ?",
            &[&data.text()?, &self.at, &self.chat, &id],
        )?;
        Ok(())
    }

    fn input(&self, head: &Head, change: InputChange) -> Result<bool> {
        let (sent, unsent) = (InputState::SENT, InputState::UNSENT);
        match change {
            InputChange::Take(input) => {
                if let Some(to) = &input.go_back {
                    if input_known(self.tx, self.chat, &input.id)? {
                        return Ok(false);
                    }
                    may_go_back(self.tx, self.chat, head, to)?;
                }
                let ring = optional_text(input.ring.as_ref())?;
                let pictures = Some(&input.pictures).filter(|pictures| !pictures.is_empty());
                let taken = self.execute(
                    "INSERT INTO input (chat, id, seq, author_id, author_name, text, pictures, turn, state, ring, compact, ring_settled, origin, ask, shown, bot_instructions_version, go_back)
                    SELECT ?1, ?2, COALESCE(MAX(seq), 0) + 1, ?3, ?4, ?5, ?6, ?7, 'stored', ?8, ?9, ?8 = '', ?10, ?11, ?12, ?13, ?14 FROM input WHERE chat = ?1
                    ON CONFLICT DO NOTHING",
                    &[
                        &self.chat,
                        &input.id,
                        &input.author.id,
                        &input.author.name,
                        &input.text,
                        &optional_text(pictures)?,
                        &turn_name(input.turn),
                        &ring,
                        &input.compact.as_str(),
                        &optional_text(input.from.as_ref())?,
                        &input.ask,
                        &input.shown,
                        &input.bot_instructions,
                        &optional_text(input.go_back.as_ref())?,
                    ],
                )?;
                Ok(taken > 0)
            }
            InputChange::Move(to) => {
                let not_stored = || format!("input {} is not stored", quote(&to.id));
                if to.to == sent {
                    self.one(
                        "UPDATE input SET state = ?, prompt = ?, bot_instructions_version = ?, bot_routines_entry = ?, ring_settled = 1 WHERE chat = ? AND id = ? AND state = 'stored'",
                        &[
                            &sent.as_str(),
                            &to.prompt,
                            &to.bot_told.instructions,
                            &to.bot_told.routine_changes,
                            &self.chat,
                            &to.id,
                        ],
                        not_stored,
                    )?;
                } else if to.to == InputState::WITHDRAWN || to.to == unsent {
                    self.one(
                        "UPDATE input SET state = ?, ring_settled = ring = '' WHERE chat = ? AND id = ? AND state = 'stored'",
                        &[&to.to.as_str(), &self.chat, &to.id],
                        not_stored,
                    )?;
                } else {
                    let to = quote(to.to.as_str());
                    return Err(format!(
                        "chatlog: an input moves to sent, withdrawn or unsent, not {to}"
                    )
                    .into());
                }
                Ok(true)
            }
            InputChange::MarkUnsent(id) => {
                let marked = self.execute(
                    "UPDATE input SET state = ?1, ring_settled = ring = '' WHERE chat = ?2 AND (id = ?3 OR prompt = ?3) AND state = ?4",
                    &[&unsent.as_str(), &self.chat, &id, &sent.as_str()],
                )?;
                Ok(marked > 0)
            }
            InputChange::SettleRing(id) => {
                let settled = self.execute(
                    "UPDATE input SET ring_settled = 1 WHERE chat = ? AND id = ? AND ring_settled = 0",
                    &[&self.chat, &id],
                )?;
                Ok(settled > 0)
            }
            InputChange::Keep { id, kept } => {
                let kept = self.execute(
                    "UPDATE input SET go_back = json_set(go_back, '$.begun', json('true'), '$.kept', json(?)) WHERE chat = ? AND id = ? AND state = 'stored' AND go_back != ''",
                    &[&json(&kept)?, &self.chat, &id],
                )?;
                Ok(kept > 0)
            }
            InputChange::KeepRestored { .. } => Ok(false),
        }
    }

    fn execute(&self, query: &str, args: &[&dyn ToSql]) -> Result<usize> {
        Ok(self.tx.prepare_cached(query)?.execute(args)?)
    }

    fn one(
        &self,
        query: &str,
        args: &[&dyn ToSql],
        otherwise: impl FnOnce() -> String,
    ) -> Result<()> {
        match self.execute(query, args)? {
            1 => Ok(()),
            _ => Err(conflict(otherwise())),
        }
    }
}
