use std::time::Duration;

use attn_protocol::{
    ChatApproveMessage, ChatContinueMessage, ChatDismissFailureMessage, ChatFailure,
    ChatModelMessage, ChatPermissionModeMessage, ChatResultMessage, ChatSendMessage,
    ChatStopMessage, Session, SessionAnnotationsSubmitMessage,
    SessionAnnotationsSubmitResultMessage, SessionID,
};
use attn_testworld::{App, CLAUDE, CODEX, Gate, OPENCODE, PI, World, git_repository};
use serde::Serialize;
use serde_json::{Value, json};

use crate::connections::{OPEN_AI, enable_attnx, idle_attnx_chat};
use crate::go_back::says;

const ANSWER_TRIPWIRE: Duration = Duration::from_mins(2);
const END_TRIPWIRE: Duration = Duration::from_mins(2);
const RESTARTS_THAT_GIVE_A_TASK_UP: usize = 5;
const SWITCH_TRIPWIRE: Duration = Duration::from_mins(2);

fn attnx_chat(w: &mut World) -> (App, Session) {
    let app = enable_attnx(w);
    app.set(OPEN_AI, "sk-attnx");
    let idle = idle_attnx_chat(w, &app);
    (app, idle)
}

fn send_with_id<T: Serialize>(app: &App, request_id: &str, command: &T) -> ChatResultMessage {
    app.request(command, "chat_result", |result: &ChatResultMessage| {
        result.request_id == request_id
    })
}

type FailureKey = (
    attn_protocol::ChatFailureKind,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<i64>,
);

fn failure_key(failure: &Option<ChatFailure>) -> Option<FailureKey> {
    failure.as_ref().map(|f| {
        (
            f.kind.clone(),
            f.text.clone(),
            f.details.clone(),
            f.model.clone(),
            f.limit.clone(),
            f.resets_at,
        )
    })
}

#[test]
fn duplicate_send_and_refused_commands_act_once_and_replay_their_stored_outcome() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let chat = idle.id.clone();

    let send_id = "req-send-dup";
    let send = ChatSendMessage {
        request_id: send_id.into(),
        session_id: chat.clone(),
        text: "hello once".into(),
        ..ChatSendMessage::new()
    };
    let first = send_with_id(&app, send_id, &send);
    assert!(first.success, "{first:?}");
    let working = app.await_state_after(&idle, |s| s.state == attn_protocol::SessionState::Working);
    let answered =
        app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

    let second = send_with_id(&app, send_id, &send);
    assert!(second.success, "{second:?}");

    let rows = app.watch_chat(chat.as_str()).await_rows(|rows| {
        rows.iter()
            .any(|row| row["_tag"] == "user" && row["text"] == "hello once")
    });
    let user_count = rows
        .iter()
        .filter(|row| row["_tag"] == "user" && row["text"] == "hello once")
        .count();
    assert_eq!(user_count, 1, "duplicate send acted twice: {rows:?}");

    let bad_mode_id = "req-mode-refused";
    let bad_mode = ChatPermissionModeMessage {
        request_id: bad_mode_id.into(),
        session_id: chat.clone(),
        mode: attn_protocol::ChatPermissionMode::from_wire("nonsense"),
        ..ChatPermissionModeMessage::new()
    };
    let first_refused = send_with_id(&app, bad_mode_id, &bad_mode);
    assert!(!first_refused.success, "{first_refused:?}");
    assert!(first_refused.failure.is_some(), "{first_refused:?}");

    let second_refused = send_with_id(&app, bad_mode_id, &bad_mode);
    assert!(!second_refused.success, "{second_refused:?}");
    assert_eq!(
        failure_key(&second_refused.failure),
        failure_key(&first_refused.failure)
    );

    let bad_continue_id = "req-continue-refused";
    let bad_continue = ChatContinueMessage {
        request_id: bad_continue_id.into(),
        session_id: chat.clone(),
        ..ChatContinueMessage::new()
    };
    let c1 = send_with_id(&app, bad_continue_id, &bad_continue);
    assert!(!c1.success, "{c1:?}");
    let c2 = send_with_id(&app, bad_continue_id, &bad_continue);
    assert!(!c2.success, "{c2:?}");
    assert_eq!(failure_key(&c1.failure), failure_key(&c2.failure));
    let _ = answered;
}

#[test]
fn a_request_whose_reply_is_dropped_is_found_with_its_outcome_after_reconnect() {
    let mut w = World::with_attnx_providers();
    let (observer, idle) = attnx_chat(&mut w);
    let chat = idle.id.clone();

    let caller = w.app();
    let send_id = "req-send-dropped";
    let send_cmd = ChatSendMessage {
        request_id: send_id.into(),
        session_id: chat.clone(),
        text: "survived disconnect".into(),
        ..ChatSendMessage::new()
    };
    caller.send(&send_cmd);
    let refused_id = "req-approve-dropped";
    let approve_cmd = ChatApproveMessage {
        request_id: refused_id.into(),
        session_id: chat.clone(),
        call: "missing-call".into(),
        choice: attn_protocol::ChatApprovalChoice::from_wire("not_a_choice"),
        ..ChatApproveMessage::new()
    };
    caller.send(&approve_cmd);
    w.disconnect(caller);

    let working =
        observer.await_state_after(&idle, |s| s.state == attn_protocol::SessionState::Working);
    observer.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

    let reconnected = w.app();
    let retry_send = send_with_id(&reconnected, send_id, &send_cmd);
    assert!(retry_send.success, "{retry_send:?}");
    let retry_refused = send_with_id(&reconnected, refused_id, &approve_cmd);
    assert!(!retry_refused.success, "{retry_refused:?}");
    assert!(retry_refused.failure.is_some(), "{retry_refused:?}");

    w.restart();
    let after_restart = w.app();
    let after_send = send_with_id(&after_restart, send_id, &send_cmd);
    assert!(after_send.success, "{after_send:?}");
    let after_refused = send_with_id(&after_restart, refused_id, &approve_cmd);
    assert!(!after_refused.success, "{after_refused:?}");
    assert_eq!(
        failure_key(&after_refused.failure),
        failure_key(&retry_refused.failure)
    );
    let rows = after_restart.watch_chat(chat.as_str()).await_rows(|rows| {
        rows.iter()
            .any(|row| row["_tag"] == "user" && row["text"] == "survived disconnect")
    });
    let user_count = rows
        .iter()
        .filter(|row| row["_tag"] == "user" && row["text"] == "survived disconnect")
        .count();
    assert_eq!(user_count, 1, "replayed send acted twice: {rows:?}");
}

#[test]
fn a_stop_request_stays_pending_until_the_run_ends_and_fails_with_the_runs_failure() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let chat = idle.id.clone();

    let gate = Gate::new(&w, "stop-ok");
    app.say_to_chat(chat.as_str(), &gate.words());
    let working = app.await_state_after(&idle, |s| s.state == attn_protocol::SessionState::Working);
    w.await_chat_prompt(&gate.words());

    let stop_ok_id = "req-stop-ok";
    let stop_ok = ChatStopMessage {
        request_id: stop_ok_id.into(),
        session_id: chat.clone(),
        ..ChatStopMessage::new()
    };
    let reply1 = send_with_id(&app, stop_ok_id, &stop_ok);
    assert!(reply1.success, "{reply1:?}");

    let reply2 = send_with_id(&app, stop_ok_id, &stop_ok);
    assert!(reply2.success, "{reply2:?}");

    let rested = app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
    let retry_ok = send_with_id(&app, stop_ok_id, &stop_ok);
    assert!(
        retry_ok.success,
        "settled stop must replay done: {retry_ok:?}"
    );

    let rows = app.watch_chat(chat.as_str()).await_rows(|rows| {
        rows.iter()
            .any(|row| row["_tag"] == "notice" && row["event"] == "interrupted")
    });
    let interrupted_count = rows
        .iter()
        .filter(|row| row["_tag"] == "notice" && row["event"] == "interrupted")
        .count();
    assert_eq!(interrupted_count, 1, "duplicate stop acted twice: {rows:?}");

    let fail_gate = Gate::new(&w, "stop-fail");
    app.say_to_chat(chat.as_str(), &fail_gate.failure_words());
    let working2 =
        app.await_state_after(&rested, |s| s.state == attn_protocol::SessionState::Working);
    w.await_chat_prompt(&fail_gate.failure_words());

    let pause = w.pause_at("chat-batch-committing");
    fail_gate.open();
    let held = pause.held();

    let stop_fail_id = "req-stop-fail";
    let stop_fail = ChatStopMessage {
        request_id: stop_fail_id.into(),
        session_id: chat.clone(),
        ..ChatStopMessage::new()
    };
    let stop_reply = send_with_id(&app, stop_fail_id, &stop_fail);
    assert!(stop_reply.success, "{stop_reply:?}");
    let pending_reply = send_with_id(&app, stop_fail_id, &stop_fail);
    assert!(
        pending_reply.success,
        "pending stop replay must succeed: {pending_reply:?}"
    );

    held.release();
    app.await_state_after(&working2, |s| {
        s.state == attn_protocol::SessionState::Idle && s.failure.is_some()
    });

    let retry_reply = send_with_id(&app, stop_fail_id, &stop_fail);
    assert!(!retry_reply.success, "{retry_reply:?}");
    let failure = retry_reply.failure.clone().expect("stop failed failure");
    assert!(!failure.kind.is_empty(), "{failure:?}");

    let reconnected = w.app();
    let seen_reply = send_with_id(&reconnected, stop_fail_id, &stop_fail);
    assert!(!seen_reply.success, "{seen_reply:?}");
    assert_eq!(
        failure_key(&seen_reply.failure),
        failure_key(&Some(failure))
    );
}

#[test]
fn stored_requests_cover_compact_dismiss_continue_model_and_permission_mode() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let chat = idle.id.clone();

    app.say_to_chat(chat.as_str(), "seed context");
    let working = app.await_state_after(&idle, |s| s.state == attn_protocol::SessionState::Working);
    let answered =
        app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

    let compact_id = "req-compact-1";
    let compact = ChatSendMessage {
        request_id: compact_id.into(),
        session_id: chat.clone(),
        text: "/compact".into(),
        ..ChatSendMessage::new()
    };
    assert!(send_with_id(&app, compact_id, &compact).success);
    let compacting = app.await_state_after(&answered, |s| {
        s.state == attn_protocol::SessionState::Working
    });
    let compacted = app.await_state_after(&compacting, |s| {
        s.state == attn_protocol::SessionState::Idle
    });
    assert!(send_with_id(&app, compact_id, &compact).success);

    let mode_id = "req-mode-1";
    let mode = ChatPermissionModeMessage {
        request_id: mode_id.into(),
        session_id: chat.clone(),
        mode: attn_protocol::ChatPermissionMode::AcceptEdits,
        ..ChatPermissionModeMessage::new()
    };
    assert!(send_with_id(&app, mode_id, &mode).success);
    assert!(send_with_id(&app, mode_id, &mode).success);

    let model_id = "req-model-1";
    let model = ChatModelMessage {
        request_id: model_id.into(),
        session_id: chat.clone(),
        model: "openai/gpt-6.1-terra".into(),
        effort: Some("high".into()),
        ..ChatModelMessage::new()
    };
    let model_reply = send_with_id(&app, model_id, &model);
    assert!(model_reply.success, "{model_reply:?}");
    assert!(send_with_id(&app, model_id, &model).success);

    let bad_effort_id = "req-effort-bad";
    let bad_effort = ChatModelMessage {
        request_id: bad_effort_id.into(),
        session_id: chat.clone(),
        model: String::new(),
        effort: Some("turbo".into()),
        ..ChatModelMessage::new()
    };
    let e1 = send_with_id(&app, bad_effort_id, &bad_effort);
    assert!(!e1.success, "{e1:?}");
    let e2 = send_with_id(&app, bad_effort_id, &bad_effort);
    assert!(!e2.success, "{e2:?}");
    assert_eq!(failure_key(&e1.failure), failure_key(&e2.failure));

    app.say_to_chat(chat.as_str(), "noCredit");
    let failed = app.await_state_after(&compacted, |s| s.failure.is_some());

    let continue_id = "req-continue-1";
    let cont = ChatContinueMessage {
        request_id: continue_id.into(),
        session_id: chat.clone(),
        ..ChatContinueMessage::new()
    };
    assert!(send_with_id(&app, continue_id, &cont).success);
    let recovered = app.await_state_after(&failed, |s| {
        s.state == attn_protocol::SessionState::Idle && s.failure.is_none()
    });
    assert!(send_with_id(&app, continue_id, &cont).success);

    app.say_to_chat(chat.as_str(), "noCredit");
    let failed2 = app.await_state_after(&recovered, |s| s.failure.is_some());
    let dismiss_id = "req-dismiss-1";
    let dismiss = ChatDismissFailureMessage {
        request_id: dismiss_id.into(),
        session_id: chat.clone(),
        ..ChatDismissFailureMessage::new()
    };
    assert!(send_with_id(&app, dismiss_id, &dismiss).success);
    app.await_state_after(&failed2, |s| {
        s.state == attn_protocol::SessionState::Idle && s.failure.is_none()
    });
    assert!(send_with_id(&app, dismiss_id, &dismiss).success);
}

#[test]
fn requests_past_the_settled_window_still_dedupe_on_retry() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let chat = idle.id.clone();

    let first_send_id = "req-old-send";
    let first_send = ChatSendMessage {
        request_id: first_send_id.into(),
        session_id: chat.clone(),
        text: "send before window".into(),
        ..ChatSendMessage::new()
    };
    assert!(send_with_id(&app, first_send_id, &first_send).success);
    let working = app.await_state_after(&idle, |s| s.state == attn_protocol::SessionState::Working);
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

    let first_refused_id = "req-old-refused";
    let bad_mode = ChatPermissionModeMessage {
        request_id: first_refused_id.into(),
        session_id: chat.clone(),
        mode: attn_protocol::ChatPermissionMode::from_wire("invalid-mode"),
        ..ChatPermissionModeMessage::new()
    };
    let refused = send_with_id(&app, first_refused_id, &bad_mode);
    assert!(!refused.success, "{refused:?}");
    assert!(refused.failure.is_some(), "{refused:?}");

    for i in 0..34 {
        let id = format!("req-fill-{i}");
        let msg = ChatDismissFailureMessage {
            request_id: id.clone(),
            session_id: chat.clone(),
            ..ChatDismissFailureMessage::new()
        };
        let reply = send_with_id(&app, &id, &msg);
        assert!(reply.success, "{id}: {reply:?}");
    }

    let replayed_refused = send_with_id(&app, first_refused_id, &bad_mode);
    assert!(!replayed_refused.success, "{replayed_refused:?}");
    assert_eq!(
        failure_key(&replayed_refused.failure),
        failure_key(&refused.failure)
    );

    let replayed_send = send_with_id(&app, first_send_id, &first_send);
    assert!(replayed_send.success, "{replayed_send:?}");
    let rows = app.watch_chat(chat.as_str()).await_rows(|rows| {
        rows.iter()
            .any(|row| row["_tag"] == "user" && row["text"] == "send before window")
    });
    let count = rows
        .iter()
        .filter(|row| row["_tag"] == "user" && row["text"] == "send before window")
        .count();
    assert_eq!(count, 1, "replayed send past window acted twice: {rows:?}");
}

#[test]
fn settled_model_request_does_not_replay_a_switch_after_changing_harness() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");

    let pick_id = "req-claude-model";
    let pick = ChatModelMessage {
        request_id: pick_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(CLAUDE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    assert!(send_with_id(&app, pick_id, &pick).success);

    app.pick_for_chat(&chat, CODEX, "");
    app.say_to_chat(&chat, "on codex");
    let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
    assert_eq!(
        app.chat_state(&chat)
            .model
            .as_ref()
            .map(|m| m.harness.as_str()),
        Some(CODEX)
    );

    let retry = send_with_id(&app, pick_id, &pick);
    assert!(retry.success, "{retry:?}");
    assert_eq!(
        app.chat_state(&chat)
            .model
            .as_ref()
            .map(|m| m.harness.as_str()),
        Some(CODEX),
        "retrying an already-settled Claude model request must not switch back from Codex"
    );
}

#[test]
fn a_send_whose_words_come_back_stays_done_and_continue_agrees_with_stored_outcome() {
    let mut w = World::new(&[CLAUDE]);
    let app = w.app();
    let chat = w.claude_chat(&app, "");
    w.advance(Duration::from_mins(15));
    w.lose_chat_program(&app, "claude_chat_executable");
    w.settle();

    let send_id = "req-send-returns";
    let send = ChatSendMessage {
        request_id: send_id.into(),
        session_id: SessionID::new(&chat),
        text: "words that come back".into(),
        ..ChatSendMessage::new()
    };
    let reply = send_with_id(&app, send_id, &send);
    assert!(reply.success, "{reply:?}");
    app.await_session(&chat, |s| {
        s.state == attn_protocol::SessionState::Idle && s.failure.is_some()
    });

    let retry_send = send_with_id(&app, send_id, &send);
    assert!(
        retry_send.success,
        "send stays done when words return: {retry_send:?}"
    );

    let cont_id = "req-continue-while-hidden";
    let cont = ChatContinueMessage {
        request_id: cont_id.into(),
        session_id: SessionID::new(&chat),
        ..ChatContinueMessage::new()
    };
    let c1 = send_with_id(&app, cont_id, &cont);
    let c2 = send_with_id(&app, cont_id, &cont);
    assert_eq!(c2.success, c1.success);
    assert_eq!(failure_key(&c2.failure), failure_key(&c1.failure));
}

#[test]
fn stored_requests_dedupe_and_survive_reconnect_on_stream_json_and_acp_chats() {
    let mut w = World::new(&[CLAUDE, CODEX]);
    let app = w.app();
    for (label, chat) in [
        ("claude", w.claude_chat(&app, "")),
        ("codex", w.codex_chat(&app)),
    ] {
        let send_id = format!("req-{label}-dup");
        let send = ChatSendMessage {
            request_id: send_id.clone(),
            session_id: SessionID::new(&chat),
            text: format!("hello {label}"),
            ..ChatSendMessage::new()
        };
        let first = send_with_id(&app, &send_id, &send);
        assert!(first.success, "{label}: {first:?}");
        let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);
        app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

        let second = send_with_id(&app, &send_id, &send);
        assert!(second.success, "{label}: {second:?}");

        let reconnected = w.app();
        let third = send_with_id(&reconnected, &send_id, &send);
        assert!(third.success, "{label}: {third:?}");

        let rows = reconnected.watch_chat(&chat).await_rows(|rows| {
            rows.iter()
                .any(|row| row["_tag"] == "user" && row["text"] == format!("hello {label}"))
        });
        let count = rows
            .iter()
            .filter(|row| row["_tag"] == "user" && row["text"] == format!("hello {label}"))
            .count();
        assert_eq!(count, 1, "{label}: duplicate send acted twice: {rows:?}");
    }
}

#[test]
fn a_stop_while_attnx_restarts_mid_run_stays_pending_and_stops_the_run() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let mut screen = app.watch_chat(idle.id.as_str());
    let gate = Gate::new(&w, "gate-restart");

    app.say_to_chat(idle.id.as_str(), &gate.words());
    let working = app.await_state_after(&idle, |s| s.state == attn_protocol::SessionState::Working);
    w.await_chat_prompt(&gate.words());

    let ended = w.pause_at("chat-agent-ended");
    w.kill_latest_attnx();
    let held = ended.held();

    let stop_id = "req-stop-attnx-restart";
    let stop = ChatStopMessage {
        request_id: stop_id.into(),
        session_id: idle.id.clone(),
        ..ChatStopMessage::new()
    };
    let reply = send_with_id(&app, stop_id, &stop);
    assert!(reply.success, "{reply:?}");
    let pending_retry = send_with_id(&app, stop_id, &stop);
    assert!(
        pending_retry.success,
        "stop while attnx restarts mid-run must stay pending: {pending_retry:?}"
    );

    held.release();
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

    let settled = send_with_id(&app, stop_id, &stop);
    assert!(
        settled.success,
        "settled stop must replay done: {settled:?}"
    );

    let rows = screen.await_rows(|rows| rows.iter().any(|row| row["_tag"] == "end"));
    let end = rows.iter().find(|row| row["_tag"] == "end").unwrap();
    assert_eq!(end["outcome"], "interrupted", "{end}");
    assert!(
        !rows.iter().any(|row| row["_tag"] == "assistant"
            && row["text"]
                .as_str()
                .unwrap_or_default()
                .contains("after the gate")),
        "replacement attnx agent must stop instead of continuing the run: {rows:?}"
    );
}

#[test]
fn a_stop_after_daemon_restart_before_chat_recovery_stays_pending_and_stops_the_run() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let chat = idle.id.clone();
    let gate = Gate::new(&w, "gate-recover");

    app.say_to_chat(chat.as_str(), &gate.words());
    app.await_state_after(&idle, |s| s.state == attn_protocol::SessionState::Working);
    w.await_chat_prompt(&gate.words());

    w.kill();
    let recovering = w.pause_at("daemon-startup-recovery");
    w.start();
    let held = recovering.held();

    let app = w.app_during_recovery();
    let stop_id = "req-stop-before-recovery";
    let stop = ChatStopMessage {
        request_id: stop_id.into(),
        session_id: chat.clone(),
        ..ChatStopMessage::new()
    };
    let reply = send_with_id(&app, stop_id, &stop);
    assert!(reply.success, "{reply:?}");
    let pending_retry = send_with_id(&app, stop_id, &stop);
    assert!(
        pending_retry.success,
        "stop before chat recovery must stay pending: {pending_retry:?}"
    );

    held.release();
    app.await_session(chat.as_str(), |s| {
        s.state == attn_protocol::SessionState::Idle
    });

    let settled = send_with_id(&app, stop_id, &stop);
    assert!(
        settled.success,
        "settled stop must replay done: {settled:?}"
    );

    let rows = app
        .watch_chat(chat.as_str())
        .await_rows(|rows| rows.iter().any(|row| row["_tag"] == "end"));
    let end = rows.iter().find(|row| row["_tag"] == "end").unwrap();
    assert_eq!(end["outcome"], "interrupted", "{end}");
    assert!(
        !rows.iter().any(|row| row["_tag"] == "assistant"
            && row["text"]
                .as_str()
                .unwrap_or_default()
                .contains("you said:")),
        "recovered agent must stop instead of answering the turn: {rows:?}"
    );
}

#[test]
fn a_switch_request_stays_pending_settles_done_on_handoff_and_dedupes_on_retry() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");

    let left = w.pause_at("chat-switch-left");
    let switch_id = "req-switch-ok";
    let switch = ChatModelMessage {
        request_id: switch_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let reply = send_with_id(&app, switch_id, &switch);
    assert!(reply.success, "{reply:?}");
    let held = left.held();

    let reconnected = w.app();
    let pending = send_with_id(&reconnected, switch_id, &switch);
    assert!(
        pending.success,
        "pending switch after reconnect: {pending:?}"
    );

    held.release();
    app.await_shown(&chat, |session| session.agent == OPENCODE);

    let retry = send_with_id(&app, switch_id, &switch);
    assert!(retry.success, "{retry:?}");
    let model_notices = app
        .chat_shows(&chat)
        .into_iter()
        .filter(|row| row.starts_with("notice: ") && row.contains("switched"))
        .count();
    assert_eq!(
        model_notices, 1,
        "retrying settled switch request id must not emit a second model notice"
    );

    let bad_id = "req-switch-invalid-harness";
    let bad = ChatModelMessage {
        request_id: bad_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some("no-such-harness".into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let first_bad = send_with_id(&app, bad_id, &bad);
    assert!(!first_bad.success, "{first_bad:?}");
    assert!(first_bad.failure.is_some(), "{first_bad:?}");
    let second_bad = send_with_id(&app, bad_id, &bad);
    assert!(!second_bad.success, "{second_bad:?}");
    assert_eq!(
        failure_key(&second_bad.failure),
        failure_key(&first_bad.failure)
    );
}

#[test]
fn a_switch_cancelled_by_picking_the_old_model_settles_done() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    let gate = Gate::new(&w, "switch-cancel");

    app.say_to_chat(&chat, &gate.words());
    let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);
    w.await_chat_prompt(&gate.words());

    let switch_id = "req-switch-to-cancel";
    let switch = ChatModelMessage {
        request_id: switch_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let reply = send_with_id(&app, switch_id, &switch);
    assert!(reply.success, "{reply:?}");

    let cancel_id = "req-switch-cancel-pick-old";
    let cancel = ChatModelMessage {
        request_id: cancel_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(CODEX.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let cancel_reply = send_with_id(&app, cancel_id, &cancel);
    assert!(cancel_reply.success, "{cancel_reply:?}");

    assert!(send_with_id(&app, switch_id, &switch).success);
    assert!(send_with_id(&app, cancel_id, &cancel).success);

    gate.open();
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
    app.await_shown(&chat, |session| session.agent == CODEX);
}

#[test]
fn a_switch_request_that_fails_stays_accepted_on_retry_and_keeps_pick_failure() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");

    let left = w.pause_at("chat-switch-left");
    let switch_id = "req-switch-fail";
    let switch = ChatModelMessage {
        request_id: switch_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let reply = send_with_id(&app, switch_id, &switch);
    assert!(reply.success, "{reply:?}");
    let held = left.held();
    assert!(send_with_id(&app, switch_id, &switch).success);

    w.advance(SWITCH_TRIPWIRE);
    held.release();

    let state = app.watch_chat(&chat).await_state(|state| {
        state
            .pick_failure
            .as_ref()
            .is_some_and(|f| f.kind == attn_protocol::ChatFailureKind::SwitchFailed)
    });
    let pick_failure = state.pick_failure.as_ref().expect("stored pick failure");
    assert_eq!(
        pick_failure.kind,
        attn_protocol::ChatFailureKind::SwitchFailed,
        "{state:?}"
    );
    assert!(
        pick_failure
            .details
            .as_deref()
            .unwrap_or_default()
            .contains("The switch to OpenCode failed"),
        "{pick_failure:?}"
    );

    let reconnected = w.app();
    let retry = send_with_id(&reconnected, switch_id, &switch);
    assert!(retry.success, "retry must stay accepted: {retry:?}");
    assert!(retry.failure.is_none(), "{retry:?}");
    let retry2 = send_with_id(&reconnected, switch_id, &switch);
    assert!(
        retry2.success,
        "second retry must stay accepted: {retry2:?}"
    );
    assert!(retry2.failure.is_none(), "{retry2:?}");
    assert_eq!(
        failure_key(&app.chat_state(&chat).pick_failure),
        failure_key(&state.pick_failure),
        "retry must keep pick_failure as it was"
    );
    assert_eq!(
        app.chat_shows(&chat)
            .into_iter()
            .filter(|row| row.contains("The switch to OpenCode failed"))
            .count(),
        1,
        "retrying failed switch request id must not start another switch"
    );
}

#[test]
fn a_go_back_request_stays_pending_settles_done_and_dedupes_on_retry() {
    let mut w = World::new(&[OPENCODE]);
    let app = w.app();
    let chat = w.chat_on(OPENCODE, "", &app);
    says(&w, &app, &chat, "first");
    says(&w, &app, &chat, "second");

    let second_place = app.place_in_chat(&chat, "second");
    let refused_id = "req-gb-stays-there";
    let refused_cmd = ChatSendMessage {
        request_id: refused_id.into(),
        session_id: SessionID::new(&chat),
        text: "same place".into(),
        place: Some(second_place),
        note: Some("note on current place".into()),
        ..ChatSendMessage::new()
    };
    let refused_reply = send_with_id(&app, refused_id, &refused_cmd);
    assert!(!refused_reply.success, "{refused_reply:?}");
    assert!(refused_reply.failure.is_some(), "{refused_reply:?}");
    let retry_refused = send_with_id(&app, refused_id, &refused_cmd);
    assert!(!retry_refused.success, "{retry_refused:?}");
    assert_eq!(
        failure_key(&retry_refused.failure),
        failure_key(&refused_reply.failure)
    );

    let first_place = app.place_in_chat(&chat, "first");
    let going_back = w.pause_at("chat-going-back");
    let ok_id = "req-gb-ok";
    let ok_cmd = ChatSendMessage {
        request_id: ok_id.into(),
        session_id: SessionID::new(&chat),
        text: "another way".into(),
        place: Some(first_place),
        ..ChatSendMessage::new()
    };
    let ok_reply = send_with_id(&app, ok_id, &ok_cmd);
    assert!(ok_reply.success, "{ok_reply:?}");
    let held = going_back.held();

    let reconnected = w.app();
    let pending = send_with_id(&reconnected, ok_id, &ok_cmd);
    assert!(
        pending.success,
        "pending go-back after reconnect: {pending:?}"
    );

    held.release();
    app.await_chat_row(&chat, "assistant: you said: another way");

    let retry_ok = send_with_id(&app, ok_id, &ok_cmd);
    assert!(retry_ok.success, "{retry_ok:?}");
    assert_eq!(
        app.chat_shows(&chat)
            .iter()
            .filter(|row| row.as_str() == "user: another way")
            .count(),
        1,
        "retrying settled go-back request id must act once"
    );
}

#[test]
fn a_go_back_request_that_fails_settles_failed_with_failure_and_replays_on_retry() {
    let mut w = World::new(&[OPENCODE]);
    let app = w.app();
    let chat = w.chat_on(OPENCODE, "", &app);
    says(&w, &app, &chat, "first");
    says(&w, &app, &chat, "second");

    let first_place = app.place_in_chat(&chat, "first");
    let fail_id = "req-gb-fail";
    let fail_cmd = ChatSendMessage {
        request_id: fail_id.into(),
        session_id: SessionID::new(&chat),
        text: "doomed branch".into(),
        place: Some(first_place),
        ..ChatSendMessage::new()
    };
    w.restart_crashing_at("chat-going-back");
    let app = w.app();
    app.send(&fail_cmd);
    w.await_crash();
    for _ in 1..RESTARTS_THAT_GIVE_A_TASK_UP {
        w.start_into_crash("chat-going-back");
    }
    w.start();
    let app = w.app();
    app.watch_chat(&chat).await_rows(|rows| {
        rows.iter().any(|row| {
            row["_tag"] == "notice"
                && row["text"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("The chat did not go on from there")
        })
    });
    let retry_fail = send_with_id(&app, fail_id, &fail_cmd);
    assert!(!retry_fail.success, "{retry_fail:?}");
    let failure = retry_fail.failure.as_ref().expect("failed go-back failure");
    assert_eq!(
        failure.kind,
        attn_protocol::ChatFailureKind::AttnFailed,
        "{failure:?}"
    );
    assert!(
        failure
            .details
            .as_deref()
            .unwrap_or_default()
            .contains("The chat did not go on from there"),
        "{failure:?}"
    );
    let retry_again = send_with_id(&app, fail_id, &fail_cmd);
    assert!(!retry_again.success, "{retry_again:?}");
    assert_eq!(
        failure_key(&retry_again.failure),
        failure_key(&retry_fail.failure)
    );
}

#[test]
fn a_same_daemon_retry_of_a_failed_go_back_returns_stored_failure() {
    let mut w = World::new(&[CODEX]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");
    says(&w, &app, &chat, "second");

    let first_place = app.place_in_chat(&chat, "first");
    let stopping = w.pause_at("chat-agent-stopping");
    let fail_id = "req-gb-same-daemon-fail";
    let cmd = ChatSendMessage {
        request_id: fail_id.into(),
        session_id: SessionID::new(&chat),
        text: "another way".into(),
        place: Some(first_place),
        ..ChatSendMessage::new()
    };
    let reply = send_with_id(&app, fail_id, &cmd);
    assert!(reply.success, "{reply:?}");
    let held = stopping.held();
    assert!(send_with_id(&app, fail_id, &cmd).success);

    w.advance(END_TRIPWIRE);
    app.watch_chat(&chat).await_rows(|rows| {
        rows.iter().any(|row| {
            row["_tag"] == "notice"
                && row["text"]
                    .as_str()
                    .unwrap_or_default()
                    .contains("The chat did not go on from there")
        })
    });
    held.release();

    let retry = send_with_id(&app, fail_id, &cmd);
    assert!(
        !retry.success,
        "same-daemon retry of failed go-back must return stored failure, got {retry:?}"
    );
    let failure = retry.failure.as_ref().expect("failed go-back failure");
    assert_eq!(
        failure.kind,
        attn_protocol::ChatFailureKind::AttnFailed,
        "{failure:?}"
    );
}

#[test]
fn repeating_a_pending_switch_id_while_parked_returns_without_blocking() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");

    let left = w.pause_at("chat-switch-left");
    let switch_id = "req-sw-repeat-pending";
    let switch = ChatModelMessage {
        request_id: switch_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let first = send_with_id(&app, switch_id, &switch);
    assert!(first.success, "{first:?}");
    let held = left.held();

    let repeat = send_with_id(&app, switch_id, &switch);
    assert!(
        repeat.success,
        "repeat of pending switch while parked must reply without blocking: {repeat:?}"
    );

    held.release();
    app.await_shown(&chat, |session| session.agent == OPENCODE);
    assert!(send_with_id(&app, switch_id, &switch).success);
}

#[test]
fn a_failed_go_back_does_not_strand_a_queued_switch() {
    let mut w = World::new(&[OPENCODE, CODEX]);
    let repo = git_repository(&w, "shop");
    let app = w.app();
    app.set("chat_agents_enabled", "true");
    let chat = w.spawn(&app, OPENCODE, &repo, |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
    });
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);
    says(&w, &app, &chat, "first");
    says(&w, &app, &chat, "second");

    let first_place = app.place_in_chat(&chat, "first");
    let stopping = w.pause_at("chat-agent-stopping");
    let gb_id = "req-gb-fails-in-step";
    let gb_cmd = ChatSendMessage {
        request_id: gb_id.into(),
        session_id: SessionID::new(&chat),
        text: "another way".into(),
        place: Some(first_place),
        restore_files: Some(true),
        ..ChatSendMessage::new()
    };
    let gb_reply = send_with_id(&app, gb_id, &gb_cmd);
    assert!(gb_reply.success, "{gb_reply:?}");
    let held = stopping.held();

    let sw_id = "req-sw-queued-beside-gb";
    let sw_cmd = ChatModelMessage {
        request_id: sw_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(CODEX.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let sw_reply = send_with_id(&app, sw_id, &sw_cmd);
    assert!(sw_reply.success, "{sw_reply:?}");

    let _other = w.spawn(&app, CODEX, &repo, |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
    });
    held.release();

    app.await_shown(&chat, |session| session.agent == CODEX);
    let gb_retry = send_with_id(&app, gb_id, &gb_cmd);
    assert!(!gb_retry.success, "{gb_retry:?}");
    assert_eq!(
        gb_retry.failure.as_ref().unwrap().kind,
        attn_protocol::ChatFailureKind::AttnFailed
    );
    let sw_retry = send_with_id(&app, sw_id, &sw_cmd);
    assert!(sw_retry.success, "{sw_retry:?}");
}

#[test]
fn a_second_switch_to_same_harness_and_a_newer_switch_replacing_pending() {
    let mut w = World::new(&[CODEX, OPENCODE, PI]);
    let app = w.app();
    let chat = w.codex_chat(&app);

    let gate_same = Gate::new(&w, "sw-same-target");
    app.say_to_chat(&chat, &gate_same.words());
    let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);
    w.await_chat_prompt(&gate_same.words());

    let same_1 = "req-sw-same-1";
    let same_2 = "req-sw-same-2";
    let same_cmds: Vec<_> = [same_1, same_2]
        .into_iter()
        .map(|id| {
            let cmd = ChatModelMessage {
                request_id: id.into(),
                session_id: SessionID::new(&chat),
                harness: Some(OPENCODE.into()),
                model: String::new(),
                ..ChatModelMessage::new()
            };
            let reply = send_with_id(&app, id, &cmd);
            assert!(reply.success, "{id}: {reply:?}");
            (id, cmd)
        })
        .collect();

    gate_same.open();
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
    app.await_shown(&chat, |session| session.agent == OPENCODE);
    for (id, cmd) in &same_cmds {
        assert!(send_with_id(&app, id, cmd).success);
    }

    app.pick_harness(&chat, CODEX);
    app.await_shown(&chat, |session| session.agent == CODEX);

    let gate_replace = Gate::new(&w, "sw-replace-target");
    app.say_to_chat(&chat, &gate_replace.words());
    let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);
    w.await_chat_prompt(&gate_replace.words());

    let old_id = "req-sw-replaced-old";
    let old_cmd = ChatModelMessage {
        request_id: old_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    assert!(send_with_id(&app, old_id, &old_cmd).success);

    let new_id = "req-sw-replacing-new";
    let new_cmd = ChatModelMessage {
        request_id: new_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(PI.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    assert!(send_with_id(&app, new_id, &new_cmd).success);

    gate_replace.open();
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);
    app.await_shown(&chat, |session| session.agent == PI);
    assert!(send_with_id(&app, old_id, &old_cmd).success);
    assert!(send_with_id(&app, new_id, &new_cmd).success);
    assert_eq!(app.chat_state(&chat).model.as_ref().unwrap().harness, PI);
}

#[test]
fn refused_switch_and_go_back_commands_store_refusal_and_replay_on_retry() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let repo = git_repository(&w, "shop");
    let app = w.app();
    for setting in ["chat_agents_enabled", "modules_enabled", "bots_enabled"] {
        app.set(setting, "true");
    }
    app.set("new_chat_harness", CODEX);
    let chat = w.spawn(&app, CODEX, &repo, |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
    });
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);
    says(&w, &app, &chat, "first");
    says(&w, &app, &chat, "second");

    let first_place = app.place_in_chat(&chat, "first");
    let second_place = app.place_in_chat(&chat, "second");

    let assert_refused = |label: &str, id: &str, msg: &Value| {
        let first = send_with_id(&app, id, msg);
        assert!(!first.success, "{label}: expected refusal, got {first:?}");
        assert!(first.failure.is_some(), "{label}: missing failure");
        let retry = send_with_id(&app, id, msg);
        assert!(!retry.success, "{label}: retry must replay refusal");
        assert_eq!(
            failure_key(&retry.failure),
            failure_key(&first.failure),
            "{label}: retry failure mismatch"
        );
    };

    let cases: [(&str, &str, Value); 5] = [
        (
            "switch invalid harness",
            "req-ref-sw-harness",
            serde_json::to_value(ChatModelMessage {
                request_id: "req-ref-sw-harness".into(),
                session_id: SessionID::new(&chat),
                harness: Some("no-such-harness".into()),
                model: String::new(),
                ..ChatModelMessage::new()
            })
            .unwrap(),
        ),
        (
            "switch invalid model",
            "req-ref-sw-model",
            serde_json::to_value(ChatModelMessage {
                request_id: "req-ref-sw-model".into(),
                session_id: SessionID::new(&chat),
                harness: Some(OPENCODE.into()),
                model: "no-such-model".into(),
                ..ChatModelMessage::new()
            })
            .unwrap(),
        ),
        (
            "switch invalid effort",
            "req-ref-sw-effort",
            serde_json::to_value(ChatModelMessage {
                request_id: "req-ref-sw-effort".into(),
                session_id: SessionID::new(&chat),
                harness: Some(OPENCODE.into()),
                model: String::new(),
                effort: Some("bogus-effort".into()),
                ..ChatModelMessage::new()
            })
            .unwrap(),
        ),
        (
            "go-back stays at current place",
            "req-ref-gb-stays",
            serde_json::to_value(ChatSendMessage {
                request_id: "req-ref-gb-stays".into(),
                session_id: SessionID::new(&chat),
                text: "same place".into(),
                place: Some(second_place),
                note: Some("note".into()),
                ..ChatSendMessage::new()
            })
            .unwrap(),
        ),
        (
            "go-back unknown place",
            "req-ref-gb-missing",
            serde_json::to_value(ChatSendMessage {
                request_id: "req-ref-gb-missing".into(),
                session_id: SessionID::new(&chat),
                text: "missing place".into(),
                place: Some(9999),
                ..ChatSendMessage::new()
            })
            .unwrap(),
        ),
    ];
    for (label, id, msg) in &cases {
        assert_refused(label, id, msg);
    }

    let other = w.spawn(&app, CODEX, &repo, |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
    });
    app.await_session(&other, |s| s.state == attn_protocol::SessionState::Idle);
    assert_refused(
        "go-back preview_files shared folder",
        "req-ref-gb-files",
        &serde_json::to_value(ChatSendMessage {
            request_id: "req-ref-gb-files".into(),
            session_id: SessionID::new(&chat),
            text: "shared folder".into(),
            place: Some(first_place),
            restore_files: Some(true),
            ..ChatSendMessage::new()
        })
        .unwrap(),
    );

    let gate = Gate::new(&w, "refuse-working-gb");
    app.say_to_chat(&chat, &gate.words());
    let working = app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Working);
    w.await_chat_prompt(&gate.words());
    assert_refused(
        "go-back while working",
        "req-ref-gb-working",
        &serde_json::to_value(ChatSendMessage {
            request_id: "req-ref-gb-working".into(),
            session_id: SessionID::new(&chat),
            text: "while working".into(),
            place: Some(first_place),
            ..ChatSendMessage::new()
        })
        .unwrap(),
    );
    gate.open();
    app.await_state_after(&working, |s| s.state == attn_protocol::SessionState::Idle);

    let cli = w.client();
    let bot: Value = cli.run("bot new", json!({"name": "Ledger"}));
    let bot_chat = bot["session_id"].as_str().unwrap().to_owned();
    app.await_session(&bot_chat, |s| s.state == attn_protocol::SessionState::Idle);
    assert_refused(
        "go-back on bot chat without branches",
        "req-ref-gb-bot",
        &serde_json::to_value(ChatSendMessage {
            request_id: "req-ref-gb-bot".into(),
            session_id: SessionID::new(&bot_chat),
            text: "branch on bot".into(),
            place: Some(1),
            ..ChatSendMessage::new()
        })
        .unwrap(),
    );
}

#[test]
fn a_refused_send_from_check_model_stores_refusal_and_replays_on_retry() {
    let mut w = World::with_attnx_providers();
    let app = enable_attnx(&mut w);
    let chat = w.spawn(&app, "attnx", &w.path("shop"), |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
    });
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);

    let req_id = "req-ref-check-model";
    let cmd = ChatSendMessage {
        request_id: req_id.into(),
        session_id: SessionID::new(&chat),
        text: "hello without model".into(),
        ..ChatSendMessage::new()
    };
    let first = send_with_id(&app, req_id, &cmd);
    assert!(!first.success, "expected check_model refusal: {first:?}");
    assert_eq!(
        first.failure.as_ref().unwrap().kind,
        attn_protocol::ChatFailureKind::ModelNotOffered,
        "{first:?}"
    );

    app.set(OPEN_AI, "sk-attnx");
    let retry = send_with_id(&app, req_id, &cmd);
    assert!(!retry.success, "retry must replay refusal: {retry:?}");
    assert_eq!(failure_key(&retry.failure), failure_key(&first.failure));
}

#[test]
fn a_switch_refused_during_recovery_stores_refusal_and_replays_on_retry() {
    let mut w = World::new(&[CODEX, OPENCODE, PI]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");

    w.restart_crashing_at("chat-switch-left");
    let app = w.app();
    let first_id = "req-sw-gs4-first";
    let first_switch = ChatModelMessage {
        request_id: first_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    app.send(&first_switch);
    w.await_crash();

    let recovery = w.pause_at("daemon-startup-recovery");
    w.start();
    let held = recovery.held();
    let app = w.app_during_recovery();

    let second_id = "req-sw-gs4-second";
    let second_switch = ChatModelMessage {
        request_id: second_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(PI.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let refused = send_with_id(&app, second_id, &second_switch);
    assert!(!refused.success, "expected switching refusal: {refused:?}");
    assert!(
        refused
            .failure
            .as_ref()
            .and_then(|f| f.details.as_deref())
            .unwrap_or_default()
            .contains("is switching to OpenCode"),
        "{refused:?}"
    );

    held.release();
    app.await_shown(&chat, |session| session.agent == OPENCODE);
    assert!(send_with_id(&app, first_id, &first_switch).success);

    let retry = send_with_id(&app, second_id, &second_switch);
    assert!(
        !retry.success,
        "retry must replay stored refusal: {retry:?}"
    );
    assert_eq!(failure_key(&retry.failure), failure_key(&refused.failure));
    assert_eq!(
        app.chat_state(&chat).model.as_ref().unwrap().harness,
        OPENCODE
    );
}

#[test]
fn a_switch_whose_start_batch_fails_stays_accepted_on_retry_and_keeps_pick_failure() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    app.set("chat_agents_enabled", "true");
    let chat = w.spawn(&app, CODEX, &w.path("shop"), |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
        m.model = Some("gpt-6.1-terra".into());
    });
    app.await_session(&chat, |s| s.state == attn_protocol::SessionState::Idle);
    says(&w, &app, &chat, "first");
    says(&w, &app, &chat, "second");
    let first_place = app.place_in_chat(&chat, "first");

    app.say_to_chat(&chat, "stubborn");
    w.await_chat_prompt("stubborn");
    app.stop_chat(&chat);
    w.await_cancel();

    let refusing = w.refuse_for_chat_hosts();
    w.advance(ANSWER_TRIPWIRE);
    app.await_session(&chat, |s| s.failure.is_some());

    let gb_id = "req-gb-stuck-before-sw";
    let gb_cmd = ChatSendMessage {
        request_id: gb_id.into(),
        session_id: SessionID::new(&chat),
        text: "branch while host refuses".into(),
        place: Some(first_place),
        ..ChatSendMessage::new()
    };
    let gb_reply = send_with_id(&app, gb_id, &gb_cmd);
    assert!(gb_reply.success, "{gb_reply:?}");

    let sw_id = "req-sw-start-batch-fails";
    let sw_cmd = ChatModelMessage {
        request_id: sw_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let first = send_with_id(&app, sw_id, &sw_cmd);
    assert!(
        first.success,
        "switch whose failure is stored as pick_failure answers accepted so the failure is told once: {first:?}"
    );

    let state = app.chat_state(&chat);
    let failure = state.pick_failure.as_ref().expect("stored pick failure");
    assert_eq!(
        failure.kind,
        attn_protocol::ChatFailureKind::SwitchFailed,
        "{failure:?}"
    );
    assert!(
        failure
            .details
            .as_deref()
            .unwrap_or_default()
            .contains("the agent cannot be stopped"),
        "{failure:?}"
    );
    let model = state.model.as_ref().expect("restored model");
    assert_eq!(model.harness, CODEX);
    assert_eq!(model.model.as_deref(), Some("gpt-6.1-terra"));

    let retry = send_with_id(&app, sw_id, &sw_cmd);
    assert!(
        retry.success,
        "retry must stay accepted with the same answer as first: {retry:?}"
    );
    assert!(retry.failure.is_none(), "{retry:?}");
    assert_eq!(
        failure_key(&app.chat_state(&chat).pick_failure),
        failure_key(&state.pick_failure),
        "retry must keep pick_failure as it was"
    );
    assert_eq!(
        app.chat_shows(&chat)
            .into_iter()
            .filter(|row| row.contains("The switch to OpenCode failed"))
            .count(),
        1,
        "retry must not run the pick a second time"
    );

    refusing.let_go();
    let sw2_id = "req-sw-after-host-recovers";
    let sw2_cmd = ChatModelMessage {
        request_id: sw2_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let sw2 = send_with_id(&app, sw2_id, &sw2_cmd);
    assert!(sw2.success, "{sw2:?}");

    app.await_shown(&chat, |session| session.agent == OPENCODE);
    let shown = app.await_chat_row(&chat, "assistant: you said: branch while host refuses");
    assert!(send_with_id(&app, sw2_id, &sw2_cmd).success);
    assert!(send_with_id(&app, gb_id, &gb_cmd).success);
    assert!(
        !shown.iter().any(|row| row.contains("second")),
        "turned branch should not contain abandoned turn: {shown:?}"
    );
}

#[test]
fn concurrent_duplicate_switch_ids_wait_on_picking_and_return_stored_outcome() {
    let mut w = World::new(&[CODEX, OPENCODE, PI]);
    let app = w.app();
    let app2 = w.app();
    let app3 = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");

    let left = w.pause_at("chat-switch-left");
    let blocker_id = "req-sw-race-blocker";
    app.send(&ChatModelMessage {
        request_id: blocker_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    });
    let held = left.held();

    let race_id = "req-sw-race-dup";
    app2.send(&ChatModelMessage {
        request_id: race_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some("no-such-harness".into()),
        model: String::new(),
        ..ChatModelMessage::new()
    });
    w.settle();
    app3.send(&ChatModelMessage {
        request_id: race_id.into(),
        session_id: SessionID::new(&chat),
        harness: Some(PI.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    });
    w.settle();

    held.release();
    let first_reply = app2.await_event("chat_result", |r: &ChatResultMessage| {
        r.request_id == race_id
    });
    let second_reply = app3.await_event("chat_result", |r: &ChatResultMessage| {
        r.request_id == race_id
    });
    assert!(!first_reply.success, "{first_reply:?}");
    assert!(
        !second_reply.success,
        "concurrent duplicate switch id must return stored refusal, not succeed: {second_reply:?}"
    );
    assert_eq!(
        failure_key(&second_reply.failure),
        failure_key(&first_reply.failure)
    );

    app.await_shown(&chat, |session| session.agent == OPENCODE);
    assert_eq!(
        app.chat_state(&chat).model.as_ref().unwrap().harness,
        OPENCODE
    );
}

#[test]
#[expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]
fn non_chat_terminal_commands_do_not_open_chat_log() {
    let mut w = World::new(&[]);
    let app = w.app();
    let term = w.spawn(&app, "shell", &w.path("shop"), |_| {});
    let chat_sessions = w.data().join("chat-sessions");
    assert!(
        !chat_sessions.exists(),
        "terminal-only daemon should start without chat-sessions dir"
    );

    let model_id = "req-term-model";
    let model_reply = send_with_id(
        &app,
        model_id,
        &ChatModelMessage {
            request_id: model_id.into(),
            session_id: SessionID::new(&term),
            harness: Some(CODEX.into()),
            model: String::new(),
            ..ChatModelMessage::new()
        },
    );
    assert!(!model_reply.success, "{model_reply:?}");
    assert!(
        !chat_sessions.exists(),
        "chat_model on a terminal session must not open chatlog"
    );

    let ann_id = "req-term-ann";
    let ann_reply: SessionAnnotationsSubmitResultMessage = app.request(
        &SessionAnnotationsSubmitMessage {
            request_id: ann_id.into(),
            session_id: SessionID::new(term),
            text: "review note".into(),
            ..SessionAnnotationsSubmitMessage::default()
        },
        "session_annotations_submit_result",
        |r: &SessionAnnotationsSubmitResultMessage| r.request_id == ann_id,
    );
    assert_eq!(ann_reply.request_id, ann_id);
    assert!(
        !chat_sessions.exists(),
        "place_session_input on a terminal session must not open chatlog"
    );
}

#[test]
fn outpost_bridge_drop_mid_send_reports_unanswered_details_and_dedupes_on_return() {
    let mut home = World::new(&[]);
    let outpost = World::new(&[CODEX]);
    let app = home.app();
    app.set("chat_agents_enabled", "true");
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let shop = outpost.path("shop");
    let chat = home.spawn(&app, CODEX, &shop, |m| {
        m.kind = Some(attn_protocol::SessionKind::Chat);
        m.host = Some(paired.id.clone());
    });
    app.await_shown(&chat, |s| {
        s.kind == attn_protocol::SessionKind::Chat && s.state == attn_protocol::SessionState::Idle
    });
    says(&outpost, &app, &chat, "warm up");

    let at_answering = outpost.pause_at("chat-send-answering");
    let req_id = "req-outpost-bridge-drop";
    let send_cmd = ChatSendMessage {
        request_id: req_id.into(),
        session_id: SessionID::new(&chat),
        text: "placed before bridge dropped".into(),
        ..ChatSendMessage::new()
    };
    app.send(&send_cmd);
    let placed = at_answering.held();

    paired.drop_link(&app);
    placed.release();

    let reply: ChatResultMessage = app.await_event("chat_result", |r: &ChatResultMessage| {
        r.request_id == req_id
    });
    assert!(!reply.success, "{reply:?}");
    let failure = reply.failure.as_ref().expect("unanswered failure");
    assert_eq!(
        failure.details.as_deref(),
        Some("No answer came back, so this may not have arrived."),
        "{reply:?}"
    );

    outpost.await_chat_prompt("placed before bridge dropped");

    paired.restore_link(&app);
    let shown = app.await_chat_row(&chat, "assistant: you said: placed before bridge dropped");
    assert_eq!(
        shown
            .iter()
            .filter(|row| *row == "user: placed before bridge dropped")
            .count(),
        1,
        "{shown:?}"
    );

    let retry = send_with_id(&app, req_id, &send_cmd);
    assert!(
        retry.success,
        "deduped retry after return must succeed: {retry:?}"
    );
    let shown = app.chat_shows(&chat);
    assert_eq!(
        shown
            .iter()
            .filter(|row| *row == "user: placed before bridge dropped")
            .count(),
        1,
        "retry with same request_id must not duplicate: {shown:?}"
    );
}
