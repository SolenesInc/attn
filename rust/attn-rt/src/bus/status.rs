use std::time::{Duration, SystemTime};

use super::log::{Consumer, Result};
use super::{Bus, Durable};
use crate::golang;

pub const RECENT_WINDOW: Duration = Duration::from_secs(60 * 60);
pub const BASELINE_WINDOW: Duration = Duration::from_secs(24 * 60 * 60);
pub const SURGE_WINDOW: Duration = Duration::from_secs(6 * 60 * 60);
pub const SURGE_RATE_PER_HOUR: f64 = 1000.0;
const STALL_AGE: Duration = Duration::from_secs(5 * 60);

pub const WARN: &str = "warn";
pub const ERROR: &str = "error";

const CONSUMER_DISABLED: &str = "consumer_disabled";
const CONSUMER_STALLED: &str = "consumer_stalled";
const CONSUMER_HALTED: &str = "consumer_halted";
const CONSUMER_NOT_LIVE: &str = "consumer_not_live";
const CONSUMER_LAGGING: &str = "consumer_lagging";
const RETENTION_PINNED: &str = "retention_pinned";
pub(super) const PRODUCER_SURGING: &str = "producer_surging";

#[derive(Debug, Clone, Default)]
pub struct Producer {
    pub name: String,
    pub events: i64,
    pub bytes: i64,
    pub subjects: i64,
    pub share: f64,
    pub recent_per_hour: f64,
    pub baseline_per_hour: f64,
    pub sustained_per_hour: f64,
    /// The window with the highest rate past the tripwire, and that rate.
    pub surge: Option<(Duration, f64)>,
}

#[derive(Debug, Clone)]
pub struct ConsumerStatus {
    pub name: String,
    pub cursor: i64,
    pub lag: i64,
    pub filter: String,
    pub enabled: bool,
    pub updated_at: Option<SystemTime>,
    pub live: bool,
    pub stalled: String,
    pub halted: String,
    pub oldest_unread_at: Option<SystemTime>,
    pub holds_retention_floor: bool,
    pub pin: Option<Pin>,
}

/// An enabled consumer whose oldest unread event is so old that it keeps the log from being trimmed.
#[derive(Debug, Clone)]
pub struct Pin {
    pub consumer: String,
    pub cursor: i64,
    pub events: i64,
    pub bytes: i64,
    pub oldest_unread_at: SystemTime,
    pub age: Duration,
    pub threshold: Duration,
}

#[derive(Debug, Clone)]
pub struct Health {
    pub level: &'static str,
    pub kind: &'static str,
    pub subject: String,
    pub message: String,
}

#[derive(Debug, Clone)]
pub struct Status {
    pub head: i64,
    pub earliest: i64,
    pub rows: i64,
    pub bytes: i64,
    pub oldest_at: Option<SystemTime>,
    pub newest_at: Option<SystemTime>,
    pub delivering: bool,
    pub retention: Duration,
    pub pin_alarm_age: Option<Duration>,
    pub producers: Vec<Producer>,
    pub consumers: Vec<ConsumerStatus>,
    pub health: Vec<Health>,
}

/// The enabled consumer that is furthest behind: nothing past its cursor can be trimmed.
pub(super) fn retention_floor(consumers: &[Consumer]) -> Option<&Consumer> {
    consumers
        .iter()
        .filter(|consumer| consumer.enabled)
        .min_by_key(|consumer| consumer.cursor)
}

fn elapsed(now: SystemTime, since: SystemTime) -> Duration {
    now.duration_since(since).unwrap_or_default()
}

fn per_hour(count: i64, window: Duration) -> f64 {
    count as f64 / golang::hours(window)
}

fn producer(row: super::ProducerRow, rows: i64) -> Producer {
    let sustained_per_hour = per_hour(row.recent[1], SURGE_WINDOW);
    let baseline_per_hour = per_hour(row.recent[2], BASELINE_WINDOW);
    let mut surge = None;
    for (window, rate) in [
        (SURGE_WINDOW, sustained_per_hour),
        (BASELINE_WINDOW, baseline_per_hour),
    ] {
        if rate >= SURGE_RATE_PER_HOUR && surge.is_none_or(|(_, highest)| rate > highest) {
            surge = Some((window, rate));
        }
    }
    Producer {
        name: row.name,
        events: row.events,
        bytes: row.bytes,
        subjects: row.subjects,
        share: row.events as f64 / rows as f64,
        recent_per_hour: per_hour(row.recent[0], RECENT_WINDOW),
        baseline_per_hour,
        sustained_per_hour,
        surge,
    }
}

impl Bus {
    async fn event_time_at(&self, seq: i64) -> Option<SystemTime> {
        self.log().event_time_at(seq).await.ok().flatten()
    }

    async fn consumer_statuses(
        &self,
        consumers: Vec<Consumer>,
        head: i64,
        now: SystemTime,
    ) -> Vec<ConsumerStatus> {
        let floor = retention_floor(&consumers).map(|floor| floor.name.clone());
        let mut statuses = Vec::with_capacity(consumers.len());
        for consumer in consumers {
            let lag = (head - consumer.cursor).max(0);
            let oldest_unread_at = match lag {
                0 => None,
                _ => self.event_time_at(consumer.cursor + 1).await,
            };
            let holds_retention_floor = floor.as_ref() == Some(&consumer.name);
            let mut pin = None;
            if let (true, true, Some(threshold), Some(oldest)) = (
                holds_retention_floor,
                lag > 0,
                self.pin_alarm_age,
                oldest_unread_at,
            ) && elapsed(now, oldest) >= threshold
            {
                pin = Some(Pin {
                    consumer: consumer.name.clone(),
                    cursor: consumer.cursor,
                    events: lag,
                    bytes: self
                        .log()
                        .pending_bytes(consumer.cursor)
                        .await
                        .unwrap_or_default(),
                    oldest_unread_at: oldest,
                    age: elapsed(now, oldest),
                    threshold,
                });
            }
            statuses.push(ConsumerStatus {
                name: consumer.name,
                cursor: consumer.cursor,
                lag,
                filter: consumer.filter,
                enabled: consumer.enabled,
                updated_at: consumer.updated_at,
                live: false,
                stalled: String::new(),
                halted: String::new(),
                oldest_unread_at,
                holds_retention_floor,
                pin,
            });
        }
        statuses
    }

    pub async fn status(&self) -> Result<Status> {
        let now = self.now();
        let (earliest, head) = self.log().bounds().await?;
        let consumers = self.log().consumers().await?;
        let cutoffs = vec![
            now - RECENT_WINDOW,
            now - SURGE_WINDOW,
            now - BASELINE_WINDOW,
        ];
        let producers = self.log().producers(cutoffs).await?;
        let rows = producers.iter().map(|producer| producer.events).sum();
        let bytes = producers.iter().map(|producer| producer.bytes).sum();
        let (oldest_at, newest_at) = match rows {
            0 => (None, None),
            _ => (
                self.event_time_at(earliest).await,
                self.event_time_at(head).await,
            ),
        };
        let mut consumers = self.consumer_statuses(consumers, head, now).await;
        let delivering = {
            let registered = self.consumers.lock().await;
            for status in &mut consumers {
                let named = |d: &&std::sync::Arc<Durable>| d.name == status.name;
                if let Some(durable) = registered.durables.iter().find(named) {
                    let state = durable.state.lock();
                    status.live = true;
                    status.stalled = state.stalled.clone();
                    status.halted = state.halted.clone();
                }
            }
            registered.started && !registered.durables.is_empty()
        };
        let mut status = Status {
            head,
            earliest,
            rows,
            bytes,
            oldest_at,
            newest_at,
            delivering,
            retention: self.retention(),
            pin_alarm_age: self.pin_alarm_age,
            producers: producers
                .into_iter()
                .map(|row| producer(row, rows))
                .collect(),
            consumers,
            health: Vec::new(),
        };
        status.health = health(&status, now);
        Ok(status)
    }

    pub async fn pins(&self) -> std::result::Result<Vec<Pin>, String> {
        if self.pin_alarm_age.is_none() {
            return Ok(Vec::new());
        }
        let now = self.now();
        let bounds = self.log().bounds().await;
        let (_, head) = bounds.map_err(|err| format!("reading log bounds: {err}"))?;
        let consumers = self.log().consumers().await;
        let consumers = consumers.map_err(|err| format!("listing consumers: {err}"))?;
        let statuses = self.consumer_statuses(consumers, head, now).await;
        Ok(statuses
            .into_iter()
            .filter_map(|consumer| consumer.pin)
            .collect())
    }
}

fn consumer_health(c: &ConsumerStatus, delivering: bool, now: SystemTime) -> Option<Health> {
    let unmoved = c.updated_at.map(|at| elapsed(now, at));
    let (level, kind, message) = if !c.halted.is_empty() {
        let message = format!(
            "consumer {} halted at seq {} and is not retrying: {}",
            c.name,
            c.cursor + 1,
            c.halted
        );
        (ERROR, CONSUMER_HALTED, message)
    } else if !c.stalled.is_empty() {
        let message = format!(
            "consumer {} is stalled at seq {} and is retrying: {}",
            c.name,
            c.cursor + 1,
            c.stalled
        );
        (ERROR, CONSUMER_STALLED, message)
    } else if let (true, true, Some(unmoved)) = (
        c.enabled,
        c.lag > 0,
        unmoved.filter(|age| *age >= STALL_AGE),
    ) {
        let mut message = format!(
            "consumer {} is {} behind and not advancing; its cursor has not moved for {}",
            c.name,
            events(c.lag),
            round_duration(unmoved)
        );
        if let Some(oldest) = c.oldest_unread_at {
            message += &format!(
                ", and its oldest unread event has waited {}",
                round_duration(elapsed(now, oldest))
            );
        }
        (ERROR, CONSUMER_LAGGING, message)
    } else if delivering && c.enabled && !c.live {
        let message = format!(
            "consumer {} is registered and enabled but has no delivery loop in this daemon, so nothing is reading its {} backlog",
            c.name,
            events(c.lag)
        );
        (WARN, CONSUMER_NOT_LIVE, message)
    } else if !c.enabled {
        let message = format!(
            "consumer {} is disabled: it is not being delivered to, and it does not hold retention open — once trimming passes its cursor at seq {}, enabling it resumes at head with a logged gap",
            c.name, c.cursor
        );
        (WARN, CONSUMER_DISABLED, message)
    } else {
        return None;
    };
    Some(Health {
        level,
        kind,
        subject: c.name.clone(),
        message,
    })
}

fn health(status: &Status, now: SystemTime) -> Vec<Health> {
    let consumers = status
        .consumers
        .iter()
        .filter_map(|consumer| consumer_health(consumer, status.delivering, now));
    let pinned = status.consumers.iter().filter_map(|consumer| {
        consumer.pin.as_ref().map(|pin| Health {
            level: WARN,
            kind: RETENTION_PINNED,
            subject: consumer.name.clone(),
            message: pin.to_string(),
        })
    });
    let surging = status.producers.iter().filter_map(|producer| {
        producer.surge.map(|(window, rate)| Health {
            level: WARN,
            kind: PRODUCER_SURGING,
            subject: producer.name.clone(),
            message: format!(
                "producer {} is publishing {rate:.0} events/hour sustained over the last {}, past the {SURGE_RATE_PER_HOUR:.0}/hour tripwire; it holds {} ({:.0}% of the log) across {} subject(s)",
                producer.name,
                round_duration(window),
                events(producer.events),
                producer.share * 100.0,
                producer.subjects
            ),
        })
    });
    let mut health: Vec<Health> = consumers.chain(pinned).chain(surging).collect();
    health.sort_by_key(|health| health.level != ERROR);
    health
}

impl std::fmt::Display for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "consumer {} has pinned the retention floor at seq {} for {}, past the {} tripwire: nothing below it can be trimmed, and the log is holding {} ({}) it has not read",
            self.consumer,
            self.cursor,
            round_duration(self.age),
            limit_duration(self.threshold),
            events(self.events),
            human_bytes(self.bytes)
        )
    }
}

fn events(count: i64) -> String {
    match count {
        1 => "1 event".into(),
        _ => format!("{} events", human_count(count)),
    }
}

fn human_count(count: i64) -> String {
    let digits = count.to_string();
    let mut grouped = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

fn human_bytes(bytes: i64) -> String {
    match bytes {
        0x10_0000.. => format!("{:.1} MB", bytes as f64 / f64::from(1 << 20)),
        0x400.. => format!("{:.1} KB", bytes as f64 / f64::from(1 << 10)),
        _ => format!("{bytes} B"),
    }
}

fn round_duration(d: Duration) -> String {
    let (hours, minutes) = (golang::hours(d), d.as_secs() / 60 % 60);
    match d.as_secs() {
        172_800.. => format!("{:.0}d", hours / 24.0),
        3_600.. if minutes != 0 => format!("{}h{minutes}m", d.as_secs() / 3_600),
        3_600.. => format!("{hours:.0}h"),
        60.. => format!("{:.0}m", golang::minutes(d)),
        _ => format!("{:.0}s", d.as_secs_f64()),
    }
}

fn limit_duration(d: Duration) -> String {
    let total = golang::round(d, Duration::from_secs(1)).as_secs();
    match (total / 3_600, total / 60 % 60, total % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, 0) => format!("{m}m"),
        (0, m, s) => format!("{m}m{s}s"),
        (h, 0, 0) => format!("{h}h"),
        (h, m, 0) => format!("{h}h{m}m"),
        (h, m, s) => format!("{h}h{m}m{s}s"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_read_as_gos_do() {
        let seconds = Duration::from_secs;
        for (d, rounded, limit) in [
            (Duration::from_millis(400), "0s", "0s"),
            (Duration::from_millis(500), "0s", "1s"),
            (Duration::from_millis(1500), "2s", "2s"),
            (seconds(59), "59s", "59s"),
            (seconds(90), "2m", "1m30s"),
            (seconds(150), "2m", "2m30s"),
            (seconds(3_599), "60m", "59m59s"),
            (seconds(3_600), "1h", "1h"),
            (seconds(3_659), "1h", "1h0m59s"),
            (seconds(5_400), "1h30m", "1h30m"),
            (seconds(172_799), "47h59m", "47h59m59s"),
            (seconds(216_000), "2d", "60h"),
        ] {
            assert_eq!(
                (round_duration(d), limit_duration(d)),
                (rounded.into(), limit.into()),
                "{d:?}"
            );
        }
        for (count, text) in [
            (0, "0 events"),
            (1, "1 event"),
            (999, "999 events"),
            (1_000, "1,000 events"),
            (12_345_678, "12,345,678 events"),
        ] {
            assert_eq!(events(count), text);
        }
        for (bytes, text) in [
            (1_023, "1023 B"),
            (1_024, "1.0 KB"),
            (1_048_575, "1024.0 KB"),
            (1_572_864, "1.5 MB"),
        ] {
            assert_eq!(human_bytes(bytes), text);
        }
    }
}
