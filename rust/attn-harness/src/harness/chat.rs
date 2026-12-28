use std::fmt;

use attn_machine::courier;
use attn_protocol::{ChatFileDiff, ChatPointFiles, ChatStopTarget, ChatTree};
use attn_rt::CancelCtx;
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};

use super::{Adapter, ID, SessionID};
use crate::error::errors;
use crate::names::names;
use crate::{Error, RawJson};

/// The wait before a chat opens its connection again after it failed with an error other than its agent's end.
pub const CHAT_RETRY_TIMER: &str = "chat-retry";

/// The wait after which a chat's agent that has nothing to do stops.
pub const CHAT_IDLE_TIMER: &str = "chat-idle";

/// The wait until the time a chat's mapper asked to step again with nothing new to read.
pub const CHAT_WAKE_TIMER: &str = "chat-wake";

/// The wait until an idle chat compacts before its prompt cache expires.
pub const CHAT_COMPACT_TIMER: &str = "chat-compact";

pub trait ChatAdapter: Adapter + ChatPart {}

impl<T: Adapter + ChatPart> ChatAdapter for T {}

pub trait ChatPart: Send + Sync {
    fn timeline<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<courier::Source, Error>>;

    fn rows<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        query: RowsQuery,
    ) -> BoxFuture<'a, Result<RawJson, Error>>;

    fn interrupt<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        request: &'a str,
        target: Option<&'a ChatStopTarget>,
    ) -> BoxFuture<'a, Result<(), Error>>;

    fn continue_run<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>>;

    /// Ends what waits for the user's next act: the hold of their Stop, and a refused start.
    fn user_acted<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>>;

    /// Puts back the turns that the go-back of that entry set aside, in place of those since.
    fn bring_back<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        request: &'a str,
        go_back: i64,
    ) -> BoxFuture<'a, Result<(), Error>>;

    /// Every place that the chat can go on from or show.
    fn tree<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
    ) -> BoxFuture<'a, Result<ChatTree, Error>>;

    /// Has the chat's agent write about the turns that would leave, beside the chat, which shows and keeps nothing of it.
    fn note<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        of: NoteOf,
    ) -> BoxFuture<'a, Result<String, Error>>;

    /// What that does to the files, or why they cannot go back.
    fn point_files<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        of: FilesOf,
    ) -> BoxFuture<'a, Result<ChatPointFiles, Error>>;

    /// How that changes one of the files.
    fn file_diff<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        of: FilesOf,
        path: &'a str,
    ) -> BoxFuture<'a, Result<ChatFileDiff, Error>>;

    /// Gives the model that was chosen.
    fn model<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        model: &'a str,
        effort: &'a str,
    ) -> BoxFuture<'a, Result<String, Error>>;

    fn permission_mode<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        mode: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>>;

    fn leave<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        to: Choice,
    ) -> BoxFuture<'a, Result<(), Error>>;

    fn approve<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        call: &'a str,
        approval: Approval,
    ) -> BoxFuture<'a, Result<(), Error>>;

    fn sync<'a>(&'a self, ctx: &'a CancelCtx, session: &'a str)
    -> BoxFuture<'a, Result<(), Error>>;

    /// Returns once the chat's log has all that its agent wrote before the call, such as the first output of a run that the
    /// agent started by itself.
    fn hear<'a>(&'a self, ctx: &'a CancelCtx, session: &'a str)
    -> BoxFuture<'a, Result<(), Error>>;

    /// Puts what the chat's bot sent to the person into the chat, and tells whether it stands alone there,
    /// because no run was open.
    fn send<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        text: String,
    ) -> BoxFuture<'a, Result<bool, Error>>;

    /// Gives the card's id.
    fn place<'a>(
        &'a self,
        ctx: &'a CancelCtx,
        session: &'a str,
        card: Card,
    ) -> BoxFuture<'a, Result<String, Error>>;
}

/// What would take turns out of the chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteOf {
    /// Going back to before this message, in a chat without branches.
    Message(i64),
    /// Going on from this place, in a chat with branches.
    Place(i64),
}

/// What moves the files of a chat's checkout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesOf {
    /// Going back to before this message would.
    Message(i64),
    /// Going on from this place would.
    Place(i64),
    /// This message did, when it began a branch.
    Restored(i64),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub key: String,
    pub module: String,
    pub screen: String,
    pub subject: RawJson,
    pub text: String,
    /// The chat's agent put it there to show the user something. Any other card is a record that attn keeps.
    pub by_agent: bool,
}

names! {
    pub enum ApprovalChoice {
        Now = "now",
        Session = "session",
        Always = "always",
        Refuse = "refuse",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Approval {
    pub choice: ApprovalChoice,
    pub patterns: Vec<String>,
    pub words: String,
}

/// A harness, with the model and the effort it runs at.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub harness: ID,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub effort: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RowsQuery {
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub limit: Option<i64>,
    pub work: Option<String>,
    pub waiting: bool,
    /// Reads the turns that this go-back set aside.
    pub aside: Option<i64>,
    /// Reads the branch up to the end of this place.
    pub place: Option<i64>,
}

errors! {
    StopTargetOver = "what this Stop was for already ended; nothing was stopped";
}

/// Why a chat with no model that can answer takes no message.
pub const CHOOSE_MODEL: &str = "Choose a model for this chat";
/// Ends a chat's reason for not taking a message of the user.
pub const NOT_SENT: &str = "Your message is not sent.";

/// The session's harness keeps no timeline that attn can watch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoChat(pub SessionID);

impl fmt::Display for NoChat {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let session = &self.0;
        write!(
            to,
            "session {session} has no chat: its harness keeps no timeline attn can watch"
        )
    }
}

impl std::error::Error for NoChat {}
