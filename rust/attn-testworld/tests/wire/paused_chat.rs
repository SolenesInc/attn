use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_protocol::{ChatModelMessage, ChatResultMessage, Session};
use attn_testworld::{App, CODEX, Gate, World, queried_session};

fn works(session: &Session) -> bool {
    session.state == STATE_WORKING
}

fn rests(session: &Session) -> bool {
    session.state == STATE_IDLE
}

fn rests_on_a_storage_failure(session: &Session) -> bool {
    rests(session) && session.failure.as_deref() == Some("storage_failed")
}

fn rests_well(session: &Session) -> bool {
    rests(session) && session.failure.is_none()
}

pub fn at_work(w: &World, app: &App) -> (String, Gate, Session) {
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
    app.await_state_after(&working, rests_well);
}

#[test]
fn a_chat_whose_log_cannot_be_written_shows_its_run_as_failed_until_it_works_again() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (chat, gate, working) = at_work(&w, &app);
    let disk = w.fail_chat_log(&chat);
    gate.open();
    let failed = app.await_state_after(&working, rests_on_a_storage_failure);

    disk.mend();
    answers_again(&app, &chat, &failed);
}

#[test]
fn dismissing_the_failure_of_a_chat_that_can_be_written_again_brings_its_answer() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (chat, gate, working) = at_work(&w, &app);
    let disk = w.fail_chat_log(&chat);
    gate.open();
    let failed = app.await_state_after(&working, rests_on_a_storage_failure);

    disk.mend();
    app.dismiss_failure(&chat);
    app.await_state_after(&failed, rests_well);
    let state = app.chat_state(&chat);
    assert_eq!(state.status, "idle", "the chat still looks at work");
}

#[test]
fn a_chat_whose_journal_cannot_be_read_shows_its_run_as_failed() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (_, gate, working) = at_work(&w, &app);
    w.spoil_journal();
    gate.open();
    app.await_state_after(&working, rests);
}

#[test]
fn a_chat_whose_log_fails_shows_its_run_as_failed_right_after_a_restart() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (chat, gate, _) = at_work(&w, &app);
    w.stop();
    let disk = w.fail_chat_log(&chat);
    gate.open();
    w.start();
    let app = w.app();
    app.await_shown(&chat, rests_on_a_storage_failure);

    w.restart();
    let app = w.app();
    w.settle();
    let failed = queried_session(&w.client(), &chat);
    assert!(
        rests_on_a_storage_failure(&failed),
        "after a second restart: {failed:?}"
    );

    disk.mend();
    w.restart();
    let app_after = w.app();
    drop(app);
    app_after.await_shown_after(&failed, rests_well);
}

#[test]
fn a_chat_that_failed_with_the_disk_goes_on_with_retry_after_a_restart() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (chat, gate, _) = at_work(&w, &app);
    w.stop();
    let disk = w.fail_chat_log(&chat);
    gate.open();
    w.start();
    w.app().await_shown(&chat, rests_on_a_storage_failure);
    w.restart();
    let app = w.app();
    let failed = app.await_shown(&chat, rests_on_a_storage_failure);
    w.settle();

    disk.mend();
    app.continue_chat(&chat);
    app.await_state_after(&failed, rests_well);
}

#[test]
fn a_chat_shown_as_failed_takes_a_retry_before_the_restarted_daemon_has_met_the_disk() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (chat, gate, _) = at_work(&w, &app);
    w.stop();
    let disk = w.fail_chat_log(&chat);
    gate.open();
    w.start();
    w.app().await_shown(&chat, rests_on_a_storage_failure);
    let committing = w.pause_at("chat-batch-committing");
    w.restart();
    let app = w.app();
    let failed = app.await_shown(&chat, rests_on_a_storage_failure);
    let held = committing.held();

    disk.mend();
    app.continue_chat(&chat);
    held.release();
    app.await_state_after(&failed, rests_well);
}

#[test]
fn a_chat_whose_log_cannot_be_read_shows_its_run_as_failed_right_after_a_restart() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (chat, _gate, _) = at_work(&w, &app);
    w.stop();
    w.ruin_chat_log(&chat);
    w.start();
    w.app().await_shown(&chat, rests_on_a_storage_failure);
}

#[test]
fn picking_a_model_of_a_chat_that_can_be_written_again_succeeds() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (chat, gate, working) = at_work(&w, &app);
    let disk = w.fail_chat_log(&chat);
    gate.open();
    app.await_state_after(&working, rests_on_a_storage_failure);

    disk.mend();
    let pick_id = "req-model-after-mend";
    let pick: ChatResultMessage = app.request(
        &ChatModelMessage {
            request_id: pick_id.into(),
            session_id: chat.clone(),
            model: "gpt-6.1-terra".into(),
            ..ChatModelMessage::new()
        },
        "chat_result",
        |result: &ChatResultMessage| result.request_id == pick_id,
    );
    assert!(pick.success, "model pick after disk mend: {pick:?}");
}
