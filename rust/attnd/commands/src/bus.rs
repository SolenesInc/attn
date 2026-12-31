use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use attn::go::tabwriter;
use attn_foundation::config;
use attn_rt::bus::{
    BASELINE_WINDOW, Bus, ConsumerStatus, EventLog, Logf, Producer, RECENT_WINDOW,
    SURGE_RATE_PER_HOUR, SURGE_WINDOW, Status,
};
use attn_rt::gojson::write_float;
use attn_rt::{bus, clock, golang};
use attn_schema::open_current_store;
use attn_store::{Store, trim_garden_receipts};
use serde::Serialize;

use crate::analytics::{UNKNOWN_COMMAND, UNKNOWN_FLAG, exit, record_usage_error, set_command_path};
use crate::db::{stamp_to_stderr, store_over};
use crate::is_help_arg;
use attnd_base::commands::{block_on, disk};
use attnd_base::daemon::bus::{COMPACTABLE, LEAVES_ONCE_READ};
use attnd_base::{errprint, errprintln, outprint, outprintln};

const HELP: &str = r#"usage: attn bus <command>

commands:
  status [--json]
        show the event log's live window, how many events it holds and what
        they weigh; every fact class writing to it with its share and its
        recent rates, loudest first; every registered consumer's cursor,
        filter, enabled bit, and lag (head - cursor, plus how long its oldest
        unread event has waited); and what is wrong with any of it.

        Whichever enabled consumer sits lowest is tagged "(retention floor)".
        Once it has held that position past the alarm's tripwire it is tagged
        "(PINNING <size>)" instead, and the same crossing writes a warning
        notification — the log is growing for as long as that lasts.

        ATTN_BUS_PIN_ALARM_AGE moves that tripwire (a duration, or 0 to turn it
        off). The daemon reads it to decide when to warn; this command reads it
        from its own environment to decide what to tag, so set it for both when
        you move it, or the table and the notification will disagree.

  trim
        run one retention pass now instead of waiting for the daemon's hourly
        tick: drop events past the age window, reduce the compactable fact
        classes to the newest event per subject, and drop the events that hold
        the text of a message. All stop at the cursor floor, so nothing an
        enabled consumer has yet to read is removed — a lagging consumer pins
        the log, and bus status shows the lag.

        ATTN_BUS_RETENTION moves the age window (a duration). It is thirty days
        by default, so a pass over a database younger than that removes nothing
        however far behind a consumer is; moving it is how a trim is watched
        doing anything at all. Set it for the daemon too, or its hourly pass and
        this one keep different windows.

  disable <consumer>
        stop delivering to a consumer. Its cursor is preserved, but a disabled
        consumer no longer holds the retention window open.

  enable <consumer>
        resume delivery from wherever the consumer's cursor stands.
"#;

pub fn run(args: &[String]) {
    let Some((word, rest)) = args.split_first().filter(|(word, _)| !is_help_arg(word)) else {
        return outprint!("{HELP}");
    };
    match word.as_str() {
        "status" => {
            set_command_path("bus status");
            block_on(status(rest));
        }
        "trim" => {
            set_command_path("bus trim");
            block_on(trim(rest));
        }
        "enable" => {
            set_command_path("bus enable");
            block_on(set_enabled(rest, true));
        }
        "disable" => {
            set_command_path("bus disable");
            block_on(set_enabled(rest, false));
        }
        _ => {
            record_usage_error("bus", UNKNOWN_COMMAND);
            errprintln!("bus: unknown command {}", golang::quote(word));
            errprint!("{HELP}");
            exit(2);
        }
    }
}

#[derive(Serialize)]
struct StatusJson<'a> {
    earliest: i64,
    head: i64,
    rows: i64,
    bytes: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    oldest_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    newest_at: Option<String>,
    delivering: bool,
    #[serde(serialize_with = "write_float")]
    retention_seconds: f64,
    #[serde(serialize_with = "write_float")]
    surge_rate_per_hour: f64,
    #[serde(serialize_with = "write_float")]
    surge_window_seconds: f64,
    #[serde(serialize_with = "write_float")]
    recent_window_seconds: f64,
    #[serde(serialize_with = "write_float")]
    baseline_window_seconds: f64,
    #[serde(serialize_with = "write_float")]
    pin_alarm_seconds: f64,
    producers: Vec<ProducerJson<'a>>,
    consumers: Vec<ConsumerJson<'a>>,
    health: Vec<HealthJson<'a>>,
}

#[derive(Serialize)]
struct ProducerJson<'a> {
    name: &'a str,
    events: i64,
    bytes: i64,
    subjects: i64,
    #[serde(serialize_with = "write_float")]
    share: f64,
    #[serde(serialize_with = "write_float")]
    recent_per_hour: f64,
    #[serde(serialize_with = "write_float")]
    baseline_per_hour: f64,
    #[serde(serialize_with = "write_float")]
    sustained_per_hour: f64,
    #[serde(serialize_with = "write_float")]
    surge_per_hour: f64,
    #[serde(serialize_with = "write_float")]
    surge_window_seconds: f64,
    surging: bool,
}

#[derive(Serialize)]
struct ConsumerJson<'a> {
    name: &'a str,
    cursor: i64,
    lag: i64,
    filter: &'a str,
    enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated_at: Option<String>,
    live: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    stalled: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    oldest_unread_at: Option<String>,
    holds_retention_floor: bool,
    pin_alarm: bool,
    pinned_bytes: i64,
}

#[derive(Serialize)]
struct HealthJson<'a> {
    level: &'a str,
    kind: &'a str,
    subject: &'a str,
    message: &'a str,
}

/// Go's alarm age of -1 ns, which stands for an alarm that is off.
const ALARM_OFF_SECONDS: f64 = -1e-9;

fn status_json(status: &Status) -> StatusJson<'_> {
    StatusJson {
        earliest: status.earliest,
        head: status.head,
        rows: status.rows,
        bytes: status.bytes,
        oldest_at: status.oldest_at.map(golang::rfc3339),
        newest_at: status.newest_at.map(golang::rfc3339),
        delivering: status.delivering,
        retention_seconds: status.retention.as_secs_f64(),
        surge_rate_per_hour: SURGE_RATE_PER_HOUR,
        surge_window_seconds: SURGE_WINDOW.as_secs_f64(),
        recent_window_seconds: RECENT_WINDOW.as_secs_f64(),
        baseline_window_seconds: BASELINE_WINDOW.as_secs_f64(),
        pin_alarm_seconds: status
            .pin_alarm_age
            .map_or(ALARM_OFF_SECONDS, |age| age.as_secs_f64()),
        producers: status.producers.iter().map(producer_json).collect(),
        consumers: status.consumers.iter().map(consumer_json).collect(),
        health: status
            .health
            .iter()
            .map(|health| HealthJson {
                level: health.level,
                kind: health.kind,
                subject: &health.subject,
                message: &health.message,
            })
            .collect(),
    }
}

fn producer_json(producer: &Producer) -> ProducerJson<'_> {
    let (surge_window, surge_per_hour) = producer.surge.unwrap_or_default();
    ProducerJson {
        name: &producer.name,
        events: producer.events,
        bytes: producer.bytes,
        subjects: producer.subjects,
        share: producer.share,
        recent_per_hour: producer.recent_per_hour,
        baseline_per_hour: producer.baseline_per_hour,
        sustained_per_hour: producer.sustained_per_hour,
        surge_per_hour,
        surge_window_seconds: surge_window.as_secs_f64(),
        surging: producer.surge.is_some(),
    }
}

fn consumer_json(consumer: &ConsumerStatus) -> ConsumerJson<'_> {
    ConsumerJson {
        name: &consumer.name,
        cursor: consumer.cursor,
        lag: consumer.lag,
        filter: &consumer.filter,
        enabled: consumer.enabled,
        updated_at: consumer.updated_at.map(golang::rfc3339),
        live: consumer.live,
        stalled: &consumer.stalled,
        oldest_unread_at: consumer.oldest_unread_at.map(golang::rfc3339),
        holds_retention_floor: consumer.holds_retention_floor,
        pin_alarm: consumer.pin.is_some(),
        pinned_bytes: consumer.pin.as_ref().map_or(0, |pin| pin.bytes),
    }
}

async fn status(args: &[String]) {
    let mut as_json = false;
    for arg in args {
        match arg.as_str() {
            "--json" => as_json = true,
            arg if is_help_arg(arg) => return outprint!("{HELP}"),
            arg => {
                record_usage_error("bus status", UNKNOWN_FLAG);
                errprintln!("bus status: unknown flag {}", golang::quote(arg));
                exit(2);
            }
        }
    }
    let store = open_store();
    let retention = bus::retention_from_env(log_to_stderr);
    let pin_alarm_age = bus::pin_alarm_age_from_env(log_to_stderr);
    let bus = over(&store, Arc::new(|_| {}), retention, pin_alarm_age).await;
    let status = bus.status().await.unwrap_or_else(|err| {
        errprintln!("bus status: {err}");
        exit(1);
    });
    match as_json {
        true => match golang::json_indent(&status_json(&status)) {
            Ok(json) => outprintln!("{json}"),
            Err(err) => {
                errprintln!("bus status: {err}");
                exit(1);
            }
        },
        false => outprint!("{}", describe(&status, clock::process().wall())),
    }
    let _ = store.close().await;
}

const PRODUCER_LINES: usize = 15;

fn describe(status: &Status, now: SystemTime) -> String {
    let retention = human_age(nanos(status.retention));
    let mut text = match status.rows {
        0 => format!("log: seq {}, empty; retention {retention}", status.head),
        rows => format!(
            "log: seq {}..{}, {rows} event(s) holding {}",
            status.earliest,
            status.head,
            human_bytes(status.bytes)
        ),
    };
    if let Some(oldest) = status.oldest_at {
        let old = human_age(nanos_between(oldest, now));
        text += &format!("; oldest {old} old, retention {retention}");
    }
    text.push('\n');
    if !status.producers.is_empty() {
        text += &describe_producers(&status.producers);
    }
    text.push('\n');
    text += &match status.consumers.is_empty() {
        true => "no registered consumers: every subscriber on this bus is ephemeral,\nso nothing holds a cursor and nothing pins retention.\n".into(),
        false => describe_consumers(&status.consumers, now),
    };
    if !status.health.is_empty() {
        text.push('\n');
        for health in &status.health {
            text += &format!("{}: {}\n", health.level.to_uppercase(), health.message);
        }
    }
    if !status.delivering {
        text += "\n(read from the database, not from the daemon: whether a consumer's\ndelivery loop is actually running is not visible from here.)\n";
    }
    text
}

fn describe_producers(producers: &[Producer]) -> String {
    let (shown, rest) = producers.split_at(producers.len().min(PRODUCER_LINES));
    let mut table = "FACT\tEVENTS\tSHARE\tSUBJECTS\tBYTES\t1H/H\t24H/H\n".to_string();
    for producer in shown {
        table += &format!(
            "{}{}\t{}\t{:.1}%\t{}\t{}\t{:.0}\t{:.0}\n",
            producer.name,
            if producer.surge.is_some() { " !" } else { "" },
            producer.events,
            producer.share * 100.0,
            producer.subjects,
            human_bytes(producer.bytes),
            producer.recent_per_hour,
            producer.baseline_per_hour
        );
    }
    let mut text = format!(
        "\nproducers (rates per hour over the last {} and {}):\n{}",
        human_age(nanos(RECENT_WINDOW)),
        human_age(nanos(BASELINE_WINDOW)),
        tabwriter::format(&table)
    );
    if !rest.is_empty() {
        let events: i64 = rest.iter().map(|producer| producer.events).sum();
        let share = rest.iter().fold(0.0, |sum, producer| sum + producer.share);
        text += &format!(
            "... and {} quieter class(es) holding {events} event(s), {:.1}% of the log (--json lists every one)\n",
            rest.len(),
            share * 100.0
        );
    }
    text
}

fn describe_consumers(consumers: &[ConsumerStatus], now: SystemTime) -> String {
    let mut table = "CONSUMER\tCURSOR\tLAG\tOLDEST UNREAD\tENABLED\tFILTER\n".to_string();
    for consumer in consumers {
        let tag = match &consumer.pin {
            Some(pin) => format!(" (PINNING {})", human_bytes(pin.bytes)),
            None if consumer.holds_retention_floor => " (retention floor)".into(),
            None => String::new(),
        };
        let unread = consumer
            .oldest_unread_at
            .map_or("-".into(), |at| human_age(nanos_between(at, now)));
        table += &format!(
            "{}{tag}\t{}\t{}\t{unread}\t{}\t{}\n",
            consumer.name, consumer.cursor, consumer.lag, consumer.enabled, consumer.filter
        );
    }
    tabwriter::format(&table)
}

fn nanos(duration: Duration) -> i128 {
    duration.as_nanos() as i128
}

/// Below zero for an event of a clock that is ahead of this one.
fn nanos_between(from: SystemTime, to: SystemTime) -> i128 {
    match to.duration_since(from) {
        Ok(passed) => nanos(passed),
        Err(ahead) => -nanos(ahead.duration()),
    }
}

fn human_age(nanos: i128) -> String {
    const SECOND: i128 = 1_000_000_000;
    const MINUTE: i128 = 60 * SECOND;
    const HOUR: i128 = 60 * MINUTE;
    let count = |unit: i128| (nanos / unit) as f64 + (nanos % unit) as f64 / unit as f64;
    if nanos >= 48 * HOUR {
        format!("{:.0}d", count(HOUR) / 24.0)
    } else if nanos >= HOUR {
        format!("{:.0}h", count(HOUR))
    } else if nanos >= MINUTE {
        format!("{:.0}m", count(MINUTE))
    } else {
        format!("{:.0}s", count(SECOND))
    }
}

fn human_bytes(bytes: i64) -> String {
    const KB: i64 = 1 << 10;
    const MB: i64 = 1 << 20;
    match bytes {
        MB.. => format!("{:.1} MB", bytes as f64 / MB as f64),
        KB.. => format!("{:.1} KB", bytes as f64 / KB as f64),
        _ => format!("{bytes} B"),
    }
}

async fn trim(args: &[String]) {
    if let Some(arg) = args.first() {
        if is_help_arg(arg) {
            return outprint!("{HELP}");
        }
        record_usage_error("bus trim", UNKNOWN_FLAG);
        errprintln!("bus trim: unknown flag {}", golang::quote(arg));
        exit(2);
    }
    let store = open_store();
    let log = event_log(&store);
    let size = async || {
        log.size().await.unwrap_or_else(|err| {
            errprintln!("bus trim: measuring the log: {err}");
            exit(1);
        })
    };
    let (before, _) = size().await;
    let retention = bus::retention_from_env(log_to_stderr);
    let bus = over(&store, Arc::new(log_to_stderr), retention, None).await;
    let (removed, passed) = bus.trim().await;
    let (after, bytes) = size().await;
    outprintln!(
        "removed {removed} event(s); log now holds {after} of {before}, weighing {}",
        human_bytes(bytes)
    );
    if let Err(err) = passed {
        errprintln!("bus trim: {err}");
        exit(1);
    }
    let _ = store.close().await;
}

async fn set_enabled(args: &[String], enabled: bool) {
    let verb = if enabled { "enable" } else { "disable" };
    let name = match args {
        [name] if !name.trim().is_empty() => name.trim(),
        _ => {
            errprintln!("usage: attn bus {verb} <consumer>");
            exit(2);
        }
    };
    let store = open_store();
    let log = event_log(&store);
    let failed = |err| -> ! {
        errprintln!("bus {verb}: {err}");
        exit(1);
    };
    if log
        .consumer(name)
        .await
        .unwrap_or_else(|err| failed(err))
        .is_none()
    {
        errprintln!(
            "bus {verb}: no consumer named {} (see `attn bus status`)",
            golang::quote(name)
        );
        exit(1);
    }
    let now = clock::process().wall();
    let flipped = log.set_consumer_enabled(name, enabled, now).await;
    if !flipped.unwrap_or_else(|err| failed(err)) {
        errprintln!(
            "bus {verb}: consumer {} was removed while this command ran, so nothing was changed (see `attn bus status`)",
            golang::quote(name)
        );
        exit(1);
    }
    outprintln!("consumer {} {verb}d", golang::quote(name));
    let _ = store.close().await;
}

fn log_to_stderr(line: String) {
    errprintln!("{line}");
}

fn event_log(store: &Store) -> EventLog {
    EventLog::new(store.database(), Box::new(trim_garden_receipts))
}

async fn over(
    store: &Store,
    logf: Logf,
    retention: Duration,
    pin_alarm_age: Option<Duration>,
) -> Arc<Bus> {
    let options = bus::Options {
        log: event_log(store),
        logf,
        clock: clock::process(),
        retention,
        pin_alarm_age,
        compactable: COMPACTABLE,
        leaves_once_read: LEAVES_ONCE_READ,
    };
    Bus::new(options).await
}

fn open_store() -> Store {
    let path = config::db_path();
    let opened = disk(|fs| {
        let opened = open_current_store(fs, Path::new(&path), &stamp_to_stderr)
            .map_err(|err| err.to_string())?;
        store_over(&path, opened)
    });
    opened.unwrap_or_else(|err| {
        errprintln!("bus: {err}");
        exit(1);
    })
}
