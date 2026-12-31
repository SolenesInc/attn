use std::sync::Arc;

use attn_rt::bus::{Bus, Event, EventLog, Filter, Options};
use attn_rt::{bus, clock};
use attn_store::{Store, trim_garden_receipts};

use crate::prelude::*;
use attnd_base::daemon::bus::{COMPACTABLE, LEAVES_ONCE_READ};
use attnd_base::daemon::ephemeral_fact::EphemeralFact;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;
use attnd_state::daemon::steps::Step;

pub async fn open(store: &Store, logf: bus::Logf) -> Arc<Bus> {
    let log = EventLog::new(store.database(), Box::new(trim_garden_receipts));
    let options = Options {
        retention: bus::retention_from_env(|line| logf(line)),
        pin_alarm_age: bus::pin_alarm_age_from_env(|line| logf(line)),
        log,
        logf,
        clock: clock::process(),
        compactable: COMPACTABLE,
        leaves_once_read: LEAVES_ONCE_READ,
    };
    Bus::new(options).await
}

pub fn register(f: &mut Features) {
    f.step(Step::StartEventBus, |d, _| async move {
        d.start_event_bus().await
    });
}

#[methods]
impl Daemon {
    async fn start_event_bus(self: &Arc<Self>) -> Result<(), String> {
        self.read_last_fact().await;
        let d = Arc::downgrade(self);
        let projecting = self.bus.subscribe(Filter::all(), move |event| {
            let d = d.upgrade();
            async move {
                if let Some(d) = d.filter(|d| d.hub.has_clients()) {
                    let projecting = d.features.projections.apply(&d, &event);
                    d.snapshots.coalesce_unawaited(projecting).await;
                }
            }
        });
        let d = Arc::downgrade(self);
        let reacting = self.bus.subscribe(Filter::all(), move |event| {
            let d = d.upgrade();
            async move {
                if let Some(d) = d {
                    let reacting = d.features.reactions.apply(&d, &event);
                    d.snapshots.coalesce_unawaited(reacting).await;
                }
            }
        });
        let waking = self.documents.listen(&self.bus);
        self.listeners.lock().extend([projecting, reacting, waking]);
        let started = async {
            self.features.register_consumers(self).await?;
            let pending = attnd_api::garden::roles::validate_pending_bells(self).await;
            pending.map_err(|err| err.to_string())?;
            self.bus.start().await.map_err(|err| err.to_string())
        };
        started
            .await
            .map_err(|err: String| format!("start event bus: {err}"))
    }

    pub async fn publish_fact(&self, name: &str, subject: &str) {
        #[expect(clippy::disallowed_methods, reason = "it is the disallowed method")]
        self.publish_facts(vec![Event::new(name, subject)]).await;
    }

    pub async fn publish_facts(&self, facts: Vec<Event>) {
        let count = facts.len();
        #[expect(clippy::disallowed_methods, reason = "it is the disallowed method")]
        let published = self.snapshots.coalesce(self.bus.publish(facts)).await;
        if let Err(err) = published {
            self.logf(&format!("bus: publishing {count} facts: {err}"));
        }
    }

    pub async fn publish_ephemeral(&self, fact: EphemeralFact) {
        self.publish_ephemerals(vec![fact]).await;
    }

    pub async fn publish_ephemerals(&self, facts: Vec<EphemeralFact>) {
        let events = facts.into_iter().map(EphemeralFact::into_event).collect();
        #[expect(
            clippy::disallowed_methods,
            reason = "EphemeralFact represents non-store facts published without a store write"
        )]
        self.publish_facts(events).await;
    }
}
