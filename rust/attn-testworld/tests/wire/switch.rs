use std::time::Duration;

use attn_protocol::ChatState;
use attn_testworld::{App, CODEX, OPENCODE, PI, World};

use crate::go_back::says;

const RESTARTS_THAT_GIVE_A_TASK_UP: usize = 5;
const SWITCH_TRIPWIRE: Duration = Duration::from_mins(2);

fn picked(state: &ChatState) -> (String, String) {
    let model = state.model.as_ref().expect("a model");
    (
        model.harness.clone(),
        model.model.clone().unwrap_or_default(),
    )
}

/// Returns once the harness has the chat, and is the one that the chat shows as picked.
fn await_harness(w: &mut World, chat: &str, harness: &str) {
    let app = w.app();
    app.await_shown(chat, |session| session.agent == harness);
    app.watch_chat(chat)
        .await_state(|state| picked(state).0 == harness);
}

fn failures(shown: &[String]) -> Vec<&String> {
    let shown = shown.iter();
    shown.filter(|row| row.starts_with("end: ")).collect()
}

/// The chat still answers on Codex, and shows why the switch failed.
fn codex_goes_on(w: &mut World, app: &App, chat: &str, why: &str) {
    let shown = app.await_chat_row(chat, "end: ");
    await_harness(w, chat, CODEX);
    let failed = failures(&shown);
    assert!(failed.len() == 1 && failed[0].contains(why), "{shown:?}");
    says(w, app, chat, "go on");
    let read = w.last_chat_prompt();
    assert_eq!(read.text, "go on");
    assert_eq!(
        read.remembers,
        ["user: first", "assistant: you said: first"]
    );
}

#[test]
fn a_switch_whose_new_harness_takes_too_long_ends_as_failed_and_the_chat_goes_on_where_it_was() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");
    let left = w.pause_at("chat-switch-left");
    app.pick_harness(&chat, OPENCODE);
    let held = left.held();
    w.advance(SWITCH_TRIPWIRE);
    held.release();
    let why = "Codex still has this chat. The switch to OpenCode failed";
    codex_goes_on(&mut w, &app, &chat, why);
}

#[test]
fn a_chat_that_never_ran_has_the_model_that_was_picked_for_it_after_a_switch_that_failed() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    app.set("chat_agents_enabled", "true");
    let chat = w.spawn(&app, CODEX, &w.path("shop"), |m| {
        m.kind = Some("chat".into());
        m.model = Some("gpt-6.1-terra".into());
    });
    let before = picked(&app.chat_state(&chat));
    let left = w.pause_at("chat-switch-left");
    app.pick_harness(&chat, OPENCODE);
    let held = left.held();
    w.advance(SWITCH_TRIPWIRE);
    held.release();
    assert_eq!(before.0, CODEX);
    app.await_chat_row(&chat, "end: ");
    let has_it_again = |state: &ChatState| picked(state) == before;
    app.watch_chat(&chat).await_state(has_it_again);
}

#[test]
fn a_chat_shows_the_harness_that_it_has_after_two_switches_that_failed() {
    let mut w = World::new(&[CODEX, OPENCODE, PI]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");
    let switches = [("chat-switch-saved", OPENCODE), ("chat-switch-left", PI)];
    for (failed, (stops_at, to)) in (1..).zip(switches) {
        let stops = w.pause_at(stops_at);
        app.pick_harness(&chat, to);
        let held = stops.held();
        w.advance(SWITCH_TRIPWIRE);
        held.release();
        let has_failed = |shown: &[String]| failures(shown).len() == failed;
        app.watch_chat(&chat).await_shown(has_failed);
        await_harness(&mut w, &chat, OPENCODE);
    }
    says(&w, &app, &chat, "second");
    assert_eq!(
        app.chat_shows(&chat).last().unwrap(),
        "assistant: you said: second"
    );
}

#[test]
fn a_harness_that_has_the_chat_keeps_it_however_long_it_takes_from_there() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");
    let takes = w.pause_at("chat-switch-held");
    app.pick_harness(&chat, OPENCODE);
    let held = takes.held();
    w.advance(SWITCH_TRIPWIRE);
    held.release();
    await_harness(&mut w, &chat, OPENCODE);
    says(&w, &app, &chat, "second");
    let shown = app.chat_shows(&chat);
    assert!(
        !shown.iter().any(|row| row.starts_with("end: ")),
        "{shown:?}"
    );
}

#[test]
fn a_switch_that_takes_each_daemon_with_it_ends_as_failed_and_the_chat_goes_on_where_it_was() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");
    w.restart_crashing_at("chat-switch-left");
    w.app().pick_harness(&chat, OPENCODE);
    w.await_crash();
    for _ in 1..RESTARTS_THAT_GIVE_A_TASK_UP {
        w.start_crashing_at("chat-switch-left");
        w.await_crash();
    }
    w.start();
    let app = w.app();
    let why = "The chat stays with the harness that it had.";
    codex_goes_on(&mut w, &app, &chat, why);
}

#[test]
fn a_harness_picked_again_while_the_chat_goes_to_it_takes_the_chat_once_and_keeps_no_later_pick_away()
 {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");
    let left = w.pause_at("chat-switch-left");
    app.pick_harness(&chat, OPENCODE);
    let held = left.held();
    app.pick_harness(&chat, OPENCODE);
    held.release();
    await_harness(&mut w, &chat, OPENCODE);
    says(&w, &app, &chat, "second");
    assert!(w.last_chat_prompt().text.contains("you said: first"));

    app.pick_harness(&chat, CODEX);
    app.await_session(&chat, |session| session.agent == CODEX);
    says(&w, &app, &chat, "third");
    let shown = app.chat_shows(&chat);
    let picks = shown.iter().filter(|row| row.contains(" switched "));
    assert_eq!(picks.count(), 2, "{shown:?}");
    assert_eq!(shown.last().unwrap(), "assistant: you said: third");
}
