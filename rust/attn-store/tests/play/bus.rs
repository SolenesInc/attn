use std::time::SystemTime;

use attn_rt::bus::Event;
use attn_rt::bus::log::{Consumer, EventLog};
use attn_store::{Result, Store, trim_garden_receipts};
use serde_json::{Value, json};

use super::{Given, time, told};

fn event(event: Event) -> Value {
    json!({
        "seq": event.seq, "name": event.name, "subject": event.subject, "payload": event.payload,
        "source": event.source, "created_at": time(event.created_at),
    })
}

fn consumer(consumer: Consumer, pins: bool) -> Value {
    json!({
        "name": consumer.name, "cursor": consumer.cursor, "filter": consumer.filter,
        "enabled": consumer.enabled, "pins_retention": pins, "updated_at": time(consumer.updated_at),
    })
}

pub async fn answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "AppendBusEventOnce"
        | "AppendBusEventOnceReplacingSource"
        | "AppendGardenSeedFileObservation"
        | "AppendGardenSeedFileTransferObservation" => append(store, op, given).await,
        "GardenSeedsWithFileObservation" => store
            .garden_seeds_with_file_observation()
            .await
            .map(|seeds| seeds.into_iter().map(|seed| (seed, true)).collect()),
        "AppendBusEvents"
        | "NewestBusEventAt"
        | "BusEventsSince"
        | "BusEventsNamedBetween"
        | "BusEventsAbout"
        | "BusBounds"
        | "GetBusConsumer"
        | "SaveBusConsumer"
        | "SetBusConsumerCursor"
        | "SetBusConsumerEnabled"
        | "DeleteBusConsumer"
        | "ListBusConsumers"
        | "TrimBusEvents"
        | "CompactBusEvents"
        | "BusProducers"
        | "BusPendingBytes"
        | "BusEventTimeAt" => log(store, op, given).await,
        _ => return None,
    })
}

async fn append(store: &Store, op: &str, given: &mut Given<'_>) -> Result<Value> {
    let now = |given: &mut Given<'_>| given.time().expect("a time");
    told(match op {
        "AppendBusEventOnce" => {
            let (kind, source, event) = (given.text(), given.text(), given.event());
            let now = now(given);
            store
                .append_bus_event_once(&kind, &source, event, now)
                .await?
        }
        "AppendBusEventOnceReplacingSource" => {
            let (kind, source, replaced) = (given.text(), given.text(), given.text());
            let (event, now) = (given.event(), now(given));
            store
                .append_bus_event_once_replacing_source(&kind, &source, &replaced, event, now)
                .await?
        }
        "AppendGardenSeedFileObservation" => {
            let (checksum, event) = (given.text(), given.event());
            let now = now(given);
            store
                .append_garden_seed_file_observation(&checksum, event, now)
                .await?
        }
        _ => {
            let (source, replaced, checksum) = (given.text(), given.text(), given.text());
            let (event, now) = (given.event(), now(given));
            store
                .append_garden_seed_file_transfer_observation(
                    &source, &replaced, &checksum, event, now,
                )
                .await?
        }
    })
}

async fn log(store: &Store, op: &str, given: &mut Given<'_>) -> Result<Value> {
    let log = EventLog::new(store.database(), Box::new(trim_garden_receipts));
    let now = |given: &mut Given<'_>| -> SystemTime { given.time().expect("a time") };
    let events = |events: Vec<Event>| -> Value { events.into_iter().map(event).collect() };
    match op {
        "AppendBusEvents" => told(log.append(given.events(), now(given)).await?),
        "NewestBusEventAt" => Ok(time(log.newest_at().await?)),
        "BusEventsSince" => Ok(events(log.since(given.take(), given.take()).await?)),
        "BusEventsNamedBetween" => {
            let (after, through, pattern) = (given.take(), given.take(), given.text());
            Ok(events(
                log.named_between(after, through, &pattern, given.take())
                    .await?,
            ))
        }
        "BusEventsAbout" => {
            let (name, subjects) = (given.text(), given.take());
            Ok(events(
                log.about(&name, subjects, given.take(), given.take())
                    .await?,
            ))
        }
        "BusBounds" => told(log.bounds().await?),
        "GetBusConsumer" => {
            let found = log.consumer(&given.text()).await?;
            let none = Consumer {
                name: String::new(),
                cursor: 0,
                filter: String::new(),
                enabled: false,
                updated_at: None,
            };
            let known = found.is_some();
            Ok(json!([consumer(found.unwrap_or(none), false), known]))
        }
        "SaveBusConsumer" => {
            let saved: Value = given.take();
            let saved = Consumer {
                name: saved["name"].as_str().unwrap_or_default().into(),
                cursor: saved["cursor"].as_i64().unwrap_or_default(),
                filter: saved["filter"].as_str().unwrap_or_default().into(),
                enabled: saved["enabled"].as_bool().unwrap_or_default(),
                updated_at: None,
            };
            told(log.save_consumer(saved, now(given)).await?)
        }
        "SetBusConsumerCursor" => told(
            log.set_cursor(&given.text(), given.take(), now(given))
                .await?,
        ),
        "SetBusConsumerEnabled" => told(
            log.set_consumer_enabled(&given.text(), given.take(), now(given))
                .await?,
        ),
        "DeleteBusConsumer" => told(log.delete_consumer(&given.text()).await?),
        "ListBusConsumers" => {
            let listed = log.consumers().await?.into_iter();
            Ok(listed
                .map(|found| {
                    let pins = found.enabled;
                    consumer(found, pins)
                })
                .collect())
        }
        "TrimBusEvents" => told(log.trim(now(given)).await?),
        "CompactBusEvents" => {
            let names: Vec<String> = given.take();
            let names: Vec<&'static str> = names.into_iter().map(|name| &*name.leak()).collect();
            told(log.compact(names.leak(), given.take()).await?)
        }
        "BusProducers" => {
            let cutoffs: Vec<String> = given.take();
            let cutoffs = cutoffs
                .iter()
                .map(|at| attn_rt::golang::parse_rfc3339(at).unwrap());
            let producers = log.producers(cutoffs.collect()).await?.into_iter();
            Ok(producers
                .map(|p| json!({"name": p.name, "events": p.events, "bytes": p.bytes, "subjects": p.subjects, "recent": p.recent}))
                .collect())
        }
        "BusPendingBytes" => told(log.pending_bytes(given.take()).await?),
        _ => {
            let at = log.event_time_at(given.take()).await?;
            Ok(json!([time(at), at.is_some()]))
        }
    }
}
