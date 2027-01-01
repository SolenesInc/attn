use attn_protocol::SessionState;
use attn_testworld::{App, CLAUDE, CODEX, Phone, World};
use serde_json::Value;

use crate::bot_branches::a_bot_and_its_routine;
use crate::bot_worker_rules::{closes, reopens};

fn says(app: &App, chat: &str, words: &str) -> String {
    app.say_to_chat(chat, words);
    format!("you said: {words}")
}

fn shows(text: &str) -> impl Fn(&Value) -> bool {
    move |row| {
        let shown = row["text"].as_str().unwrap_or_default();
        row["_tag"] == "assistant" && shown.ends_with(text)
    }
}

fn a_watch_ends_at_the_close_and_another_follows_the_resumed_chat(
    app: &App,
    phone: &Phone,
    chat: &str,
) {
    let mut before = phone.watch_chat(chat, "before");
    let first = says(app, chat, "sweep the floor");
    before.await_row(shows(&first));
    app.await_session(chat, |s| s.state == SessionState::Idle);

    closes(app, chat);
    let ended = phone.courier_ended("before");
    assert!(ended["outpost"].is_null(), "{ended}");
    assert!(!ended["reason"].as_str().unwrap().is_empty(), "{ended}");

    reopens(app, chat);
    let mut after = phone.watch_chat(chat, "after");
    after.await_row(shows(&first));
    let second = says(app, chat, "and the tables");
    after.await_row(shows(&second));
}

#[test]
fn a_watch_of_an_attnx_chat_ends_when_it_closes_and_another_follows_it_after_resume() {
    let mut w = World::with_cloud_and_attnx_providers();
    let app = w.app();
    let chat = w.attnx_chat(&app);
    let phone = w.phone(&app);
    a_watch_ends_at_the_close_and_another_follows_the_resumed_chat(&app, &phone, &chat);
}

#[test]
fn a_watch_of_a_bots_worker_ends_when_it_closes_and_another_follows_it_after_resume() {
    let mut w = World::with_cloud(&[CLAUDE, CODEX]);
    let (app, cli) = (w.app(), w.client());
    let [bot, _] = a_bot_and_its_routine(&w, &app, &cli);
    let worker = cli.delegate(&bot, CODEX, "chat", &w.path("shop"), "Migrate the table");
    let worker = worker.session_id.to_string();
    app.await_session(&worker, |s| s.state == SessionState::Idle);
    let phone = w.phone(&app);
    a_watch_ends_at_the_close_and_another_follows_the_resumed_chat(&app, &phone, &worker);
}
