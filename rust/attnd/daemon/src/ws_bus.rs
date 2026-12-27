use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn_protocol::{
    BusConsumerStatus, BusHealthEntry, BusProducerStatus, BusSetConsumerEnabledMessage,
    BusSetConsumerEnabledResultMessage, BusStatusGetMessage, BusStatusResultMessage,
};
use attn_rt::bus::{ConsumerStatus, Producer, Status};
use attn_rt::receive::{Beside, From, Holds, Recovery, Rules, everyone};
use attn_rt::{bus, golang};

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

pub fn register(f: &mut Features) {
    f.commands.app(
        Daemon::bus_set_consumer_enabled,
        Holds,
        everyone("event bus consumer state is daemon-wide"),
        Recovery::Served,
        Rules::default(),
    );
    f.commands.app(
        Daemon::bus_status_get,
        Beside,
        everyone("event bus status is daemon-wide"),
        Recovery::Served,
        Rules {
            unlogged: true,
            ..Rules::default()
        },
    );
}

/// Go says the alarm is off with an age of minus one nanosecond.
const ALARM_OFF_SECONDS: f64 = -1e-9;

fn stamp(at: Option<SystemTime>) -> String {
    at.map(golang::rfc3339).unwrap_or_default()
}

fn producer(p: Producer) -> BusProducerStatus {
    let (surge_window, surge_per_hour) = p.surge.unwrap_or_default();
    BusProducerStatus {
        name: p.name,
        events: p.events,
        bytes: p.bytes,
        subjects: p.subjects,
        share: p.share,
        recent_per_hour: p.recent_per_hour,
        baseline_per_hour: p.baseline_per_hour,
        sustained_per_hour: p.sustained_per_hour,
        surging: p.surge.is_some(),
        surge_window_seconds: surge_window.as_secs_f64(),
        surge_per_hour,
    }
}

fn consumer(c: ConsumerStatus) -> BusConsumerStatus {
    BusConsumerStatus {
        name: c.name,
        cursor: c.cursor,
        lag: c.lag,
        filter: c.filter,
        enabled: c.enabled,
        updated_at: stamp(c.updated_at),
        live: c.live,
        stalled: c.stalled,
        oldest_unread_at: stamp(c.oldest_unread_at),
        holds_retention_floor: c.holds_retention_floor,
        pin_alarm: c.pin.is_some(),
        pinned_bytes: c.pin.map_or(0, |pin| pin.bytes),
    }
}

fn status_result(status: Status) -> BusStatusResultMessage {
    BusStatusResultMessage {
        success: true,
        earliest: status.earliest,
        head: status.head,
        rows: status.rows,
        bytes: status.bytes,
        oldest_at: stamp(status.oldest_at),
        newest_at: stamp(status.newest_at),
        delivering: status.delivering,
        retention_seconds: status.retention.as_secs_f64(),
        recent_window_seconds: bus::RECENT_WINDOW.as_secs_f64(),
        baseline_window_seconds: bus::BASELINE_WINDOW.as_secs_f64(),
        surge_rate_per_hour: bus::SURGE_RATE_PER_HOUR,
        pin_alarm_seconds: status
            .pin_alarm_age
            .map_or(ALARM_OFF_SECONDS, |age: Duration| age.as_secs_f64()),
        producers: status.producers.into_iter().map(producer).collect(),
        consumers: status.consumers.into_iter().map(consumer).collect(),
        health: status
            .health
            .into_iter()
            .map(|health| BusHealthEntry {
                level: health.level.into(),
                kind: health.kind.into(),
                subject: health.subject,
                message: health.message,
            })
            .collect(),
        ..BusStatusResultMessage::new()
    }
}

#[methods]
impl Daemon {
    pub async fn bus_status_get(self: Arc<Self>, from: From<Self>, m: BusStatusGetMessage) {
        let request_id = m.request_id.trim();
        if request_id.is_empty() {
            return self.send_command_error(
                &from.client,
                "bus_status_get",
                "bus_status_get is missing a request id",
            );
        }
        let mut answer = match self.bus.status().await {
            Ok(status) => status_result(status),
            Err(err) => BusStatusResultMessage {
                error: Some(err.to_string()),
                ..BusStatusResultMessage::new()
            },
        };
        answer.request_id = request_id.into();
        self.send_to_client(&from.client, &answer);
    }

    pub async fn bus_set_consumer_enabled(
        self: Arc<Self>,
        from: From<Self>,
        m: BusSetConsumerEnabledMessage,
    ) {
        let (request_id, name) = (m.request_id.trim(), m.consumer.trim());
        if request_id.is_empty() {
            return self.send_command_error(
                &from.client,
                "bus_set_consumer_enabled",
                "bus_set_consumer_enabled is missing a request id",
            );
        }
        let error = self.flip_bus_consumer(name, m.enabled).await.err();
        let answer = BusSetConsumerEnabledResultMessage {
            request_id: request_id.into(),
            consumer: name.into(),
            success: error.is_none(),
            error,
            ..BusSetConsumerEnabledResultMessage::new()
        };
        self.send_to_client(&from.client, &answer);
    }

    async fn flip_bus_consumer(&self, name: &str, enabled: bool) -> Result<(), String> {
        if name.is_empty() {
            return Err("bus_set_consumer_enabled: consumer is required".into());
        }
        let log = self.bus.log();
        let known = log.consumer(name).await.map_err(|err| err.to_string())?;
        if known.is_none() {
            return Err(format!("no consumer named {name}"));
        }
        log.set_consumer_enabled(name, enabled, self.clock.wall())
            .await
            .map_err(|err| err.to_string())?;
        if enabled {
            self.bus.wake(name).await;
        }
        let verb = if enabled { "enabled" } else { "disabled" };
        self.logf(&format!("bus: consumer {name} {verb} from the app"));
        Ok(())
    }
}
