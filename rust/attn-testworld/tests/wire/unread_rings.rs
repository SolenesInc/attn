#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::time::Duration;

use attn_protocol::{AgentMsgResult, AgentPeerMessage};
use attn_test_programs::write_program;
use attn_testworld::{App, CLAUDE, CODEX, Client, World, register_sessions};
use serde_json::json;

use super::paused_chat::at_work;
use super::returned_words::{draft_reads, said_once};

const IDLE_AGENT_ENDS: Duration = Duration::from_mins(15);

pub fn tells(cli: &Client, chat: &str, words: &str) -> AgentMsgResult {
    cli.run_as("lead", "agent msg", json!({"target": chat, "text": words}))
}

pub fn stays_unread(cli: &Client, sent: &AgentMsgResult) {
    let message = json!({"message": sent.message_id});
    let now: AgentPeerMessage = cli.run_as("lead", "agent msg-status", message);
    assert_eq!(now.read_at, None, "{now:?}");
}

/// Waits until the chat's agent has read the person's words, and after them that its inbox holds a message.
pub fn reads_then_hears_of_its_inbox(w: &World, app: &App, chat: &str, words: &str) {
    app.say_to_chat(chat, words);
    let told = w.told_in_chats_once("inbox");
    let [.., said, rung] = &told[..] else {
        panic!("the agent was told {told:?}");
    };
    assert_eq!(said, words, "{told:?}");
    assert!(rung.contains("inbox"), "{told:?}");
}

#[test]
fn a_message_to_a_chat_that_the_person_stopped_waits_for_their_next_words_after_a_restart() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let (chat, _gate, working) = at_work(&w, &app);
    app.stop_chat(&chat);
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

    w.restart();
    let app = w.app();
    let cli = w.client();
    register_sessions(&w, &cli, &["lead"]);
    app.await_shown(&chat, |s| s.state == attn_protocol::SessionState::Idle);
    let sent = tells(&cli, &chat, "Hold this until the user speaks.");
    let waits = "the user stopped the target; lands after the user's next prompt";
    assert!(sent.detail.contains(waits), "{sent:?}");
    w.settle();
    assert_eq!(w.chat_prompts(), 1);
}

#[test]
fn a_message_to_a_chat_whose_agent_is_gone_stays_unread_until_an_agent_can_start() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let cli = w.client();
    register_sessions(&w, &cli, &["lead"]);
    let chat = w.claude_chat(&app, "");
    w.await_resting_agent();
    let ended = w.pause_at("chat-agent-end-handled");
    w.advance(IDLE_AGENT_ENDS);
    ended.held().release();
    w.lose_chat_program(&app, "claude_chat_executable");
    w.settle();

    let sent = tells(&cli, &chat, "Check the release notes.");
    assert_eq!(
        sent.status,
        attn_protocol::AgentMsgStatus::Queued,
        "{sent:?}"
    );
    w.settle();
    stays_unread(&cli, &sent);

    app.set("claude_chat_executable", "");
    reads_then_hears_of_its_inbox(&w, &app, &chat, "hello");
}

fn an_agent_that_ends_before_it_reads(harness: &str, ends: &str) {
    let mut w = World::new(&[harness]);
    let app = w.app();
    let cli = w.client();
    register_sessions(&w, &cli, &["lead"]);
    let (chat, program) = match harness {
        CLAUDE => (w.claude_chat(&app, ""), "ATTN_CLAUDE_CHAT_EXECUTABLE"),
        _ => (w.codex_chat(&app), "ATTN_CODEX_CHAT_EXECUTABLE"),
    };
    app.say_to_chat(&chat, "hi");
    said_once(&app, &chat, "assistant", "");
    let starts = w.data().join("starts");
    let broken = w.data().join("broken-agent");
    let script = format!("#!/bin/sh\necho x >> '{}'\n{ends}\n", starts.display());
    write_program(&broken, &script, 0o755);
    let setting = format!("{harness}_chat_executable");
    let ended = w.pause_every("chat-agent-end-handled");
    app.set(&setting, broken.to_str().unwrap());
    ended.held().release();

    let first = tells(&cli, &chat, "Audit the migration.");
    ended.held().release();
    stays_unread(&cli, &first);
    let second = tells(&cli, &chat, "Second audit.");
    assert_eq!(
        second.status,
        attn_protocol::AgentMsgStatus::Queued,
        "{second:?}"
    );
    w.settle();
    stays_unread(&cli, &second);
    assert_eq!(fs::read_to_string(&starts).unwrap(), "x\n");

    app.say_to_chat(&chat, "try broken");
    draft_reads(&app, &chat, "try broken");
    ended.held().release();
    let rows = app.watch_chat(&chat).await_rows(|rows| !rows.is_empty());
    let last = rows.last().unwrap();
    assert_eq!(
        (&last["_tag"], &last["outcome"]),
        (&"end".into(), &"failed".into())
    );
    assert!(
        rows.iter().all(|row| row["text"] != "try broken"),
        "{rows:?}"
    );

    write_program(
        &broken,
        format!("#!/bin/sh\nexec \"${program}\" \"$@\"\n"),
        0o755,
    );
    reads_then_hears_of_its_inbox(&w, &app, &chat, "hello");
}

#[test]
fn what_an_agent_that_fails_before_it_reads_was_told_goes_back_unread_and_to_the_person() {
    an_agent_that_ends_before_it_reads(CLAUDE, "echo 'broken' >&2; exit 1");
    an_agent_that_ends_before_it_reads(CODEX, "echo 'broken' >&2; exit 1");
}

#[test]
fn what_an_agent_that_leaves_before_it_reads_was_told_goes_back_unread_and_to_the_person() {
    an_agent_that_ends_before_it_reads(CLAUDE, "exit 0");
    an_agent_that_ends_before_it_reads(CODEX, "exit 0");
}
