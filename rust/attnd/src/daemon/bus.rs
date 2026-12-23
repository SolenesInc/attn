use std::sync::Arc;

use attn_rt::bus::{self, Bus, Event, EventLog, Filter, Options, Rules};
use attn_rt::{Database, clock};
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{Daemon, bus_pin_alarm, projections};
use crate::unconverted;

const COMPACTABLE: &[&str] = &[
    "session.title.changed",
    "document.changed",
    "document.collection.removed",
    "document.collection.redeclared",
    "session.assistant_window.changed",
];

pub async fn open(db: Arc<Database>, logf: bus::Logf) -> Arc<Bus> {
    let log = EventLog::new(db, Box::new(unconverted::events_trimmed));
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

/// What the app is told of which events, feature by feature.
pub fn rules() -> Rules<Daemon> {
    let mut rules = Rules::default();
    projections::rules(&mut rules);
    rules
}

impl Daemon {
    pub async fn start_event_bus(self: &Arc<Self>) -> Result<(), String> {
        let d = Arc::downgrade(self);
        let projecting = self.bus.subscribe(Filter::all(), move |event| {
            let d = d.upgrade();
            async move {
                if let Some(d) = d.filter(|d| d.hub.has_clients()) {
                    d.rules.apply(&d, &event).await;
                }
            }
        });
        let waking = self.documents.listen(&self.bus);
        self.listeners.lock().extend([projecting, waking]);
        let started = async {
            unconverted::register_consumers(&self.bus).await?;
            self.bus.start().await
        };
        started
            .await
            .map_err(|err| format!("start event bus: {err}"))
    }

    pub async fn stop_event_bus(&self) {
        self.listeners.lock().clear();
        self.bus.stop().await;
    }

    pub fn watch_event_bus(self: &Arc<Self>) {
        let bus = self.bus.clone();
        self.life.go("reportLoudProducersAtStart", async move {
            bus.report_loud_producers().await
        });
        if let Some(age) = self.bus.pin_alarm_age() {
            let d = self.clone();
            self.life.go(
                "busPinAlarm",
                async move { bus_pin_alarm::run(&d, age).await },
            );
        }
    }

    /// Tells of facts that a store write committed with its own change.
    pub async fn announce_committed(&self) {
        self.snapshots.coalesce(self.bus.announce()).await;
    }

    pub async fn publish_fact(&self, name: &str, subject: &str) {
        self.publish_facts(vec![Event::new(name, subject)]).await;
    }

    pub async fn publish_fact_with(&self, name: &str, subject: &str, payload: &impl Serialize) {
        self.publish_facts(vec![Event::with_payload(name, subject, payload)])
            .await;
    }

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
