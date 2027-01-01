#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;

use attn_protocol::{
    ChatDraft, ChatDraftPicture, ChatPicture, ChatSendMessage, Draft, DraftOwner, DraftSaveMessage,
    DraftSaveResultMessage, DraftUpdatedMessage, WaitSessionMessage,
};
use attn_test_programs::write_program;
use attn_testworld::{App, CLAUDE, CODEX, Gate, World};
use serde_json::Value;
use uuid::Uuid;

use super::agent_tools_hints::{acp_mcp_endpoint, mcp_initialize};
use super::bot_branches::a_bot_and_its_routine;

const EXECUTABLE: &str = "codex_chat_executable";
const CLAUDE_EXECUTABLE: &str = "claude_chat_executable";
const ATTNX_KEY: &str = "attnx.opencode_key";
pub(super) const PICTURE: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

/// Has every Codex that starts from now on end before it reads anything.
fn break_codex(w: &World, app: &App) {
    let broken = w.data().join("broken-codex");
    write_program(&broken, "#!/bin/sh\nexit 1\n", 0o755);
    app.set(EXECUTABLE, broken.to_str().unwrap());
}

pub fn draft_reads(app: &App, chat: &str, text: &str) -> Draft {
    let updated = app.await_event("draft_updated", |m: &DraftUpdatedMessage| {
        let held = m.draft.chat.as_ref();
        m.draft.owner.id == chat && held.is_some_and(|held| held.markdown.as_deref() == Some(text))
    });
    updated.draft
}

pub(super) fn save(app: &App, chat: &str, generation: i64, text: &str) -> DraftSaveResultMessage {
    let written = (!text.is_empty()).then(|| ChatDraft {
        text: text.into(),
        ..ChatDraft::default()
    });
    save_draft(app, chat, generation, written)
}

fn save_draft(
    app: &App,
    chat: &str,
    generation: i64,
    written: Option<ChatDraft>,
) -> DraftSaveResultMessage {
    let request_id = Uuid::new_v4().to_string();
    let save = DraftSaveMessage {
        request_id: request_id.clone(),
        draft: Draft {
            owner: DraftOwner {
                kind: attn_protocol::DraftKind::Chat,
                id: chat.into(),
            },
            generation,
            chat: written,
            ..Draft::default()
        },
        ..DraftSaveMessage::new()
    };
    app.request(&save, "draft_save_result", |r: &DraftSaveResultMessage| {
        r.request_id == request_id
    })
}

pub(super) fn saves(app: &App, chat: &str, generation: i64, text: &str) {
    let saved = save(app, chat, generation, text);
    assert!(saved.success, "{:?}", saved.error);
}

/// What the person said, in a chat that has a row of that kind whose text begins like that.
pub fn said_once(app: &App, chat: &str, kind: &str, start: &str) -> Vec<String> {
    let text = |row: &Value| row["text"].as_str().unwrap_or_default().to_owned();
    let has_it = |row: &Value| row["_tag"] == kind && text(row).starts_with(start);
    let rows = app.watch_chat(chat).rows_once(has_it);
    let said = rows.iter().filter(|row| row["_tag"] == "user");
    said.map(text).collect()
}

#[test]
fn words_that_no_agent_read_are_back_in_the_draft_alone_and_the_next_message_goes_without_them() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    break_codex(&w, &app);
    app.say_to_chat(&chat, "read the plan");
    draft_reads(&app, &chat, "read the plan");
    assert_eq!(said_once(&app, &chat, "end", ""), [""; 0]);

    app.set(EXECUTABLE, "");
    app.say_to_chat(&chat, "hello");
    assert_eq!(
        said_once(&app, &chat, "assistant", "you said: hello"),
        ["hello"]
    );
}

#[test]
fn what_an_app_writes_meanwhile_stays_behind_the_words_that_come_back() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    break_codex(&w, &app);
    app.say_to_chat(&chat, "read the plan");
    draft_reads(&app, &chat, "read the plan");

    saves(&app, &chat, 1, "read the plan");
    draft_reads(&app, &chat, "read the plan\n\nread the plan");
    saves(&app, &chat, 2, "read the planning notes");
    let both = draft_reads(&app, &chat, "read the plan\n\nread the planning notes");
    assert_eq!(save(&app, &chat, 1, "late").stale, Some(true));

    saves(&app, &chat, both.generation + 1, "only the notes");
    assert_eq!(save(&app, &chat, 3, "late").stale, Some(true));
}

#[test]
fn words_that_came_back_stay_away_once_they_are_sent_while_another_app_writes() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    break_codex(&w, &app);
    app.say_to_chat(&chat, "read the plan");
    let back = draft_reads(&app, &chat, "read the plan");

    saves(&app, &chat, 1, "and the notes");
    draft_reads(&app, &chat, "read the plan\n\nand the notes");
    let sent = save(&app, &chat, back.generation + 1, "");
    assert_eq!(sent.stale, Some(true));
    saves(&app, &chat, sent.generation + 1, "");
    let left = app.await_event("draft_updated", |m: &DraftUpdatedMessage| {
        m.draft.generation > sent.generation
    });
    assert!(left.draft.chat.is_none(), "{:?}", left.draft.chat);
}

#[test]
fn words_that_attn_could_not_put_back_come_back_when_the_person_writes_again() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    break_codex(&w, &app);
    let refused = w.refuse("database-commits");
    app.say_to_chat(&chat, "read the plan");
    said_once(&app, &chat, "end", "");
    w.settle();
    refused.lift();

    app.set(EXECUTABLE, "");
    app.say_to_chat(&chat, "hello");
    draft_reads(&app, &chat, "read the plan");
    assert_eq!(
        said_once(&app, &chat, "assistant", "you said: hello"),
        ["hello"]
    );
}

#[test]
fn what_attn_wrote_to_an_agent_stays_out_of_the_draft() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    break_codex(&w, &app);
    app.send(&WaitSessionMessage {
        session_id: attn_protocol::SessionID::new(&chat),
        until: "2099-01-01T00:00:00Z".into(),
        ..WaitSessionMessage::new()
    });
    said_once(&app, &chat, "end", "");
    app.say_to_chat(&chat, "read the plan");
    draft_reads(&app, &chat, "read the plan");
}

fn come_back_once_past_a_crash_at(point: &str) {
    let mut w = World::new(&[CODEX]);
    w.restart_crashing_at(point);
    let app = w.app();
    let chat = w.codex_chat(&app);
    break_codex(&w, &app);
    app.send(&ChatSendMessage {
        request_id: "words".into(),
        session_id: attn_protocol::SessionID::new(&chat),
        text: "read the plan".into(),
        ..ChatSendMessage::new()
    });
    w.await_crash();
    w.start();
    let app = w.app();
    w.settle();
    saves(&app, &chat, 1, "and the notes");
    draft_reads(&app, &chat, "read the plan\n\nand the notes");
}

#[test]
fn words_come_back_when_attn_dies_before_they_are_in_the_draft() {
    come_back_once_past_a_crash_at("unread-words-returning");
}

#[test]
fn words_come_back_once_when_attn_dies_after_they_are_in_the_draft() {
    come_back_once_past_a_crash_at("unread-words-returned");
}

#[test]
fn a_new_version_of_a_message_that_no_agent_read_leaves_the_earlier_one_to_go_on_from() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    app.say_to_chat(&chat, "one");
    said_once(&app, &chat, "assistant", "you said: one");
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);
    break_codex(&w, &app);
    app.say_from(&chat, Some(0), "one, better");
    draft_reads(&app, &chat, "one, better");
    let places = app.places_in_chat(&chat);
    let said: Vec<_> = places.iter().map(|place| place.said.as_str()).collect();
    assert_eq!(said, ["one"]);

    app.set(EXECUTABLE, "");
    app.say_to_chat(&chat, "one, again");
    assert_eq!(
        said_once(&app, &chat, "assistant", "you said: one, again"),
        ["one, again"]
    );
}

/// A message that goes on after those words, or before the first, comes back while the chat holds two more turns.
fn all_turns_stay_in_reach_of_a_message_after(words: Option<&str>) {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    for turn in ["one", "two"] {
        app.say_to_chat(&chat, turn);
        said_once(&app, &chat, "assistant", &format!("done: {turn}"));
        app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);
    }
    let place = words.map_or(0, |words| app.place_in_chat(&chat, words));
    w.lose_chat_program(&app, CLAUDE_EXECUTABLE);
    app.say_from(&chat, Some(place), "another way");
    draft_reads(&app, &chat, "another way");
    let ends = |app: &App| {
        let state = app.chat_state(&chat);
        (state.place, state.branches)
    };
    assert_eq!(ends(&app), (Some(place), Some(2)));

    w.stop();
    w.start();
    let app = w.app();
    assert_eq!(ends(&app), (Some(place), Some(2)), "after a restart");
    app.set(CLAUDE_EXECUTABLE, "");
    let latest = app.place_in_chat(&chat, "two");
    app.say_from(&chat, Some(latest), "three");
    assert_eq!(
        said_once(&app, &chat, "assistant", "done: three"),
        ["one", "two", "three"]
    );
}

#[test]
fn later_turns_stay_in_reach_when_no_agent_read_a_message_from_an_earlier_place() {
    all_turns_stay_in_reach_of_a_message_after(Some("one"));
}

#[test]
fn all_turns_stay_in_reach_when_no_agent_read_a_new_version_of_the_first_message() {
    all_turns_stay_in_reach_of_a_message_after(None);
}

pub(super) fn pictures(draft: &Draft) -> Vec<&str> {
    let held = draft.chat.iter().flat_map(|chat| &chat.pictures).flatten();
    held.map(|held| &held.picture.id[..]).collect()
}

pub fn failed_end(app: &App, chat: &str) -> Value {
    let failed = |row: &Value| row["_tag"] == "end" && row["outcome"] == "failed";
    app.watch_chat(chat).await_row(failed)
}

pub fn details(end: &Value) -> &str {
    end["failure"]["details"].as_str().unwrap_or_default()
}

#[test]
fn a_message_whose_agent_is_gone_comes_back_with_its_picture_and_goes_out_with_it_once_sent_again()
{
    let mut w = World::new(&[CLAUDE]);
    let app = w.trusted_app();
    let chat = w.claude_chat(&app, "");
    app.say_to_chat(&chat, "first");
    said_once(&app, &chat, "assistant", "done: first");
    let gone = w.lose_chat_program(&app, CLAUDE_EXECUTABLE);

    let pasted = app.paste_into_chat(&chat, PICTURE);
    let sent = app.try_say_with(&chat, "hello", |m| m.pictures = Some(vec![pasted]));
    assert!(sent.success, "{:?}", sent.failure);
    let end = failed_end(&app, &chat);
    assert_eq!(
        (&end["notStarted"], &end["harness"]),
        (&true.into(), &CLAUDE.into()),
        "{end}"
    );
    assert!(details(&end).contains(gone.to_str().unwrap()), "{end}");
    let read = w.attn(&["session", "transcript", &chat], "");
    assert!(
        read.stdout.contains("attn could not start the agent: "),
        "{read:?}"
    );

    let back = draft_reads(&app, &chat, "hello");
    let typed = ChatDraft {
        text: "see Picture 1".into(),
        markdown: Some("see [Picture 1]".into()),
        pictures: Some(vec![ChatDraftPicture {
            number: 1,
            picture: ChatPicture {
                id: "typed".into(),
                media_type: "image/png".into(),
                width: 40,
                height: 30,
            },
        }]),
        ..ChatDraft::default()
    };
    let saved = save_draft(&app, &chat, 1, Some(typed));
    assert!(saved.success, "{:?}", saved.error);
    let both = draft_reads(&app, &chat, "hello [Picture 1]\n\nsee [Picture 2]");
    assert_eq!(pictures(&both), [pictures(&back), vec!["typed"]].concat());

    app.set(CLAUDE_EXECUTABLE, "");
    let again = pictures(&back).into_iter().map(String::from).collect();
    let sent = app.try_say_with(&chat, "hello", |m| m.pictures = Some(again));
    assert!(sent.success, "{:?}", sent.failure);
    let turn = w.await_chat_turn("hello");
    assert!(turn.prompt.ends_with("hello"), "{turn:?}");
    assert_eq!(turn.images, [PICTURE]);
    let resumed = turn.flag("--resume");
    assert!(
        resumed.is_some_and(|id| id.starts_with("fake-claude-")),
        "{turn:?}"
    );
}

#[test]
fn a_message_that_arrives_as_the_agents_host_dies_comes_back_and_goes_out_once_sent_again() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    let owed = w.pause_every("acp-prompt-owed");
    app.say_to_chat(&chat, "hello");
    owed.held().release();
    said_once(&app, &chat, "assistant", "you said: hello");

    app.say_to_chat(&chat, "are you there?");
    let handing_over = owed.held();
    w.kill_chat_hosts();
    handing_over.release();
    let end = failed_end(&app, &chat);
    assert!(details(&end).contains("before it read"), "{end}");
    draft_reads(&app, &chat, "are you there?");
    assert_eq!(said_once(&app, &chat, "end", ""), ["hello"]);

    app.say_to_chat(&chat, "are you there?");
    owed.held().release();
    let answered = said_once(&app, &chat, "assistant", "you said: are you there?");
    assert_eq!(answered, ["hello", "are you there?"]);
    assert_eq!(
        w.told_in_chats_once("are you there?"),
        ["hello", "are you there?"]
    );
}

#[test]
fn messages_that_wait_when_attnx_loses_its_key_come_back_in_order_and_are_taken_once_it_is_back() {
    let mut w = World::with_attnx_providers();
    let app = w.app();
    let chat = w.attnx_chat(&app);
    let gate = Gate::new(&w, "gate");
    app.say_to_chat(&chat, &gate.words());
    said_once(&app, &chat, "call", "");
    for waits in ["keep these words", "and these"] {
        let sent = app.try_say_with(&chat, waits, |m| m.after_turn = Some(true));
        assert!(sent.success, "{:?}", sent.failure);
    }
    app.set(ATTNX_KEY, "");
    gate.open();

    let words = "keep these words\n\nand these";
    draft_reads(&app, &chat, words);
    let end = failed_end(&app, &chat);
    assert!(details(&end).contains(ATTNX_KEY), "{end}");
    let refused = app.refused_continue(&chat);
    assert!(refused.contains(ATTNX_KEY), "{refused}");
    assert_eq!(said_once(&app, &chat, "end", ""), [gate.words()]);
    assert_eq!(w.chat_prompts(), 1);

    app.set(ATTNX_KEY, "sk-back");
    app.say_to_chat(&chat, words);
    said_once(&app, &chat, "assistant", &format!("you said: {words}"));
    assert_eq!(w.chat_prompts(), 2);
}

#[test]
fn a_message_to_a_bot_that_cannot_start_without_attns_key_comes_back_until_the_key_is_readable() {
    let mut w = World::new(&[CODEX]);
    let (app, cli) = (w.app(), w.client());
    let [bot, _] = a_bot_and_its_routine(&w, &app, &cli);
    let (_, servers) = w.next_chat_open();
    let (attn, credential) = acp_mcp_endpoint(&servers);
    w.stop();
    let key = w.data().join("agent-key");
    let held = fs::read(&key).unwrap();
    fs::set_permissions(&key, Permissions::from_mode(0o0)).unwrap();
    w.start();

    let app = w.app();
    app.say_to_chat(&bot, "which receipts came in?");
    let end = failed_end(&app, &bot);
    let refusal = format!(
        "attn cannot read its key for agent tools: open {}: permission denied",
        key.display()
    );
    assert_eq!(
        (&end["notStarted"], details(&end)),
        (&true.into(), &refusal[..])
    );
    app.await_shown(&bot, |s| {
        s.state == attn_protocol::SessionState::WaitingInput
    });
    draft_reads(&app, &bot, "which receipts came in?");
    let other = w.codex_chat(&app);
    app.say_to_chat(&other, "find the flaky test");
    said_once(&app, &other, "assistant", "you said: find the flaky test");

    fs::set_permissions(&key, Permissions::from_mode(0o600)).unwrap();
    assert_eq!(fs::read(&key).unwrap(), held, "attn replaced its key");
    app.say_to_chat(&bot, "which receipts came in?");
    let answered = said_once(&app, &bot, "assistant", "you said: which receipts came in?");
    assert_eq!(answered, ["which receipts came in?"]);
    app.await_session(&bot, |s| s.state == attn_protocol::SessionState::Idle);
    assert!(!mcp_initialize(&attn, "/mcp", &credential).is_empty());
}
