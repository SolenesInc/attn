use std::sync::atomic::AtomicU64;
use std::time::SystemTime;

use attn_foundation::who::{Address, MemberKey};
use attn_protocol::{SessionID, SessionPlaceMessage};
use attn_rt::clock::FuncTimer;
use attn_session_monitor::Delivery;
use serde::{Deserialize, Serialize};

use crate::agents::go_time;
use crate::agents::inbox_gate::Gates;
use crate::agents::tender_resume::TenderResume;

/// The deliveries under way. What they need after a restart is in the store.
#[derive(Default)]
pub struct Inbox {
    pub wakes: Gates<Address, MailboxWake>,
    pub bells: Gates<SessionID, Doorbell>,
    pub timers: AtomicU64,
}

/// A mailbox that waits for a reader.
#[derive(Default)]
pub struct MailboxWake {
    pub timer: Option<Armed>,
    /// Why the last start for it was refused.
    pub refusal: String,
}

/// A session that is rung.
#[derive(Default)]
pub struct Doorbell {
    pub timer: Option<Armed>,
    pub stop_hold: Option<Armed>,
    /// The ring that was sent and is not known to have arrived.
    pub pending: Option<InboxRing>,
    pub opening: Option<Opening>,
    /// The ring that carries the note for which attn resumed the session, while the session holds it back.
    pub held_resume: String,
}

/// A session that attn started for mail.
pub struct Opening {
    pub address: Address,
    pub member: Option<MemberKey>,
    pub tender_resume: Option<TenderResume>,
}

pub struct Armed {
    pub id: u64,
    pub _timer: FuncTimer,
}

/// A ring that was sent. It is stored before it is sent, so that a daemon that stops meanwhile sends the same one again.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct InboxRing {
    pub message: SessionPlaceMessage,
    pub finishing_start: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub opened: String,
    pub bell_waits_for_prompt: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub resumes: bool,
    #[serde(with = "go_time")]
    pub held_until: Option<SystemTime>,
    #[serde(with = "go_time")]
    pub at: Option<SystemTime>,
    #[serde(
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "attn_rt::golang::zero_if_null"
    )]
    pub lapsed_turns: Vec<String>,
}

impl Default for InboxRing {
    fn default() -> InboxRing {
        InboxRing {
            message: Delivery::default().message(""),
            finishing_start: false,
            opened: String::new(),
            bell_waits_for_prompt: false,
            resumes: false,
            held_until: None,
            at: None,
            lapsed_turns: Vec::new(),
        }
    }
}
