use std::time::Duration;

use attn_protocol::{ChatDismissFailureMessage, ChatResultMessage, ChatState};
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
    shown
        .iter()
        .filter(|row| {
            row.starts_with("end: ")
                || row.contains("still has this chat")
                || row.contains("The chat stays with the harness")
                || row.contains("could not take it over")
        })
        .collect()
}

/// The chat still answers on Codex, and shows why the switch failed.
fn codex_goes_on(w: &mut World, app: &App, chat: &str, why: &str) {
    let shown = app
        .watch_chat(chat)
        .await_shown(|shown| !failures(shown).is_empty());
    await_harness(w, chat, CODEX);
    assert!(
        !shown.iter().any(|row| row.starts_with("end: ")),
        "failed switch must not write a run end: {shown:?}"
    );
    let failed = failures(&shown);
    assert!(failed.len() == 1 && failed[0].contains(why), "{shown:?}");
    assert_eq!(
        app.chat_state(chat)
            .pick_failure
            .as_ref()
            .map(|f| f.kind.as_str()),
        Some("switch_failed")
    );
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
        m.kind = Some(attn_protocol::SessionKind::Chat);
        m.model = Some("gpt-6.1-terra".into());
    });
    let before = picked(&app.chat_state(&chat));
    let left = w.pause_at("chat-switch-left");
    app.pick_harness(&chat, OPENCODE);
    let held = left.held();
    w.advance(SWITCH_TRIPWIRE);
    held.release();
    assert_eq!(before.0, CODEX);
    app.watch_chat(&chat)
        .await_shown(|shown| !failures(shown).is_empty());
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
        w.start_into_crash("chat-switch-left");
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
    let left = w.pause_at("chat-switch-left");
    app.pick_harness(&chat, CODEX);
    let held = left.held();
    app.send_harness_pick(&chat, CLAUDE);
    w.settle();
    held.release();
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
    for harness in [CODEX, OPENCODE, PI] {
        app.send_harness_pick(&chat, harness);
    }
    let switches = |shown: &[String]| -> Vec<String> {
        let switched = shown.iter().filter_map(|row| row.split_once(" switched "));
        switched.map(|(_, to)| to.to_string()).collect()
    };
    await_harness(&mut w, &chat, PI);
    let shown = app
        .watch_chat(&chat)
        .await_shown(|shown| switches(shown).last().is_some_and(|s| s.contains(" to Pi")));
    let sw = switches(&shown);
    assert!(
        !sw.is_empty() && sw.len() <= 3 && sw.last().unwrap().contains(" to Pi"),
        "quick picks should end on Pi without extra rows: {shown:?}"
    );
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
    assert_eq!(
        answered.failure.unwrap().kind,
        attn_protocol::ChatFailureKind::StorageFailed
    );
}

#[test]
fn waiting_words_are_answered_on_old_harness_after_switch_timeout_and_give_up() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");
    let left = w.pause_at("chat-switch-left");
    app.pick_harness(&chat, OPENCODE);
    let held = left.held();
    app.say_to_chat(&chat, "waiting during timeout");
    w.advance(SWITCH_TRIPWIRE);
    held.release();
    app.await_chat_row(&chat, "assistant: you said: waiting during timeout");
    await_harness(&mut w, &chat, CODEX);
    assert_eq!(
        app.chat_state(&chat)
            .pick_failure
            .as_ref()
            .map(|f| f.kind.as_str()),
        Some("switch_failed")
    );

    let mut w2 = World::new(&[CODEX, OPENCODE]);
    let app2 = w2.app();
    let chat2 = w2.codex_chat(&app2);
    says(&w2, &app2, &chat2, "first");
    let left2 = w2.pause_at("chat-switch-left");
    app2.pick_harness(&chat2, OPENCODE);
    let held2 = left2.held();
    app2.say_to_chat(&chat2, "waiting across restarts");
    w2.kill();
    drop(held2);
    left2.disarm();

    for _ in 1..RESTARTS_THAT_GIVE_A_TASK_UP {
        w2.start_into_crash("chat-switch-left");
    }
    w2.start();
    let app2 = w2.app();
    app2.await_chat_row(&chat2, "assistant: you said: waiting across restarts");
    await_harness(&mut w2, &chat2, CODEX);
    assert_eq!(
        app2.chat_state(&chat2)
            .pick_failure
            .as_ref()
            .map(|f| f.kind.as_str()),
        Some("switch_failed")
    );
}

#[test]
fn pick_failure_persists_across_restart_broadcasts_to_two_apps_opens_no_turn_and_clears() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app1 = w.app();
    let app2 = w.app();
    let chat = w.codex_chat(&app1);
    let before = app2.await_shown(&chat, |s| s.state == attn_protocol::SessionState::Idle);

    let left = w.pause_at("chat-switch-left");
    app1.pick_harness(&chat, OPENCODE);
    let held = left.held();
    w.advance(SWITCH_TRIPWIRE);
    held.release();

    app1.await_shown(&chat, |s| {
        s.pick_failure == Some(attn_protocol::ChatFailureKind::SwitchFailed)
    });
    let seen = app2.await_session(&chat, |s| {
        s.pick_failure == Some(attn_protocol::ChatFailureKind::SwitchFailed)
    });
    assert_eq!(
        seen.failure, None,
        "pick failure must not set Session.failure"
    );
    assert_eq!(
        seen.turn_opened_at, before.turn_opened_at,
        "pick failure must not open a turn: {seen:?}"
    );
    assert_eq!(
        seen.turn_owed, before.turn_owed,
        "pick failure must not change turn_owed: {seen:?}"
    );
    assert_eq!(
        seen.state_since, before.state_since,
        "pick failure must not touch state_since: {seen:?}"
    );

    says(&w, &app1, &chat, "turn while failed");
    let working =
        app2.await_state_after(&seen, |s| s.state == attn_protocol::SessionState::Working);
    let after_turn =
        app2.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
    assert_eq!(
        after_turn.pick_failure,
        Some(attn_protocol::ChatFailureKind::SwitchFailed),
        "Session.pick_failure must survive idle -> working -> idle: {after_turn:?}"
    );

    w.restart();
    let app3 = w.app();
    let app4 = w.app();
    let after_restart = app3.await_shown(&chat, |s| {
        s.pick_failure == Some(attn_protocol::ChatFailureKind::SwitchFailed)
    });
    assert_eq!(after_restart.failure, None);

    let dismiss = ChatDismissFailureMessage {
        request_id: "dismiss-pick-1".into(),
        session_id: attn_protocol::SessionID::new(&chat),
        target: Some("pick".into()),
        ..ChatDismissFailureMessage::new()
    };
    let reply: ChatResultMessage =
        app3.request(&dismiss, "chat_result", |r: &ChatResultMessage| {
            r.request_id == dismiss.request_id
        });
    assert!(reply.success, "{reply:?}");
    app3.await_shown(&chat, |s| s.pick_failure.is_none());
    app4.await_shown(&chat, |s| s.pick_failure.is_none());

    w.restart();
    let app5 = w.app();
    app5.await_shown(&chat, |s| s.pick_failure.is_none());

    let left = w.pause_at("chat-switch-left");
    app5.pick_harness(&chat, OPENCODE);
    let held = left.held();
    w.advance(SWITCH_TRIPWIRE);
    held.release();
    app5.await_shown(&chat, |s| {
        s.pick_failure == Some(attn_protocol::ChatFailureKind::SwitchFailed)
    });

    app5.pick_harness(&chat, OPENCODE);
    app5.await_shown(&chat, |s| s.agent == OPENCODE && s.pick_failure.is_none());
    w.restart();
    let app6 = w.app();
    app6.await_shown(&chat, |s| s.agent == OPENCODE && s.pick_failure.is_none());
}

#[test]
fn pick_failure_sync_under_concurrent_dismiss_matches_chat_head() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    let report = w.pause_at("chat-pick-failure-report");
    let left = w.pause_at("chat-switch-left");
    app.pick_harness(&chat, OPENCODE);
    let held_left = left.held();
    w.advance(SWITCH_TRIPWIRE);
    held_left.release();

    let held_report = report.held();
    let dismiss = ChatDismissFailureMessage {
        request_id: "dismiss-during-report".into(),
        session_id: attn_protocol::SessionID::new(&chat),
        target: Some("pick".into()),
        ..ChatDismissFailureMessage::new()
    };
    app.send(&dismiss);
    app.watch_chat(&chat)
        .await_state(|s| s.pick_failure.is_none());

    held_report.release();
    report.disarm();
    left.disarm();
    let reply: ChatResultMessage = app.await_event("chat_result", |r: &ChatResultMessage| {
        r.request_id == dismiss.request_id
    });
    assert!(reply.success, "{reply:?}");

    w.settle();
    let after = w.app().await_shown(&chat, |s| s.id.as_str() == chat);
    assert_eq!(
        after.pick_failure, None,
        "Session.pick_failure must match cleared Head.pick_failure: {after:?}"
    );
}

#[test]
fn waiting_words_and_later_words_go_to_the_new_harness_after_takeover_fails_past_save() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    says(&w, &app, &chat, "first");
    let left = w.pause_at("chat-switch-left");
    let saved = w.pause_at("chat-switch-saved");
    app.pick_harness(&chat, CODEX);
    let held_left = left.held();
    app.say_to_chat(&chat, "waiting after save");
    held_left.release();
    let held_saved = saved.held();
    w.advance(SWITCH_TRIPWIRE);
    app.watch_chat(&chat)
        .await_shown(|shown| !failures(shown).is_empty());
    held_saved.release();
    app.await_chat_row(&chat, "assistant: you said: waiting after save");
    await_harness(&mut w, &chat, CODEX);
    assert_eq!(
        app.chat_state(&chat)
            .pick_failure
            .as_ref()
            .map(|f| f.kind.as_str()),
        Some("switch_failed")
    );

    let mut w2 = World::new(&[CLAUDE, CODEX]);
    let app2 = w2.app();
    let chat2 = w2.claude_chat(&app2, "");
    says(&w2, &app2, &chat2, "first");
    let delivering = w2.pause_at("session-input-delivering");
    let awaits_input = w2.pause_at("chat-switch-awaits-input");
    app2.send_to_chat(&chat2, "in flight");
    let held_delivering = delivering.held();
    app2.pick_harness(&chat2, CODEX);
    let held_awaits = awaits_input.held();
    w2.advance(SWITCH_TRIPWIRE);
    app2.watch_chat(&chat2)
        .await_shown(|shown| !failures(shown).is_empty());
    held_awaits.release();
    held_delivering.release();
    app2.await_chat_row(&chat2, "assistant: you said: in flight");
    app2.say_to_chat(&chat2, "after failed takeover");
    app2.await_chat_row(&chat2, "assistant: you said: after failed takeover");
    await_harness(&mut w2, &chat2, CODEX);
}
