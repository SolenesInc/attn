use attn_protocol::{CourierAckMessage, CourierCloseMessage};

/// The screen's end of a courier: which message it applied last, so it applies each message
/// once and in order, acknowledges it, and asks the owner to resume from there. It knows
/// nothing of what the courier carries.
#[derive(Clone, Debug)]
pub struct Courier {
    id: String,
    applied: Option<i64>,
    /// The screen asked the owner again on this connection, and skips what comes until the
    /// owner's answer: a message it can apply.
    asked: bool,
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
