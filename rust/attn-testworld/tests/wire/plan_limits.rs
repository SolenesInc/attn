#![expect(
    clippy::disallowed_methods,
    reason = "the test writes the file that an older attn left"
)]

use std::fs;
use std::time::Duration;

use attn_protocol::ChatState;
use attn_testworld::{CLAUDE, CODEX, World};
use serde_json::json;

const RESETS: (&str, i64) = ("2100-01-01T00:00:00+00:00", 4_102_444_800);

/// Each limit's name, its period in minutes and how much of it is used.
fn limits(state: &ChatState) -> Vec<(&str, Option<i64>, i64)> {
    let limits = state.limits.iter().flatten();
    limits
        .map(|limit| {
            assert_eq!(limit.resets_at, RESETS.1);
            (&*limit.name, limit.minutes, limit.percent)
        })
        .collect()
}

const fn five_hours(used: i64) -> (&'static str, Option<i64>, i64) {
    ("5-hour", Some(300), used)
}

const fn week(used: i64) -> (&'static str, Option<i64>, i64) {
    ("weekly", Some(10_080), used)
}

#[test]
fn what_one_claude_chat_learns_of_its_plan_before_any_message_shows_in_all_of_them_and_after_a_restart()
 {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();
    let asked_in_time = Duration::from_secs(5 * 60);
    w.claude_used(Some((Some(62), 4)), RESETS.0);
    let (asks, other, codex) = (
        w.claude_chat(&app, ""),
        w.claude_chat(&app, ""),
        w.codex_chat(&app),
    );
    for chat in [&asks, &other] {
        let mut watching = app.watch_chat(chat);
        watching.await_state(|state| limits(state) == [five_hours(62), week(4)]);
    }
    let state = app.chat_state(&other);
    let for_older_phones = state.weeklyLimit.map(|limit| limit.percent);
    assert_eq!(for_older_phones, Some(4));
    assert!(
        limits(&app.chat_state(&codex)).is_empty(),
        "another provider's chat has no Claude limit"
    );

    let mut watching = app.watch_chat(&other);
    w.claude_used(Some((None, 57)), RESETS.0);
    w.advance(asked_in_time);
    app.say_to_chat(&asks, "how much is used now?");
    watching.await_state(|state| limits(state) == [week(57)]);

    w.settle();
    w.restart();
    let app = w.app();
    assert_eq!(limits(&app.chat_state(&other)), [week(57)]);

    let mut watching = app.watch_chat(&other);
    w.claude_used(None, RESETS.0);
    w.advance(asked_in_time);
    app.say_to_chat(&asks, "how much is used on an API key?");
    watching.await_state(|state| limits(state).is_empty() && state.weeklyLimit.is_none());
}

#[test]
fn a_codex_chat_shows_the_limits_of_its_plan_as_it_opens_and_as_codex_says_them_again() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();
    w.codex_used(Some((62, 4)), RESETS.0);
    let (chat, other) = (w.codex_chat(&app), w.codex_chat(&app));
    for chat in [&chat, &other] {
        let mut watching = app.watch_chat(chat);
        watching.await_state(|state| limits(state) == [five_hours(62), week(4)]);
    }

    let mut watching = app.watch_chat(&other);
    w.codex_used(Some((100, 9)), RESETS.0);
    app.say_to_chat(&chat, "how much is used now?");
    watching.await_state(|state| limits(state) == [five_hours(100), week(9)]);

    w.codex_says_of_its_pools(&json!([{"poolId": "codex_other", "meters": []}]));
    app.say_to_chat(&chat, "how much is used of another model's own limit?");
    w.settle();
    assert_eq!(limits(&app.chat_state(&other)), [five_hours(100), week(9)]);

    w.codex_used(None, RESETS.0);
    app.say_to_chat(&chat, "how much is used on an API key?");
    watching.await_state(|state| limits(state).is_empty());
}

#[test]
fn a_chat_shows_the_weekly_limit_that_an_attn_before_the_list_of_limits_kept() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    w.stop();
    let after_any_answer = RESETS.1 * 1000;
    let kept = json!({"claude": {"at": after_any_answer, "limit": {
        "name": "weekly", "serves": [], "percent": 57, "resets_at": RESETS.1,
    }}});
    fs::write(w.data().join("chat-weekly-limits.json"), kept.to_string()).unwrap();
    w.start();
    let app = w.app();
    assert_eq!(limits(&app.chat_state(&chat)), [week(57)]);
}
