#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

#[path = "../../../attn-harness/tests/support/log_of_sessions.rs"]
mod log_of_sessions;

use std::fs;

use attn_testworld::{CODEX, World};

use crate::paused_chat::at_work;
use log_of_sessions::log_of_sessions;

#[test]
fn a_chat_that_ran_as_attn_stopped_goes_on_once_its_log_is_in_a_session() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (chat, gate, _) = at_work(&w, &app);
    w.stop();
    let (sessions, log) = (w.data().join("chat-sessions"), w.data().join("chatlog.db"));
    assert!(log_of_sessions(&w.data(), &log));
    fs::remove_dir_all(&sessions).unwrap();

    w.start();
    let app = w.app();
    app.await_shown(&chat, |session| {
        session.state == attn_protocol::SessionState::Working
    });
    assert!(sessions.join(format!("{chat}.db")).exists() && !log.exists());
    gate.open();
    let ended = app.await_shown(&chat, |session| {
        session.state == attn_protocol::SessionState::Idle
    });

    app.say_to_chat(&chat, "and now?");
    let working = app.await_state_after(&ended, |session| {
        session.state == attn_protocol::SessionState::Working
    });
    app.await_state_after(&working, |session| {
        session.state == attn_protocol::SessionState::Idle
    });
}
