use attn_protocol::{
    ChatModelMessage, ChatResultMessage, Session, SessionClosedMessage, SessionReopenMessage,
    SessionReopenResultMessage, UnregisterMessage,
};
use attn_testworld::{App, CODEX, Gate, World, queried_session};
use serde_json::{Value, json};

fn works(session: &Session) -> bool {
    session.state == attn_protocol::SessionState::Working
}

fn rests(session: &Session) -> bool {
    session.state == attn_protocol::SessionState::Idle
}

fn rests_on_a_storage_failure(session: &Session) -> bool {
    rests(session) && session.failure == Some(attn_protocol::ChatFailureKind::StorageFailed)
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
    assert_eq!(
        state.status,
        attn_protocol::ChatStatus::Idle,
        "the chat still looks at work"
    );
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
            session_id: attn_protocol::SessionID::new(&chat),
            model: "gpt-6.1-terra".into(),
            ..ChatModelMessage::new()
        },
        "chat_result",
        |result: &ChatResultMessage| result.request_id == pick_id,
    );
    assert!(pick.success, "model pick after disk mend: {pick:?}");
}

fn try_reopen(app: &App, session: &str, request_id: &str) -> SessionReopenResultMessage {
    let ask = SessionReopenMessage {
        session_id: attn_protocol::SessionID::new(session),
        request_id: Some(request_id.into()),
        ..SessionReopenMessage::new()
    };
    app.request(
        &ask,
        "session_reopen_result",
        |result: &SessionReopenResultMessage| result.request_id == request_id,
    )
}

#[test]
fn a_closed_chat_reopens_once_its_log_can_be_read_again() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    for setting in ["chat_agents_enabled", "modules_enabled", "bots_enabled"] {
        app.set(setting, "true");
    }
    app.set("new_chat_harness", CODEX);
    let bot_made: Value = cli.run("bot new", json!({"name": "Ledger"}));
    let bot = bot_made["session_id"].as_str().unwrap().to_owned();
    app.await_session(&bot, rests);
    let worker = cli.delegate(&bot, CODEX, "chat", &w.path("shop"), "Check the log");
    let chat = worker.session_id;
    w.await_chat_prompt(&worker.seed_id);
    let idle = app.await_session(chat.as_str(), rests_well);
    app.say_to_chat(chat.as_str(), "hello");
    let working = app.await_state_after(&idle, works);
    app.await_state_after(&working, rests_well);
    let before = app.chat_shows(chat.as_str());
    assert!(before.iter().any(|row| row == "user: hello"), "{before:?}");

    app.send(&UnregisterMessage {
        id: chat.clone(),
        ..UnregisterMessage::new()
    });
    app.await_event("session_closed", |closed: &SessionClosedMessage| {
        closed.session_ledger_entry.id == chat
    });
    w.restart();
    let app = w.app();
    w.settle();

    let hidden = w.hide_chat_log(chat.as_str());
    let refused = try_reopen(&app, chat.as_str(), "reopen-while-unreadable");
    assert!(
        !refused.success,
        "reopen succeeded while log was unreadable"
    );
    let err = refused.error.as_deref().unwrap_or_default();
    assert!(
        err.contains("read the log of chat"),
        "expected chat log storage error, got {err:?}"
    );

    hidden.restore();
    let reopened = try_reopen(&app, chat.as_str(), "reopen-after-restore");
    assert!(
        reopened.success,
        "reopen after log restored failed: {:?}",
        reopened.error
    );
    app.await_session(chat.as_str(), rests_well);
    assert_eq!(app.chat_shows(chat.as_str()), before);
}
