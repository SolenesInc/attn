use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::future::ready;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::headless::Task;
use attn_foundation::command;
use attn_foundation::launchcontract::ApprovalRoute;
use attn_foundation::machinename::Machine;
use attn_foundation::setting::Setting;
use attn_protocol::{
    ApprovalRule, BackgroundTask, InitialStateMessage, ProfileID, Response, Session,
    TranscriptActivityResult,
};
use attn_rt::files::Fs;
use attn_rt::{CancelCtx, Clock, Lifetime as Life};
use attn_transcript::transcript::{EventPage, PageOptions};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::net::UnixListener;

use super::{
    AssistantWindow, Availability, ConversationRef, Events, Executable, Exited, Health, ID, Kind,
    Lifetime, OneShot, SessionID, TerminalID, Turn,
};
use crate::chat_commands::ModelEfforts;
use crate::{Error, RawJson};

/// The daemon, as an adapter sees it.
///
/// An adapter awaits each call to its end and stops it through its context. The daemon starts, kills and removes a terminal
/// in a task of its Lifetime, so that one which was started is also recorded.
pub trait Host: Send + Sync {
    fn life(&self) -> &Life;

    fn clock(&self) -> &Clock;

    fn logf(&self, line: &str);

    fn events(&self) -> &dyn Events;

    fn sessions(&self) -> &dyn HostSessions;

    fn files(&self) -> &dyn FileConversations;

    fn terminals(&self) -> &dyn HostTerminals;

    fn records(&self) -> &dyn ServerRecords;

    fn notifications(&self) -> &dyn HostNotifications;

    fn profiles(&self) -> &dyn HostProfiles;

    fn approval_rules(&self) -> &dyn HostApprovalRules;

    fn data_dir(&self) -> &str;

    fn daemon_socket(&self) -> &str;

    fn spawn_routing_env(&self) -> Vec<String>;

    fn plugin_mcp_servers(&self) -> Vec<McpServer>;

    fn setting<'a>(&'a self, setting: &'a Setting) -> BoxFuture<'a, String>;

    /// The value of a secret setting, of which `setting` shows only where it is kept.
    fn secret<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        setting: &'a Setting,
    ) -> BoxFuture<'a, Result<String, Error>>;

    fn login_env(&self) -> BoxFuture<'_, Vec<String>>;

    /// None while attn serves its tools to no such caller. So do the next two.
    fn server_tools<'a>(&'a self, subject: &'a str) -> BoxFuture<'a, Option<AgentTools>>;

    fn terminal_tools<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, Option<AgentTools>>;

    fn chat_tools<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Option<AgentTools>>;

    fn executable_health<'a>(
        &'a self,
        id: &'a str,
        kind: Kind,
        executable: &'a Executable,
        offered: bool,
    ) -> BoxFuture<'a, Health>;

    fn executable<'a>(
        &'a self,
        id: &'a str,
        kind: Kind,
        executable: &'a Executable,
        configured: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>>;

    /// Forgets the models of one kind of the harness, or of every kind.
    fn invalidate_models<'a>(
        &'a self,
        id: &'a str,
        kind: Option<Kind>,
        profile: &'a str,
    ) -> BoxFuture<'a, ()>;

    /// The name under which a harness last listed the model to the chat's profile, or else the id.
    fn chat_model_name<'a>(
        &'a self,
        _chat: &'a str,
        _harness: &'a str,
        id: &'a str,
    ) -> BoxFuture<'a, String> {
        Box::pin(ready(id.into()))
    }

    /// The effort levels a harness last listed for the model (or its default when `id` is empty) in `profile`.
    fn chat_model_efforts(&self, _profile: &str, _harness: &str, _id: &str) -> ModelEfforts {
        ModelEfforts::Unknown
    }

    fn machines(&self) -> BoxFuture<'_, Result<Vec<Machine>, Error>>;

    /// Sends a command, as the JSON of its message, to the machine that the message places it on.
    fn call_machine<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        message: Value,
    ) -> BoxFuture<'a, Result<Response, Error>>;

    /// Runs a command in a shell tile, and says whether it ran.
    fn run_in_shell_tile<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        tile: ShellTile<'a>,
        command: &'a str,
    ) -> BoxFuture<'a, ShellRun>;

    fn listen_agent_socket<'a>(
        &'a self,
        path: &'a str,
    ) -> BoxFuture<'a, Result<UnixListener, Error>>;

    /// Gives what the program wrote to its output and its errors.
    fn run_binary<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        binary: &'a str,
        args: &'a [&'a str],
        environment: &'a [String],
    ) -> BoxFuture<'a, BinaryRun>;

    fn headless<'a>(
        &'a self,
        task: Task,
        id: &'a str,
        session: &'a str,
    ) -> BoxFuture<'a, Result<Arc<dyn OneShot>, Error>>;

    /// Gives what puts the job in the queue now.
    fn register_cron(
        &self,
        kind: &str,
        interval: Duration,
        run_on_start: bool,
        job: CronJob,
    ) -> EnqueueNow;

    fn register_client_command(
        &self,
        command: &str,
        blocks_during_recovery: bool,
        handler: ClientCommand,
    );

    fn register_socket_command(&self, command: &str, handler: SocketCommand);

    fn register_catalog_command(&self, name: &str, handler: command::Handler);

    /// Gives what tells the apps of some profiles, or of all, that the snapshot changed.
    fn register_profile_snapshot(&self, snapshot: ProfileSnapshot) -> SnapshotChanged;
}

pub type CronJob = Arc<dyn Fn(CancelCtx) -> attn_rt::BoxFuture<Result<(), Error>> + Send + Sync>;

pub type EnqueueNow = Arc<dyn Fn() -> attn_rt::BoxFuture<()> + Send + Sync>;

/// From the client's profile and the message's JSON to the JSON of the reply, if there is one.
pub type ClientCommand =
    Arc<dyn Fn(String, RawJson) -> attn_rt::BoxFuture<Option<RawJson>> + Send + Sync>;

/// From the message's JSON, with the caller's profile in it, to the answer.
pub type SocketCommand =
    Arc<dyn Fn(CancelCtx, RawJson) -> attn_rt::BoxFuture<Response> + Send + Sync>;

/// With no profile it is told to all.
pub type SnapshotChanged = Arc<dyn Fn(Vec<String>) -> attn_rt::BoxFuture<()> + Send + Sync>;

/// A part of the state that each app has of its profile.
#[derive(Clone)]
pub struct ProfileSnapshot {
    pub fact: String,
    pub snapshot: String,
    /// Fills its part of the first message that an app gets of its profile.
    pub initial: Arc<
        dyn Fn(String, InitialStateMessage) -> attn_rt::BoxFuture<InitialStateMessage>
            + Send
            + Sync,
    >,
    /// The JSON of the message that says how the part is now.
    pub changed: Arc<dyn Fn(String) -> attn_rt::BoxFuture<RawJson> + Send + Sync>,
}

/// Where a shell tile opens. The host is empty for this machine.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShellTile<'a> {
    pub host: &'a str,
    pub profile: &'a str,
    pub desktop: &'a str,
    pub label: &'a str,
}

/// Whether the command ran in the tile, and how that went.
#[derive(Debug)]
pub struct ShellRun {
    pub ran: bool,
    pub ended: Result<(), Error>,
}

#[derive(Debug)]
pub struct BinaryRun {
    pub output: Vec<u8>,
    pub ended: Result<(), Error>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct AgentTools {
    #[serde(skip)]
    pub url: String,
    #[serde(skip)]
    pub credential: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub instructions: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServer {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

/// How far a chat's agent has been told what others changed in its bot.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BotTold {
    /// The version of the bot's instructions that the agent has, None when attn knows of none.
    pub instructions: Option<i64>,
    /// The entry of the bot chat up to which the agent was told of changed routines, None when attn knows of none.
    pub routine_changes: Option<i64>,
    /// The mark of the list of skills that the agent has, None when attn knows of none.
    pub skills: Option<i64>,
    /// The number of the newest change of the bot's memory that the agent has, None when its conversation has no memory.
    pub memory: Option<i64>,
}

pub trait HostSessions: Send + Sync {
    fn get<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Option<Session>>;

    fn list(&self) -> BoxFuture<'_, Vec<Session>>;

    /// The session that holds the conversation open, or empty.
    fn holder<'a>(&'a self, profile: &'a str, conversation: &'a str) -> BoxFuture<'a, SessionID>;

    fn stored_conversation<'a>(&'a self, id: &'a str) -> BoxFuture<'a, StoredConversation>;

    fn conversation_owner<'a>(
        &'a self,
        session: &'a str,
        conversation: &'a str,
    ) -> BoxFuture<'a, SessionID>;

    fn resolve<'a>(
        &'a self,
        reference: &'a str,
        profile: &'a str,
    ) -> BoxFuture<'a, Result<SessionID, Error>>;

    /// None for a session that attn does not know.
    fn lifetime<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Option<(ID, Kind, Lifetime)>>;

    fn conversation<'a>(&'a self, id: &'a str) -> BoxFuture<'a, String>;

    fn hidden<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool>;

    fn mirror_label<'a>(&'a self, id: &'a str) -> BoxFuture<'a, ()>;

    fn launch_info<'a>(&'a self, id: &'a str, agent: &'a str) -> BoxFuture<'a, SessionLaunchInfo>;

    fn is_bots_own_chat<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool>;

    /// The session's instructions, and their version.
    fn instructions<'a>(
        &'a self,
        id: &'a str,
        agent_tools: bool,
        launch_map: &'a str,
    ) -> BoxFuture<'a, (String, i64)>;

    fn instructions_version<'a>(&'a self, id: &'a str) -> BoxFuture<'a, i64>;

    /// What a prompt says of the changes that others made to the session's bot since told, and what its agent has been told
    /// with them.
    fn bot_notes<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        id: &'a str,
        told: BotTold,
    ) -> BoxFuture<'a, (Vec<String>, BotTold)>;

    fn refuse_start<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<(), Error>>;

    fn reload<'a>(&'a self, id: &'a str, cols: u16, rows: u16) -> BoxFuture<'a, Result<(), Error>>;

    fn launch_unconfirmed<'a>(&'a self, id: &'a str, reason: &'a str) -> BoxFuture<'a, ()>;

    fn ensure_transcript_watcher<'a>(&'a self, id: &'a str, path: &'a str) -> BoxFuture<'a, ()>;

    fn stop_hook_reported<'a>(
        &'a self,
        terminal: &'a str,
        transcript_path: &'a str,
        running: Vec<BackgroundTask>,
        scheduled: i64,
    ) -> BoxFuture<'a, ()>;

    fn finish_usage<'a>(&'a self, id: &'a str) -> BoxFuture<'a, ()>;

    fn remote<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool>;

    fn primary_terminal<'a>(&'a self, id: &'a str) -> BoxFuture<'a, TerminalID>;

    fn showing(&self, terminal: &str) -> Option<SessionID>;

    fn channel_up<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool>;

    fn evidence(&self, id: &str) -> Option<SessionEvidence>;

    fn trace_server_status(&self, id: &str, turn: Turn, at: SystemTime);

    fn begin_launch<'a>(
        &'a self,
        id: &'a str,
        owner: &'a str,
        run: &'a str,
        route: &'a str,
    ) -> BoxFuture<'a, ()>;

    fn restore_run<'a>(&'a self, id: &'a str, run: &'a str) -> BoxFuture<'a, ()>;

    /// The number of the newest turn that the session took of the run.
    fn last_turn<'a>(&'a self, id: &'a str, run: &'a str) -> BoxFuture<'a, u64>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredConversation {
    pub conversation: String,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoShellMarksError {
    pub shell: String,
}

impl fmt::Display for NoShellMarksError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "shell {} gives attn no command marks", self.shell)
    }
}

impl std::error::Error for NoShellMarksError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShellExitError {
    pub code: i32,
}

impl fmt::Display for ShellExitError {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "command exited {}", self.code)
    }
}

impl std::error::Error for ShellExitError {}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionLaunchInfo {
    pub context_cap: i64,
    pub approval_route: Option<ApprovalRoute>,
    /// attn keeps what the agent remembers, so its harness keeps no notes of its own.
    pub attn_remembers: bool,
    pub awareness_dirs: Vec<String>,
    pub unprompted: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SessionEvidence {
    pub turn_open: bool,
    pub tool_open: bool,
    pub compacting: bool,
    pub turn_ended: bool,
    pub terminal_claims_working: bool,
    pub follows_server: bool,
}

pub trait HostTerminals: Send + Sync {
    fn live<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>>;

    fn local_live<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, HashSet<TerminalID>>;

    fn start<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        spec: TerminalSpec,
    ) -> BoxFuture<'a, Result<(), Error>>;

    fn require_startable<'a>(&'a self, ctx: &'a CancelCtx) -> BoxFuture<'a, Result<(), Error>>;

    fn adopt<'a>(&'a self, ctx: &'a CancelCtx, terminal: &'a str) -> BoxFuture<'a, ()>;

    fn owned<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, bool>;

    /// None when the machine's terminals cannot say. A terminal that is not there is an `io::Error`
    /// of the kind NotFound, so that a harness which relaunches it tells the user.
    fn info<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<Option<TerminalInfo>, Error>>;

    fn kill<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        signal: i32,
    ) -> BoxFuture<'a, Result<(), Error>>;

    fn remove<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>>;

    fn remove_exited<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        terminal: &'a str,
        exited: Exited,
    ) -> BoxFuture<'a, Result<(), Error>>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalInfo {
    pub running: bool,
    pub pid: i32,
    pub cols: u16,
    pub rows: u16,
    pub executable: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalSpec {
    pub id: TerminalID,
    pub agent: String,
    pub label: String,
    pub dir: String,
    pub executable: String,
    pub argv: Vec<String>,
    pub env: Vec<String>,
}

pub trait HostNotifications: Send + Sync {
    fn list(&self) -> BoxFuture<'_, Result<Vec<Notification>, Error>>;

    fn ensure(&self, notification: Notification) -> BoxFuture<'_, Result<(), Error>>;

    fn resolve<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<(), Error>>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notification {
    pub id: String,
    pub kind: String,
    pub severity: String,
    pub title: String,
    pub body: String,
    pub trigger: String,
    pub impact: String,
    pub actions: Vec<NotificationAction>,
    pub source_kind: String,
    pub source_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NotificationAction {
    pub kind: String,
    pub label: String,
}

pub trait HostApprovalRules: Send + Sync {
    fn in_scope<'a>(&'a self, session: &'a str) -> BoxFuture<'a, Result<Vec<ApprovalRule>, Error>>;

    fn keep<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        scope: &'a str,
        tool: &'a str,
        patterns: &'a [String],
    ) -> BoxFuture<'a, Result<Vec<ApprovalRule>, Error>>;
}

pub trait HostProfiles: Send + Sync {
    fn list(&self) -> BoxFuture<'_, Result<Vec<String>, Error>>;

    fn resolve<'a>(
        &'a self,
        caller: &'a str,
        requested: &'a attn_protocol::ProfileRef,
    ) -> BoxFuture<'a, Result<NamedProfile, Error>>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NamedProfile {
    pub id: ProfileID,
    pub name: String,
}

pub trait ServerRecords: Send + Sync {
    fn terminal_views<'a>(
        &'a self,
        kind: &'a str,
    ) -> BoxFuture<'a, Result<Vec<TerminalView>, Error>>;

    fn save_terminal_view(&self, view: TerminalView) -> BoxFuture<'_, Result<(), Error>>;

    fn delete_terminal_view<'a>(&'a self, terminal: &'a str) -> BoxFuture<'a, Result<(), Error>>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TerminalView {
    pub terminal: TerminalID,
    pub kind: String,
    pub profile: String,
}

/// Whether a harness can resume the conversation with that id.
pub type Resumable = Arc<dyn Fn(&Fs, &str) -> bool + Send + Sync>;

/// The conversations of a harness that keeps them in transcript files.
pub trait FileConversations: Send + Sync {
    fn page<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        options: PageOptions<'a>,
    ) -> BoxFuture<'a, Result<EventPage, Error>>;

    fn last_reply<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        max: usize,
    ) -> BoxFuture<'a, Result<String, Error>>;

    fn window<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
    ) -> BoxFuture<'a, (AssistantWindow, bool)>;

    fn activity<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        conversation: &'a ConversationRef,
        kind: &'a str,
        cursor: &'a str,
    ) -> BoxFuture<'a, Result<TranscriptActivityResult, Error>>;

    fn path<'a>(&'a self, conversation: &'a ConversationRef) -> BoxFuture<'a, String>;

    fn check<'a>(
        &'a self,
        refs: &'a [ConversationRef],
        resumable: Resumable,
    ) -> BoxFuture<'a, HashMap<ConversationRef, Availability>>;

    fn ready<'a>(
        &'a self,
        conversation: &'a ConversationRef,
        resumable: Resumable,
    ) -> BoxFuture<'a, bool>;
}
