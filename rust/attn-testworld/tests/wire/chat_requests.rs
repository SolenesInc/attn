use std::time::Duration;

use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_protocol::{
    ChatApproveMessage, ChatContinueMessage, ChatDismissFailureMessage, ChatFailure,
    ChatModelMessage, ChatPermissionModeMessage, ChatRequest, ChatResultMessage, ChatSendMessage,
    ChatState, ChatStopMessage, Session,
};
use attn_testworld::{App, CLAUDE, CODEX, Gate, World};
use serde::Serialize;

use crate::connections::{OPEN_AI, enable_attnx, idle_attnx_chat};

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

fn request_of<'a>(state: &'a ChatState, id: &str) -> Option<&'a ChatRequest> {
    state.requests.as_ref()?.get(id)
}

type FailureKey = (
    String,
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
    let mut screen = app.watch_chat(&chat);

    let send_id = "req-send-dup";
    let send = ChatSendMessage {
        request_id: send_id.into(),
        session_id: chat.clone(),
        text: "hello once".into(),
        ..ChatSendMessage::new()
    };
    let first = send_with_id(&app, send_id, &send);
    assert!(first.success, "{first:?}");
    let working = app.await_state_after(&idle, |s| s.state == STATE_WORKING);
    let answered = app.await_state_after(&working, |s| s.state == STATE_IDLE);

    let second = send_with_id(&app, send_id, &send);
    assert!(second.success, "{second:?}");

    let state =
        screen.await_state(|s| request_of(s, send_id).is_some_and(|req| req.status == "done"));
    let req = request_of(&state, send_id).unwrap();
    assert_eq!(req.command, "send");
    assert!(req.failure.is_none(), "{req:?}");

    let rows = app.watch_chat(&chat).await_rows(|rows| {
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
        mode: "nonsense".into(),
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

    let state = screen
        .await_state(|s| request_of(s, bad_mode_id).is_some_and(|req| req.status == "refused"));
    let req = request_of(&state, bad_mode_id).unwrap();
    assert_eq!(req.command, "permission_mode");
    assert_eq!(
        failure_key(&req.failure),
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

    let state = app.chat_state(&chat);
    let req = request_of(&state, bad_continue_id).unwrap();
    assert_eq!(req.command, "continue");
    assert_eq!(req.status, "refused");
    assert_eq!(failure_key(&req.failure), failure_key(&c1.failure));
    let _ = answered;
}

#[test]
fn a_request_whose_reply_is_dropped_is_found_with_its_outcome_after_reconnect() {
    let mut w = World::with_attnx_providers();
    let (observer, idle) = attnx_chat(&mut w);
    let chat = idle.id.clone();

    let caller = w.app();
    let send_id = "req-send-dropped";
    caller.send(&ChatSendMessage {
        request_id: send_id.into(),
        session_id: chat.clone(),
        text: "survived disconnect".into(),
        ..ChatSendMessage::new()
    });
    let refused_id = "req-approve-dropped";
    caller.send(&ChatApproveMessage {
        request_id: refused_id.into(),
        session_id: chat.clone(),
        call: "missing-call".into(),
        choice: "not_a_choice".into(),
        ..ChatApproveMessage::new()
    });
    w.disconnect(caller);

    let working = observer.await_state_after(&idle, |s| s.state == STATE_WORKING);
    observer.await_state_after(&working, |s| s.state == STATE_IDLE);

    let reconnected = w.app();
    let mut screen = reconnected.watch_chat(&chat);
    let state = screen.await_state(|s| {
        request_of(s, send_id).is_some_and(|r| r.status == "done")
            && request_of(s, refused_id).is_some_and(|r| r.status == "refused")
    });
    let sent = request_of(&state, send_id).unwrap();
    assert_eq!(sent.command, "send");
    assert!(sent.failure.is_none(), "{sent:?}");

    let refused = request_of(&state, refused_id).unwrap();
    assert_eq!(refused.command, "approve");
    assert!(refused.failure.is_some(), "{refused:?}");

    w.restart();
    let after_restart = w.app();
    let state = after_restart.chat_state(&chat);
    assert_eq!(
        request_of(&state, send_id).map(|r| r.status.as_str()),
        Some("done")
    );
    assert_eq!(
        request_of(&state, refused_id).map(|r| r.status.as_str()),
        Some("refused")
    );
    assert_eq!(
        failure_key(&request_of(&state, refused_id).and_then(|r| r.failure.clone())),
        failure_key(&refused.failure)
    );
}

#[test]
fn a_stop_request_stays_pending_until_the_run_ends_and_fails_with_the_runs_failure() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let chat = idle.id.clone();
    let mut screen = app.watch_chat(&chat);

    let gate = Gate::new(&w, "stop-ok");
    app.say_to_chat(&chat, &gate.words());
    let working = app.await_state_after(&idle, |s| s.state == STATE_WORKING);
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

    let rested = app.await_state_after(&working, |s| s.state == STATE_IDLE);
    let state =
        screen.await_state(|s| request_of(s, stop_ok_id).is_some_and(|r| r.status == "done"));
    let req = request_of(&state, stop_ok_id).unwrap();
    assert_eq!(req.command, "stop");
    assert!(req.failure.is_none(), "{req:?}");

    let rows = app.watch_chat(&chat).await_rows(|rows| {
        rows.iter()
            .any(|row| row["_tag"] == "notice" && row["event"] == "interrupted")
    });
    let interrupted_count = rows
        .iter()
        .filter(|row| row["_tag"] == "notice" && row["event"] == "interrupted")
        .count();
    assert_eq!(interrupted_count, 1, "duplicate stop acted twice: {rows:?}");

    let fail_gate = Gate::new(&w, "stop-fail");
    app.say_to_chat(&chat, &fail_gate.failure_words());
    let working2 = app.await_state_after(&rested, |s| s.state == STATE_WORKING);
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

    let pending_state =
        screen.await_state(|s| request_of(s, stop_fail_id).is_some_and(|r| r.status == "pending"));
    assert_eq!(
        request_of(&pending_state, stop_fail_id).unwrap().command,
        "stop"
    );

    held.release();
    app.await_state_after(&working2, |s| s.state == STATE_IDLE);

    let failed_state =
        screen.await_state(|s| request_of(s, stop_fail_id).is_some_and(|r| r.status == "failed"));
    let failed_req = request_of(&failed_state, stop_fail_id).unwrap();
    let failure = failed_req.failure.clone().expect("stop failed failure");
    assert!(!failure.kind.is_empty(), "{failure:?}");

    let retry_reply = send_with_id(&app, stop_fail_id, &stop_fail);
    assert!(!retry_reply.success, "{retry_reply:?}");
    assert_eq!(
        failure_key(&retry_reply.failure),
        failure_key(&Some(failure.clone()))
    );

    let reconnected = w.app();
    let seen = reconnected.chat_state(&chat);
    let seen_req = request_of(&seen, stop_fail_id).unwrap();
    assert_eq!(seen_req.status, "failed");
    assert_eq!(failure_key(&seen_req.failure), failure_key(&Some(failure)));
}

#[test]
fn stored_requests_cover_compact_dismiss_continue_model_and_permission_mode() {
    let mut w = World::with_attnx_providers();
    let (app, idle) = attnx_chat(&mut w);
    let chat = idle.id.clone();

    app.say_to_chat(&chat, "seed context");
    let working = app.await_state_after(&idle, |s| s.state == STATE_WORKING);
    let answered = app.await_state_after(&working, |s| s.state == STATE_IDLE);

    let compact_id = "req-compact-1";
    let compact = ChatSendMessage {
        request_id: compact_id.into(),
        session_id: chat.clone(),
        text: "/compact".into(),
        ..ChatSendMessage::new()
    };
    assert!(send_with_id(&app, compact_id, &compact).success);
    let compacting = app.await_state_after(&answered, |s| s.state == STATE_WORKING);
    let compacted = app.await_state_after(&compacting, |s| s.state == STATE_IDLE);
    assert!(send_with_id(&app, compact_id, &compact).success);

    let mode_id = "req-mode-1";
    let mode = ChatPermissionModeMessage {
        request_id: mode_id.into(),
        session_id: chat.clone(),
        mode: "accept_edits".into(),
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

    app.say_to_chat(&chat, "noCredit");
    let failed = app.await_state_after(&compacted, |s| s.failure.is_some());

    let continue_id = "req-continue-1";
    let cont = ChatContinueMessage {
        request_id: continue_id.into(),
        session_id: chat.clone(),
        ..ChatContinueMessage::new()
    };
    assert!(send_with_id(&app, continue_id, &cont).success);
    let recovered =
        app.await_state_after(&failed, |s| s.state == STATE_IDLE && s.failure.is_none());
    assert!(send_with_id(&app, continue_id, &cont).success);

    app.say_to_chat(&chat, "noCredit");
    let failed2 = app.await_state_after(&recovered, |s| s.failure.is_some());
    let dismiss_id = "req-dismiss-1";
    let dismiss = ChatDismissFailureMessage {
        request_id: dismiss_id.into(),
        session_id: chat.clone(),
        ..ChatDismissFailureMessage::new()
    };
    assert!(send_with_id(&app, dismiss_id, &dismiss).success);
    app.await_state_after(&failed2, |s| s.state == STATE_IDLE && s.failure.is_none());
    assert!(send_with_id(&app, dismiss_id, &dismiss).success);

    let state = app.chat_state(&chat);
    for (id, command, status) in [
        (compact_id, "compact", "done"),
        (mode_id, "permission_mode", "done"),
        (model_id, "model", "done"),
        (bad_effort_id, "model", "refused"),
        (continue_id, "continue", "done"),
        (dismiss_id, "dismiss_failure", "done"),
    ] {
        let req = request_of(&state, id).unwrap_or_else(|| panic!("missing {id} in {state:?}"));
        assert_eq!(req.command, command, "{req:?}");
        assert_eq!(req.status, status, "{req:?}");
    }
}

#[test]
fn requests_past_the_settled_window_evict_from_chat_state_but_still_dedupe_on_retry() {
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
    let working = app.await_state_after(&idle, |s| s.state == STATE_WORKING);
    app.await_state_after(&working, |s| s.state == STATE_IDLE);

    let first_refused_id = "req-old-refused";
    let bad_mode = ChatPermissionModeMessage {
        request_id: first_refused_id.into(),
        session_id: chat.clone(),
        mode: "invalid-mode".into(),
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

    let state = app.chat_state(&chat);
    let requests = state.requests.as_ref().expect("requests map");
    assert_eq!(requests.len(), 32);
    assert!(!requests.contains_key(first_send_id));
    assert!(!requests.contains_key(first_refused_id));
    assert!(!requests.contains_key("req-fill-0"));
    assert!(!requests.contains_key("req-fill-1"));
    assert!(requests.contains_key("req-fill-33"));

    let replayed_refused = send_with_id(&app, first_refused_id, &bad_mode);
    assert!(!replayed_refused.success, "{replayed_refused:?}");
    assert_eq!(
        failure_key(&replayed_refused.failure),
        failure_key(&refused.failure)
    );

    let replayed_send = send_with_id(&app, first_send_id, &first_send);
    assert!(replayed_send.success, "{replayed_send:?}");
    let rows = app.watch_chat(&chat).await_rows(|rows| {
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
        session_id: chat.clone(),
        harness: Some(CLAUDE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    assert!(send_with_id(&app, pick_id, &pick).success);

    app.pick_for_chat(&chat, CODEX, "");
    app.say_to_chat(&chat, "on codex");
    let working = app.await_session(&chat, |s| s.state == STATE_WORKING);
    app.await_state_after(&working, |s| s.state == STATE_IDLE);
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
        session_id: chat.clone(),
        text: "words that come back".into(),
        ..ChatSendMessage::new()
    };
    let reply = send_with_id(&app, send_id, &send);
    assert!(reply.success, "{reply:?}");
    app.await_session(&chat, |s| s.state == STATE_IDLE && s.failure.is_some());

    let state = app.chat_state(&chat);
    let sent_req = request_of(&state, send_id).expect("stored send request");
    assert_eq!(sent_req.command, "send");
    assert_eq!(sent_req.status, "done");
    assert!(sent_req.failure.is_none(), "{sent_req:?}");

    let cont_id = "req-continue-while-hidden";
    let cont = ChatContinueMessage {
        request_id: cont_id.into(),
        session_id: chat.clone(),
        ..ChatContinueMessage::new()
    };
    let c1 = send_with_id(&app, cont_id, &cont);
    let state = app.chat_state(&chat);
    let cont_req = request_of(&state, cont_id).expect("stored continue request");
    assert_eq!(cont_req.command, "continue");
    assert_eq!(
        c1.success,
        cont_req.status == "done",
        "reply={c1:?} stored={cont_req:?}"
    );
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
            session_id: chat.clone(),
            text: format!("hello {label}"),
            ..ChatSendMessage::new()
        };
        let first = send_with_id(&app, &send_id, &send);
        assert!(first.success, "{label}: {first:?}");
        let working = app.await_session(&chat, |s| s.state == STATE_WORKING);
        app.await_state_after(&working, |s| s.state == STATE_IDLE);

        let second = send_with_id(&app, &send_id, &send);
        assert!(second.success, "{label}: {second:?}");

        let reconnected = w.app();
        let state = reconnected.chat_state(&chat);
        let req =
            request_of(&state, &send_id).unwrap_or_else(|| panic!("{label}: missing {send_id}"));
        assert_eq!(req.command, "send", "{label}: {req:?}");
        assert_eq!(req.status, "done", "{label}: {req:?}");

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
    let mut screen = app.watch_chat(&idle.id);
    let gate = Gate::new(&w, "gate-restart");

    app.say_to_chat(&idle.id, &gate.words());
    let working = app.await_state_after(&idle, |s| s.state == STATE_WORKING);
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

    let state = app.chat_state(&idle.id);
    let pending = request_of(&state, stop_id).expect("stop request while attnx restarts mid-run");
    assert_eq!(pending.command, "stop");
    assert_eq!(
        pending.status, "pending",
        "stop while attnx restarts mid-run must stay pending: {pending:?}"
    );

    held.release();
    app.await_state_after(&working, |s| s.state == STATE_IDLE);

    let state = app.chat_state(&idle.id);
    let settled = request_of(&state, stop_id).expect("settled stop request");
    assert_eq!(settled.status, "done", "{settled:?}");
    assert!(settled.failure.is_none(), "{settled:?}");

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

    app.say_to_chat(&chat, &gate.words());
    app.await_state_after(&idle, |s| s.state == STATE_WORKING);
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

    let state = app.chat_state(&chat);
    let pending = request_of(&state, stop_id).expect("stop request before chat recovery");
    assert_eq!(pending.command, "stop");
    assert_eq!(
        pending.status, "pending",
        "stop before chat recovery must stay pending: {pending:?}"
    );

    held.release();
    app.await_session(&chat, |s| s.state == STATE_IDLE);

    let state = app.chat_state(&chat);
    let settled = request_of(&state, stop_id).expect("settled stop request");
    assert_eq!(settled.status, "done", "{settled:?}");
    assert!(settled.failure.is_none(), "{settled:?}");

    let rows = app
        .watch_chat(&chat)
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
