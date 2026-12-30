use std::time::Duration;

use attn_protocol::go_values::{STATE_IDLE, STATE_WORKING};
use attn_protocol::{
    ChatApproveMessage, ChatContinueMessage, ChatDismissFailureMessage, ChatFailure,
    ChatModelMessage, ChatPermissionModeMessage, ChatRequest, ChatResultMessage, ChatSendMessage,
    ChatState, ChatStopMessage, Session, SessionAnnotationsSubmitMessage,
    SessionAnnotationsSubmitResultMessage,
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
        session_id: chat.clone(),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let reply = send_with_id(&app, switch_id, &switch);
    assert!(reply.success, "{reply:?}");
    let held = left.held();

    let state = app.chat_state(&chat);
    let pending = request_of(&state, switch_id).expect("pending switch request");
    assert_eq!(pending.command, "model");
    assert_eq!(pending.status, "pending", "{pending:?}");

    let reconnected = w.app();
    let reconnected_state = reconnected.chat_state(&chat);
    let seen =
        request_of(&reconnected_state, switch_id).expect("pending switch visible after reconnect");
    assert_eq!(seen.status, "pending", "{seen:?}");

    held.release();
    app.await_shown(&chat, |session| session.agent == OPENCODE);
    let settled_state = app
        .watch_chat(&chat)
        .await_state(|state| request_of(state, switch_id).is_some_and(|req| req.status == "done"));
    let settled = request_of(&settled_state, switch_id).unwrap();
    assert_eq!(settled.command, "model");
    assert!(settled.failure.is_none(), "{settled:?}");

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
        session_id: chat.clone(),
        harness: Some("no-such-harness".into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let first_bad = send_with_id(&app, bad_id, &bad);
    assert!(!first_bad.success, "{first_bad:?}");
    let bad_state = app.chat_state(&chat);
    let stored_bad = request_of(&bad_state, bad_id).expect("stored refused switch");
    assert_eq!(stored_bad.command, "model");
    assert_eq!(stored_bad.status, "refused", "{stored_bad:?}");
    assert!(stored_bad.failure.is_some(), "{stored_bad:?}");
    let second_bad = send_with_id(&app, bad_id, &bad);
    assert!(!second_bad.success, "{second_bad:?}");
    assert_eq!(
        failure_key(&second_bad.failure),
        failure_key(&stored_bad.failure)
    );
}

#[test]
fn a_switch_cancelled_by_picking_the_old_model_settles_done() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    let gate = Gate::new(&w, "switch-cancel");

    app.say_to_chat(&chat, &gate.words());
    let working = app.await_session(&chat, |s| s.state == STATE_WORKING);
    w.await_chat_prompt(&gate.words());

    let switch_id = "req-switch-to-cancel";
    let switch = ChatModelMessage {
        request_id: switch_id.into(),
        session_id: chat.clone(),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let reply = send_with_id(&app, switch_id, &switch);
    assert!(reply.success, "{reply:?}");
    let pending_state = app.chat_state(&chat);
    let pending = request_of(&pending_state, switch_id).expect("pending switch");
    assert_eq!(pending.status, "pending", "{pending:?}");

    let cancel_id = "req-switch-cancel-pick-old";
    let cancel = ChatModelMessage {
        request_id: cancel_id.into(),
        session_id: chat.clone(),
        harness: Some(CODEX.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let cancel_reply = send_with_id(&app, cancel_id, &cancel);
    assert!(cancel_reply.success, "{cancel_reply:?}");

    let state = app.chat_state(&chat);
    let settled = request_of(&state, switch_id).expect("cancelled switch settled");
    assert_eq!(settled.status, "done", "{settled:?}");
    assert!(settled.failure.is_none(), "{settled:?}");
    let cancel_req = request_of(&state, cancel_id).expect("cancel pick stored");
    assert_eq!(cancel_req.status, "done", "{cancel_req:?}");

    gate.open();
    app.await_state_after(&working, |s| s.state == STATE_IDLE);
    app.await_shown(&chat, |session| session.agent == CODEX);
}

#[test]
fn a_switch_request_that_fails_settles_failed_with_failure_and_replays_on_retry() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    let chat = w.codex_chat(&app);
    says(&w, &app, &chat, "first");

    let left = w.pause_at("chat-switch-left");
    let switch_id = "req-switch-fail";
    let switch = ChatModelMessage {
        request_id: switch_id.into(),
        session_id: chat.clone(),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let reply = send_with_id(&app, switch_id, &switch);
    assert!(reply.success, "{reply:?}");
    let held = left.held();
    assert_eq!(
        request_of(&app.chat_state(&chat), switch_id)
            .unwrap()
            .status,
        "pending"
    );

    w.advance(SWITCH_TRIPWIRE);
    held.release();

    let state = app.watch_chat(&chat).await_state(|state| {
        request_of(state, switch_id).is_some_and(|req| req.status == "failed")
    });
    let failed = request_of(&state, switch_id).unwrap();
    assert_eq!(failed.command, "model");
    let failure = failed.failure.as_ref().expect("failed switch failure");
    assert_eq!(failure.kind, "switch_failed", "{failure:?}");
    assert_eq!(
        state.pick_failure.as_ref().map(|f| f.kind.as_str()),
        Some("switch_failed"),
        "{state:?}"
    );
    assert!(
        failure
            .details
            .as_deref()
            .unwrap_or_default()
            .contains("The switch to OpenCode failed"),
        "{failure:?}"
    );

    let reconnected = w.app();
    let reconnected_state = reconnected.chat_state(&chat);
    let seen =
        request_of(&reconnected_state, switch_id).expect("failed switch visible after reconnect");
    assert_eq!(seen.status, "failed");
    assert_eq!(failure_key(&seen.failure), failure_key(&failed.failure));

    let retry = send_with_id(&reconnected, switch_id, &switch);
    assert!(!retry.success, "{retry:?}");
    assert_eq!(failure_key(&retry.failure), failure_key(&failed.failure));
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
        session_id: chat.clone(),
        text: "same place".into(),
        place: Some(second_place),
        note: Some("note on current place".into()),
        ..ChatSendMessage::new()
    };
    let refused_reply = send_with_id(&app, refused_id, &refused_cmd);
    assert!(!refused_reply.success, "{refused_reply:?}");
    let refused_state = app.chat_state(&chat);
    let refused_req = request_of(&refused_state, refused_id).expect("stored refused go-back");
    assert_eq!(refused_req.command, "send");
    assert_eq!(refused_req.status, "refused", "{refused_req:?}");
    assert!(refused_req.failure.is_some(), "{refused_req:?}");
    let retry_refused = send_with_id(&app, refused_id, &refused_cmd);
    assert!(!retry_refused.success, "{retry_refused:?}");
    assert_eq!(
        failure_key(&retry_refused.failure),
        failure_key(&refused_req.failure)
    );

    let first_place = app.place_in_chat(&chat, "first");
    let going_back = w.pause_at("chat-going-back");
    let ok_id = "req-gb-ok";
    let ok_cmd = ChatSendMessage {
        request_id: ok_id.into(),
        session_id: chat.clone(),
        text: "another way".into(),
        place: Some(first_place),
        ..ChatSendMessage::new()
    };
    let ok_reply = send_with_id(&app, ok_id, &ok_cmd);
    assert!(ok_reply.success, "{ok_reply:?}");
    let held = going_back.held();

    let reconnected = w.app();
    let reconnected_state = reconnected.chat_state(&chat);
    let pending =
        request_of(&reconnected_state, ok_id).expect("pending go-back visible after reconnect");
    assert_eq!(pending.command, "send");
    assert_eq!(pending.status, "pending", "{pending:?}");

    held.release();
    app.await_chat_row(&chat, "assistant: you said: another way");
    let ok_state = app
        .watch_chat(&chat)
        .await_state(|state| request_of(state, ok_id).is_some_and(|req| req.status == "done"));
    let done_req = request_of(&ok_state, ok_id).unwrap();
    assert!(done_req.failure.is_none(), "{done_req:?}");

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
        session_id: chat.clone(),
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
    let failed_state = app
        .watch_chat(&chat)
        .await_state(|state| request_of(state, fail_id).is_some_and(|req| req.status == "failed"));
    let failed_req = request_of(&failed_state, fail_id).unwrap();
    assert_eq!(failed_req.command, "send");
    let failure = failed_req.failure.as_ref().expect("failed go-back failure");
    assert_eq!(failure.kind, "attn_failed", "{failure:?}");
    assert!(
        failure
            .details
            .as_deref()
            .unwrap_or_default()
            .contains("The chat did not go on from there"),
        "{failure:?}"
    );
    let retry_fail = send_with_id(&app, fail_id, &fail_cmd);
    assert!(!retry_fail.success, "{retry_fail:?}");
    assert_eq!(
        failure_key(&retry_fail.failure),
        failure_key(&failed_req.failure)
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
        session_id: chat.clone(),
        text: "another way".into(),
        place: Some(first_place),
        ..ChatSendMessage::new()
    };
    let reply = send_with_id(&app, fail_id, &cmd);
    assert!(reply.success, "{reply:?}");
    let held = stopping.held();
    assert_eq!(
        request_of(&app.chat_state(&chat), fail_id).unwrap().status,
        "pending"
    );

    w.advance(END_TRIPWIRE);
    held.release();

    let state = app
        .watch_chat(&chat)
        .await_state(|state| request_of(state, fail_id).is_some_and(|req| req.status == "failed"));
    let failed = request_of(&state, fail_id).unwrap();
    assert_eq!(failed.command, "send");
    let failure = failed.failure.as_ref().expect("failed go-back failure");
    assert_eq!(failure.kind, "attn_failed", "{failure:?}");

    let retry = send_with_id(&app, fail_id, &cmd);
    assert!(
        !retry.success,
        "same-daemon retry of failed go-back must return stored failure, got {retry:?}"
    );
    assert_eq!(failure_key(&retry.failure), failure_key(&failed.failure));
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
        session_id: chat.clone(),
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
    let pending_state = app.chat_state(&chat);
    assert_eq!(
        request_of(&pending_state, switch_id).unwrap().status,
        "pending"
    );

    held.release();
    app.await_shown(&chat, |session| session.agent == OPENCODE);
    app.watch_chat(&chat)
        .await_state(|state| request_of(state, switch_id).is_some_and(|req| req.status == "done"));
}

#[test]
fn a_failed_go_back_does_not_strand_a_queued_switch() {
    let mut w = World::new(&[OPENCODE, CODEX]);
    let repo = git_repository(&w, "shop");
    let app = w.app();
    app.set("chat_agents_enabled", "true");
    let chat = w.spawn(&app, OPENCODE, &repo, |m| {
        m.kind = Some("chat".into());
    });
    app.await_session(&chat, |s| s.state == STATE_IDLE);
    says(&w, &app, &chat, "first");
    says(&w, &app, &chat, "second");

    let first_place = app.place_in_chat(&chat, "first");
    let stopping = w.pause_at("chat-agent-stopping");
    let gb_id = "req-gb-fails-in-step";
    let gb_cmd = ChatSendMessage {
        request_id: gb_id.into(),
        session_id: chat.clone(),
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
        session_id: chat.clone(),
        harness: Some(CODEX.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let sw_reply = send_with_id(&app, sw_id, &sw_cmd);
    assert!(sw_reply.success, "{sw_reply:?}");

    let _other = w.spawn(&app, CODEX, &repo, |m| {
        m.kind = Some("chat".into());
    });
    held.release();

    let state = app.watch_chat(&chat).await_state(|state| {
        request_of(state, gb_id).is_some_and(|req| req.status == "failed")
            && request_of(state, sw_id).is_some_and(|req| req.status == "done")
    });
    let gb_req = request_of(&state, gb_id).unwrap();
    assert_eq!(gb_req.failure.as_ref().unwrap().kind, "attn_failed");
    let sw_req = request_of(&state, sw_id).unwrap();
    assert!(sw_req.failure.is_none(), "{sw_req:?}");
    app.await_shown(&chat, |session| session.agent == CODEX);
}

#[test]
fn a_second_switch_to_same_harness_and_a_newer_switch_replacing_pending() {
    let mut w = World::new(&[CODEX, OPENCODE, PI]);
    let app = w.app();
    let chat = w.codex_chat(&app);

    let gate_same = Gate::new(&w, "sw-same-target");
    app.say_to_chat(&chat, &gate_same.words());
    let working = app.await_session(&chat, |s| s.state == STATE_WORKING);
    w.await_chat_prompt(&gate_same.words());

    let same_1 = "req-sw-same-1";
    let same_2 = "req-sw-same-2";
    for id in [same_1, same_2] {
        let cmd = ChatModelMessage {
            request_id: id.into(),
            session_id: chat.clone(),
            harness: Some(OPENCODE.into()),
            model: String::new(),
            ..ChatModelMessage::new()
        };
        let reply = send_with_id(&app, id, &cmd);
        assert!(reply.success, "{id}: {reply:?}");
    }
    let state = app.chat_state(&chat);
    assert_eq!(request_of(&state, same_1).unwrap().status, "pending");
    assert_eq!(request_of(&state, same_2).unwrap().status, "pending");

    gate_same.open();
    app.await_state_after(&working, |s| s.state == STATE_IDLE);
    app.await_shown(&chat, |session| session.agent == OPENCODE);
    app.watch_chat(&chat).await_state(|state| {
        request_of(state, same_1).is_some_and(|req| req.status == "done")
            && request_of(state, same_2).is_some_and(|req| req.status == "done")
    });

    app.pick_harness(&chat, CODEX);
    app.await_shown(&chat, |session| session.agent == CODEX);

    let gate_replace = Gate::new(&w, "sw-replace-target");
    app.say_to_chat(&chat, &gate_replace.words());
    let working = app.await_session(&chat, |s| s.state == STATE_WORKING);
    w.await_chat_prompt(&gate_replace.words());

    let old_id = "req-sw-replaced-old";
    let old_cmd = ChatModelMessage {
        request_id: old_id.into(),
        session_id: chat.clone(),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    assert!(send_with_id(&app, old_id, &old_cmd).success);
    assert_eq!(
        request_of(&app.chat_state(&chat), old_id).unwrap().status,
        "pending"
    );

    let new_id = "req-sw-replacing-new";
    let new_cmd = ChatModelMessage {
        request_id: new_id.into(),
        session_id: chat.clone(),
        harness: Some(PI.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    assert!(send_with_id(&app, new_id, &new_cmd).success);

    let state = app.chat_state(&chat);
    assert_eq!(request_of(&state, old_id).unwrap().status, "done");
    assert_eq!(request_of(&state, new_id).unwrap().status, "pending");

    gate_replace.open();
    app.await_state_after(&working, |s| s.state == STATE_IDLE);
    app.await_shown(&chat, |session| session.agent == PI);
    app.watch_chat(&chat)
        .await_state(|state| request_of(state, new_id).is_some_and(|req| req.status == "done"));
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
        m.kind = Some("chat".into());
    });
    app.await_session(&chat, |s| s.state == STATE_IDLE);
    says(&w, &app, &chat, "first");
    says(&w, &app, &chat, "second");

    let first_place = app.place_in_chat(&chat, "first");
    let second_place = app.place_in_chat(&chat, "second");

    let assert_refused = |label: &str, target: &str, id: &str, command: &str, msg: &Value| {
        let first = send_with_id(&app, id, msg);
        assert!(!first.success, "{label}: expected refusal, got {first:?}");
        assert!(first.failure.is_some(), "{label}: missing failure");
        let state = app.chat_state(target);
        let stored = request_of(&state, id).unwrap_or_else(|| panic!("{label}: not stored"));
        assert_eq!(stored.command, command, "{label}");
        assert_eq!(stored.status, "refused", "{label}: {stored:?}");
        assert_eq!(
            failure_key(&stored.failure),
            failure_key(&first.failure),
            "{label}"
        );
        let retry = send_with_id(&app, id, msg);
        assert!(!retry.success, "{label}: retry must replay refusal");
        assert_eq!(
            failure_key(&retry.failure),
            failure_key(&stored.failure),
            "{label}: retry failure mismatch"
        );
    };

    let cases: [(&str, &str, &str, Value); 5] = [
        (
            "switch invalid harness",
            "req-ref-sw-harness",
            "model",
            serde_json::to_value(ChatModelMessage {
                request_id: "req-ref-sw-harness".into(),
                session_id: chat.clone(),
                harness: Some("no-such-harness".into()),
                model: String::new(),
                ..ChatModelMessage::new()
            })
            .unwrap(),
        ),
        (
            "switch invalid model",
            "req-ref-sw-model",
            "model",
            serde_json::to_value(ChatModelMessage {
                request_id: "req-ref-sw-model".into(),
                session_id: chat.clone(),
                harness: Some(OPENCODE.into()),
                model: "no-such-model".into(),
                ..ChatModelMessage::new()
            })
            .unwrap(),
        ),
        (
            "switch invalid effort",
            "req-ref-sw-effort",
            "model",
            serde_json::to_value(ChatModelMessage {
                request_id: "req-ref-sw-effort".into(),
                session_id: chat.clone(),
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
            "send",
            serde_json::to_value(ChatSendMessage {
                request_id: "req-ref-gb-stays".into(),
                session_id: chat.clone(),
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
            "send",
            serde_json::to_value(ChatSendMessage {
                request_id: "req-ref-gb-missing".into(),
                session_id: chat.clone(),
                text: "missing place".into(),
                place: Some(9999),
                ..ChatSendMessage::new()
            })
            .unwrap(),
        ),
    ];
    for (label, id, command, msg) in &cases {
        assert_refused(label, &chat, id, command, msg);
    }

    let other = w.spawn(&app, CODEX, &repo, |m| {
        m.kind = Some("chat".into());
    });
    app.await_session(&other, |s| s.state == STATE_IDLE);
    assert_refused(
        "go-back preview_files shared folder",
        &chat,
        "req-ref-gb-files",
        "send",
        &serde_json::to_value(ChatSendMessage {
            request_id: "req-ref-gb-files".into(),
            session_id: chat.clone(),
            text: "shared folder".into(),
            place: Some(first_place),
            restore_files: Some(true),
            ..ChatSendMessage::new()
        })
        .unwrap(),
    );

    let gate = Gate::new(&w, "refuse-working-gb");
    app.say_to_chat(&chat, &gate.words());
    let working = app.await_session(&chat, |s| s.state == STATE_WORKING);
    w.await_chat_prompt(&gate.words());
    assert_refused(
        "go-back while working",
        &chat,
        "req-ref-gb-working",
        "send",
        &serde_json::to_value(ChatSendMessage {
            request_id: "req-ref-gb-working".into(),
            session_id: chat.clone(),
            text: "while working".into(),
            place: Some(first_place),
            ..ChatSendMessage::new()
        })
        .unwrap(),
    );
    gate.open();
    app.await_state_after(&working, |s| s.state == STATE_IDLE);

    let cli = w.client();
    let bot: Value = cli.run("bot new", json!({"name": "Ledger"}));
    let bot_chat = bot["session_id"].as_str().unwrap().to_owned();
    app.await_session(&bot_chat, |s| s.state == STATE_IDLE);
    assert_refused(
        "go-back on bot chat without branches",
        &bot_chat,
        "req-ref-gb-bot",
        "send",
        &serde_json::to_value(ChatSendMessage {
            request_id: "req-ref-gb-bot".into(),
            session_id: bot_chat.clone(),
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
        m.kind = Some("chat".into());
    });
    app.await_session(&chat, |s| s.state == STATE_IDLE);

    let req_id = "req-ref-check-model";
    let cmd = ChatSendMessage {
        request_id: req_id.into(),
        session_id: chat.clone(),
        text: "hello without model".into(),
        ..ChatSendMessage::new()
    };
    let first = send_with_id(&app, req_id, &cmd);
    assert!(!first.success, "expected check_model refusal: {first:?}");
    assert_eq!(
        first.failure.as_ref().unwrap().kind,
        "model_not_offered",
        "{first:?}"
    );
    let state = app.chat_state(&chat);
    let stored = request_of(&state, req_id).expect("stored check_model refusal");
    assert_eq!(stored.command, "send");
    assert_eq!(stored.status, "refused");
    assert_eq!(failure_key(&stored.failure), failure_key(&first.failure));

    app.set(OPEN_AI, "sk-attnx");
    let retry = send_with_id(&app, req_id, &cmd);
    assert!(!retry.success, "retry must replay refusal: {retry:?}");
    assert_eq!(failure_key(&retry.failure), failure_key(&stored.failure));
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
        session_id: chat.clone(),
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
        session_id: chat.clone(),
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
    let state = app.chat_state(&chat);
    let stored = request_of(&state, second_id).expect("stored recovery refusal");
    assert_eq!(stored.command, "model");
    assert_eq!(stored.status, "refused");
    assert_eq!(failure_key(&stored.failure), failure_key(&refused.failure));

    held.release();
    app.await_shown(&chat, |session| session.agent == OPENCODE);
    app.watch_chat(&chat)
        .await_state(|state| request_of(state, first_id).is_some_and(|req| req.status == "done"));

    let retry = send_with_id(&app, second_id, &second_switch);
    assert!(
        !retry.success,
        "retry must replay stored refusal: {retry:?}"
    );
    assert_eq!(failure_key(&retry.failure), failure_key(&stored.failure));
    assert_eq!(
        app.chat_state(&chat).model.as_ref().unwrap().harness,
        OPENCODE
    );
}

#[test]
fn a_switch_whose_start_batch_fails_unswitches_settles_failed_and_replays_on_retry() {
    let mut w = World::new(&[CODEX, OPENCODE]);
    let app = w.app();
    app.set("chat_agents_enabled", "true");
    let chat = w.spawn(&app, CODEX, &w.path("shop"), |m| {
        m.kind = Some("chat".into());
        m.model = Some("gpt-6.1-terra".into());
    });
    app.await_session(&chat, |s| s.state == STATE_IDLE);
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
        session_id: chat.clone(),
        text: "branch while host refuses".into(),
        place: Some(first_place),
        ..ChatSendMessage::new()
    };
    let gb_reply = send_with_id(&app, gb_id, &gb_cmd);
    assert!(gb_reply.success, "{gb_reply:?}");

    let sw_id = "req-sw-start-batch-fails";
    let sw_cmd = ChatModelMessage {
        request_id: sw_id.into(),
        session_id: chat.clone(),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let first = send_with_id(&app, sw_id, &sw_cmd);
    assert!(
        !first.success,
        "switch whose start_batch fails must settle failed and reply error: {first:?}"
    );
    let failure = first.failure.as_ref().expect("switch failure");
    assert_eq!(failure.kind, "switch_failed", "{failure:?}");
    assert!(
        failure
            .details
            .as_deref()
            .unwrap_or_default()
            .contains("the agent cannot be stopped"),
        "{failure:?}"
    );

    let state = app.chat_state(&chat);
    let stored = request_of(&state, sw_id).expect("stored failed switch");
    assert_eq!(stored.command, "model");
    assert_eq!(stored.status, "failed");
    assert_eq!(failure_key(&stored.failure), failure_key(&first.failure));
    let model = state.model.as_ref().expect("restored model");
    assert_eq!(model.harness, CODEX);
    assert_eq!(model.model.as_deref(), Some("gpt-6.1-terra"));

    let retry = send_with_id(&app, sw_id, &sw_cmd);
    assert!(!retry.success, "retry must replay failed switch: {retry:?}");
    assert_eq!(failure_key(&retry.failure), failure_key(&stored.failure));

    refusing.let_go();
    let sw2_id = "req-sw-after-host-recovers";
    let sw2_cmd = ChatModelMessage {
        request_id: sw2_id.into(),
        session_id: chat.clone(),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    };
    let sw2 = send_with_id(&app, sw2_id, &sw2_cmd);
    assert!(sw2.success, "{sw2:?}");

    app.await_shown(&chat, |session| session.agent == OPENCODE);
    app.watch_chat(&chat).await_state(|state| {
        request_of(state, sw2_id).is_some_and(|req| req.status == "done")
            && request_of(state, gb_id).is_some_and(|req| req.status == "done")
    });
    let shown = app.await_chat_row(&chat, "assistant: you said: branch while host refuses");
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
        session_id: chat.clone(),
        harness: Some(OPENCODE.into()),
        model: String::new(),
        ..ChatModelMessage::new()
    });
    let held = left.held();

    let race_id = "req-sw-race-dup";
    app2.send(&ChatModelMessage {
        request_id: race_id.into(),
        session_id: chat.clone(),
        harness: Some("no-such-harness".into()),
        model: String::new(),
        ..ChatModelMessage::new()
    });
    w.settle();
    app3.send(&ChatModelMessage {
        request_id: race_id.into(),
        session_id: chat.clone(),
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
            session_id: term.clone(),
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
            session_id: term,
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
        m.kind = Some("chat".into());
        m.host = Some(paired.id.clone());
    });
    app.await_shown(&chat, |s| s.kind == "chat" && s.state == "idle");
    says(&outpost, &app, &chat, "warm up");

    let at_answering = outpost.pause_at("chat-send-answering");
    let req_id = "req-outpost-bridge-drop";
    let send_cmd = ChatSendMessage {
        request_id: req_id.into(),
        session_id: chat.clone(),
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
    app.watch_chat(&chat)
        .await_state(|state| request_of(state, req_id).is_some_and(|req| req.status == "done"));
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
