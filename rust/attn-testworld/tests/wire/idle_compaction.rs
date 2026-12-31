use std::time::Duration;

use attn_testworld::{CLAUDE, World};
use serde_json::json;

const CHAT_IDLE_TIMER: &str = "chat-idle";
const CHAT_COMPACT_TIMER: &str = "chat-compact";
const ONE_HOUR_NS: i64 = 3_600_000_000_000;

fn setup_idle_claude_chat() -> (World, attn_testworld::App, String) {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    w.claude_answers_json(
        "fill context",
        vec![json!({"text": "done", "used": 400_000, "cache_ttl": ONE_HOUR_NS})],
    );
    w.claude_answers_json("/compact", vec![json!({"compaction": {}})]);
    w.claude_answers_json(
        "compacting",
        vec![
            json!({"compaction": {"result": "success", "before": 400_000, "after": 30_000}}),
            json!({"text": ""}),
        ],
    );

    let armings = w.clock_armings();
    app.say_to_chat(&chat, "fill context");
    let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
    w.await_timer_since(CHAT_IDLE_TIMER, armings);
    w.await_timer_since(CHAT_COMPACT_TIMER, armings);
    w.advance(Duration::from_mins(15));
    w.await_no_agents_running();
    w.settle();
    (w, app, chat)
}

#[test]
fn slash_compact_replaces_a_queued_idle_compaction_instead_of_compacting_twice() {
    let (w, app, chat) = setup_idle_claude_chat();
    let mut screen = app.watch_chat(&chat);

    let committing = w.pause_at("stream-json-batch-committing");
    w.elapse(Duration::from_mins(43));
    let held = committing.held();

    app.say_to_chat(&chat, "/compact");
    held.release();

    let compacted = screen.await_row(|row| {
        row["_tag"] == "notice" && row["text"] == "Compacted on request · 400k → 30k tokens"
    });
    assert_eq!(compacted["event"], "compacted");
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);

    app.say_to_chat(&chat, "after compact");
    let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

    let told = w.told_in_chats_once("after compact");
    let compact_count = told.iter().filter(|prompt| *prompt == "/compact").count();
    assert_eq!(
        compact_count, 1,
        "typed /compact should replace queued idle compaction instead of compacting twice: {told:?}"
    );

    let rows = app.watch_chat(&chat).await_rows(|rows| {
        rows.iter()
            .any(|row| row["_tag"] == "assistant" && row["text"] == "done: after compact")
    });
    let compaction_lines: Vec<_> = rows
        .iter()
        .filter(|row| row["_tag"] == "notice" && row["event"] == "compacted")
        .map(|row| row["text"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(
        compaction_lines,
        vec!["Compacted on request · 400k → 30k tokens"]
    );
}

#[test]
fn ordinary_message_keeps_a_queued_idle_compaction() {
    let (w, app, chat) = setup_idle_claude_chat();
    let mut screen = app.watch_chat(&chat);

    let committing = w.pause_at("stream-json-batch-committing");
    w.elapse(Duration::from_mins(43));
    let held = committing.held();

    app.say_to_chat(&chat, "ordinary hello");
    held.release();

    screen.await_row(|row| {
        row["_tag"] == "notice" && row["text"] == "Compacted while idle · 400k → 30k tokens"
    });
    screen.await_row(|row| row["_tag"] == "assistant" && row["text"] == "done: ordinary hello");

    let told = w.told_in_chats_once("ordinary hello");
    let compact_pos = told.iter().position(|prompt| prompt == "/compact");
    let msg_pos = told.iter().position(|prompt| prompt == "ordinary hello");
    assert!(
        compact_pos.is_some() && compact_pos < msg_pos,
        "queued idle compaction must run before ordinary hello: {told:?}"
    );
}
