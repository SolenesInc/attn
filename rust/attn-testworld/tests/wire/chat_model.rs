use attn_protocol::{HarnessModel, HarnessModelsMessage, HarnessModelsResultMessage};
use attn_testworld::{App, CLAUDE, CODEX, World};
use serde_json::Value;

const LONG_CONTEXT: &str = "claude-fable-fake[1m]";
const ASTRA: &str = "gpt-6.2-astra";
const OPUS: &str = "claude-opus-fake";

fn listed(app: &App, harness: &str) -> Vec<HarnessModel> {
    let get = HarnessModelsMessage {
        harness: harness.into(),
        kind: attn_protocol::SessionKind::Chat,
        request_id: "models".into(),
        ..HarnessModelsMessage::new()
    };
    let reply = app.request(
        &get,
        "harness_models_result",
        |m: &HarnessModelsResultMessage| m.request_id == get.request_id,
    );
    assert!(reply.success, "{:?}", reply.error);
    reply.models
}

/// The model by which an app names the chat's: the one it runs, or the default while it has none.
fn shown(app: &App, chat: &str) -> HarnessModel {
    let runs = app.chat_state(chat).model.and_then(|model| model.model);
    let models = listed(app, CLAUDE);
    let mut named = models.iter().filter(|model| match &runs {
        Some(id) => model.id == *id,
        None => model.default == Some(true),
    });
    let named = named.next().cloned();
    named.unwrap_or_else(|| panic!("the chat shows {runs:?}, which is none of {models:?}"))
}

fn say_and_await_the_end(app: &App, chat: &str, words: &str) {
    app.say_to_chat(chat, words);
    let mut screen = app.watch_chat(chat);
    screen.await_row(|row| row["text"] == format!("done: {words}"));
    screen.await_state(|state| state.status == attn_protocol::ChatStatus::Idle);
}

fn is_of_model(row: &Value) -> bool {
    row["event"] == "model"
}

fn is_said(row: &Value, words: &str) -> bool {
    row["text"] == words
}

fn model_notices(app: &App, chat: &str, newest: &str) -> Vec<String> {
    let rows = app.watch_chat(chat).rows_once(|row| is_said(row, newest));
    let notices = rows.iter().filter(|row| is_of_model(row));
    notices
        .map(|row| row["text"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_new_claude_chat_names_the_same_model_before_and_after_its_first_message() {
    let mut w = World::new(&[CLAUDE]);
    w.set_claude_default(LONG_CONTEXT);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    let before = shown(&app, &chat);
    assert_eq!(before.id, LONG_CONTEXT);

    say_and_await_the_end(&app, &chat, "hello");
    let after = shown(&app, &chat);
    assert_eq!((after.id, after.name), (before.id, before.name));
    assert_eq!(model_notices(&app, &chat, "hello"), [""; 0]);
}

#[test]
fn a_chat_whose_claude_goes_over_to_another_model_shows_that_one_and_says_so_once() {
    let mut w = World::new(&[CLAUDE]);
    w.set_claude_default(LONG_CONTEXT);
    let app = w.app();
    let named = listed(&app, CLAUDE)
        .into_iter()
        .find(|m| m.id == LONG_CONTEXT);
    let name = named.unwrap().name;
    let chat = w.claude_chat(&app, LONG_CONTEXT);
    w.claude_goes_over_to(OPUS);
    say_and_await_the_end(&app, &chat, "one");
    assert_eq!(shown(&app, &chat).id, LONG_CONTEXT);
    assert_eq!(model_notices(&app, &chat, "one"), [""; 0]);

    w.claude_goes_over_to(LONG_CONTEXT);
    say_and_await_the_end(&app, &chat, "two");
    assert_eq!(shown(&app, &chat).id, OPUS);
    let left = format!("Claude Code runs {OPUS} instead of {name}");
    assert_eq!(
        model_notices(&app, &chat, "two"),
        std::slice::from_ref(&left)
    );

    say_and_await_the_end(&app, &chat, "three");
    assert_eq!(shown(&app, &chat).id, LONG_CONTEXT);
    let back = format!("Claude Code runs {name} instead of {OPUS}");
    say_and_await_the_end(&app, &chat, "four");
    assert_eq!(model_notices(&app, &chat, "four"), [left, back]);
}

#[test]
fn a_chat_over_acp_whose_agent_goes_over_to_another_model_shows_that_one_and_says_so() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    let models = listed(&app, CODEX);
    let runs = models.iter().find(|model| model.default == Some(true));
    let other = models.iter().find(|model| model.default != Some(true));
    let (runs, other) = (runs.unwrap(), other.unwrap());
    app.pick_for_chat(&chat, CODEX, &runs.id);

    app.say_to_chat(&chat, &format!("goes-over {}", other.id));
    let mut screen = app.watch_chat(&chat);
    let notice = screen.await_row(|row| {
        let text = row["text"].as_str().unwrap_or_default();
        is_of_model(row) && text.ends_with(&format!("runs {} instead of {}", other.name, runs.name))
    });
    assert!(notice["author"].is_null(), "{notice}");
    screen.await_state(|state| {
        let model = state.model.as_ref().and_then(|model| model.model.as_ref());
        model == Some(&other.id)
    });
}

#[test]
fn a_chat_keeps_its_model_when_a_new_agent_names_its_own_before_it_has_opened_a_session() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    let models = listed(&app, CODEX);
    let default = models.iter().find(|model| model.default == Some(true));
    let picked = models.iter().find(|model| model.default != Some(true));
    let (default, picked) = (default.unwrap(), picked.unwrap());
    app.pick_for_chat(&chat, CODEX, &picked.id);
    app.say_to_chat(&chat, &format!("forget {}", default.id));
    let mut screen = app.watch_chat(&chat);
    screen.await_row(|row| is_said(row, "forgotten"));
    screen.await_state(|state| state.status == attn_protocol::ChatStatus::Idle);

    app.reload(&chat);
    app.say_to_chat(&chat, "model");
    let mut screen = app.watch_chat(&chat);
    let on_picked = format!("on {} at ", picked.id);
    let said = |row: &Value| row["text"].as_str().unwrap_or_default().to_string();
    screen.await_row(|row| said(row).starts_with("on "));
    let rows = screen.rows_once(|row| said(row).starts_with(&on_picked));
    let notice = rows.iter().find(|row| said(row).contains(" instead of "));
    assert!(notice.is_none(), "{notice:?}");
}

#[test]
fn a_switch_to_another_harness_names_the_model_that_the_chat_leaves_as_the_picker_does() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    w.set_claude_default(LONG_CONTEXT);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    let left = shown(&app, &chat).name;
    say_and_await_the_end(&app, &chat, "one");

    app.pick_for_chat(&chat, CODEX, ASTRA);
    let mut screen = app.watch_chat(&chat);
    let row = screen.await_row(is_of_model);
    let text = row["text"].as_str().unwrap();
    assert!(
        text.contains(&format!("from Claude Code · {left}")),
        "{text}"
    );
}
