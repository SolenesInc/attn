use std::time::Duration;

use attn_protocol::Session;
use attn_protocol::go_values::STATE_IDLE;
use attn_testworld::{App, World, queried_session};
use serde_json::{Value, json};

fn rests_at_a_limit(session: &Session) -> bool {
    session.state == attn_protocol::SessionState::Idle
        && session.failure == Some(attn_protocol::ChatFailureKind::RateLimited)
}

fn rests_well(session: &Session) -> bool {
    session.state == attn_protocol::SessionState::Idle && session.failure.is_none()
}

fn an_answered_chat() -> (World, App, String, Session) {
    let mut w = World::with_attnx_providers();
    let app = w.app();
    let chat = w.attnx_chat(&app);
    app.say_to_chat(&chat, "first");
    let working = app.await_session(&chat, |session| {
        session.state == attn_protocol::SessionState::Working
    });
    let answered = app.await_state_after(&working, rests_well);
    (w, app, chat, answered)
}

/// What has the stand-in reach a limit that resets in an hour.
fn a_limit(w: &World) -> String {
    format!("limit {}", w.now().as_millisecond() + 3_600_000)
}

#[test]
fn retry_asks_a_provider_again_though_its_limit_has_not_reset() {
    let (w, app, chat, answered) = an_answered_chat();
    app.say_to_chat(&chat, &a_limit(&w));
    let failed = app.await_state_after(&answered, rests_at_a_limit);
    app.continue_chat(&chat);
    app.await_state_after(&failed, rests_well);
}

#[test]
fn a_chat_that_went_on_from_before_its_failed_turn_is_not_marked_as_failed_after_a_restart() {
    let (mut w, app, chat, answered) = an_answered_chat();
    app.say_to_chat(&chat, "noCredit");
    let failed = app.await_state_after(&answered, |session| session.failure.is_some());
    app.say_from(&chat, Some(0), "again");
    app.await_state_after(&failed, rests_well);

    w.restart();
    let _app = w.app();
    w.settle();
    let shown = queried_session(&w.client(), &chat);
    assert!(rests_well(&shown), "after a restart: {shown:?}");
}

#[test]
fn a_chat_that_was_compacted_after_it_failed_still_goes_on_with_retry() {
    let (_w, app, chat, answered) = an_answered_chat();
    app.say_to_chat(&chat, "noCredit");
    let failed = app.await_state_after(&answered, |session| session.failure.is_some());
    app.say_to_chat(&chat, "/compact");
    let compacting = app.await_state_after(&failed, |session| {
        session.state == attn_protocol::SessionState::Working
    });
    let compacted = app.await_state_after(&compacting, |session| {
        session.state == attn_protocol::SessionState::Idle
    });
    assert_eq!(
        compacted.failure,
        Some(attn_protocol::ChatFailureKind::NoCredit)
    );
    app.continue_chat(&chat);
    app.await_state_after(&compacted, rests_well);
}

#[test]
fn a_dismissed_failure_stays_closed_after_a_restart_and_the_next_message_goes_on() {
    let (mut w, app, chat, answered) = an_answered_chat();
    app.say_to_chat(&chat, "noCredit");
    let failed = app.await_state_after(&answered, |session| session.failure.is_some());
    app.dismiss_failure(&chat);
    app.await_state_after(&failed, rests_well);
    app.dismiss_failure(&chat);

    w.restart();
    let app = w.app();
    w.settle();
    let shown = queried_session(&w.client(), &chat);
    assert!(rests_well(&shown), "after a restart: {shown:?}");

    app.say_to_chat(&chat, "again");
    let working = app.await_session(&chat, |session| {
        session.state == attn_protocol::SessionState::Working
    });
    app.await_state_after(&working, rests_well);
}

#[test]
fn a_phone_sees_a_failed_chat_dismisses_it_and_reads_structured_send_refusals() {
    let mut w = World::with_cloud_and_attnx_providers();
    let app = w.app();
    let chat = w.attnx_chat(&app);
    app.say_to_chat(&chat, "first");
    let working = app.await_session(&chat, |session| {
        session.state == attn_protocol::SessionState::Working
    });
    let answered = app.await_state_after(&working, rests_well);

    let phone = w.phone(&app);

    app.say_to_chat(&chat, "noCredit");
    let failed = app.await_state_after(&answered, |session| session.failure.is_some());

    let old = w.phone_of_api(&app, 57);

    let session_in = |event: &Value| -> Option<Value> {
        event["sessions"]
            .as_array()?
            .iter()
            .find(|s| s["id"] == chat)
            .cloned()
    };

    phone.await_event("sessions", |event| {
        session_in(event).is_some_and(|s| s["failure"] == "no_credit")
    });
    old.await_event("sessions", |event| {
        session_in(event).is_some_and(|s| s["state"] == STATE_IDLE && s.get("failure").is_none())
    });

    let dismissed = phone.request(
        &json!({
            "cmd": "chat_dismiss_failure",
            "session_id": chat,
            "request_id": "dismiss-1"
        }),
        "chat_result",
        "dismiss-1",
    );
    assert!(dismissed.get("error").is_none(), "{dismissed}");
    app.await_state_after(&failed, rests_well);
    phone.await_event("sessions", |event| {
        session_in(event).is_some_and(|s| s.get("failure").is_none())
    });

    app.say_to_chat(&chat, &a_limit(&w));
    let _limited = app.await_state_after(&failed, rests_at_a_limit);
    phone.await_event("sessions", |event| {
        session_in(event).is_some_and(|s| s["failure"] == "rate_limited")
    });

    let limited_reply = phone.request(
        &json!({
            "cmd": "submit_prompt",
            "session_id": chat,
            "text": "hello",
            "request_id": "refuse-58"
        }),
        "submit_result",
        "refuse-58",
    );
    assert_eq!(limited_reply["delivered"], false);
    assert_eq!(
        limited_reply["failure"]["kind"], "rate_limited",
        "api 58 phone should receive structured rate_limited failure: {limited_reply}"
    );
    assert!(
        limited_reply["failure"]["resets_at"].is_i64(),
        "api 58 rate_limited failure should carry resets_at: {limited_reply}"
    );

    let old_reply = old.request(
        &json!({
            "cmd": "submit_prompt",
            "session_id": chat,
            "text": "hello",
            "request_id": "refuse-57"
        }),
        "submit_result",
        "refuse-57",
    );
    assert_eq!(old_reply["delivered"], false);
    assert!(
        old_reply.get("failure").is_none(),
        "api 57 phone should not receive submit_result.failure: {old_reply}"
    );
}

#[test]
fn a_phone_sees_a_pick_failure_and_dismisses_it_by_target() {
    let mut w = World::with_cloud(&["codex", "opencode"]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    let phone = w.phone(&app);

    let left = w.pause_at("chat-switch-left");
    app.pick_harness(&chat, "opencode");
    let held = left.held();
    w.advance(Duration::from_secs(120));
    held.release();

    let failed = app.await_shown(&chat, |session| {
        session.pick_failure == Some(attn_protocol::ChatFailureKind::SwitchFailed)
    });
    let old = w.phone_of_api(&app, 57);

    let session_in = |event: &Value| -> Option<Value> {
        event["sessions"]
            .as_array()?
            .iter()
            .find(|s| s["id"] == chat)
            .cloned()
    };

    phone.await_event("sessions", |event| {
        session_in(event).is_some_and(|s| s["pick_failure"] == "switch_failed")
    });
    old.await_event("sessions", |event| {
        session_in(event)
            .is_some_and(|s| s["state"] == STATE_IDLE && s.get("pick_failure").is_none())
    });

    let dismissed = phone.request(
        &json!({
            "cmd": "chat_dismiss_failure",
            "session_id": chat,
            "request_id": "dismiss-pick-1",
            "target": "pick"
        }),
        "chat_result",
        "dismiss-pick-1",
    );
    assert!(dismissed.get("error").is_none(), "{dismissed}");
    app.await_state_after(&failed, |session| session.pick_failure.is_none());
    phone.await_event("sessions", |event| {
        session_in(event).is_some_and(|s| s.get("pick_failure").is_none())
    });
}
