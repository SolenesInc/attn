use std::fmt;

use attn_rt::gojson::is_default;
use serde::{Deserialize, Serialize};

use super::{Chat, Input, Log, MovedFiles, Result};
use crate::harness;

/// Which rows of a chat a read gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    /// The ones that its agent goes on from.
    Live,
    /// The branch up to the end of that place.
    Aside(i64),
}

/// A place in one of the harness's sessions, in the harness's own words.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SessionRef {
    pub session: String,
    /// Empty for the whole session.
    #[serde(skip_serializing_if = "is_default")]
    pub at: String,
}

/// What an input asks for before an agent gets it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GoBack {
    /// The place that the input goes on from.
    pub to: i64,
    /// What the person's client calls the input.
    pub request_id: String,
    /// What the agent is told about the turns that leave.
    #[serde(skip_serializing_if = "is_default")]
    pub note: String,
    /// The files go back too.
    #[serde(skip_serializing_if = "is_default")]
    pub files: bool,
    /// Stored before the harness cuts its session, which may have been cut from then on.
    #[serde(skip_serializing_if = "is_default")]
    pub begun: bool,
    /// Where the harness keeps the turns that leave.
    #[serde(skip_serializing_if = "is_default")]
    pub kept: Option<SessionRef>,
    /// The session has the turns again that it goes on from, and the harness kept them there.
    #[serde(skip_serializing_if = "is_default")]
    pub restored: bool,
    /// What the chat goes on with, stored once the harness and the files are ready.
    #[serde(skip_serializing_if = "is_default")]
    pub ready: Option<Ready>,
    /// Why the chat stays where it was, stored before the sessions and the files return.
    #[serde(skip_serializing_if = "is_default")]
    pub failed: Option<CouldNot>,
}

/// Why a go-back failed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CouldNot {
    pub why: String,
    /// The harness changed no session since the last step.
    #[serde(skip_serializing_if = "is_default")]
    pub is_uncut: bool,
    /// The files did not go back, so none have to return.
    #[serde(skip_serializing_if = "is_default")]
    pub files_stay: bool,
}

/// Names where in the harness's session an entry ends.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Place {
    /// The entry's id, or empty for the newest.
    pub entry: String,
    pub at: String,
    /// The instructions went with the prompt after the place, so the session does not have them there.
    pub before_instructions: bool,
}

/// What the harness has to do with its sessions before the chat goes on from a place, in this order. Nothing of it when the
/// chat goes on in a session as it is, or in a new one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Way {
    /// The session that changes, which has to be kept for what else goes on in it.
    pub keeps: Option<String>,
    /// The turns up to the place are kept there.
    pub restores: Option<SessionRef>,
    pub cuts: Option<SessionRef>,
}

/// How a branch began, stored with its first message.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BranchStart {
    /// The place that it goes on from.
    pub after: i64,
    /// What the agent is told about the turns that it left.
    #[serde(skip_serializing_if = "is_default")]
    pub note: String,
    #[serde(skip_serializing_if = "is_default")]
    pub files: Option<MovedFiles>,
    /// What the agent is told of the files that those turns had changed.
    #[serde(skip_serializing_if = "is_default")]
    pub told_files: String,
}

impl BranchStart {
    pub(super) fn says_something(&self) -> bool {
        !self.note.is_empty() || self.files.is_some() || !self.told_files.is_empty()
    }
}

/// One of the user's messages that began a run, with what a list tells of it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreePlace {
    pub entry: i64,
    /// The place that it follows, 0 for the start of the chat.
    pub after: i64,
    /// How the message begins.
    pub said: String,
    pub pictures: i64,
    pub at: i64,
    /// The lines that its turns changed.
    pub added: i64,
    pub removed: i64,
    pub why_not: Option<CannotGoOn>,
}

/// Where the live branch of a chat ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TreeAt {
    pub place: i64,
    /// How many places nothing follows, and one more while the live branch ends with a place that others follow.
    pub branches: i64,
}

/// The turns that would leave if the chat went back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Leaving {
    /// How many of the user's messages are among them.
    pub messages: i64,
    /// What the user wrote in the first of them.
    pub first: String,
}

/// What the caller of a go-back has ready for the chat.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ready {
    /// Where the harness opens the chat's next session, or None for a new one.
    pub open: Option<SessionRef>,
    /// The files that moved already.
    pub files: Option<MovedFiles>,
    /// What the agent is told of the files that the turns which leave changed.
    pub told_files: String,
}

/// The chat cannot do what a go-back asks, for the reason given to the person.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CannotGoBack(pub &'static str);

impl fmt::Display for CannotGoBack {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        to.write_str(self.0)
    }
}

impl std::error::Error for CannotGoBack {}

/// Why a chat can only show a place and not go on from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CannotGoOn {
    /// Its harness told no place in its session there.
    Unmarked,
    /// This harness ran it, and another one runs the chat.
    Ran(harness::ID),
    /// This harness ran it and has its turns no more.
    Gone(harness::ID),
}

impl fmt::Display for CannotGoOn {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CannotGoOn::Unmarked => to.write_str("no session ends there"),
            CannotGoOn::Ran(by) => write!(to, "{by} ran it"),
            CannotGoOn::Gone(by) => write!(to, "{by} has it no more"),
        }
    }
}

impl std::error::Error for CannotGoOn {}

pub(super) const WORKING: CannotGoBack =
    CannotGoBack("the chat is working: try again once it has answered");
pub(super) const WAITING: CannotGoBack =
    CannotGoBack("a message waits in the chat: try again once the agent has it");
pub(super) const AT_PLACE: CannotGoBack = CannotGoBack("the chat is at that message already");
pub(super) const STILL_GOING_BACK: CannotGoBack =
    CannotGoBack("the chat is still going back: try again once it has");
pub(super) const SWITCHING: CannotGoBack =
    CannotGoBack("the chat is switching to another agent: try again once it has");
pub(super) const NOT_IN_CHAT: CannotGoBack =
    CannotGoBack("that message is not in the chat any more");
impl Log {
    /// The branch of the chat up to the end of that place, as a chat of its own to read. None when it has no such place.
    pub async fn branch(&self, chat: &str, place: i64) -> Result<Option<Chat>> {
        let chat = self.chat(chat);
        let side = chat.read(async move |kept| Ok(kept.side_of(place)));
        let side = side.await?;
        Ok(side.map(|side| Chat { side, ..chat }))
    }
}

impl Chat {
    /// Whether it reads another branch than the live one.
    pub fn is_branch(&self) -> bool {
        self.side != Side::Live
    }

    /// Every place of the chat, the oldest first.
    pub async fn tree(&self) -> Result<Vec<TreePlace>> {
        self.read(async move |kept| Ok(kept.tree())).await
    }

    /// The place that the live branch ends with.
    pub async fn place(&self) -> Result<i64> {
        self.read(async move |kept| Ok(kept.tree_at().place)).await
    }

    /// The latest place, when what the checkout holds now is of that place.
    pub async fn place_of_files(&self) -> Result<Option<i64>> {
        self.read(async move |kept| Ok(kept.place_of_files())).await
    }

    /// What the harness has to do before the chat goes on from there.
    pub async fn way(&self, place: i64) -> Result<Way> {
        self.read(async move |kept| kept.way(place)).await
    }

    /// Refuses a place that the chat cannot go to now.
    pub async fn require_way(&self, place: i64) -> Result<()> {
        self.read(async move |kept| {
            kept.may_go_back(&GoBack {
                to: place,
                ..GoBack::default()
            })
        })
        .await
    }

    /// The input that takes the chat back, while it has not yet.
    pub async fn going_back(&self) -> Result<Option<Input>> {
        self.read(async move |kept| kept.going_back().await).await
    }

    /// What would leave if the chat went back to that message now, refused as going back is.
    pub async fn leaving(&self, point: i64) -> Result<Leaving> {
        self.read(async move |kept| kept.leaving(point).await).await
    }

    /// The notes of the go-backs after which no agent has said anything yet, oldest first. Going back to the message that
    /// carried a note takes the note from the agent again.
    pub async fn untold_notes(&self) -> Result<Vec<String>> {
        self.read(async move |kept| {
            let notes = kept.untold().await?.into_iter().map(|went| went.note);
            Ok(notes.filter(|note| !note.is_empty()).collect())
        })
        .await
    }

    /// What the agent is to be told of the files at the go-backs after which no agent has said anything yet.
    pub async fn untold_files(&self) -> Result<Vec<String>> {
        self.read(async move |kept| {
            let told = kept.untold().await?.into_iter().map(|went| went.told_files);
            Ok(told.filter(|told| !told.is_empty()).collect())
        })
        .await
    }
}
