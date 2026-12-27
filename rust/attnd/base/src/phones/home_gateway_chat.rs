use std::collections::VecDeque;

use attn_rt::pausepoint;

use crate::pausepoints;
use attnd_macros::methods;
use attnd_state::phones::home_gateway_chat::PhoneQueue;

/// The chat bytes held for a phone that stopped reading, past which its link ends. The phone connects again and resumes.
/// Unacknowledged courier messages add at most the courier's send-ahead and one message per chat watched. Across the 7
/// chats in a production log, the largest default page was 143 KB deflated and the largest whole chat 146 KB (2026-12-22).
const QUEUE_TRIPWIRE: usize = 8 << 20;

#[methods]
impl PhoneQueue {
    fn add(&self, message: Vec<u8>) {
        let mut queued = self.queued.lock();
        if queued.behind {
            return;
        }
        if queued.bytes > QUEUE_TRIPWIRE {
            queued.messages = VecDeque::new();
            queued.behind = true;
            self.behind.notify_one();
            pausepoint::at_blocking(pausepoints::HOME_GATEWAY_PHONE_BEHIND);
            return;
        }
        queued.bytes += message.len();
        queued.messages.push_back(message);
        self.arrived.notify_one();
    }
}
