use std::time::Duration;

use attn_protocol::Session;
use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_testworld::{App, CODEX, Gate, World, queried_session};

/// The chat tries an agent that it cannot follow again after a second, four times.
const RETRY: Duration = Duration::from_secs(1);
const RETRIES: usize = 4;
const RETRY_TIMER: &str = "chat-retry";

fn works(session: &Session) -> bool {
    session.state == STATE_WORKING
}

fn rests(session: &Session) -> bool {
    session.state == STATE_IDLE
}

fn at_work(w: &World, app: &App) -> (String, Gate, Session) {
    let chat = w.codex_chat(app);
    let gate = Gate::new(w, "gate");
    app.say_to_chat(&chat, &gate.words());
    let working = app.await_session(&chat, works);
    w.await_chat_prompt(&gate.words());
    w.settle();
    (chat, gate, working)
}

fn answers_again(app: &App, chat: &str, failed: &Session) {
    app.say_to_chat(chat, "and now?");
    let working = app.await_state_after(failed, works);
    app.await_state_after(&working, rests);
}

fn a_chat_whose_log_cannot_be_written_shows_its_run_as_failed_until_it_works_again(mut w: World) {
    let app = w.app();
    let (chat, gate, working) = at_work(&w, &app);
    let disk = w.fail_chat_log(&chat);
    gate.open();
    let failed = app.await_state_after(&working, rests);

    disk.mend();
    answers_again(&app, &chat, &failed);
}

fn a_chat_whose_agent_cannot_be_given_up_shows_its_run_as_failed(mut w: World) {
    let app = w.app();
    let (_, gate, working) = at_work(&w, &app);
    w.spoil_journal();
    gate.open();
    w.advance_each_time_armed(RETRY_TIMER, RETRY, RETRIES);
    app.await_state_after(&working, rests);
}

fn a_chat_whose_log_fails_shows_its_run_as_failed_right_after_a_restart(mut w: World) {
    let app = w.app();
    let (chat, gate, _) = at_work(&w, &app);
    w.stop();
    let disk = w.fail_chat_log(&chat);
    gate.open();
    w.start();
    let app = w.app();
    app.await_shown(&chat, rests);

    w.restart();
    let app = w.app();
    w.settle();
    let failed = queried_session(&w.client(), &chat);
    assert_eq!(failed.state, STATE_IDLE, "after a second restart");

    disk.mend();
    w.restart();
    let app_after = w.app();
    drop(app);
    app_after.await_shown_after(&failed, rests);
}

fn a_chat_whose_log_cannot_be_read_shows_its_run_as_failed_right_after_a_restart(mut w: World) {
    let app = w.app();
    let (chat, _gate, _) = at_work(&w, &app);
    w.stop();
    w.ruin_chat_log(&chat);
    w.start();
    w.app().await_shown(&chat, rests);
}

macro_rules! in_both_stores {
    ($($test:ident)*) => {
        mod kept_in_the_chat_log {$(
            #[test]
            fn $test() {
                super::$test(super::World::new(&[super::CODEX]));
            }
        )*}

        mod kept_in_sessions {$(
            #[test]
            fn $test() {
                super::$test(super::World::with_chats_in_sessions(&[super::CODEX]));
            }
        )*}
    };
}

in_both_stores! {
    a_chat_whose_log_cannot_be_written_shows_its_run_as_failed_until_it_works_again
    a_chat_whose_agent_cannot_be_given_up_shows_its_run_as_failed
    a_chat_whose_log_fails_shows_its_run_as_failed_right_after_a_restart
    a_chat_whose_log_cannot_be_read_shows_its_run_as_failed_right_after_a_restart
}
