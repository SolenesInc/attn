#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::time::Duration;

use attn_testworld::{CODEX, World};

use crate::paused_chat::at_work;

const UNUSED_SESSION_CLOSED: &str = "chat-session-unused-closed";

#[test]
fn a_chat_that_nothing_asks_for_is_not_kept_open_and_goes_on_when_asked() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (chat, gate, working) = at_work(&w, &app);
    let written = w.data().join(format!("chat-sessions/{chat}.db-wal"));
    assert!(written.exists());
    gate.open();
    let rests = app.await_state_after(&working, |session| {
        session.state == attn_protocol::SessionState::Idle
    });
    w.settle();

    let closed = w.pause_at(UNUSED_SESSION_CLOSED);
    w.advance(Duration::from_mins(10));
    closed.held().release();
    assert!(
        !written.exists(),
        "SQLite removes this file as the last connection closes"
    );

    app.say_to_chat(&chat, "and now?");
    let working = app.await_state_after(&rests, |session| {
        session.state == attn_protocol::SessionState::Working
    });
    app.await_state_after(&working, |session| {
        session.state == attn_protocol::SessionState::Idle
    });
}
