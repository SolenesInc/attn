use std::time::{Duration, SystemTime};

use attn_protocol::{BackgroundTask, ChatUnreadMessage, InboxRingRecord, PeerTurn};
use attn_rt::CancelCtx;
use attn_transcript::sessioncost::{Observation, Usage};
use attn_transcript::transcript::EventPage;
use futures_util::future::BoxFuture;

use super::{Choice, PickTurn, Reach, SessionID, TerminalID, TurnUse};
use crate::Error;
use crate::chatlog::FailureKind;

/// Reads what the user and the agent said, forward from a cursor.
pub trait SaidPages: Send + Sync {
    fn page<'a>(&'a self, cursor: &'a str) -> BoxFuture<'a, Result<EventPage, Error>>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Turn {
    /// A report that cannot tell, such as one whose harness went quiet.
    #[default]
    Unknown,
    /// A turn that started, or went on after an approval or a question.
    Running,
    /// Waits on the user's approval.
    Approval,
    /// Waits on the user's answer, asked during the turn or as it ended.
    Question,
    /// Leaves the agent at its prompt.
    Ended,
    /// The harness says its prompt has waited a while for the user.
    PromptIdle,
    /// The turn stopped before it finished.
    Aborted,
    /// The turn ended in an error.
    Failed,
}

#[derive(Clone, Debug, Default)]
pub struct TurnEvent {
    pub turn: Turn,
    pub epoch: String,
    pub seq: u64,
    pub restated: bool,
    pub inferred: bool,
    pub status: bool,
    pub detail: String,
    pub stop: Option<Stop>,
    pub said: Option<String>,
    /// The run ended with nothing for the person to read.
    pub silent: bool,
    /// The agent rests well, and nobody but agents, programs and attn wrote to it since its run before this one.
    pub unprompted: bool,
    /// Why the run failed.
    pub failure: Option<FailureKind>,
}

#[derive(Clone, Debug, Default)]
pub struct Stop {
    pub left: Option<Left>,
    pub yielded: bool,
    pub classifies: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Left {
    pub running: Vec<BackgroundTask>,
    pub pending_cron: bool,
}

/// Who a report is from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reporter {
    Session(SessionID),
    Terminal(TerminalID),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    pub text: String,
    pub live: bool,
    pub history: bool,
    pub titles: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ToolUse {
    pub edited_files: Vec<String>,
    pub pull_requests: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Move {
    pub conversation: String,
    pub path: String,
    pub run: String,
    pub server_confirmed: bool,
    pub forked: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StartedConversation {
    pub parent: SessionID,
    pub conversation: String,
    pub title: String,
    pub reopen: bool,
}

/// Waits until the daemon has done what a report asked for.
pub type Receipt = Box<dyn FnOnce(CancelCtx) -> attn_rt::BoxFuture<Result<(), Error>> + Send>;

/// What a harness reports. The daemon has taken a report once its future is done, so an adapter that awaits its reports in
/// order has them applied in order.
pub trait Events: Send + Sync {
    fn turn<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        event: TurnEvent,
    ) -> BoxFuture<'a, ()>;

    fn compacting<'a>(
        &'a self,
        from: &'a Reporter,
        active: bool,
        trigger: &'a str,
    ) -> BoxFuture<'a, ()>;

    fn prompt<'a>(
        &'a self,
        from: &'a Reporter,
        at: SystemTime,
        prompt: Prompt,
    ) -> BoxFuture<'a, ()>;

    fn tool<'a>(&'a self, session: &'a str, used: ToolUse) -> BoxFuture<'a, Result<(), Error>>;

    fn usage<'a>(
        &'a self,
        session: &'a str,
        source: &'a str,
        root: bool,
        observations: Vec<Observation>,
    ) -> BoxFuture<'a, ()>;

    fn said<'a>(&'a self, session: &'a str, text: &'a str) -> BoxFuture<'a, ()>;

    fn replied<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()>;

    /// The chat's log has a new message of the user.
    fn logged(&self, _session: &str) {}

    /// The chat ended, and nothing more comes into its log. False when the log must stay, because not all of it was read.
    fn log_ended<'a>(&'a self, _session: &'a str, _log: &'a dyn SaidPages) -> BoxFuture<'a, bool> {
        Box::pin(std::future::ready(true))
    }

    fn named<'a>(&'a self, session: &'a str, title: &'a str) -> BoxFuture<'a, ()>;

    /// Reports the chat's standing pick failure (switch_failed / mode_failed), or None once cleared.
    fn pick_failure<'a>(
        &'a self,
        _session: &'a str,
        _failure: Option<FailureKind>,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    fn moved<'a>(&'a self, from: &'a Reporter, to: Move) -> BoxFuture<'a, Option<Receipt>>;

    fn started(&self, started: StartedConversation) -> BoxFuture<'_, Option<Receipt>>;

    /// The harness ended the agent of a session that it had started itself, so the session closes, and no other with it.
    fn ended<'a>(&'a self, _session: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    fn compaction<'a>(&'a self, session: &'a str, compaction: Compaction) -> BoxFuture<'a, ()>;

    fn model_called<'a>(
        &'a self,
        session: &'a str,
        at: SystemTime,
        call: ModelCall,
    ) -> BoxFuture<'a, ()>;

    fn returned<'a>(
        &'a self,
        session: &'a str,
        id: &'a str,
        text: &'a str,
        turn: TurnUse,
    ) -> BoxFuture<'a, ()>;

    /// Calls back once the ring is settled for good.
    fn settled<'a>(
        &'a self,
        delivery: &'a str,
        ring: InboxRingRecord,
        placed: bool,
        taken_as: Option<PeerTurn>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()>;

    /// Gives the person the words that no agent of the chat read, the oldest first. Calls back once they have them, and drops
    /// the call when they could not get them.
    fn unread<'a>(
        &'a self,
        session: &'a str,
        messages: Vec<ChatUnreadMessage>,
        done: Box<dyn FnOnce() + Send>,
    ) -> BoxFuture<'a, ()>;

    fn reach<'a>(&'a self, session: &'a str, reach: Reach) -> BoxFuture<'a, ()>;

    fn reloaded<'a>(&'a self, session: &'a str) -> BoxFuture<'a, ()>;

    /// Waits for the turn to say what the chat runs on, behind who asked before.
    fn pick_turn<'a>(&'a self, session: &'a str) -> BoxFuture<'a, PickTurn>;

    /// A harness set the chat aside for another. Returns once that one has it.
    fn left<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        to: Choice,
    ) -> BoxFuture<'a, Result<(), Error>>;

    /// A switch failed after another harness already owns the session; that harness takes it on.
    fn switch_failed<'a>(&'a self, _session: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelCall {
    pub provider: String,
    pub model: String,
    pub attempt: i64,
    pub answered: bool,
    pub took: Duration,
    pub first_token: Option<Duration>,
    pub usage: Usage,
    pub list_cost: Option<f64>,
    pub cost: Option<f64>,
    pub payer: Option<&'static str>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CompactionResult {
    #[default]
    Compacted,
    Failed,
    /// The compact met a running turn. attn places it again at the turn's end.
    Busy,
    /// The turn a busy compact met has ended, so attn places the compact again now.
    Ready,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Compaction {
    pub input: String,
    pub result: CompactionResult,
    pub reason: String,
    pub turn_unknown: bool,
}
