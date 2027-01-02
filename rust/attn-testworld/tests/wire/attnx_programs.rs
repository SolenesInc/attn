use std::time::Duration;

use attn_protocol::{
    ChatBackgroundMessage, ChatCallAct, ChatResultMessage, ChatSendMessage, ChatStopMessage,
    Session, SessionID,
};
use attn_testworld::{App, Reply, World, called, said};
use serde::Serialize;
use serde_json::{Value, json};

use crate::attnx_server::{rests, says, with_server};
use crate::connections::idle_attnx_chat;

const OVER: &str = "This call is no longer running.";
const IN_BACKGROUND: &str = "This call is already running in the background.";

/// A program that runs until it is stopped.
fn endless(call: &str) -> Reply {
    let code = format!("return await tools.bash({{command: 'echo {call} started; sleep 600'}});");
    let program = json!({"code": code, "description": "Watch the build"});
    Reply::Whole(called(call, "codemode", &program))
}

fn can(row: &Value, acts: &Value) -> bool {
    row["name"] == "codemode" && row["can"] == *acts
}

fn id(row: &Value) -> String {
    row["id"].as_str().unwrap().into()
}

/// Nothing when the chat did it, and the words of the refusal otherwise.
fn told(app: &App, request_id: &str, command: &impl Serialize) -> Option<String> {
    let told = app.request(command, "chat_result", |told: &ChatResultMessage| {
        told.request_id == request_id
    });
    refusal(told)
}

fn refusal(told: ChatResultMessage) -> Option<String> {
    let failure = told.failure?;
    Some(failure.details.unwrap_or(failure.text))
}

fn stop(chat: &Session, call: &str, request_id: &str) -> ChatStopMessage {
    ChatStopMessage {
        request_id: request_id.into(),
        session_id: chat.id.clone(),
        call: Some(call.into()),
        ..ChatStopMessage::new()
    }
}

fn stops(app: &App, chat: &Session, call: &str, request_id: &str) -> Option<String> {
    told(app, request_id, &stop(chat, call, request_id))
}

fn moves(app: &App, chat: &SessionID, call: &str, request_id: &str) -> Option<String> {
    let background = ChatBackgroundMessage {
        request_id: request_id.into(),
        session_id: chat.clone(),
        call: call.into(),
        ..ChatBackgroundMessage::new()
    };
    told(app, request_id, &background)
}

#[test]
fn a_person_moves_one_program_to_the_background_and_stops_it_there() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let replies = vec![
        endless("build"),
        endless("tests"),
        Reply::Whole(said("Both are watched.")),
    ];
    w.model().answers("watch both", replies);
    let chat = idle_attnx_chat(&w, &app);
    let mut screen = app.watch_chat(chat.id.as_str());
    let working = says(&app, &chat, "watch both");

    let (both, stop, none) = (json!(["stop", "background"]), json!(["stop"]), json!(null));
    let build = id(&screen.await_row(|row| can(row, &both)));
    assert_eq!(moves(&app, &chat.id, &build, "move"), None);
    assert_eq!(moves(&app, &chat.id, &build, "move"), None);
    screen.await_row(|row| row["id"] == build[..] && can(row, &stop));
    let again = moves(&app, &chat.id, &build, "move-again");
    assert_eq!(again.as_deref(), Some(IN_BACKGROUND));

    let tests = id(&screen.await_row(|row| row["id"] != build[..] && can(row, &both)));
    assert_eq!(stops(&app, &chat, &tests, "stop-tests"), None);
    screen.await_row(|row| row["id"] == tests[..] && can(row, &none));
    screen.await_row(|row| row["text"] == "Both are watched.");
    let late = stops(&app, &chat, &tests, "stop-tests-late");
    assert_eq!(late.as_deref(), Some(OVER));
    screen.await_state(|state| {
        let tasks = state.background.iter().flatten();
        let offered = tasks.map(|task| (&task.id, task.can.as_deref()));
        offered.eq([(&build, Some(&[ChatCallAct::Stop][..]))])
    });

    assert_eq!(stops(&app, &chat, &build, "stop-build"), None);
    screen.await_row(|row| row["id"] == build[..] && can(row, &none));
    let late = moves(&app, &chat.id, &build, "move-late");
    assert_eq!(late.as_deref(), Some(OVER));
    w.advance(Duration::from_mins(1));
    rests(&app, &working);
}

#[test]
fn words_sent_twice_while_a_program_runs_reach_the_model_once_after_it() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let replies = vec![endless("build"), Reply::Whole(said("And the tests."))];
    w.model().answers("watch the build", replies);
    let chat = idle_attnx_chat(&w, &app);
    let mut screen = app.watch_chat(chat.id.as_str());
    let working = says(&app, &chat, "watch the build");
    let both = json!(["stop", "background"]);
    let build = id(&screen.await_row(|row| can(row, &both)));

    let words = ChatSendMessage {
        request_id: "words".into(),
        session_id: chat.id.clone(),
        text: "and the tests".into(),
        ..ChatSendMessage::new()
    };
    for _ in 0..2 {
        assert_eq!(told(&app, &words.request_id, &words), None);
    }
    w.settle();
    assert_eq!(w.model().times_asked("watch the build"), 1);
    assert_eq!(stops(&app, &chat, &build, "stop"), None);

    let asked = w.model().await_asked("and the tests", 1).body.to_string();
    assert_eq!(asked.matches("and the tests").count(), 1, "{asked}");
    let rows = screen.rows_once(|row| row["text"] == "And the tests.");
    let said = rows.iter().filter(|row| row["text"] == "and the tests");
    assert_eq!(said.count(), 1, "{rows:?}");
    rests(&app, &working);
    assert_eq!(w.model().times_asked("watch the build"), 2);
}

#[test]
fn of_two_that_stop_one_program_at_once_the_run_goes_on_and_nothing_else_stops() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let other = w.app();
    w.model().answers(
        "watch the build",
        vec![endless("build"), Reply::Whole(said("It was stopped."))],
    );
    w.model().answers("watch the tests", vec![endless("tests")]);
    let (first, second) = (idle_attnx_chat(&w, &app), idle_attnx_chat(&w, &app));
    let both = json!(["stop", "background"]);
    let mut screen = app.watch_chat(first.id.as_str());
    let mut beside = app.watch_chat(second.id.as_str());
    let working = says(&app, &first, "watch the build");
    says(&app, &second, "watch the tests");
    let build = id(&screen.await_row(|row| can(row, &both)));
    let tests = id(&beside.await_row(|row| can(row, &both)));

    let foreign = stops(&app, &first, &tests, "stop-foreign");
    assert_eq!(foreign.as_deref(), Some(OVER));
    other.send(&stop(&first, &build, "stop-there"));
    let here = stops(&app, &first, &build, "stop-here");
    let there = other.await_event("chat_result", |told: &ChatResultMessage| {
        told.request_id == "stop-there"
    });
    let answers = [here, refusal(there)];
    assert!(answers.contains(&None), "{answers:?}");
    assert!(
        answers.iter().flatten().all(|why| why == OVER),
        "{answers:?}"
    );
    screen.await_row(|row| row["text"] == "It was stopped.");
    rests(&app, &working);
    beside.await_row(|row| row["id"] == tests[..] && can(row, &both));
}

#[test]
fn a_call_that_is_no_program_is_not_stopped_alone_and_goes_on() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let command = json!({"command": "echo started; sleep 600"});
    w.model().answers(
        "count the rows",
        vec![Reply::Whole(called("count", "bash", &command))],
    );
    let chat = idle_attnx_chat(&w, &app);
    let mut screen = app.watch_chat(chat.id.as_str());
    let working = says(&app, &chat, "count the rows");
    let row = screen.await_row(|row| row["output"]["text"] == "started");
    assert!(row["can"].is_null(), "{row}");

    let alone = Some("This call cannot be stopped or moved to the background on its own.");
    let count = id(&row);
    assert_eq!(stops(&app, &chat, &count, "stop").as_deref(), alone);
    assert_eq!(moves(&app, &chat.id, &count, "move").as_deref(), alone);
    let row = screen.await_row(|row| row["id"] == count[..]);
    assert_eq!(row["status"], "running");
    app.stop_chat(chat.id.as_str());
    rests(&app, &working);
}

#[test]
fn a_phone_moves_and_stops_one_program() {
    let mut w = World::with_cloud_and_attnx_providers();
    let app = with_server(&mut w);
    let replies = vec![endless("build"), Reply::Whole(said("It is watched."))];
    w.model().answers("watch the build", replies);
    let chat = idle_attnx_chat(&w, &app);
    let phone = w.phone(&app);
    let mut screen = phone.watch_chat(chat.id.as_str(), "programs");
    let working = says(&app, &chat, "watch the build");
    let both = json!(["stop", "background"]);
    let build = id(&screen.await_row(|row| can(row, &both)));
    let acts = |cmd: &str, request: &str| {
        let asked = json!({
            "cmd": cmd, "request_id": request, "session_id": chat.id.as_str(), "call": build,
        });
        phone.request(&asked, "chat_result", request)
    };

    let moved = acts("chat_background", "move");
    assert!(moved["failure"].is_null(), "{moved}");
    screen.await_row(|row| can(row, &json!(["stop"])));
    let again = acts("chat_background", "move-again");
    assert!(again.to_string().contains(IN_BACKGROUND), "{again}");
    screen.await_row(|row| row["text"] == "It is watched.");
    let stopped = acts("chat_call_stop", "stop");
    assert!(stopped["failure"].is_null(), "{stopped}");
    screen.await_row(|row| can(row, &json!(null)));
    let late = acts("chat_call_stop", "stop-late");
    assert!(late.to_string().contains(OVER), "{late}");
    w.advance(Duration::from_mins(1));
    rests(&app, &working);
}
