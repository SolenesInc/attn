use std::sync::Arc;
use std::time::Duration;

use attn_rt::bus::{Pin, PinEpisodes};
use attn_rt::golang;
use attn_store::{NotificationRecord, NotificationSeverity};

use super::Daemon;

const NOTIFICATION_CREATED: &str = "notification.created";
const TIMER: &str = "bus_pin_alarm";
// Go's own number, unmeasured there too.
const MIN_INTERVAL: Duration = Duration::from_secs(60);

/// A job of the daemon's queue in Go. Without the queue it is a loop, whose first check comes one interval after the start.
pub async fn run(d: &Arc<Daemon>, age: Duration) {
    let interval = (age / 4).max(MIN_INTERVAL);
    let mut timer = d.clock.new_timer(TIMER, interval);
    let mut episodes = PinEpisodes::default();
    loop {
        tokio::select! {
            biased;
            () = d.life.done().cancelled() => return,
            _ = timer.fired() => {}
        }
        match d.bus.pins().await {
            Ok(pins) => {
                for pin in episodes.untold(pins) {
                    d.notify_bus_pin(pin).await;
                }
            }
            Err(err) => d.logf(&format!("checking the event log's retention floor: {err}")),
        }
        timer.reset(interval);
    }
}

impl Daemon {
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
