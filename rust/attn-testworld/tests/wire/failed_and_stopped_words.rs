#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::time::Duration;

use attn_protocol::{
    ChatStopMessage, Draft, DraftUpdatedMessage, SessionClosedMessage, UnregisterMessage,
};
use attn_testworld::{App, CLAUDE, CODEX, Gate, World, register_sessions};
use base64::Engine as _;
use serde_json::{Value, json};
use uuid::Uuid;

use super::returned_words::{PICTURE, draft_reads, pictures, said_once, saves};

const ATTNX: &str = "attnx";

#[derive(Clone, Copy)]
enum Harness {
    Claude,
    Codex,
    Attnx,
}

impl Harness {
    const ALL: [Harness; 3] = [Harness::Claude, Harness::Codex, Harness::Attnx];

    fn name(self) -> &'static str {
        match self {
            Harness::Claude => CLAUDE,
            Harness::Codex => CODEX,
            Harness::Attnx => ATTNX,
        }
    }

    fn keeps_closed_chats(self) -> bool {
        matches!(self, Harness::Attnx)
    }

    fn world(self, cloud: bool) -> World {
        match (self, cloud) {
            (Harness::Attnx, true) => World::with_cloud_and_attnx_providers(),
            (Harness::Attnx, false) => World::with_attnx_providers(),
            (_, true) => World::with_cloud(&[self.name()]),
            (_, false) => World::new(&[self.name()]),
        }
    }

    fn chat(self, w: &World, app: &App) -> String {
        match self {
            Harness::Claude => w.claude_chat(app, ""),
            Harness::Codex => w.codex_chat(app),
            Harness::Attnx => w.attnx_chat(app),
        }
    }

    fn held_words(self, w: &World, name: &str) -> (String, Option<Gate>) {
        match self {
            Harness::Claude => ("hold on".into(), None),
            Harness::Codex | Harness::Attnx => {
                let gate = Gate::new(w, name);
                (gate.words(), Some(gate))
            }
        }
    }

    fn await_received(self, w: &World, turn_index: usize) -> (String, Vec<String>) {
        match self {
            Harness::Claude => {
                let turn = w.await_chat_turn_nth(turn_index);
                (turn.prompt, turn.images)
            }
            Harness::Codex => w.await_acp_read_nth("session/prompt", turn_index),
            Harness::Attnx => w.await_acp_read_nth("attnx submit", turn_index),
        }
    }

    fn await_stopped(self, w: &World) {
        match self {
            Harness::Claude => {}
            Harness::Codex => {
                w.await_acp_read("session/cancel");
            }
            Harness::Attnx => {
                w.await_acp_read("attnx stop");
            }
        }
    }
}

fn inbox_len(s: &attn_protocol::ChatState) -> usize {
    s.inbox.as_ref().map_or(0, Vec::len)
}

fn inbox_texts(s: &attn_protocol::ChatState) -> Vec<&str> {
    s.inbox
        .iter()
        .flatten()
        .map(|item| item.text.as_str())
        .collect()
}

fn is_interrupted(row: &Value) -> bool {
    row["kind"] == "interrupted" || row["event"] == "interrupted"
}

fn draft_holding_picture(app: &App, chat: &str, picture_id: &str) -> Draft {
    let updated = app.await_event("draft_updated", |m: &DraftUpdatedMessage| {
        m.draft.owner.id == chat && pictures(&m.draft).contains(&picture_id)
    });
    updated.draft
}

fn draft_in_initial(app: &App, chat: &str) -> Option<Draft> {
    app.initial
        .drafts
        .iter()
        .flatten()
        .find(|d| d.owner.kind == attn_protocol::DraftKind::Chat && d.owner.id == chat)
        .cloned()
}

fn draft_markdown(draft: &Draft) -> Option<&str> {
    let chat = draft.chat.as_ref()?;
    chat.markdown
        .as_deref()
        .or((!chat.text.is_empty()).then_some(chat.text.as_str()))
}

#[test]
fn stop_ends_the_chats_run_and_returns_waiting_words_to_the_draft_and_continue_runs_it_again() {
    for harness in Harness::ALL {
        let mut w = harness.world(false);
        let app = w.app();
        let chat = harness.chat(&w, &app);
        let (held, _gate) = harness.held_words(&w, "hold");

        app.say_to_chat(&chat, &held);
        harness.await_received(&w, 0);
        let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);

        let waiting = "only the payment step";
        let sent = app.try_say_with(&chat, waiting, |m| m.after_turn = Some(true));
        assert!(sent.success, "{:?}", sent.failure);
        let mut screen = app.watch_chat(&chat);
        screen.await_state(|s| inbox_len(s) == 1);

        app.stop_chat_with(&chat, "stop-1");
        harness.await_stopped(&w);
        let stop_row = screen.await_row(is_interrupted);
        assert_eq!(stop_row["requestId"], "stop-1", "{stop_row}");
        assert!(stop_row["withdrawn"].is_null(), "{stop_row}");
        draft_reads(&app, &chat, waiting);
        let idle =
            app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

        app.continue_chat(&chat);
        harness.await_received(&w, 1);
        app.await_state_after(&idle, |s| s.state == attn_protocol::SessionState::Working);

        assert!(!app.refused_continue(&chat).is_empty());
    }
}

#[test]
fn stop_cancels_an_acp_run_whose_agent_has_not_answered_a_steer_and_returns_the_steer_to_the_draft()
{
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    let gate = Gate::new(&w, "mute");
    let held = gate.words().replacen("gate ", "mute ", 1);

    app.say_to_chat(&chat, &held);
    w.await_acp_read("session/prompt");
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);

    let steer = "only the payment step";
    app.say_to_chat(&chat, steer);
    w.await_acp_read("_session/steering");

    let mut screen = app.watch_chat(&chat);
    screen.await_state(|s| s.status == attn_protocol::ChatStatus::Working);

    app.stop_chat_with(&chat, "stop-1");
    w.await_acp_read("session/cancel");
    let stop_row = screen.await_row(is_interrupted);
    assert!(stop_row["withdrawn"].is_null(), "{stop_row}");
    draft_reads(&app, &chat, steer);
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);

    let rows = screen.await_rows(|rows| rows.iter().any(is_interrupted));
    let user_texts: Vec<&str> = rows
        .iter()
        .filter(|r| r["_tag"] == "user")
        .filter_map(|r| r["text"].as_str())
        .collect();
    assert_eq!(user_texts, [held.as_str()]);
    assert_eq!(w.acp_read_count("session/prompt"), 1);
}

#[test]
fn stop_returns_a_steer_claude_has_not_taken_to_the_draft() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");

    app.say_to_chat(&chat, "hold on");
    w.await_chat_turn_nth(0);
    let steer = "only the payment step";
    app.say_to_chat(&chat, steer);
    w.await_claude_waiting();

    let mut screen = app.watch_chat(&chat);
    screen.await_state(|s| s.status == attn_protocol::ChatStatus::Working);

    app.stop_chat_with(&chat, "stop-1");
    let stop_row = screen.await_row(is_interrupted);
    assert!(stop_row["withdrawn"].is_null(), "{stop_row}");
    draft_reads(&app, &chat, steer);
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);

    app.say_to_chat(&chat, "start over");
    let next = w.await_chat_turn_nth(1);
    assert_eq!(next.prompt, "start over");
}

#[test]
fn a_pasted_picture_reaches_its_agent_comes_back_on_stop_and_leaves_with_the_log_of_the_closed_chat()
 {
    for harness in Harness::ALL {
        let mut w = harness.world(false);
        let app = w.trusted_app();
        let chat = harness.chat(&w, &app);
        let other = harness.chat(&w, &app);
        let (held, _gate) = harness.held_words(&w, "hold");

        let first = app.paste_into_chat(&chat, PICTURE);
        let sent = app.try_say_with(&chat, &held, |m| {
            m.pictures = Some(vec![first.clone()]);
            m.after_turn = Some(true);
        });
        assert!(sent.success, "{:?}", sent.failure);
        let (words, images) = harness.await_received(&w, 0);
        assert_eq!(
            (words.as_str(), images.as_slice()),
            (held.as_str(), &[PICTURE.to_owned()][..])
        );
        let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);

        let second = app.paste_into_chat(&chat, PICTURE);
        let sent = app.try_say_with(&chat, "", |m| {
            m.pictures = Some(vec![second.clone()]);
            m.after_turn = Some(true);
        });
        assert!(sent.success, "{:?}", sent.failure);

        app.stop_chat_with(&chat, "stop-1");
        harness.await_stopped(&w);
        app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

        let returned = draft_holding_picture(&app, &chat, &second);
        let draft_pics: Vec<(&str, &str, i64, i64)> = returned
            .chat
            .as_ref()
            .and_then(|c| c.pictures.as_deref())
            .unwrap_or(&[])
            .iter()
            .map(|p| {
                (
                    p.picture.id.as_str(),
                    p.picture.media_type.as_str(),
                    p.picture.width,
                    p.picture.height,
                )
            })
            .collect();
        assert_eq!(draft_pics, [(second.as_str(), "image/png", 1, 1)]);

        let rows = app.watch_chat(&chat).rows_once(is_interrupted);
        let user_pics: Vec<(&str, &str, i64, i64)> = rows
            .iter()
            .filter(|r| r["_tag"] == "user")
            .flat_map(|r| r["pictures"].as_array().into_iter().flatten())
            .map(|p| {
                (
                    p["id"].as_str().unwrap_or_default(),
                    p["media_type"].as_str().unwrap_or_default(),
                    p["width"].as_i64().unwrap_or_default(),
                    p["height"].as_i64().unwrap_or_default(),
                )
            })
            .collect();
        assert_eq!(user_pics, [(first.as_str(), "image/png", 1, 1)]);
        let stop_row = rows.iter().find(|r| is_interrupted(r)).unwrap();
        assert!(stop_row["withdrawn"].is_null(), "{stop_row}");

        let sent = app.try_say_with(&chat, "", |m| {
            m.pictures = Some(vec![second.clone()]);
            m.after_turn = Some(true);
        });
        assert!(sent.success, "{:?}", sent.failure);
        let (words, images) = harness.await_received(&w, 1);
        assert_eq!(
            (words.as_str(), images.as_slice()),
            ("", &[PICTURE.to_owned()][..])
        );

        let theirs = app.paste_into_chat(&other, PICTURE);
        let refused = app.try_say_with(&chat, "look", |m| m.pictures = Some(vec![theirs.clone()]));
        assert!(!refused.success);
        let why = refused
            .failure
            .as_ref()
            .and_then(|f| f.details.as_deref())
            .unwrap_or_default();
        assert!(why.contains(&theirs), "{refused:?}");

        let refused_compact = app.try_say_with(&chat, "/compact", |m| {
            m.pictures = Some(vec![first.clone()]);
        });
        assert!(!refused_compact.success);

        let (_, bad_paste) = app.try_paste_into_chat(&Uuid::new_v4().to_string(), PICTURE);
        assert!(!bad_paste.success);

        let got_bytes = app.read_attachment(&first);
        let want_bytes = base64::engine::general_purpose::STANDARD
            .decode(PICTURE)
            .unwrap();
        assert_eq!(got_bytes, want_bytes);

        let ended = w.pause_every("chat-agent-end-handled");
        app.send(&UnregisterMessage {
            id: attn_protocol::SessionID::new(&chat),
            ..UnregisterMessage::new()
        });
        app.await_event("session_closed", |m: &SessionClosedMessage| {
            m.session_ledger_entry.id.as_str() == chat
        });
        ended.held().release();
        w.settle();

        if harness.keeps_closed_chats() {
            w.advance(Duration::from_hours(29 * 24));
            w.settle();
            assert!(app.open_attachment(&first).success);
            assert!(app.open_attachment(&second).success);
            w.advance(Duration::from_hours(25));
            w.settle();
        }
        assert!(!app.open_attachment(&first).success);
        assert!(!app.open_attachment(&second).success);
        let dir = w.data().join("chat-pictures").join(&chat);
        let left = fs::read_dir(&dir).map_or(0, |entries| entries.count());
        assert_eq!(left, 0);
        assert!(app.open_attachment(&theirs).success);
    }
}

#[test]
fn a_phone_stops_the_run_it_sees_returns_waiting_words_to_the_draft_and_continues_until_the_chat_closes()
 {
    for harness in Harness::ALL {
        let mut w = harness.world(true);
        let app = w.app();
        let chat = harness.chat(&w, &app);
        let phone = w.phone(&app);
        let mut screen = phone.watch_chat(&chat, "phone-1");
        let (held, _gate) = harness.held_words(&w, "hold");

        let sent = phone.submit_to_chat(&chat, "words-1", &held, false);
        assert_eq!(sent["delivered"], true, "{sent}");
        harness.await_received(&w, 0);
        let running = screen.await_state(|s| s.stopTarget.is_some());

        let waiting = ["then update the docs", "and the changelog"];
        for (i, words) in waiting.iter().enumerate() {
            let sent = phone.submit_to_chat(&chat, &format!("waits-{i}"), words, true);
            assert_eq!(sent["delivered"], true, "{sent}");
        }

        let stopped = phone.stop_chat(&chat, "stop-1", running.stopTarget.as_ref().unwrap());
        assert!(stopped["error"].is_null(), "{stopped}");
        harness.await_stopped(&w);

        let stop_row = screen.await_row(is_interrupted);
        assert_eq!(stop_row["requestId"], "stop-1", "{stop_row}");
        assert!(stop_row["withdrawn"].is_null(), "{stop_row}");
        screen.await_state(|s| s.status == attn_protocol::ChatStatus::Idle);

        let expected = "then update the docs\n\nand the changelog";
        draft_reads(&app, &chat, expected);
        let phone_draft = phone.await_event("chat_draft", |v| {
            v["draft"]["session_id"] == chat && v["draft"]["text"] == expected
        });
        assert_eq!(phone_draft["draft"]["text"], expected);

        let continued = phone.continue_chat(&chat, "continue-1");
        assert!(continued["error"].is_null(), "{continued}");
        harness.await_received(&w, 1);
        let refused = phone.continue_chat(&chat, "continue-2");
        assert!(!refused["error"].is_null(), "{refused}");

        app.send(&UnregisterMessage {
            id: attn_protocol::SessionID::new(&chat),
            ..UnregisterMessage::new()
        });
        let ended = phone.courier_ended("phone-1");
        assert!(ended["outpost"].is_null(), "{ended}");
        assert!(
            !ended["reason"].as_str().unwrap_or_default().is_empty(),
            "{ended}"
        );
    }
}

fn failed_run_returns_two_waiting_messages_and_picture(crash_at: Option<&str>) {
    let mut w = World::with_attnx_providers();
    if let Some(point) = crash_at {
        w.restart_crashing_at(point);
    }
    let app1 = w.trusted_app();
    let app2 = w.app();
    let cli = w.client();
    register_sessions(&w, &cli, &["lead"]);
    let chat = w.attnx_chat(&app1);
    let gate = Gate::new(&w, "fail-run");

    app1.say_to_chat(&chat, &gate.failure_words());
    w.await_acp_read("attnx submit");
    app1.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);

    let sent1 = app1.try_say_with(&chat, "first waiting", |m| m.after_turn = Some(true));
    assert!(sent1.success, "{:?}", sent1.failure);

    let pic = app1.paste_into_chat(&chat, PICTURE);
    let sent2 = app1.try_say_with(&chat, "second with pic", |m| {
        m.pictures = Some(vec![pic.clone()]);
        m.after_turn = Some(true);
    });
    assert!(sent2.success, "{:?}", sent2.failure);

    let _: Value = cli.run_as(
        "lead",
        "agent msg",
        json!({"target": chat, "text": "bot note", "steer": true}),
    );

    saves(&app1, &chat, 1, "still typing");
    let mut screen = app2.watch_chat(&chat);
    screen.await_state(|s| inbox_len(s) == 3);
    w.await_acp_read("attnx submit steer");

    gate.open();

    let expected = "first waiting\n\nsecond with pic [Picture 1]\n\nstill typing";
    if crash_at.is_some() {
        w.await_crash();
        w.start();
        let reopened1 = w.app();
        let reopened2 = w.app();
        w.settle();
        for reopened in [&reopened1, &reopened2] {
            let draft = match draft_in_initial(reopened, &chat) {
                Some(d) if draft_markdown(&d) == Some(expected) => d,
                _ => draft_reads(reopened, &chat, expected),
            };
            assert_eq!(pictures(&draft), [pic.as_str()]);
            assert!(
                !draft_markdown(&draft)
                    .unwrap_or_default()
                    .contains("bot note")
            );
        }
        let state = reopened1.chat_state(&chat);
        assert_eq!(inbox_len(&state), 1, "{:?}", state.inbox);
        assert!(
            inbox_texts(&state)[0].contains("bot note") || inbox_texts(&state)[0].contains("inbox"),
            "{:?}",
            state.inbox
        );
        return;
    }

    let d1 = draft_reads(&app1, &chat, expected);
    let d2 = draft_reads(&app2, &chat, expected);
    assert_eq!(pictures(&d1), [pic.as_str()]);
    assert_eq!(pictures(&d2), [pic.as_str()]);
    assert!(!draft_markdown(&d1).unwrap_or_default().contains("bot note"));

    let state =
        screen.await_state(|s| s.status == attn_protocol::ChatStatus::Idle && inbox_len(s) == 1);
    assert!(
        inbox_texts(&state)[0].contains("bot note") || inbox_texts(&state)[0].contains("inbox"),
        "{:?}",
        state.inbox
    );

    w.stop();
    w.start();
    let after_restart = w.app();
    let held = draft_in_initial(&after_restart, &chat).expect("draft kept after restart");
    assert_eq!(draft_markdown(&held), Some(expected));
    assert_eq!(pictures(&held), [pic.as_str()]);
    let state = after_restart.chat_state(&chat);
    assert_eq!(inbox_len(&state), 1, "{:?}", state.inbox);
    assert!(
        inbox_texts(&state)[0].contains("bot note") || inbox_texts(&state)[0].contains("inbox"),
        "{:?}",
        state.inbox
    );
}

#[test]
fn failed_run_returns_two_waiting_messages_and_a_picture_before_the_draft_once_across_restart_and_two_apps_without_bots_words()
 {
    failed_run_returns_two_waiting_messages_and_picture(None);
    failed_run_returns_two_waiting_messages_and_picture(Some("unread-words-returning"));
    failed_run_returns_two_waiting_messages_and_picture(Some("unread-words-returned"));
}

#[test]
fn stop_gives_waiting_words_back_even_when_the_app_that_pressed_it_is_gone() {
    let mut w = World::new(&[CODEX]);
    let app1 = w.app();
    let app2 = w.app();
    let chat = w.codex_chat(&app1);
    let gate = Gate::new(&w, "hold");

    app1.say_to_chat(&chat, &gate.words());
    w.await_acp_read("session/prompt");
    app1.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);

    let waiting = "keep these words after stop";
    let sent = app1.try_say_with(&chat, waiting, |m| m.after_turn = Some(true));
    assert!(sent.success, "{:?}", sent.failure);
    app2.watch_chat(&chat).await_state(|s| inbox_len(s) == 1);

    app1.send(&ChatStopMessage {
        request_id: "stop-gone".into(),
        session_id: attn_protocol::SessionID::new(&chat),
        ..ChatStopMessage::new()
    });
    app1.close();

    w.await_acp_read("session/cancel");
    app2.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);
    draft_reads(&app2, &chat, waiting);

    let fresh = w.app();
    let held = draft_in_initial(&fresh, &chat).expect("draft holds stopped words");
    assert_eq!(draft_markdown(&held), Some(waiting));

    fresh.say_to_chat(&chat, "fresh start");
    assert_eq!(
        said_once(&fresh, &chat, "assistant", "you said: fresh start"),
        [gate.words(), "fresh start".into()]
    );
}

#[test]
fn stop_and_failure_of_the_same_run_return_waiting_words_once_in_order_across_restart() {
    for crash_at in [None, Some("unread-words-returned")] {
        let mut w = World::new(&[CLAUDE]);
        if let Some(point) = crash_at {
            w.restart_crashing_at(point);
        }
        let app = w.app();
        let chat = w.claude_chat(&app, "");
        let gate = Gate::new(&w, "race");

        app.say_to_chat(&chat, &gate.failure_words());
        w.await_chat_turn_nth(0);
        app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);

        for words in ["first message", "second message"] {
            let sent = app.try_say_with(&chat, words, |m| m.after_turn = Some(true));
            assert!(sent.success, "{:?}", sent.failure);
        }
        app.watch_chat(&chat).await_state(|s| inbox_len(s) == 2);

        app.send(&ChatStopMessage {
            request_id: "stop-race".into(),
            session_id: attn_protocol::SessionID::new(&chat),
            ..ChatStopMessage::new()
        });
        gate.open();

        let expected = "first message\n\nsecond message";
        if crash_at.is_some() {
            w.await_crash();
            w.start();
            let reopened = w.app();
            w.settle();
            let held = draft_in_initial(&reopened, &chat).expect("draft after crash");
            assert_eq!(draft_markdown(&held), Some(expected));
        } else {
            draft_reads(&app, &chat, expected);
            app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);
            w.stop();
            w.start();
            let reopened = w.app();
            let held = draft_in_initial(&reopened, &chat).expect("draft after restart");
            assert_eq!(draft_markdown(&held), Some(expected));
        }
    }
}

#[test]
fn phone_stop_while_desktop_types_keeps_desktops_unsaved_typing_behind_returned_words() {
    let mut w = World::with_cloud(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    let phone = w.phone(&app);
    let mut screen = phone.watch_chat(&chat, "phone-1");
    let gate = Gate::new(&w, "hold");

    app.say_to_chat(&chat, &gate.words());
    w.await_acp_read("session/prompt");
    let running = screen.await_state(|s| s.stopTarget.is_some());

    let sent = app.try_say_with(&chat, "from before stop", |m| m.after_turn = Some(true));
    assert!(sent.success, "{:?}", sent.failure);
    screen.await_state(|s| inbox_len(s) == 1);

    let stopped = phone.stop_chat(&chat, "stop-phone", running.stopTarget.as_ref().unwrap());
    assert!(stopped["error"].is_null(), "{stopped}");
    w.await_acp_read("session/cancel");
    draft_reads(&app, &chat, "from before stop");

    saves(&app, &chat, 1, "typed on desktop");
    let expected = "from before stop\n\ntyped on desktop";
    draft_reads(&app, &chat, expected);
    let phone_draft = phone.await_event("chat_draft", |v| {
        v["draft"]["session_id"] == chat && v["draft"]["text"] == expected
    });
    assert_eq!(phone_draft["draft"]["text"], expected);
}

#[test]
fn steer_in_doubt_never_appears_in_both_chat_and_draft() {
    let mut w = World::with_attnx_providers();
    let app = w.app();
    let chat = w.attnx_chat(&app);
    let gate = Gate::new(&w, "fail-steer");

    app.say_to_chat(&chat, &gate.failure_words());
    w.await_acp_read("attnx submit");
    let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);

    let steer = "unanswered steer";
    app.say_to_chat(&chat, steer);
    w.await_acp_read("attnx submit steer");

    gate.open();
    draft_reads(&app, &chat, steer);
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
    let rows = app
        .watch_chat(&chat)
        .rows_once(|r| r["_tag"] == "end" && r["outcome"] == "failed");
    let users: Vec<&str> = rows
        .iter()
        .filter(|r| r["_tag"] == "user")
        .filter_map(|r| r["text"].as_str())
        .collect();
    assert_eq!(users, [gate.failure_words().as_str()]);

    let mut w2 = World::new(&[CODEX]);
    let app2 = w2.app();
    let chat2 = w2.codex_chat(&app2);
    let gate2 = Gate::new(&w2, "taken-steer");

    app2.say_to_chat(&chat2, &gate2.words());
    w2.await_acp_read("session/prompt");
    let working2 = app2.await_session(&chat2, |s| s.state == attn_protocol::SessionState::Working);

    let taken = "acknowledged steer";
    app2.say_to_chat(&chat2, taken);
    let mut screen2 = app2.watch_chat(&chat2);
    screen2.await_row(|r| r["_tag"] == "user" && r["text"] == taken);

    app2.stop_chat_with(&chat2, "stop-taken");
    w2.await_acp_read("session/cancel");
    screen2.await_row(is_interrupted);
    app2.await_state_after(&working2, |s| s.state == attn_protocol::SessionState::Idle);
    w2.settle();

    let fresh = w2.app();
    assert!(
        draft_in_initial(&fresh, &chat2).is_none(),
        "taken steer must not also be in the draft"
    );
}
