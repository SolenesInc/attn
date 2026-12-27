use std::sync::Arc;

use attn_rt::bus::{self, Bus, Event, EventLog, Filter, Options};
use attn_rt::clock;
use attn_store::{Store, trim_garden_receipts};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::steps::Step;
use super::{Daemon, Features};

pub const COMPACTABLE: &[&str] = &[
    "session.title.changed",
    "document.changed",
    "document.collection.removed",
    "document.collection.redeclared",
    "session.assistant_window.changed",
];

pub async fn open(store: &Store, logf: bus::Logf) -> Arc<Bus> {
    let log = EventLog::new(store.database(), Box::new(trim_garden_receipts));
    let options = Options {
        retention: bus::retention_from_env(|line| logf(line)),
        pin_alarm_age: bus::pin_alarm_age_from_env(|line| logf(line)),
        log,
        logf,
        clock: clock::process(),
        compactable: COMPACTABLE,
    };
    Bus::new(options).await
}

pub fn register(f: &mut Features) {
    f.step(Step::StartEventBus, |d, _| async move {
        d.start_event_bus().await
    });
}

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
            let pending = crate::garden::validate_pending_bells(self).await;
            pending.map_err(|err| err.to_string())?;
            self.bus.start().await.map_err(|err| err.to_string())
        };
        started
            .await
            .map_err(|err: String| format!("start event bus: {err}"))
    }

    /// Tells of facts that a store write committed with its own change.
    pub async fn announce_committed(&self) {
        self.snapshots.coalesce(self.bus.announce()).await;
    }

    #[expect(clippy::disallowed_methods, reason = "it is the disallowed method")]
    pub async fn publish_fact(&self, name: &str, subject: &str) {
        self.publish_facts(vec![Event::new(name, subject)]).await;
    }

    #[expect(clippy::disallowed_methods, reason = "it is the disallowed method")]
    pub async fn publish_fact_with(&self, name: &str, subject: &str, payload: &impl Serialize) {
        self.publish_facts(vec![Event::with_payload(name, subject, payload)])
            .await;
    }

    #[expect(clippy::disallowed_methods, reason = "it is the disallowed method")]
    pub async fn publish_facts(&self, facts: Vec<Event>) {
        let count = facts.len();
        let published = self.snapshots.coalesce(self.bus.publish(facts)).await;
        if let Err(err) = published {
            self.logf(&format!("bus: publishing {count} facts: {err}"));
        }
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
