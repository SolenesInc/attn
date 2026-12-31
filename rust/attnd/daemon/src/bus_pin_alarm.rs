use std::sync::Arc;
use std::time::Duration;

use attn_machine::jobs::{Failure, HandlerConfig, Job, encode};
use attn_protocol::NotificationSeverity;
use attn_rt::bus::Pin;
use attn_rt::{CancelCtx, golang};
use attn_store::NotificationRecord;
use serde_json::json;

use crate::prelude::*;
use attnd_base::daemon::facts::NOTIFICATION_CREATED;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::{Features, Runs};

const BUS_PIN_ALARM: &str = "bus_pin_alarm";

// Go's own numbers, unmeasured there too.
const TIMEOUT: Duration = Duration::from_secs(30);

const MIN_INTERVAL: Duration = Duration::from_secs(60);

pub fn register(f: &mut Features) {
    let config = HandlerConfig {
        timeout: TIMEOUT,
        ..HandlerConfig::default()
    };
    let every = |d: &Daemon| d.bus.pin_alarm_age().map(|age| (age / 4).max(MIN_INTERVAL));
    f.cron(
        BUS_PIN_ALARM,
        Runs::AtHome,
        every,
        config,
        Daemon::check_bus_pins,
    );
}

#[methods]
impl Daemon {
    async fn check_bus_pins(self: Arc<Self>, _: CancelCtx, _: Job) -> Result<String, Failure> {
        let pins = self.bus.pins().await;
        let pins =
            pins.map_err(|err| format!("checking the event log's retention floor: {err}"))?;
        let pinned = pins.len();
        let untold = self.pin_episodes.lock().untold(pins);
        let notified = untold.len();
        for pin in untold {
            self.notify_bus_pin(pin).await;
        }
        encode(&json!({"pinned": pinned, "notified": notified}))
    }

    async fn notify_bus_pin(&self, pin: Pin) {
        self.logf(&format!("bus: {pin}"));
        let notification = NotificationRecord {
            kind: "bus_retention_pinned".to_owned(),
            severity: NotificationSeverity::Warning,
            title: format!("Event log held open by {}", pin.consumer),
            body: format!(
                "{pin}. `attn bus status` shows why it stopped; `attn bus disable {}` releases the log if you do not need it to catch up.",
                pin.consumer
            ),
            detail: format!(
                "oldest unread event: seq {}, {}",
                pin.cursor + 1,
                golang::rfc3339(pin.oldest_unread_at)
            ),
            source_kind: "bus_consumer".to_owned(),
            source_id: pin.consumer.clone(),
            ..NotificationRecord::default()
        };
        let added =
            self.store
                .add_notification(notification, self.clock.wall(), NOTIFICATION_CREATED);
        if let Err(err) = added.await {
            return self.logf(&format!(
                "notifications: add bus-pin notification for {}: {err}",
                pin.consumer
            ));
        }
        self.announce_committed().await;
    }
}
