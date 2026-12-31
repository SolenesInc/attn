use std::time::Duration;

use attn_protocol::{ChatCompactionCause, ChatStatus, SessionState};
use attn_testworld::{CLAUDE, CODEX, World};
use serde_json::json;

const WINDOW: i64 = 1_000_000;
const SHORT_OF_THE_WINDOW: i64 = 967_000;
const TUNED_FOR_THE_MODEL: i64 = 367_000;

#[test]
fn a_claude_chat_shows_where_its_agent_says_it_compacts_on_the_computer_and_the_phone_and_after_a_restart()
 {
    let mut w = World::with_cloud(&[CLAUDE]);
    let app = w.app();
    w.claude_compacts_at(TUNED_FOR_THE_MODEL);
    let chat = w.claude_chat(&app, "");
    w.claude_answers_json("begin", vec![json!({"text": "ok", "used": 60_000})]);
    w.claude_answers_json("go on", vec![json!({"text": "ok", "used": 196_000})]);
    let phone = w.phone(&app);
    let mut computer = app.watch_chat(&chat);
    let mut handheld = phone.watch_chat(&chat, "phone-1");

    app.say_to_chat(&chat, "begin");
    for screen in [&mut computer, &mut handheld] {
        let sized = screen.await_state(|state| state.compactThreshold.is_some());
        assert_eq!(
            (sized.contextWindow, sized.compactThreshold),
            (Some(WINDOW), Some(TUNED_FOR_THE_MODEL)),
            "a chat that compacts at 367k never says {SHORT_OF_THE_WINDOW}"
        );
    }

    w.settle();
    w.restart();
    let app = w.app();
    let mut computer = app.watch_chat(&chat);
    let kept = computer.await_state(|_| true);
    assert_eq!(kept.compactThreshold, Some(TUNED_FOR_THE_MODEL));

    app.say_to_chat(&chat, "go on");
    let went_on = computer.await_state(|state| state.context == Some(196_000));
    assert_eq!(went_on.compactThreshold, Some(TUNED_FOR_THE_MODEL));
}

#[test]
fn a_chat_that_goes_from_codex_to_claude_shows_where_claude_compacts_on_the_screen_that_stayed_open()
 {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();
    w.claude_compacts_at(TUNED_FOR_THE_MODEL);
    let chat = w.codex_chat(&app);
    let mut screen = app.watch_chat(&chat);
    app.say_to_chat(&chat, "begin");
    screen.await_shown(|shown| shown.iter().any(|row| row.contains("you said: begin")));
    app.await_session(&chat, |s| s.state == SessionState::Idle);

    app.pick_harness(&chat, CLAUDE);
    app.await_shown(&chat, |session| session.agent == CLAUDE);
    w.claude_answers_json("go on", vec![json!({"text": "ok", "used": 60_000})]);
    app.say_to_chat(&chat, "go on");
    let sized = screen
        .await_state(|state| state.context == Some(60_000) && state.compactThreshold.is_some());
    assert_eq!(sized.compactThreshold, Some(TUNED_FOR_THE_MODEL));
}

#[test]
fn a_claude_chat_that_compacts_when_full_shows_it_compacting_since_its_start_then_one_line_with_its_sizes()
 {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    let mut screen = app.watch_chat(&chat);
    w.hold_chat_turns();

    app.say_to_chat(&chat, "fill the context");
    let filling = w.next_chat_turn();
    filling.answer_json(json!({"text": "filled", "used": 980_009}));
    let full = screen.await_state(|state| state.compactThreshold.is_some());
    assert_eq!(
        (full.context, full.contextWindow, full.compactThreshold),
        (Some(980_009), Some(WINDOW), Some(SHORT_OF_THE_WINDOW))
    );
    app.await_session(&chat, |s| s.state == SessionState::Idle);

    app.say_to_chat(&chat, "one more");
    w.next_chat_turn().answer_json(json!({"compaction": {}}));
    let compacting = w.next_chat_turn();
    let shown = screen.await_state(|state| state.status == ChatStatus::Compacting);
    assert_eq!(shown.compaction, Some(ChatCompactionCause::Full));
    app.await_session(&chat, |s| s.state_reason.as_deref() == Some("compacting"));
    let line = screen.await_row(|row| row["_tag"] == "notice" && row["event"] == "compacting");
    assert_eq!(line["text"], "Compacting when full…");
    assert_eq!(shown.since, line["at"].as_i64());
    w.advance(Duration::from_mins(10));
    let later = app.chat_state(&chat);
    assert_eq!(
        (later.status, later.since),
        (ChatStatus::Compacting, shown.since)
    );

    let sizes = json!({"result": "success", "before": 980_009, "after": 2_900});
    compacting.answer_json(json!({"compaction": sizes}));
    w.next_chat_turn().answer("after the compaction");
    let rested = screen.await_state(|state| state.status == ChatStatus::Idle);
    assert_eq!(rested.context, Some(2_900));
    let rows = screen.await_rows(|_| true);
    let lines: Vec<_> = rows
        .iter()
        .filter(|row| row["_tag"] == "notice")
        .map(|row| &row["text"])
        .collect();
    assert_eq!(lines, ["Compacted when full · 980k → 2.9k tokens"]);
}
