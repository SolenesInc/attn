//! The seam between the daemon and the agent programs it runs. An adapter runs one harness in one kind of session, and the
//! daemon is the adapter's Host.
//!
//! A method is a future where the Go behind it waits: for the store, a file, another process, or a lock that is held over
//! such a wait. It borrows its context and its arguments. The other methods answer from memory. What one takes `&Fs` for
//! is called on a thread that may block.
//!
//! Await each call to its end, and stop one by cancelling its context. Go runs a function to its end, and a dropped future
//! here stops between two steps, for instance after a process started and before it was recorded. What must not stop there
//! an implementation runs in a task of its Lifetime.

mod accounts;
mod caller;
mod channel;
mod chat;
mod conversation;
mod conversation_files;
mod descriptor;
mod direct_launch;
mod environment;
mod events;
mod host;
mod launch_command;
mod launch_map;
mod logo;
mod mcp_env;
mod models;
mod oneshot;
mod plugin;
mod runs;
mod terminal;
mod transcript;

pub use accounts::*;
pub use caller::*;
pub use channel::*;
pub use chat::*;
pub use conversation::*;
pub use conversation_files::*;
pub use descriptor::*;
pub use direct_launch::*;
pub use environment::*;
pub use events::*;
pub use host::*;
pub use launch_command::*;
pub use launch_map::*;
pub use logo::*;
pub use mcp_env::*;
pub use models::*;
pub use oneshot::*;
pub use plugin::*;
pub use runs::*;
pub use terminal::*;
pub use transcript::*;

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use attn_foundation::launchcontract::UnattendedLaunchSpec;
use attn_foundation::launchmodel::LaunchModel;
use attn_foundation::protocol::RefusedError;
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_protocol::{
    ChatPermissionMode, HarnessModel, SessionKind, SessionMessageWindowStatus,
    TranscriptActivityResult,
};
pub use attn_protocol::{SessionID, TerminalID};
use attn_rt::golang::{filepath, quote};
use attn_rt::{CancelCtx, files::Fs};
use attn_transcript::prompts;
use attn_transcript::transcript::{
    AssistantMessage, AssistantWindowReport, EventPage, PageOptions,
};
use futures_util::future::BoxFuture;

use crate::names::names;
use crate::{Error, RawJson};

/// Names a harness: a built-in's name, or the agent a plugin registered.
pub type ID = String;

/// A session's kind: what draws it, the harness in a terminal or attn as a chat.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    #[default]
    Terminal,
    Chat,
}

/// Every session kind, in the order a walk over a harness's adapters takes them.
pub const KINDS: [Kind; 2] = [Kind::Terminal, Kind::Chat];

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Terminal => "terminal",
            Kind::Chat => "chat",
        }
    }

    pub fn to_wire(self) -> SessionKind {
        match self {
            Kind::Terminal => SessionKind::Terminal,
            Kind::Chat => SessionKind::Chat,
        }
    }

    pub fn from_wire(kind: &SessionKind) -> Option<Kind> {
        match kind {
            SessionKind::Terminal => Some(Kind::Terminal),
            SessionKind::Chat => Some(Kind::Chat),
            SessionKind::Unrecognized(_) => None,
        }
    }

    pub fn read(name: &str) -> Option<Kind> {
        KINDS.into_iter().find(|kind| kind.as_str() == name)
    }
}

impl fmt::Display for Kind {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(self.as_str())
    }
}

/// From a lookup in the user's environment and the home folder to the folders of the harness's skills.
pub type SkillDirs =
    Arc<dyn Fn(&dyn Fn(&str) -> String, &str) -> Result<Vec<String>, Error> + Send + Sync>;

/// Who an agent is, the same in every kind of session, and the adapters that run it.
#[derive(Clone, Default)]
pub struct Harness {
    pub id: ID,
    pub display_name: String,
    pub logo: Logo,
    /// The account the harness answers through, under the id a chat adapter's server lists it by. None when it answers
    /// through several or names none.
    pub provider: Option<Provider>,
    pub skill_dirs: Option<SkillDirs>,
    /// The plugin that registered the agent, or empty for a built-in harness.
    pub owner: String,
    pub terminal: Option<Arc<dyn Adapter>>,
    pub chat: Option<Arc<dyn ChatAdapter>>,
}

impl Harness {
    /// The harness's adapter for sessions of that kind, or None when it runs in none.
    pub fn adapter(&self, kind: Kind) -> Option<Arc<dyn Adapter>> {
        match kind {
            Kind::Terminal => self.terminal.clone(),
            Kind::Chat => self.chat.clone().map(|chat| chat as Arc<dyn Adapter>),
        }
    }

    /// The harness's adapters by the kind each runs, in the order of KINDS.
    pub fn adapters(&self) -> impl Iterator<Item = (Kind, Arc<dyn Adapter>)> {
        let of_kind = |kind| self.adapter(kind).map(|adapter| (kind, adapter));
        KINDS.into_iter().filter_map(of_kind)
    }
}

/// Why a closed chat cannot come back.
pub const CHAT_LOG_GONE: &str = "a chat's log goes when the chat closes";

pub const PLUGIN_CONFIG_CHANGED_KEY: &str = "plugins.mcp";

/// Runs one harness in one kind of session: everything attn asks of it there. The methods from `keeper` on give the
/// optional parts, which only some harnesses have.
///
/// The daemon awaits each call to its end and stops it through its context. A launch, an end or a recovery that has begun a
/// step which must not stop halfway runs that step in a task of the Host's Lifetime.
pub trait Adapter: Send + Sync {
    fn facts(&self) -> AdapterFacts;

    fn health<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Health>;

    /// What the harness offers the profile, or the machine with no profile's state when the profile is empty.
    fn models<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        profile: &'a str,
        refresh: bool,
    ) -> BoxFuture<'a, Result<Models, Error>>;

    /// Decides, at the home and before anything starts, where the launch's conversation runs.
    fn plan(&self, req: &LaunchRequest) -> Result<Planned, Error>;

    fn launch<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        req: LaunchRequest,
    ) -> BoxFuture<'a, Result<Command, Error>>;

    fn conversation(&self, session: &SessionFacts) -> Box<dyn Conversation>;

    /// Runs once after a close commits, for a session whose conversation lives in the harness's server.
    fn end<'a>(&'a self, ctx: &'a CancelCtx, ending: Ending) -> BoxFuture<'a, ()>;

    fn terminal<'a>(&'a self, terminal: &'a str, event: TerminalEvent) -> BoxFuture<'a, ()>;

    fn start<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>>;

    fn recover<'a>(&'a self, ctx: &'a CancelCtx, point: RecoverPoint) -> BoxFuture<'a, ()>;

    fn setting_changed<'a>(&'a self, key: &'a str) -> BoxFuture<'a, ()>;

    /// The harness's server of the profile may have nothing left to do, for that reason. It runs on while a session still uses
    /// it. A deleted profile is told again at each deletion and each connection of an outpost.
    fn released<'a>(&'a self, profile: &'a str, why: Released) -> BoxFuture<'a, ()>;

    fn stop(&self) -> BoxFuture<'_, ()>;

    fn conversations(&self) -> Arc<dyn ConversationStore>;

    fn keeper(&self) -> Option<&dyn Keeper> {
        None
    }

    fn trust(&self) -> Option<&dyn Trust> {
        None
    }

    fn renamer(&self) -> Option<&dyn Renamer> {
        None
    }

    fn accounts(&self) -> Option<&dyn Accounts> {
        None
    }

    fn caller_resolver(&self) -> Option<&dyn CallerResolver> {
        None
    }

    fn channel(&self) -> Option<&dyn Channel> {
        None
    }

    fn transcript(&self) -> Option<&dyn Transcript> {
        None
    }

    fn one_shot(&self) -> Option<Arc<dyn OneShot>> {
        None
    }

    fn spare_starter(&self) -> Option<&dyn SpareStarter> {
        None
    }

    fn runs(&self) -> Option<&dyn Runs> {
        None
    }

    fn folder_trust_reader(&self) -> Option<&dyn FolderTrustReader> {
        None
    }

    fn screen_reader(&self) -> Option<&dyn ScreenReader> {
        None
    }
}

/// One launch of a session's harness.
#[derive(Clone, Debug)]
pub struct LaunchRequest {
    pub reason: Reason,
    pub session: SessionID,
    pub terminal: TerminalID,
    /// For a plan, the one stored for an open session the launch brings back, or None for a session that starts. For a
    /// launch, what the plan decided.
    pub lifetime: Option<Lifetime>,
    pub profile: String,
    pub dir: String,
    pub label: String,
    pub cols: u16,
    pub rows: u16,
    pub conversation: String,
    pub picker: bool,
    pub initial_prompt: String,
    pub options: LaunchOptions,
    pub executable: String,
    pub unattended: UnattendedLaunchSpec,
    pub guidance: prompts::Launch,
    pub awareness_dirs: Vec<String>,
    /// attn keeps what the agent remembers, so the harness keeps no notes of its own.
    pub attn_remembers: bool,
    /// attn knows the user trusts the folder, so the harness settles its folder-trust question instead of asking it.
    pub trusted_folder: bool,
    pub note: RawJson,
    /// Names this run of the terminal, minted before the launch.
    pub lifecycle: String,
    /// The Harness's owner that the home planned the launch with.
    pub owner: String,
    /// For a chat, shows an agent that does not start as an entry in the chat, and the launch succeeds.
    pub keeps_failed_start: bool,
}

impl LaunchRequest {
    pub fn new(reason: Reason, session: impl Into<SessionID>) -> LaunchRequest {
        LaunchRequest {
            reason,
            session: session.into(),
            terminal: TerminalID::default(),
            lifetime: None,
            profile: String::new(),
            dir: String::new(),
            label: String::new(),
            cols: 0,
            rows: 0,
            conversation: String::new(),
            picker: false,
            initial_prompt: String::new(),
            options: LaunchOptions::default(),
            executable: String::new(),
            unattended: UnattendedLaunchSpec::default(),
            guidance: prompts::Launch::default(),
            awareness_dirs: Vec::new(),
            attn_remembers: false,
            trusted_folder: false,
            note: RawJson::default(),
            lifecycle: String::new(),
            owner: String::new(),
            keeps_failed_start: false,
        }
    }

    pub fn normalize(mut self, facts: &AdapterFacts) -> LaunchRequest {
        if !self.unattended.is_zero() {
            self.options.auto_approve = true;
            self.options.model = LaunchModel::recorded(&self.unattended.model);
            self.options.effort = self.unattended.effort.clone();
        }
        if !facts.options.resume {
            (self.conversation, self.picker) = (String::new(), false);
        }
        self
    }
}

names! {
    /// Why a terminal launches the harness.
    pub enum Reason {
        Start = "start",
        /// Brings back a session that ran before, or picks up a conversation.
        Resume = "resume",
        Reload = "reload",
    }
}

/// The options a launch asks of the harness.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchOptions {
    pub yolo: bool,
    pub auto_approve: bool,
    pub model: LaunchModel,
    pub effort: String,
    pub context_cap: i64,
    /// The mode a chat starts in, empty for the harness's own.
    pub permission_mode: ChatPermissionMode,
}

/// What the terminal runs. The folder is the one the harness asks for, or empty for the session's.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Command {
    pub argv: Vec<String>,
    pub env: Vec<String>,
    pub dir: String,
    pub login_shell: bool,
    pub executable: String,
    pub title_signals: Option<TitleKind>,
}

/// A launch refusal the user can fix in the named folder, as an automation shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixableError {
    pub message: String,
    pub fix: Fix,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fix {
    pub harness: ID,
    pub dir: String,
}

impl fmt::Display for FixableError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(&self.message)
    }
}

impl std::error::Error for FixableError {}

/// The optional part of a harness whose conversations attn keeps copies of.
pub trait Keeper: Send + Sync {
    /// Maps each conversation to its transcript first, then the files that travel with it.
    fn conversation_files(&self, fs: &Fs, ids: &[String]) -> HashMap<String, Vec<String>>;

    /// What a file, named relative to the harness home, is to a conversation's copy.
    fn classify_file(&self, id: &str, name: &str) -> KeptFile;
}

/// What a file is to a kept conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeptFile {
    None,
    Main,
    Auxiliary,
}

/// The optional part of a harness that can trust a folder ahead of a launch there.
pub trait Trust: Send + Sync {
    fn trust_folder<'a>(&'a self, dir: &'a str) -> BoxFuture<'a, Result<(), Error>>;
}

/// The optional part of a harness whose server mirrors a session's name.
pub trait Renamer: Send + Sync {
    fn rename<'a>(&'a self, session: &'a str, label: &'a str) -> BoxFuture<'a, ()>;
}

/// What a plan decided for a launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planned {
    pub lifetime: Lifetime,
    /// What the launch records as its session's conversation before it runs, so the harness's first report of it is never
    /// a move.
    pub conversation: LaunchConversation,
}

/// A launch's conversation as its plan knows it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LaunchConversation {
    /// The session's stored conversation stays as it is.
    #[default]
    Unchanged,
    /// The launch's conversation is not known yet and is not the stored one.
    Cleared,
    Is(String),
}

impl LaunchConversation {
    pub fn is(id: impl Into<String>) -> LaunchConversation {
        match id.into() {
            id if id.is_empty() => LaunchConversation::Unchanged,
            id => LaunchConversation::Is(id),
        }
    }

    /// The conversation to record, empty to clear it, or None when the launch records none.
    pub fn recorded(&self) -> Option<&str> {
        match self {
            LaunchConversation::Unchanged => None,
            LaunchConversation::Cleared => Some(""),
            LaunchConversation::Is(id) => Some(id),
        }
    }
}

/// Why a harness's server may have nothing left to do for a profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Released {
    SessionEnded,
    /// Nothing of the profile comes back, so what the harness keeps for it can go.
    ProfileDeleted,
}

/// A step of the daemon's start at which a harness brings back what it ran before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecoverPoint {
    /// The terminals are back, and sessions are not reconciled yet.
    Processes,
    /// Sessions are reconciled, and their monitors are not started yet.
    Views,
    /// Startup recovery is over.
    Monitors,
}

/// Where a harness keeps its conversations.
pub trait ConversationStore: Send + Sync {
    /// Answers for each conversation whether a resume could pick it up.
    fn check<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        refs: &'a [ConversationRef],
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>>;

    /// Readies a conversation for a resume, and says whether a resume can read it now.
    fn prepare<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, Result<bool, Error>>;

    /// Refuses a conversation that another profile or harness holds open.
    fn admit<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, Result<(), Error>>;

    /// Reads one page of a conversation's events.
    fn page<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        options: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>>;

    /// The conversation's last assistant message, cut to its last characters.
    fn last_reply<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        max: usize,
    ) -> BoxFuture<'a, Result<String, Error>>;

    /// The conversation's recent assistant messages, and whether it has any to read.
    fn window<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, (AssistantWindow, bool)>;

    /// Answers the activity line's reads: the kind is head, modified or events.
    fn activity<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        kind: &'a str,
        cursor: &'a str,
    ) -> BoxFuture<'a, Result<TranscriptActivityResult, Error>>;

    /// The harness version that wrote the conversation, or empty.
    fn version<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, String>;

    /// The conversation's transcript file: its path resolved, else found by its id. Empty when the harness keeps none.
    fn locate<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, String>;

    /// The conversation a transcript file holds, or empty.
    fn id_from_path(&self, path: &str) -> String;
}

/// A conversation's recent assistant messages.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub struct AssistantWindow {
    pub status: SessionMessageWindowStatus,
    #[serde(deserialize_with = "attn_rt::golang::zero_if_null")]
    pub messages: Vec<AssistantMessage>,
    pub report: AssistantWindowReport,
    pub detail: String,
}

/// Proof that a [`DirMissing::Missing`] value came from a [`attn_git::checkout::Verdict`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CheckedMissing(());

/// Whether a conversation's working folder is known to be missing.
///
/// Passing a raw `bool` or constructing [`DirMissing::Missing`] without a verdict fails to compile:
///
/// ```compile_fail,E0308
/// use attn_harness::harness::ConversationRef;
/// let _ = ConversationRef {
///     dir_missing: true,
///     ..ConversationRef::default()
/// };
/// ```
///
/// ```compile_fail,E0308
/// use attn_harness::harness::ConversationRef;
/// let dir_missing = true;
/// let _ = ConversationRef {
///     dir_missing,
///     ..ConversationRef::default()
/// };
/// ```
///
/// ```compile_fail,E0603
/// use attn_harness::harness::{CheckedMissing, DirMissing};
/// let _ = DirMissing::Missing(CheckedMissing(()));
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DirMissing {
    #[default]
    Present,
    Missing(CheckedMissing),
    PendingWorktreeRestore,
}

impl DirMissing {
    #[must_use]
    pub fn from_verdict(verdict: &attn_git::checkout::Verdict) -> Self {
        if verdict.missing() {
            Self::Missing(CheckedMissing(()))
        } else {
            Self::Present
        }
    }

    #[must_use]
    pub fn from_verdict_or_error(verdict: &attn_git::checkout::Verdict) -> Self {
        if verdict.missing() || verdict.error().is_some() {
            Self::Missing(CheckedMissing(()))
        } else {
            Self::Present
        }
    }

    #[must_use]
    pub fn is_missing(self) -> bool {
        !matches!(self, Self::Present)
    }
}

/// Names one conversation of a session.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ConversationRef {
    pub harness: ID,
    pub session: SessionID,
    pub profile: String,
    pub host: String,
    pub dir: String,
    pub dir_missing: DirMissing,
    pub id: String,
    pub path: String,
    pub lifetime: Option<Lifetime>,
}

/// Whether a resume could pick a conversation up, and why not.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Availability {
    pub resumable: bool,
    pub reason: String,
    pub check_failed: bool,
    pub outpost_lost: bool,
    /// The conversation is deleted, so no resume will ever pick it up.
    pub gone: bool,
}

/// An account a harness answers through, as people know it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub logo: Logo,
}

/// The terminal that a session's monitor is anchored on while its conversation runs in the harness's server, by profile.
pub type ServerTerminal = Arc<dyn Fn(&str) -> TerminalID + Send + Sync>;

/// How an adapter runs its harness, constant for a built-in and fixed by the registration for a plugin.
#[derive(Clone, Default)]
pub struct AdapterFacts {
    pub options: Options,
    pub executable: Executable,
    /// The effort of a background call, by the names of attn_foundation::modeltiers, where it is not the harness's own.
    pub tier_efforts: BTreeMap<&'static str, &'static str>,
    pub signals: Signals,
    pub recovery: Recovery,
    /// Whether the harness can list the models it offers.
    pub model_discovery: bool,
    /// Whether attn can read the harness's conversations to write activity lines.
    pub activity: bool,
    /// Whether every launch hands the agent attn's tools while attn serves them, so attn's texts to the agent name
    /// commands as calls. A launch through a harness's server gets the tools only once that server has registered them, so a
    /// server-bound harness leaves it false.
    pub agent_tools: bool,
    /// Whether the harness gives its model the images in a tool's result, so attn's tools answer with pictures.
    pub tool_images: bool,
    /// A launch that names no conversation starts one with the session's own id.
    pub conversation_is_session: bool,
    /// Whether a closed chat can go on later, such as when the agent above writes to it, so attn keeps its log.
    pub goes_on_after_close: bool,
    /// The input that brings the harness's own scrolled view back to its latest output after a client scrolled it with
    /// wheel reports. Empty when it has none, and the client sends as many wheel-downs as it sent wheel-ups.
    pub scroll_to_bottom: String,
    /// None for a harness with no server.
    pub server_terminal: Option<ServerTerminal>,
    /// The terminal of the server that runs each of its chats without a process of its own. None when every chat has one.
    pub shared_chat_server: Option<ServerTerminal>,
    /// The environment variables a server-backed harness sets for its tool callers.
    pub caller: CallerEnv,
}

names! {
    /// Where a session's conversation runs: in its terminal's process, or in a server that outlives the terminal.
    pub enum Lifetime {
        InTerminal = "terminal",
        InServer = "server",
    }
}

/// A lifetime in JSON as Go writes it, whose zero is an empty text.
pub mod named_lifetime {
    use serde::{Deserialize, Deserializer, Serializer};

    use super::Lifetime;

    pub fn serialize<S: Serializer>(of: &Option<Lifetime>, to: S) -> Result<S::Ok, S::Error> {
        to.collect_str(&of.map(|of| of.to_string()).unwrap_or_default())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<Option<Lifetime>, D::Error> {
        let named = String::deserialize(from)?;
        let known = [Lifetime::InTerminal, Lifetime::InServer];
        Ok(known.into_iter().find(|known| known.to_string() == named))
    }
}

/// Who keeps a session whose terminal is lost: attn, from the terminal's last claim, or the harness's server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Recovery {
    #[default]
    ByTerminal,
    ByServer,
}

/// What a harness tells attn about its turns, and how long its terminal's signals stay fresh.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Signals {
    pub turn_starts: TurnStarts,
    pub state_authority: StateAuthority,
    /// How long the terminal's last sign of work counts as working.
    pub heartbeat: Duration,
    /// Holds a settled state while a reviewer in the loop may still answer.
    pub reviewer_dwell: Duration,
    /// The harness reports its tool use, so the agent is not asked to report its pull requests.
    pub reports_tools: bool,
    /// The harness's stops list the background tasks it left running.
    pub reports_background_tasks: bool,
    /// The harness reports each step of a run as it finishes, so a working agent that reports none has stopped moving.
    pub reports_steps: bool,
    /// An automation waits for the harness's first report before it counts as delivered.
    pub confirms_first_turn: bool,
    /// Which of attn's title parsers reads the terminal's titles. None reads no titles.
    pub titles: Option<TitleKind>,
    /// A stop's last assistant message can be read from the harness's transcript.
    pub stops_readable: bool,
    /// attn's classifier judges a stop whose verdict the harness does not state.
    pub stops_classified: bool,
    /// After a daemon restart, the terminal's last waiting or approval claim says nothing.
    pub forgets_recovered_claim: bool,
    /// The harness reports no state, so a launching session counts as working at once.
    pub launches_working: bool,
    /// The SessionStart source with which the harness reports that its terminal moved to a fork of the conversation it
    /// held. Empty when no source means that.
    pub fork_start: String,
}

names! {
    /// One of attn's terminal-title parsers.
    pub enum TitleKind {
        Claude = "claude-titles",
        Codex = "codex-titles",
    }
}

/// Whether the harness announces a turn's start or attn infers it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TurnStarts {
    #[default]
    Inferred,
    Reported,
}

/// Who sets a session's state while its harness runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StateAuthority {
    #[default]
    ByResolver,
    ByHarness,
}

/// How attn finds a harness's program when no setting names one: an environment variable, then a default name. Empty for a
/// harness that resolves its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Executable {
    pub default: String,
    pub env: String,
    pub own: String,
}

/// The folder of what attn downloaded for the harness's adapter of that kind, in the data folder.
pub fn own_programs(data_dir: &str, id: &str, kind: Kind) -> String {
    filepath::join(&[data_dir, "programs", id, kind.as_str()])
}

/// Where the program that attn downloaded for the harness's adapter of that kind runs from.
pub fn own_program(data_dir: &str, id: &str, kind: Kind, executable: &Executable) -> String {
    filepath::join(&[&own_programs(data_dir, id, kind), &executable.own])
}

/// The launch options a harness takes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub resume: bool,
    pub yolo: bool,
    pub auto_approve: bool,
    pub auto_approve_unreviewed: bool,
    pub automation_executable: bool,
    pub initial_prompt: bool,
    pub launch_instructions: bool,
    pub model_pin: bool,
    pub effort_pin: bool,
    /// Each model has efforts of its own, so attn picks none for a launch that names no model.
    pub model_efforts: bool,
    pub context_cap: bool,
    pub picker: bool,
    /// A launch can name a second model the agent consults.
    pub advisor: bool,
}

/// The launch options a caller asks of a harness.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Request {
    pub initial_prompt: bool,
    pub model: bool,
    pub effort: bool,
    pub yolo: bool,
    pub auto_approve: bool,
    pub automation_executable: bool,
    pub context_cap: bool,
    pub advisor: bool,
}

impl Harness {
    /// Refuses the first option asked that the harness's adapter of those facts does not take.
    pub fn accept(&self, facts: &AdapterFacts, asked: &Request) -> Result<(), Error> {
        let taken = &facts.options;
        let options = [
            (
                asked.initial_prompt,
                taken.initial_prompt,
                "does not support initial prompts",
            ),
            (asked.model, taken.model_pin, "does not support model pins"),
            (
                asked.effort,
                taken.effort_pin,
                "does not support effort pins",
            ),
            (asked.yolo, taken.yolo, "does not support yolo launches"),
            (
                asked.auto_approve,
                taken.auto_approve || taken.auto_approve_unreviewed,
                "does not support automation automatic approval",
            ),
            (
                asked.context_cap,
                taken.context_cap,
                "takes no context-window cap",
            ),
            (asked.advisor, taken.advisor, "takes no advisor model"),
        ];
        let mut refused = options.iter().filter(|(asked, taken, _)| *asked && !taken);
        if let Some((_, _, refusal)) = refused.next() {
            return Err(format!("agent {} {refusal}", quote(&self.id)).into());
        }
        if asked.automation_executable && !taken.automation_executable {
            let (id, name) = (&self.id, &self.display_name);
            let refusal = format!(
                "launch.executable cannot be set for {id}: every {name} session runs on its profile's shared app server; set {id}_terminal_executable with {{attn settings set {id}_terminal_executable <path>}} instead"
            );
            return Err(RefusedError::new(REFUSAL_INVALID_INPUT, refusal).into());
        }
        Ok(())
    }
}

/// The models a harness offers now, with a sentence on where the list comes from.
#[derive(Clone, Debug, Default)]
pub struct Models {
    pub list: Vec<HarnessModel>,
    pub detail: String,
}

/// Whether the harness can run on this machine now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Installation {
    /// attn cannot tell yet, as while the login environment is captured.
    #[default]
    Unknown,
    Installed,
    Missing,
}

/// Whether the harness can start a session now, and whether attn offers it for new ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Health {
    pub installation: Installation,
    pub offered: bool,
    pub executable: String,
    pub reason: String,
}

/// The models answer of a harness that cannot list its models.
pub fn no_model_discovery() -> Models {
    Models {
        list: Vec::new(),
        detail:
            "This harness does not expose model discovery. Add an exact model or use its default."
                .into(),
    }
}

pub fn no_compaction(id: &str) -> String {
    format!("attn has no way to compact a {id} session; close without --compact")
}
