use std::fmt;

use attn_protocol::{CourierAckMessage, CourierCloseMessage};
use miniz_oxide::inflate::stream::{InflateState, inflate};
use miniz_oxide::{DataFormat, MZError, MZFlush, MZStatus};

/// The screen's end of a courier: which message it applied last, so it applies each message
/// once and in order, acknowledges it, and asks the owner to resume from there, and the
/// deflate stream the messages it applied came in. It knows nothing of what the courier
/// carries.
#[derive(Clone, Debug)]
pub struct Courier {
    id: String,
    applied: Option<i64>,
    /// The screen asked the owner again on this connection, and skips what comes until the
    /// owner's answer: a message it can apply.
    asked: bool,
    stream: Option<Stream>,
}

/// A courier's deflate stream from its last fresh message on, as far as the screen applied it.
#[derive(Clone)]
struct Stream(Box<InflateState>);

/// What one inflate call writes at most; a courier's message is a few hundred bytes to 15 KB
/// inflated (seed s-9afkpb), so most take one.
const INFLATE_CHUNK: usize = 32 << 10;

impl Stream {
    fn new() -> Stream {
        Stream(InflateState::new_boxed(DataFormat::Raw))
    }

    /// One message: the next part of the stream, ending in a sync flush.
    fn inflate(&mut self, mut deflated: &[u8]) -> Option<Vec<u8>> {
        let mut load = Vec::new();
        loop {
            let at = load.len();
            load.resize(at + INFLATE_CHUNK, 0);
            let result = inflate(&mut self.0, deflated, &mut load[at..], MZFlush::None);
            load.truncate(at + result.bytes_written);
            deflated = &deflated[result.bytes_consumed..];
            match result.status {
                Ok(MZStatus::Ok) if deflated.is_empty() && result.bytes_written < INFLATE_CHUNK => {
                    return Some(load);
                }
                Ok(MZStatus::Ok) => {}
                Err(MZError::Buf) if deflated.is_empty() => return Some(load),
                _ => return None,
            }
        }
    }
}

impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Stream")
    }
}

/// What the screen does with a courier message that arrived.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Arrival {
    Apply,
    /// Already applied, or sent before the owner heard the screen ask again.
    Skip,
    /// A message is missing before this one: ask the owner again from the last one applied.
    AskAgain,
}

impl Courier {
    pub(crate) fn new(id: String) -> Courier {
        Courier {
            id,
            applied: None,
            asked: true,
            stream: None,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    /// The last message applied, which a watch resumes after.
    pub fn resume(&self) -> Option<i64> {
        self.applied
    }

    pub(crate) fn arrive(&mut self, n: i64, fresh: bool) -> Arrival {
        if fresh || self.applied.is_some_and(|applied| n == applied + 1) {
            Arrival::Apply
        } else if self.asked || self.applied.is_some_and(|applied| n <= applied) {
            Arrival::Skip
        } else {
            self.asked = true;
            Arrival::AskAgain
        }
    }

    /// The load of a message `arrive` said to apply: a fresh one starts a new stream. `None`
    /// when it does not inflate.
    pub(crate) fn inflate(&mut self, deflated: &[u8], fresh: bool) -> Option<Vec<u8>> {
        if fresh {
            self.stream = Some(Stream::new());
        }
        self.stream.as_mut()?.inflate(deflated)
    }

    pub(crate) fn applied(&mut self, n: i64) -> CourierAckMessage {
        self.applied = Some(n);
        self.asked = false;
        CourierAckMessage {
            courier: self.id.clone(),
            applied: n,
            ..CourierAckMessage::new()
        }
    }

    /// Forgets what was applied, so only a fresh message applies next: for a watch that
    /// starts over, or a message the screen could not apply.
    pub(crate) fn start_over(&mut self) {
        self.applied = None;
        self.asked = true;
        self.stream = None;
    }

    /// A new connection carries nothing the old one sent, so the owner's first answer on it
    /// is the next message to apply.
    pub(crate) fn reconnected(&mut self) {
        self.asked = false;
    }

    pub(crate) fn close(&self) -> CourierCloseMessage {
        CourierCloseMessage {
            courier: self.id.clone(),
            ..CourierCloseMessage::new()
        }
    }
}
