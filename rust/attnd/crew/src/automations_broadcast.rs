use attn_protocol::AutomationsChangedMessage;
use attn_rt::bus::Event;
use serde_json::to_value;

use crate::prelude::*;
use attnd_base::daemon::facts::AUTOMATION_CHANGED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.projections
        .on([AUTOMATION_CHANGED], |d, event| async move {
            if let Ok(id) = event.subject.parse() {
                d.project_automation_changed(id).await;
            }
        });
}

pub(super) fn automation_changed(id: i64) -> Vec<Event> {
    match id {
        0 => Vec::new(),
        id => vec![Event::new(AUTOMATION_CHANGED, &id.to_string())],
    }
}

#[methods]
impl Daemon {
    async fn project_automation_changed(&self, id: i64) {
        let changed = self.store.automation_definition_including_deleted(id).await;
        let Ok(Some(definition)) = changed else {
            return;
        };
        let changed = AutomationsChangedMessage {
            definition_ids: vec![id],
            ..AutomationsChangedMessage::new()
        };
        if let Ok(changed) = to_value(changed) {
            #[expect(
                clippy::disallowed_methods,
                reason = "it is a projection: the fact came first"
            )]
            self.publish_to_profile(&definition.profile_id, &changed);
        }
    }
}
