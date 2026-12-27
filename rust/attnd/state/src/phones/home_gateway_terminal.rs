use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use attn_links::homegateway::*;
use parking_lot::Mutex;

use crate::terminals::terminal_stream::TerminalStream;

/// The terminals that one phone shows, by id.
#[derive(Default)]
pub struct PhoneTerminals(pub Mutex<HashMap<String, Arc<PhoneTerminal>>>);

pub struct PhoneTerminal {
    pub id: String,
    pub held: Mutex<Held>,
}

/// `credit` is how many bytes the phone still has room for. A screen that covers `screens_asked` holds all output up to
/// `floor`.
#[derive(Default)]
pub struct Held {
    pub stream: Option<Arc<TerminalStream>>,
    pub pending: VecDeque<Chunk>,
    pub pending_bytes: usize,
    pub floor: u32,
    pub credit: i64,
    pub screens_asked: u64,
    pub screens_covered: u64,
    pub flushing: bool,
    pub detached: bool,
    /// Its machine went away. The terminal opens again once the machine answers.
    pub awaiting_host: bool,
}

pub enum Chunk {
    Output {
        data: Vec<u8>,
        sent: usize,
        seq: u32,
    },
    Resized(TerminalResized),
    Ended,
}
