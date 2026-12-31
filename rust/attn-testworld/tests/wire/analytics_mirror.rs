use attn_protocol::go_values::{STATE_WAITING_INPUT, STATE_WORKING};
use attn_protocol::{
    BusConsumerStatus, BusSetConsumerEnabledMessage, BusSetConsumerEnabledResultMessage,
    BusStatusGetMessage, BusStatusResultMessage, ListAnalyticsRecordsMessage,
    ListAnalyticsRecordsResultMessage,
};
use attn_testworld::{App, CLAUDE, World};
use serde_json::Value;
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

fn list_bus_analytics(app: &App) -> Vec<Value> {
    let request_id = Uuid::new_v4().to_string();
    let listed: ListAnalyticsRecordsResultMessage = app.request(
        &ListAnalyticsRecordsMessage {
            request_id: Some(request_id.clone()),
            stream: Some("bus".into()),
            limit: 1000,
            ..ListAnalyticsRecordsMessage::new()
        },
        "list_analytics_records_result",
        |m: &ListAnalyticsRecordsResultMessage| m.request_id == request_id,
    );
    assert!(listed.success, "list_analytics_records: {:?}", listed.error);
    listed
        .records
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|row| serde_json::from_str(&row.record).unwrap())
        .collect()
}

#[test]
fn a_delayed_analytics_record_keeps_the_state_at_its_event() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    app.set("analytics.enabled", "true");
    w.settle();

    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let run = w.launched(&session);
    app.type_line(&session, "first turn");
    run.prompted();
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });
    w.settle();

    set_consumer_enabled(&app, "analytics-mirror", false);
    let cursor_before = consumer(&bus_status(&app), "analytics-mirror").cursor;

    run.reply("Done. <!-- attn:state=waiting_input -->");
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::WaitingInput
    });

    app.type_line(&session, "second turn");
    run.prompted();
    app.await_session(&session, |s| {
        s.state == attn_protocol::SessionState::Working
    });

    set_consumer_enabled(&app, "analytics-mirror", true);
    w.settle();

    let states: Vec<String> = list_bus_analytics(&app)
        .into_iter()
        .filter(|record| {
            record["name"] == "session.state.changed"
                && record["seq"].as_i64().unwrap_or_default() > cursor_before
        })
        .filter_map(|record| {
            record["props"]["session"]["state"]
                .as_str()
                .map(String::from)
        })
        .collect();

    assert!(
        states.iter().any(|state| state == STATE_WAITING_INPUT),
        "delayed analytics mirror stamped session.state.changed with live state instead of carried core: {states:?}"
    );
    assert_eq!(
        states.last().map(String::as_str),
        Some(STATE_WORKING),
        "expected trailing working state in mirrored session.state.changed records: {states:?}"
    );
}
