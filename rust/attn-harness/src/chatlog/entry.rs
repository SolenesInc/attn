use std::sync::Arc;

use attn_protocol::{ApprovalRule, ChatFrom, ChatPicture, ChatSlashCommandKind};
use attn_rt::gojson::{self, is_default, write_float};
use attn_rt::golang::quote;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::{BranchStart, CallInput, Failure, FailureKind, Point};
use crate::names::{names, stored_names};
use crate::{Error, RawJson, harness};

names! {
    pub enum Kind {
        User = "user",
        Assistant = "assistant",
        Reasoning = "reasoning",
        Call = "call",
        Notice = "notice",
        End = "end",
        Card = "card",
        Attn = "attn",
    }
}

#[derive(Clone, Debug)]
pub enum Data {
    User(User),
    Assistant(Assistant),
    Reasoning(Reasoning),
    Call(Box<Call>),
    Notice(Notice),
    End(End),
    Card(Card),
    Attn(Attn),
}

pub(super) const RUN_KINDS: [Kind; 5] = [
    Kind::User,
    Kind::Attn,
    Kind::Assistant,
    Kind::Reasoning,
    Kind::Call,
];

impl Data {
    pub fn kind(&self) -> Kind {
        match self {
            Data::User(_) => Kind::User,
            Data::Assistant(_) => Kind::Assistant,
            Data::Reasoning(_) => Kind::Reasoning,
            Data::Call(_) => Kind::Call,
            Data::Notice(_) => Kind::Notice,
            Data::End(_) => Kind::End,
            Data::Card(_) => Kind::Card,
            Data::Attn(_) => Kind::Attn,
        }
    }

    pub fn in_run(&self) -> bool {
        RUN_KINDS.contains(&self.kind())
    }

    /// Holds for words that the agent took back, as when it starts an answer again after its model's service failed. An
    /// entry cannot go, so it stays with no words.
    pub fn is_taken_back(&self) -> bool {
        match self {
            Data::Assistant(said) => said.text.is_empty(),
            Data::Reasoning(thought) => thought.text.is_empty(),
            _ => false,
        }
    }

    pub(super) fn text(&self) -> serde_json::Result<String> {
        use attn_rt::golang::json;
        match self {
            Data::User(data) => json(data),
            Data::Assistant(data) => json(data),
            Data::Reasoning(data) => json(data),
            Data::Call(data) => json(data),
            Data::Notice(data) => json(data),
            Data::End(data) => json(data),
            Data::Card(data) => json(data),
            Data::Attn(data) => json(data),
        }
    }

    pub(super) fn decode(kind: &str, raw: &[u8]) -> Result<Data, Error> {
        use crate::Named;
        fn read<T: DeserializeOwned>(raw: &[u8], as_data: fn(T) -> Data) -> Result<Data, Error> {
            Ok(as_data(gojson::parse(raw)?))
        }
        let Some(kind) = Kind::read(kind) else {
            return Err(format!("unknown entry kind {}", quote(kind)).into());
        };
        match kind {
            Kind::User => read(raw, Data::User),
            Kind::Assistant => read(raw, Data::Assistant),
            Kind::Reasoning => read(raw, Data::Reasoning),
            Kind::Call => read(raw, Data::Call),
            Kind::Notice => read(raw, Data::Notice),
            Kind::End => read(raw, Data::End),
            Kind::Card => read(raw, Data::Card),
            Kind::Attn => read(raw, Data::Attn),
        }
    }

    /// The text that grows while the agent speaks or a call runs.
    pub(super) fn grows(&mut self) -> Option<&mut String> {
        match self {
            Data::Assistant(said) => Some(&mut said.text),
            Data::Reasoning(thought) => Some(&mut thought.text),
            Data::Call(call) => Some(&mut call.output.text),
            _ => None,
        }
    }

    /// False for an entry that has no text to append to.
    pub(super) fn append(&mut self, text: &str) -> bool {
        self.grows().map(|held| held.push_str(text)).is_some()
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub seq: i64,
    pub id: String,
    pub changed: i64,
    pub data: Arc<Data>,
    pub point: Point,
    /// How the message began that a go-back replaced, for the entry of the go-back.
    pub replaced: String,
    /// For a message of the user, every message that follows the same place, this one among them, when there are others.
    pub versions: Vec<i64>,
}

/// Starts the ids of a message that the bot sent while no run was open, and of the end that makes it a run of its own.
pub(super) const SENT_ALONE: &str = "sent-alone/";

pub fn sent_alone_end(key: &str) -> String {
    format!("{SENT_ALONE}{key}/end")
}

impl Entry {
    /// Holds for the entries of a message that the bot sent while no run was open. They tell nothing of the agent's runs.
    pub fn is_sent_alone(&self) -> bool {
        self.id.starts_with(SENT_ALONE)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Author {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct User {
    pub input: String,
    pub author: Author,
    pub text: String,
    #[serde(skip_serializing_if = "is_default")]
    pub ask: String,
    /// What a person wrote, when the agent read more than that as text.
    #[serde(skip_serializing_if = "is_default")]
    pub shown: String,
    pub at: i64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<ChatPicture>,
    #[serde(skip_serializing_if = "is_default")]
    pub branch: Option<BranchStart>,
}

/// What attn handed the agent, which no person wrote.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Attn {
    pub input: String,
    pub from: ChatFrom,
    pub text: String,
    /// The person reads the words of the run that this starts once the run has ended, because the agent may hide them.
    #[serde(skip_serializing_if = "is_default")]
    pub held: bool,
    pub at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Assistant {
    pub text: String,
    /// The bot sent it with a tool that messages the person.
    #[serde(skip_serializing_if = "is_default")]
    pub sent: bool,
    pub at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reasoning {
    pub text: String,
    pub at: i64,
}

stored_names! {
    pub struct ToolKind {
        READ = "read",
        EDIT = "edit",
        EXECUTE = "execute",
        SEARCH = "search",
        FETCH = "fetch",
        AGENT = "agent",
        PLAN = "plan",
        OTHER = "other",
    }

    pub struct CallStatus {
        RUNNING = "running",
        DONE = "done",
        FAILED = "failed",
        INTERRUPTED = "interrupted",
    }

    pub struct ApprovalState {
        WAITING = "waiting",
        ALLOWED = "allowed",
        REFUSED = "refused",
        CANCELLED = "cancelled",
    }

    pub struct ApprovalChoice {
        NOW = "now",
        SESSION = "session",
        ALWAYS = "always",
        REFUSE = "refuse",
        CANCELLED = "cancelled",
    }

    pub struct NoticeEvent {
        INTERRUPTED = "interrupted",
        CONTINUED = "continued",
        MODEL = "model",
        COMPACTED = "compacted",
        RESET = "reset",
        BACKGROUND = "background",
        INFO = "info",
        COMPACTING = "compacting",
        COMPACTION_FAILED = "compaction_failed",
        INSTRUCTIONS = "instructions",
        COMMANDS = "commands",
        /// The agent hid the words of its open run from the person.
        HIDDEN = "hidden",
        /// A routine's run reported the text to its bot.
        REPORTED = "reported",
        /// The turns after an earlier message left the chat here.
        WENT_BACK = "went_back",
    }

    pub struct CompactTrigger {
        IDLE = "idle",
        FULL = "full",
        REQUEST = "request",
        RETURN = "return",
    }

    pub struct Outcome {
        ANSWERED = "answered",
        INTERRUPTED = "interrupted",
        FAILED = "failed",
        /// The agent's process was gone before the run ended. The end's calls are those that had started and not returned.
        CUT_SHORT = "cut_short",
        /// The agent answered attn's input with nothing for the person to read. Only a commit gives it, in place of ANSWERED.
        NO_REPLY = "no_reply",
    }
}

impl Outcome {
    /// Whether the agent ended the run by itself, with or without something to show.
    pub fn completed(&self) -> bool {
        *self == Outcome::ANSWERED || *self == Outcome::NO_REPLY
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Call {
    pub tool: ToolKind,
    pub name: String,
    #[serde(skip_serializing_if = "is_default")]
    pub server: String,
    #[serde(skip_serializing_if = "is_default")]
    pub title: String,
    #[serde(skip_serializing_if = "is_default")]
    pub subject: String,
    #[serde(skip_serializing_if = "is_default")]
    pub paths: Vec<String>,
    pub status: CallStatus,
    #[serde(skip_serializing_if = "is_default")]
    pub input: CallInput,
    #[serde(skip_serializing_if = "is_default")]
    pub diff: Option<Diff>,
    pub output: Output,
    pub started: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub ended: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub task: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
    /// The id of the call entry whose subagent or program made this call.
    #[serde(skip_serializing_if = "is_default")]
    pub parent: String,
}

impl Call {
    /// Whether the call waits on the person's answer.
    pub fn waits(&self) -> bool {
        let approval = self.approval.as_ref();
        approval.is_some_and(|approval| approval.state == ApprovalState::WAITING)
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Approval {
    pub state: ApprovalState,
    #[serde(skip_serializing_if = "is_default")]
    pub tool: String,
    /// Go keeps an empty list in it as null, and so do the choices.
    #[serde(skip_serializing_if = "is_default")]
    pub commands: Vec<Option<Vec<String>>>,
    #[serde(skip_serializing_if = "is_default")]
    pub choices: Vec<Option<Vec<i64>>>,
    #[serde(skip_serializing_if = "is_default")]
    pub pick: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub choice: ApprovalChoice,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<ApprovalRule>,
    #[serde(skip_serializing_if = "is_default")]
    pub words: String,
    #[serde(skip_serializing_if = "is_default")]
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Diff {
    pub added: i64,
    pub removed: i64,
    pub patch: String,
    #[serde(skip_serializing_if = "is_default")]
    pub truncated: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Output {
    pub text: String,
    #[serde(skip_serializing_if = "is_default")]
    pub truncated: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub first_line: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Compaction {
    pub trigger: CompactTrigger,
    #[serde(skip_serializing_if = "is_default")]
    pub before: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub after: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub message: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlashCommand {
    pub name: String,
    /// Empty when the harness does not say.
    #[serde(skip_serializing_if = "is_default")]
    pub kind: ChatSlashCommandKind,
    #[serde(skip_serializing_if = "is_default")]
    pub description: String,
    #[serde(skip_serializing_if = "is_default")]
    pub hint: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SlashCommands {
    #[serde(skip_serializing_if = "is_default")]
    pub harness: String,
    #[serde(skip_serializing_if = "is_default")]
    pub items: Vec<SlashCommand>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Notice {
    pub event: NoticeEvent,
    #[serde(skip_serializing_if = "is_default")]
    pub author: Option<Author>,
    pub text: String,
    #[serde(skip_serializing_if = "is_default")]
    pub request_id: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub withdrawn: Vec<Withdrawn>,
    #[serde(skip_serializing_if = "is_default")]
    pub model: Option<Model>,
    #[serde(skip_serializing_if = "is_default")]
    pub compaction: Option<Compaction>,
    #[serde(skip_serializing_if = "is_default")]
    pub instructions: Option<i64>,
    #[serde(skip_serializing_if = "is_default")]
    pub commands: Option<SlashCommands>,
    /// attn's input started the run that the person continued.
    #[serde(skip_serializing_if = "is_default")]
    pub by_attn: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub went_back: Option<WentBack>,
    /// The agent tells only of its own work in it, so a bot's own chat leaves it out.
    #[serde(skip_serializing_if = "is_default")]
    pub own_work: bool,
    pub at: i64,
}

/// What a go-back set aside.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WentBack {
    /// How many of the user's messages left.
    pub turns: i64,
    /// What the agent that goes on from here is told about the turns that left.
    #[serde(skip_serializing_if = "is_default")]
    pub note: String,
    /// The same for the side that is away, which a swap puts back.
    #[serde(skip_serializing_if = "is_default")]
    pub note_aside: String,
    /// The harness that can bring them back, empty when none can.
    #[serde(skip_serializing_if = "is_default")]
    pub kept_by: harness::ID,
    #[serde(skip_serializing_if = "is_default")]
    pub files: Option<MovedFiles>,
    /// What the agent that goes on from here is told of the files that the turns which left had changed.
    #[serde(skip_serializing_if = "is_default")]
    pub told_files: String,
}

/// The files that moved as the chat went back or its turns returned.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MovedFiles {
    /// The git ref that holds the files of the turns that are away.
    pub aside: String,
    pub changed: i64,
}

impl Notice {
    pub fn compacting(&self) -> bool {
        self.event == NoticeEvent::COMPACTING && self.compaction.is_some()
    }

    /// Whether it tells only of the agent's own work, and of nothing a person asked for.
    pub(crate) fn is_work(&self) -> bool {
        let asked = |compaction: &Compaction| compaction.trigger == CompactTrigger::REQUEST;
        let of_work = [
            NoticeEvent::BACKGROUND,
            NoticeEvent::COMPACTING,
            NoticeEvent::COMPACTED,
            NoticeEvent::COMPACTION_FAILED,
        ];
        self.own_work
            || of_work.contains(&self.event) && !self.compaction.as_ref().is_some_and(asked)
    }

    pub fn quiet(&self) -> bool {
        let settles = self.model.is_some()
            || self.instructions.is_some()
            || self.event == NoticeEvent::COMMANDS;
        self.event == NoticeEvent::HIDDEN
            || self.event == NoticeEvent::REPORTED
            || settles && self.author.is_none() && self.text.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Model {
    pub harness: String,
    pub id: String,
    #[serde(skip_serializing_if = "is_default")]
    pub effort: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Withdrawn {
    pub input: String,
    pub author: Author,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<ChatPicture>,
}

/// How a run ended. One that failed or was cut short has its failure.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct End {
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "is_default")]
    pub stop_reason: String,
    #[serde(skip_serializing_if = "is_default")]
    pub failure: Option<Failure>,
    #[serde(skip_serializing_if = "is_default")]
    pub not_started: bool,
    #[serde(skip_serializing_if = "is_default")]
    pub calls: Vec<String>,
    #[serde(skip_serializing_if = "is_default")]
    pub usage: Option<Usage>,
    #[serde(skip_serializing_if = "is_default")]
    pub cost: Option<Cost>,
    #[serde(skip_serializing_if = "is_default")]
    pub context: Option<Context>,
    #[serde(skip_serializing_if = "is_default")]
    pub cache_expires_at: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub model: String,
    #[serde(skip_serializing_if = "is_default")]
    pub harness: String,
    pub at: i64,
}

impl End {
    pub fn failed(failure: Failure) -> End {
        End {
            outcome: Outcome::FAILED,
            failure: Some(failure),
            ..End::default()
        }
    }

    /// The end of a run whose agent was gone, with the calls that had not returned.
    pub fn cut_short(details: impl Into<String>, calls: Vec<String>) -> End {
        End {
            outcome: Outcome::CUT_SHORT,
            calls,
            ..End::failed(Failure::new(FailureKind::AgentExited, details))
        }
    }

    pub fn kind(&self) -> Option<FailureKind> {
        self.failure.as_ref().map(|failure| failure.kind)
    }

    /// Why it failed. Empty when it did not.
    pub fn said(&self) -> &str {
        self.failure.as_ref().map_or("", Failure::said)
    }

    /// Why it failed, as a sentence that stands without the run it ended.
    pub fn why(&self) -> String {
        if self.not_started {
            return format!("attn could not start the agent: {}", self.said());
        }
        match &self.failure {
            Some(failure) if failure.kind == FailureKind::AttnFailed => failure.explained(),
            _ => self.said().into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Usage {
    pub input: i64,
    pub output: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub cached_read: i64,
    #[serde(skip_serializing_if = "is_default")]
    pub cached_write: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cost {
    #[serde(serialize_with = "write_float")]
    pub amount: f64,
    pub currency: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    pub module: String,
    pub screen: String,
    #[serde(skip_serializing_if = "is_default")]
    pub subject: RawJson,
    pub text: String,
    #[serde(skip_serializing_if = "is_default")]
    pub run: String,
    pub at: i64,
    /// The chat's agent put it there to show the user something. Any other card is a record that attn keeps.
    #[serde(skip_serializing_if = "is_default")]
    pub by_agent: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Context {
    pub used: i64,
    pub size: i64,
}
