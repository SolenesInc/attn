use std::time::Duration;

use attn_testworld::{App, CLAUDE, CODEX, World};

const WEEK_ENDS: (&str, i64) = ("2100-01-01T00:00:00+00:00", 4_102_444_800);

fn used(app: &App, chat: &str) -> Option<(i64, i64)> {
    let limit = app.chat_state(chat).weeklyLimit?;
    Some((limit.percent, limit.resets_at))
}

#[test]
fn what_one_claude_chat_learns_of_the_weekly_limit_before_any_message_shows_in_all_of_them_and_after_a_restart()
 {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();
    let asked_in_time = Duration::from_secs(5 * 60);
    w.claude_used_week(Some((4, WEEK_ENDS.0)));
    let (asks, other, codex) = (
        w.claude_chat(&app, ""),
        w.claude_chat(&app, ""),
        w.codex_chat(&app),
    );
    for chat in [&asks, &other] {
        let mut watching = app.watch_chat(chat);
        watching.await_state(|state| state.weeklyLimit.as_ref().is_some_and(|l| l.percent == 4));
    }
    assert_eq!(
        used(&app, &codex),
        None,
        "another provider's chat has no Claude limit"
    );

    let mut watching = app.watch_chat(&other);
    w.claude_used_week(Some((57, WEEK_ENDS.0)));
    w.advance(asked_in_time);
    app.say_to_chat(&asks, "how much is used now?");
    watching.await_state(|state| state.weeklyLimit.as_ref().is_some_and(|l| l.percent == 57));

    w.settle();
    w.restart();
    let app = w.app();
    assert_eq!(used(&app, &other), Some((57, WEEK_ENDS.1)));

    let mut watching = app.watch_chat(&other);
    w.claude_used_week(None);
    w.advance(asked_in_time);
    app.say_to_chat(&asks, "how much is used on an API key?");
    watching.await_state(|state| state.weeklyLimit.is_none());
}
