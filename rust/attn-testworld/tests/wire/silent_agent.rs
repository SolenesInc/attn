use std::time::Duration;

use attn_protocol::Session;
use attn_testworld::{
    App, CLAUDE, CODEX, Gate, Pause, World, queried_session, register_sessions, settle_turn,
};

use crate::go_back::says;
use crate::returned_words::draft_reads;
use crate::unread_rings::{reads_then_hears_of_its_inbox, stays_unread, tells};

const OPEN_TRIPWIRE: Duration = Duration::from_mins(10);
const ANSWER_TRIPWIRE: Duration = Duration::from_mins(2);
const END_TRIPWIRE: Duration = Duration::from_mins(2);
const IDLE_AFTER: Duration = Duration::from_mins(15);
const COMPACTS_AFTER: Duration = Duration::from_mins(58);
const HALF: u32 = 2;

fn failures(shown: Vec<String>) -> Vec<String> {
    let shown = shown.into_iter();
    shown.filter(|row| row.starts_with("end: ")).collect()
}

fn has_not_failed(app: &App, chat: &str) {
    assert_eq!(failures(app.chat_shows(chat)), [""; 0]);
}

fn fails_once(app: &App, chat: &str, why: &str) {
    let failed = failures(app.await_chat_row(chat, "end: "));
    assert_eq!(failed, [format!("end: agent_silent {why}")]);
}

/// A Codex chat with words that wait for a session, which its agent does not open.
fn waits_for_a_session(w: &mut World) -> (App, Gate, String) {
    let app = w.app();
    let gate = Gate::for_new_sessions(w);
    app.set("chat_agents_enabled", "true");
    let chat = w.spawn(&app, CODEX, &w.path("shop"), |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
    });
    app.send_to_chat(&chat, "first");
    w.await_new_session();
    w.settle();
    (app, gate, chat)
}

const NEVER_OPENED: &str = "Codex did not answer session/new within 10 minutes.";

/// The person has the words back that the agent never read, and only what they send next goes out.
fn was_given_up_and_goes_on(app: &App, gate: Gate, chat: &str, unread: &str) {
    fails_once(app, chat, NEVER_OPENED);
    draft_reads(app, chat, unread);
    gate.remove();
    app.say_to_chat(chat, "again");
    let shown = app.await_chat_row(chat, "assistant: ");
    assert_eq!(shown.last().unwrap(), "assistant: you said: again");
}

#[test]
fn an_agent_that_never_opens_its_session_is_given_up_and_the_chat_goes_on_with_another() {
    let mut w = World::new(&[CODEX]);
    let (app, gate, chat) = waits_for_a_session(&mut w);
    w.advance(OPEN_TRIPWIRE - Duration::from_secs(5));
    has_not_failed(&app, &chat);
    w.advance(Duration::from_secs(5));
    was_given_up_and_goes_on(&app, gate, &chat, "first");
}

#[test]
fn an_agent_keeps_its_time_while_the_machine_sleeps() {
    let mut w = World::new(&[CODEX]);
    let (app, gate, chat) = waits_for_a_session(&mut w);
    w.advance(OPEN_TRIPWIRE / HALF);
    w.sleep(OPEN_TRIPWIRE);
    let looked_at_its_time = w.pause_at("chat-rests");
    app.say_to_chat(&chat, "are you there?");
    looked_at_its_time.held().release();
    has_not_failed(&app, &chat);
    w.advance(OPEN_TRIPWIRE / HALF);
    was_given_up_and_goes_on(&app, gate, &chat, "first\n\nare you there?");
}

#[test]
fn a_restart_does_not_give_a_silent_agent_its_time_again() {
    let mut w = World::new(&[CODEX]);
    let (_, gate, chat) = waits_for_a_session(&mut w);
    w.advance(OPEN_TRIPWIRE / HALF);
    w.restart();
    let app = w.app();
    w.advance(OPEN_TRIPWIRE / HALF);
    was_given_up_and_goes_on(&app, gate, &chat, "first");
}

#[test]
fn an_agent_whose_time_passes_with_no_daemon_is_given_up_once_as_the_next_one_starts() {
    let mut w = World::new(&[CODEX]);
    let (_, gate, chat) = waits_for_a_session(&mut w);
    w.stop();
    w.advance(OPEN_TRIPWIRE);
    w.start();
    let app = w.app();
    was_given_up_and_goes_on(&app, gate, &chat, "first");
}

#[test]
fn a_message_that_an_agent_never_opened_for_stays_unread_until_the_person_writes() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let cli = w.client();
    register_sessions(&w, &cli, &["lead"]);
    app.set("chat_agents_enabled", "true");
    let gate = Gate::for_new_sessions(&w);
    let chat = w.spawn(&app, CODEX, &w.path("shop"), |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
    });
    let sent = tells(&cli, &chat, "Audit the migration.");
    w.await_new_session();
    w.settle();
    w.advance(OPEN_TRIPWIRE);
    fails_once(&app, &chat, NEVER_OPENED);
    w.settle();
    stays_unread(&cli, &sent);
    w.advance(OPEN_TRIPWIRE);
    fails_once(&app, &chat, NEVER_OPENED);
    gate.remove();
    reads_then_hears_of_its_inbox(&w, &app, &chat, "hello");
}

#[test]
fn a_restart_does_not_let_a_resting_agent_run_longer() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    w.await_resting_agent();
    w.advance(IDLE_AFTER / HALF);
    w.restart();
    let app = w.app();
    let ended = w.pause_at("chat-agent-end-handled");
    w.advance(IDLE_AFTER / HALF);
    ended.held().release();
    assert_eq!(
        queried_session(&w.client(), &chat).state,
        attn_protocol::SessionState::Idle
    );
    assert_eq!(app.chat_shows(&chat), [""; 0]);
}

#[test]
fn a_resting_agent_that_does_not_end_is_no_failure_also_when_a_restart_comes_between() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    w.await_resting_agent();
    w.restart_crashing_at("chat-agent-stopping");
    w.advance(IDLE_AFTER);
    w.await_crash();
    let stopping = w.pause_at("chat-agent-stopping");
    w.start();
    let app = w.app();
    let held = stopping.held();
    w.advance(END_TRIPWIRE);
    has_not_failed(&app, &chat);
    held.release();
    says(&w, &app, &chat, "again");
    has_not_failed(&app, &chat);
}

/// Settles the turn of the chat, whose agent then does not end in time. Gives the chat as the person sees it.
fn after_its_agent_does_not_end(w: &World, app: &App, chat: &str, stopping: &Pause) -> Session {
    let held = stopping.held();
    settle_turn(app, chat);
    let ended = w.pause_at("chat-agent-ended");
    w.advance(END_TRIPWIRE);
    held.release();
    ended.held().release();
    queried_session(&w.client(), chat)
}

#[test]
fn a_settled_chat_owes_no_turn_when_its_resting_agent_does_not_end() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    w.await_resting_agent();
    let stopping = w.pause_at("chat-agent-stopping");
    w.advance(IDLE_AFTER);
    let shown = after_its_agent_does_not_end(&w, &app, &chat, &stopping);
    assert_ne!(shown.turn_owed, Some(true), "{shown:?}");
}

/// attn ends an attnx whose run failed.
#[test]
fn a_dismissed_failure_stays_closed_when_the_agent_of_the_failed_run_does_not_end() {
    let mut w = World::with_attnx_providers();
    let app = w.app();
    let chat = w.attnx_chat(&app);
    let stopping = w.pause_at("chat-agent-stopping");
    app.say_to_chat(&chat, "noCredit");
    let failed = app.await_session(&chat, |session| session.failure.is_some());
    app.dismiss_failure(&chat);
    app.await_state_after(&failed, |session| session.failure.is_none());
    let shown = after_its_agent_does_not_end(&w, &app, &chat, &stopping);
    assert_eq!(shown.failure, None, "{shown:?}");
    assert_ne!(shown.turn_owed, Some(true), "{shown:?}");
}

#[test]
fn a_chat_compacts_before_its_cache_expires_also_when_its_resting_agent_did_not_end() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    w.claude_caches(200_000);
    says(&w, &app, &chat, "fill");
    w.await_resting_agent();
    let stopping = w.pause_at("chat-agent-stopping");
    w.advance(IDLE_AFTER);
    let held = stopping.held();
    w.advance(END_TRIPWIRE);
    has_not_failed(&app, &chat);
    held.release();
    w.advance(COMPACTS_AFTER - IDLE_AFTER - END_TRIPWIRE);
    w.await_chat_turn("/compact");
    has_not_failed(&app, &chat);
}

#[test]
fn an_agent_that_goes_on_after_a_stop_is_given_up_and_the_chat_goes_on_with_another() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    app.say_to_chat(&chat, "stubborn");
    w.await_chat_prompt("stubborn");
    w.advance(ANSWER_TRIPWIRE);
    has_not_failed(&app, &chat);
    app.stop_chat(&chat);
    w.await_cancel();
    w.advance(ANSWER_TRIPWIRE);
    let why = "Codex did not stop within 2 minutes.";
    fails_once(&app, &chat, why);
    says(&w, &app, &chat, "again");
    assert_eq!(
        app.chat_shows(&chat).last().unwrap(),
        "assistant: you said: again"
    );
}

#[test]
fn words_for_another_place_come_back_when_the_agent_does_not_end() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");
    says(&w, &app, &chat, "second");
    let stopping = w.pause_at("chat-agent-stopping");
    app.go_back_in_chat(&chat, "first", "another way");
    let held = stopping.held();
    w.advance(END_TRIPWIRE);
    let silent = "Codex did not end within 2 minutes of being told to.";
    let shown = app.await_chat_row(&chat, "notice: The chat did not go on");
    held.release();
    let stays = shown.last().unwrap();
    assert!(
        stays.contains(silent) && stays.contains("another way"),
        "{shown:?}"
    );
    says(&w, &app, &chat, "third");
    assert_eq!(w.last_chat_prompt().remembers.len(), 4);
}
