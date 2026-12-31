use attn_rt::bus::Event;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;

#[methods]
impl Daemon {
    pub async fn publish_fact_with(&self, name: &str, subject: &str, payload: &impl Serialize) {
        #[expect(clippy::disallowed_methods, reason = "it is the disallowed method")]
        self.publish_facts(vec![Event::with_payload(name, subject, payload)])
            .await;
    }

    pub fn decode_fact<T: DeserializeOwned + Default>(&self, event: &Event) -> Option<T> {
        event
            .decode()
            .inspect_err(|err| {
                self.logf(&format!(
                    "bus: decoding {} payload for {}: {err}",
                    event.name, event.subject
                ))
            })
            .ok()
    }
}
