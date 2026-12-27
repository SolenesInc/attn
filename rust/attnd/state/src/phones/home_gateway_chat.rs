use std::collections::VecDeque;

use parking_lot::Mutex;
use tokio::sync::Notify;

#[derive(Default)]
pub struct Queued {
    pub messages: VecDeque<Vec<u8>>,
    pub bytes: usize,
    pub behind: bool,
}

/// The chat messages on their way to a phone. A courier adds to it without waiting for the phone.
#[derive(Default)]
pub struct PhoneQueue {
    pub queued: Mutex<Queued>,
    pub arrived: Notify,
    /// Told when the phone has stopped reading. Nothing is held for it from then on.
    pub behind: Notify,
}
