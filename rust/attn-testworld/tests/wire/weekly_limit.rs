use attn_testworld::{App, CLAUDE, CODEX, World};
use serde_json::{Value, json};

const WEEK_ENDS: i64 = 4_102_444_800;

fn week(utilization: f64) -> Value {
    json!({"text": "told", "weekly_limit": {"utilization": utilization, "resets_at": WEEK_ENDS}})
}

fn used(app: &App, chat: &str) -> Option<(i64, i64)> {
    let limit = app.chat_state(chat).weeklyLimit?;
    Some((limit.percent, limit.resetsAt))
}

#[test]
fn what_one_claude_chat_hears_of_the_weekly_limit_shows_in_all_of_them_and_after_a_restart() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();
    let (told, other, codex) = (
        w.claude_chat(&app, ""),
        w.claude_chat(&app, ""),
        w.codex_chat(&app),
    );
    assert_eq!(used(&app, &told), None, "nothing is known before a reply");

    let mut watching = app.watch_chat(&other);
    w.claude_answers_json("how much", vec![week(0.04), week(0.57)]);
    app.say_to_chat(&told, "how much is used?");
    watching.await_state(|state| state.weeklyLimit.as_ref().is_some_and(|l| l.percent == 4));
    app.say_to_chat(&told, "how much is used now?");
    watching.await_state(|state| state.weeklyLimit.as_ref().is_some_and(|l| l.percent == 57));

    let both_told = |shown: &[String]| shown.iter().filter(|row| row.contains("told")).count() == 2;
    app.watch_chat(&told).await_shown(both_told);

    let known = Some((57, WEEK_ENDS * 1000));
    assert_eq!(used(&app, &told), known);
    assert_eq!(
        used(&app, &codex),
        None,
        "another provider's chat has no Claude limit"
    );

    w.restart();
    let app = w.app();
    assert_eq!(used(&app, &other), known);
}
