use attn_protocol::AutomationsChangedMessage;
use attn_rt::bus::Event;
use serde_json::to_value;

use crate::daemon::facts::AUTOMATION_CHANGED;
use crate::daemon::{Daemon, Features};

pub fn register(f: &mut Features) {
    f.projections
        .on([AUTOMATION_CHANGED], |d, event| async move {
            if let Ok(id) = event.subject.parse() {
                d.project_automation_changed(id).await;
            }
        });
}

impl Daemon {
    pub(super) async fn broadcast_automations_changed(&self, ids: &[i64]) {
        let ids = ids.iter().filter(|id| **id != 0);
        let facts = ids.map(|id| Event::new(AUTOMATION_CHANGED, &id.to_string()));
        self.publish_facts(facts.collect()).await;
    }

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
            self.publish_to_profile(&definition.profile_id, &changed);
        }
    }
}
