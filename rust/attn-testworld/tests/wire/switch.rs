use std::time::Duration;

use attn_protocol::{ChatResultMessage, ChatState};
use attn_testworld::{App, CLAUDE, CODEX, OPENCODE, PI, World};

use crate::go_back::says;

const RESTARTS_THAT_GIVE_A_TASK_UP: usize = 5;
const IDLE_AFTER: Duration = Duration::from_mins(15);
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
    app.send_harness_pick(&chat, OPENCODE);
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

/// A chat that goes to another harness at once, because its agent rested for long enough to end.
fn a_chat_whose_agent_ended(w: &mut World, app: &App) -> String {
    let chat = w.claude_chat(app, "");
    says(w, app, &chat, "first");
    w.await_resting_agent();
    let ended = w.pause_at("chat-agent-end-handled");
    w.advance(IDLE_AFTER);
    ended.held().release();
    chat
}

#[test]
fn a_harness_picked_while_the_chat_goes_to_another_has_the_chat_after_it() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();
    let chat = a_chat_whose_agent_ended(&mut w, &app);
    app.pick_harness(&chat, CODEX);
    app.pick_harness(&chat, CLAUDE);
    await_harness(&mut w, &chat, CLAUDE);
    says(&w, &app, &chat, "second");
    let shown = app.chat_shows(&chat);
    assert!(failures(&shown).is_empty(), "{shown:?}");
    assert_eq!(shown.last().unwrap(), "assistant: done: second");
}

#[test]
fn the_last_of_three_quick_picks_has_the_chat() {
    let mut w = World::new(&[CLAUDE, CODEX, OPENCODE, PI]);
    let app = w.app();
    let chat = a_chat_whose_agent_ended(&mut w, &app);
    the_last_quick_pick_has(&mut w, &app, &chat);
}

#[test]
fn the_last_of_three_quick_picks_has_the_chat_whose_agent_rests() {
    let mut w = World::new(&[CLAUDE, CODEX, OPENCODE, PI]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    says(&w, &app, &chat, "first");
    w.await_resting_agent();
    the_last_quick_pick_has(&mut w, &app, &chat);
}

fn the_last_quick_pick_has(w: &mut World, app: &App, chat: &str) {
    for harness in [CODEX, OPENCODE, PI] {
        app.send_harness_pick(chat, harness);
    }
    let switches = |shown: &[String]| -> Vec<String> {
        let switched = shown.iter().filter_map(|row| row.split_once(" switched "));
        switched.map(|(_, to)| to.to_string()).collect()
    };
    let all = |shown: &[String]| switches(shown).len() == 3;
    let shown = app.watch_chat(chat).await_shown(all);
    let last = switches(&shown).pop().unwrap();
    assert!(last.contains(" to Pi"), "{shown:?}");
    await_harness(w, chat, PI);
}

#[test]
fn a_pick_beside_a_switch_that_the_disk_fails_is_answered() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();
    let chat = a_chat_whose_agent_ended(&mut w, &app);
    let left = w.pause_at("chat-switch-left");
    app.pick_harness(&chat, CODEX);
    let held = left.held();
    app.send_harness_pick(&chat, CLAUDE);
    w.settle();
    let _disk = w.fail_chat_log(&chat);
    held.release();
    let answered = app.await_event("chat_result", |result: &ChatResultMessage| !result.success);
    assert_eq!(answered.failure.unwrap().kind, "storage_failed");
}
