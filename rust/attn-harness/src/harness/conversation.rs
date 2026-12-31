use std::time::{Duration, SystemTime};

use attn_protocol::{ChatFrom, InboxRingRecord, SessionPlacePicture};
use attn_rt::CancelCtx;
use futures_util::future::{BoxFuture, ready};

use super::{ID, Kind, LaunchConversation, LaunchRequest, Lifetime, SessionID, TerminalID};
use crate::Error;
use crate::chatlog::Failure;
use crate::error::errors;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Voice {
    /// attn's own: agent mail, heartbeats, nudges, maintenance.
    #[default]
    Attn,
    /// The user's words: annotations, prompts the user sends, user input items (Quick Captures, ask answers,
    /// authorizations, surface answers) and peer messages sent --as-user.
    User,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionFacts {
    pub session: SessionID,
    pub harness: ID,
    pub kind: Kind,
    pub profile: String,
    pub lifetime: Option<Lifetime>,
    pub terminal: TerminalID,

    pub conversation: String,
    pub path: String,
    pub run: String,
    pub run_owner: String,
    pub route: String,
}

impl SessionFacts {
    pub fn new(session: impl Into<SessionID>, harness: impl Into<ID>, kind: Kind) -> SessionFacts {
        SessionFacts {
            session: session.into(),
            harness: harness.into(),
            kind,
            profile: String::new(),
            lifetime: None,
            terminal: TerminalID::default(),
            conversation: String::new(),
            path: String::new(),
            run: String::new(),
            run_owner: String::new(),
            route: String::new(),
        }
    }
}

pub trait Conversation: Send + Sync {
    fn deliver<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody>;

    fn compact<'a>(&'a self, ctx: &'a CancelCtx, input: Input) -> BoxFuture<'a, Custody>;

    fn can_compact(&self) -> BoxFuture<'_, Result<(), Error>>;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnUse {
    /// Waits for the running turn to end: the harness's normal delivery.
    #[default]
    Queue,
    /// Joins the running turn at its next step without stopping it.
    Steer,
    /// Stops the running turn now and starts the next one with the input.
    Interrupt,
}

/// Where a chat goes on from with an input.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GoOnFrom {
    pub place: i64,
    /// What the person's client calls the input.
    pub request_id: String,
    /// What the agent is told about the turns that leave.
    pub note: String,
    /// The files go back too.
    pub restore_files: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Input {
    pub id: String,
    pub request_id: String,
    pub text: String,
    pub pictures: Vec<SessionPlacePicture>,
    pub voice: Voice,
    /// Where attn's own input came from.
    pub from: Option<ChatFrom>,
    /// The version of its bot's instructions up to which the text tells what others changed in them.
    pub bot_instructions: Option<i64>,
    pub ask: String,
    /// What the chat shows of the user's text, when the agent reads more than they wrote.
    pub shown: String,
    /// The person wrote it, and gets it back when no agent of the chat reads it.
    pub comes_back: bool,
    pub ring: Option<InboxRingRecord>,
    pub turn: TurnUse,
    /// The person asked for these words to wait for the running turn's end.
    pub after_turn: bool,
    pub go_on_from: Option<GoOnFrom>,
    pub send_anyway: bool,
    pub pending_approval: bool,
    pub asked_in_turn: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Outcome {
    /// Not taken now, for the reason given.
    #[default]
    Deferred,
    Taken,
    /// Taken, to be typed or returned later.
    Held,
    /// Refused for good, for the reason given.
    Rejected,
    /// The user stopped the session at the time given, and attn's input waits STOP_HOLD from then.
    Stopped,
    /// Not over the harness's channel, so attn types it into the terminal.
    NotMine,
}

/// How long attn's input waits after the user stops a session, unless the user's next prompt comes first. The user chose
/// 5 minutes on 2026-12-05.
pub const STOP_HOLD: Duration = Duration::from_mins(5);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Custody {
    pub outcome: Outcome,
    pub at: Option<SystemTime>,
    pub reason: String,
    /// Why a chat did not take the input, beside the words of its reason.
    pub failure: Option<Failure>,
    pub took_as: TurnUse,
    pub uncertain: bool,
}

/// The conversation of a harness that attn reaches only by typing into its terminal, with why it cannot compact, if so.
pub fn typed_conversation(compact_refusal: Option<String>) -> Box<dyn Conversation> {
    Box::new(TypedConversation(compact_refusal))
}

struct TypedConversation(Option<String>);

fn not_mine<'a>() -> BoxFuture<'a, Custody> {
    Box::pin(ready(Custody {
        outcome: Outcome::NotMine,
        ..Custody::default()
    }))
}

impl Conversation for TypedConversation {
    fn deliver<'a>(&'a self, _: &'a CancelCtx, _: Input) -> BoxFuture<'a, Custody> {
        not_mine()
    }

    fn compact<'a>(&'a self, _: &'a CancelCtx, _: Input) -> BoxFuture<'a, Custody> {
        not_mine()
    }

    fn can_compact(&self) -> BoxFuture<'_, Result<(), Error>> {
        let refused = self.0.clone();
        Box::pin(ready(refused.map_or(Ok(()), |why| Err(why.into()))))
    }
}

pub fn resumed_or_terminal(req: &LaunchRequest) -> LaunchConversation {
    let resumed = !req.conversation.is_empty();
    LaunchConversation::is(if resumed {
        &req.conversation[..]
    } else {
        req.terminal.as_str()
    })
}

errors! {
    TranscriptUnavailable = "transcript unavailable";
}
