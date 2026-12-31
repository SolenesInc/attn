//! What the user wrote and a chat gave back undelivered, until the session takes it.

use std::sync::Arc;

use attn_harness::harness::TurnUse;
use attn_protocol::SessionID;
use attn_rt::{BoxFuture, CancelCtx, pausepoint};
use attn_session_monitor::{Delivery, InputError, Stage};

use crate::prelude::*;
use attnd_base::pausepoints;
use attnd_macros::methods;
use attnd_state::agents::returned_input::ReturnedInputs;
use attnd_state::daemon::Daemon;

#[methods]
impl ReturnedInputs {
    fn add(&self, session: &str, input: Delivery) {
        let mut returned = self.0.lock();
        let queue = returned.queued.entry(SessionID::new(session)).or_default();
        queue.push_back(input);
    }

    /// Whether the caller is the one to place them now.
    fn start(&self, session: &str) -> bool {
        let mut returned = self.0.lock();
        if !returned.queued.contains_key(session) {
            return false;
        }
        if returned.placing.insert(SessionID::new(session)) {
            return true;
        }
        returned.again.insert(SessionID::new(session));
        false
    }

    fn drop_all(&self, session: &str) {
        let mut returned = self.0.lock();
        returned.queued.remove(session);
        returned.placing.remove(session);
    }

    fn drop_placed(&self, session: &str, placed: &Delivery) {
        let mut returned = self.0.lock();
        let Some(queue) = returned.queued.get_mut(session) else {
            return;
        };
        if queue.front().is_some_and(|head| head.id == placed.id) {
            queue.pop_front();
        }
        if queue.is_empty() {
            returned.queued.remove(session);
        }
    }

    /// False when somebody asked again meanwhile.
    fn stop(&self, session: &str) -> bool {
        let mut returned = self.0.lock();
        if returned.again.contains(session) {
            return false;
        }
        returned.placing.remove(session);
        true
    }
}

#[methods]
impl Daemon {
    pub fn return_input(self: &Arc<Self>, session: &str, id: &str, text: &str, turn: TurnUse) {
        let input = Delivery::returned_user_input(id, text, turn == TurnUse::Steer);
        self.agents.returned.add(session, input);
        self.place_returned(session);
    }

    pub fn place_returned(self: &Arc<Self>, session: &str) {
        let returned = &self.agents.returned;
        if returned.start(session) {
            let placing = self.clone().place_returned_now(SessionID::new(session));
            if !self.life.go("placeReturned", placing) {
                returned.stop(session);
            }
        }
    }

    fn place_returned_now(self: Arc<Self>, session: SessionID) -> BoxFuture<()> {
        Box::pin(async move {
            let returned = &self.agents.returned;
            while let Some(head) = returned.head(session.as_str()) {
                if self
                    .store
                    .across_profiles(
                        "checks whether the session is still open before placing returned input",
                    )
                    .session(session.as_str())
                    .await
                    .is_none()
                {
                    return returned.drop_all(session.as_str());
                }
                let ctx = CancelCtx::background();
                let attempt = self.place_delivery(&ctx, session.as_str(), &head).await;
                if attempt.stage == Stage::Placed {
                    returned.drop_placed(session.as_str(), &head);
                    continue;
                }
                let refusal = attempt.err;
                if let Some(delay) = refusal.as_ref().and_then(InputError::retry_delay) {
                    let d = self.clone();
                    let again = move || d.place_returned_now(session);
                    let timer = self
                        .life
                        .after_func(&self.clock, "placeReturned", delay, again);
                    return timer.detach();
                }
                if returned.stop(session.as_str()) {
                    let refusal = refusal.map(|err| err.to_string()).unwrap_or_default();
                    self.logf(&format!(
                        "returned input {} waits for session {session} to change state: {refusal}",
                        head.id
                    ));
                    return pausepoint::at(pausepoints::RETURNED_INPUT_WAITS).await;
                }
            }
        })
    }
}
