use attn_foundation::who::{Actor, Address};
use attn_protocol::{PeerTurn, SessionID, SupervisorNotice};

pub const SEED_UPDATE: &str = "garden_seed";
pub const PEER_MESSAGE: &str = "peer_message";
pub const QUICK_CAPTURE: &str = "quick_capture";
pub const ASK_ANSWER: &str = "ask_answer";
pub const AUTHORIZATION: &str = "authorization";
pub const NOTICE: &str = "maintenance_prompt";
pub const AUTOMATION_MESSAGE: &str = "automation";
pub const SURFACE_ANSWERS: &str = "surface_answers";
pub const ARTIFACT_COMMENTS: &str = "artifact_comments";
pub const FILE_COMMENT: &str = "file_comment";

/// Whether an item carries what the user said.
pub fn users_voice(kind: &str, peer: Option<&Message>) -> bool {
    match kind {
        ASK_ANSWER | QUICK_CAPTURE | AUTHORIZATION | SURFACE_ANSWERS | ARTIFACT_COMMENTS
        | FILE_COMMENT => true,
        PEER_MESSAGE => peer.is_some_and(|message| message.as_user),
        _ => false,
    }
}

/// Whether an item is typed into the session instead of waiting to be read.
pub fn typed(kind: &str, peer: Option<&Message>) -> bool {
    let turn = kind == PEER_MESSAGE && peer.is_some_and(|message| !message.turn.is_empty());
    turn || users_voice(kind, peer)
}

pub const DEFAULT_INBOX_LIMIT: i64 = 20;
pub const MAX_INBOX_LIMIT: i64 = attn_protocol::go_values::INBOX_MAX_LIMIT;

#[derive(Debug, Clone)]
pub struct Item {
    pub id: String,
    pub to: Address,
    pub kind: String,
    pub text: String,
    pub hint: String,
    pub source: String,
    pub key: String,
    pub notice: Option<SupervisorNotice>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Message {
    pub id: String,
    pub sender: Option<Actor>,
    pub body: String,
    pub created_at: String,
    pub turn: PeerTurn,
    pub as_user: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Queued,
    Notified,
    Read,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Queued => "queued",
            State::Notified => "notified",
            State::Read => "read",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PeerRecord {
    pub to: Address,
    pub message: Message,
    pub read_by: SessionID,
    pub notified_at: String,
    pub read_at: String,
    pub delivered_as: PeerTurn,
    pub turn_lapse: String,
    pub held: bool,
}

impl PeerRecord {
    pub fn state(&self) -> State {
        if !self.read_at.is_empty() && !self.held {
            State::Read
        } else if !self.notified_at.is_empty() {
            State::Notified
        } else {
            State::Queued
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeerGuardCounts {
    pub duplicate_from_sender: bool,
    pub from_sender_in_window: usize,
    pub unread_for_recipient: usize,
}
