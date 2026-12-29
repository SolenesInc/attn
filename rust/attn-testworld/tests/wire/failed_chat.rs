use attn_protocol::Session;
use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_testworld::{App, World, queried_session};

fn rests_at_a_limit(session: &Session) -> bool {
    session.state == STATE_IDLE && session.failure.as_deref() == Some("rate_limited")
}

fn rests_well(session: &Session) -> bool {
    session.state == STATE_IDLE && session.failure.is_none()
}

fn an_answered_chat() -> (World, App, String, Session) {
    let mut w = World::with_attnx_providers();
    let app = w.app();
    let chat = w.attnx_chat(&app);
    app.say_to_chat(&chat, "first");
    let working = app.await_session(&chat, |session| session.state == STATE_WORKING);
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
    let compacting = app.await_state_after(&failed, |session| session.state == STATE_WORKING);
    let compacted = app.await_state_after(&compacting, |session| session.state == STATE_IDLE);
    assert_eq!(compacted.failure.as_deref(), Some("no_credit"));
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
    let working = app.await_session(&chat, |session| session.state == STATE_WORKING);
    app.await_state_after(&working, rests_well);
}
