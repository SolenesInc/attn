use std::collections::HashSet;

use attn_garden::garden;
use attn_protocol::{AutomationsChangedMessage, SessionID};
use attn_rt::bus::Event;
use attn_rt::docstore;
use serde_json::to_value;

use crate::prelude::*;
use attnd_base::daemon::facts::{
    AUTOMATION_CHANGED, SESSION_CLOSED, SESSION_REGISTERED, SESSION_REREGISTERED,
    SESSION_STATE_CHANGED,
};
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::garden::dispatches::Dispatches;

/// The facts after which a run may be over, or go on again, with nothing of the routine itself changed.
const MAY_END_A_RUN: [&str; 5] = [
    SESSION_STATE_CHANGED,
    SESSION_REGISTERED,
    SESSION_REREGISTERED,
    SESSION_CLOSED,
    docstore::CHANGED,
];

pub fn register(f: &mut Features) {
    f.projections
        .on([AUTOMATION_CHANGED], |d, event| async move {
            if let Ok(id) = event.subject.parse() {
                d.project_automation_changed(id).await;
            }
        });
    f.projections.on(MAY_END_A_RUN, |d, event| async move {
        for routine in d.routines_of_work(&event).await {
            d.project_automation_changed(routine).await;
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
    /// The routines whose chat turns or whose worker is concerned.
    async fn routines_of_work(&self, event: &Event) -> Vec<i64> {
        let chats: HashSet<SessionID> = match &event.name[..] {
            SESSION_STATE_CHANGED => {
                let turning = [SessionID::new(&event.subject)];
                turning
                    .into_iter()
                    .filter(|chat| self.policy_of(chat.as_str()).routine)
                    .collect()
            }
            docstore::CHANGED => {
                let seeds = format!("{}/{}/", garden::NAMESPACE, garden::COLLECTION_SEEDS);
                let Some(seed) = event.subject.strip_prefix(&seeds) else {
                    return Vec::new();
                };
                let dispatches = self.dispatches().await;
                let at_seed = dispatches
                    .records
                    .crowns
                    .iter()
                    .filter(|(_, crown)| *crown == seed);
                at_seed
                    .filter_map(|(worker, _)| self.routine_chat_above(&dispatches, worker.as_str()))
                    .collect()
            }
            _ => {
                let dispatches = self.dispatches().await;
                self.routine_chat_above(&dispatches, &event.subject)
                    .into_iter()
                    .collect()
            }
        };
        let mut routines = Vec::new();
        for chat in chats {
            routines.extend(self.routine_of_session(chat.as_str()).await);
        }
        routines
    }

    fn routine_chat_above(&self, dispatches: &Dispatches, worker: &str) -> Option<SessionID> {
        let mut chain = dispatches.chain(worker).into_iter();
        chain.find(|above| self.policy_of(above.as_str()).routine)
    }

    async fn project_automation_changed(&self, id: i64) {
        let changed = self
            .store
            .across_profiles("project automation change event to owning profile")
            .automation_definition_including_deleted(id)
            .await;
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
