use std::time::Duration;

use attn_protocol::{
    AgentInboxBatchResult, BusConsumerStatus, BusSetConsumerEnabledMessage,
    BusSetConsumerEnabledResultMessage, BusStatusGetMessage, BusStatusResultMessage,
    SeedPlantResult,
};
use attn_testworld::{App, World, register_sessions};
use serde_json::{Value, json};
use uuid::Uuid;

fn bus_status(app: &App) -> BusStatusResultMessage {
    let request_id = Uuid::new_v4().to_string();
    let status: BusStatusResultMessage = app.request(
        &BusStatusGetMessage {
            request_id: request_id.clone(),
            ..BusStatusGetMessage::new()
        },
        "bus_status_result",
        |m: &BusStatusResultMessage| m.request_id == request_id,
    );
    assert!(status.success, "bus_status_get: {:?}", status.error);
    status
}

fn consumer<'a>(status: &'a BusStatusResultMessage, name: &str) -> &'a BusConsumerStatus {
    status
        .consumers
        .iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| {
            panic!(
                "bus status lists no consumer {name}: {:?}",
                status.consumers
            )
        })
}

fn set_consumer_enabled(app: &App, name: &str, enabled: bool) {
    let request_id = Uuid::new_v4().to_string();
    let result: BusSetConsumerEnabledResultMessage = app.request(
        &BusSetConsumerEnabledMessage {
            request_id: request_id.clone(),
            consumer: name.into(),
            enabled,
            ..BusSetConsumerEnabledMessage::new()
        },
        "bus_set_consumer_enabled_result",
        |m: &BusSetConsumerEnabledResultMessage| m.request_id == request_id,
    );
    assert!(
        result.success,
        "set {name} enabled={enabled}: {:?}",
        result.error
    );
}

#[test]
fn garden_seed_bells_resumes_at_head_after_trim_and_delivers_later_bells() {
    let mut w = World::with_env(&[], &[("ATTN_BUS_RETENTION", "1h")]);
    let app = w.app();
    let cli = w.client();
    register_sessions(&w, &cli, &["watcher", "writer"]);

    let watched: SeedPlantResult =
        cli.run_as("writer", "seed plant", json!({"title": "Watched seed"}));
    let _: Value = cli.run_as("watcher", "seed watch", json!({"seed": watched.id}));
    w.settle();

    let before = bus_status(&app);
    let bells_before = consumer(&before, "garden-seed-bells");
    assert!(bells_before.enabled, "{bells_before:?}");
    assert!(bells_before.cursor > 0, "{bells_before:?}");
    let cursor_before = bells_before.cursor;

    set_consumer_enabled(&app, "garden-seed-bells", false);

    let _: SeedPlantResult = cli.run_as(
        "writer",
        "seed plant",
        json!({"title": "Planted while disabled"}),
    );
    w.settle();
    let disabled = bus_status(&app);
    let bells_disabled = consumer(&disabled, "garden-seed-bells");
    assert!(!bells_disabled.enabled, "{bells_disabled:?}");
    assert_eq!(bells_disabled.cursor, cursor_before, "{bells_disabled:?}");
    assert!(disabled.head > cursor_before, "{disabled:?}");

    w.advance(Duration::from_secs(2 * 3600 + 60));
    let trimmed = bus_status(&app);
    assert!(
        trimmed.earliest > cursor_before + 1,
        "expected trim past cursor {cursor_before}, got earliest={} head={}",
        trimmed.earliest,
        trimmed.head
    );

    set_consumer_enabled(&app, "garden-seed-bells", true);
    w.settle();

    let resumed = bus_status(&app);
    let bells_resumed = consumer(&resumed, "garden-seed-bells");
    assert!(bells_resumed.enabled, "{bells_resumed:?}");
    assert!(
        bells_resumed.cursor >= trimmed.head,
        "expected cursor >= trimmed head {}, got {bells_resumed:?}",
        trimmed.head
    );
    assert!(bells_resumed.stalled.is_empty(), "{bells_resumed:?}");
    assert!(
        !resumed
            .health
            .iter()
            .any(|h| h.subject == "garden-seed-bells" && h.level == "error"),
        "{:?}",
        resumed.health
    );

    let logged = w.attn(
        &[
            "debug",
            "daemon-log",
            "--tail",
            "0",
            "--grep",
            "bus: consumer garden-seed-bells resumed at head",
        ],
        "",
    );
    assert!(logged.accepted, "daemon-log stderr: {}", logged.stderr);
    assert!(
        logged
            .stdout
            .contains("event(s) were trimmed before its cursor"),
        "expected logged trim gap, got:\n{}",
        logged.stdout
    );

    let _: Value = cli.run_as(
        "writer",
        "seed note",
        json!({"seed": watched.id, "text": "after gap recovery", "ring": true}),
    );
    w.settle();

    let inbox: AgentInboxBatchResult = cli.run_as("watcher", "agent inbox", json!({}));
    assert_eq!(inbox.items.len(), 1, "{:?}", inbox.items);
    assert!(
        inbox.items[0].content.contains(&watched.id),
        "{:?}",
        inbox.items
    );
}
