use std::collections::VecDeque;

use attn_session_monitor::Delivery;

use attnd_macros::methods;
use attnd_state::agents::returned_input::ReturnedInputs;

#[methods]
impl ReturnedInputs {
    fn head(&self, session: &str) -> Option<Delivery> {
        let mut returned = self.0.lock();
        returned.again.remove(session);
        let head = returned.queued.get(session).and_then(VecDeque::front);
        let head = head.cloned();
        if head.is_none() {
            returned.placing.remove(session);
        }
        head
    }
}
