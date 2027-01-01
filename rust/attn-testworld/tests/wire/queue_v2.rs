use attn_protocol::{
    AskAnswer, AskAnswerMessage, AskAnswerResultMessage, AskDismissMessage,
    AskDismissResultMessage, Session, SessionState,
};
use attn_testworld::{App, CLAUDE, Client, Phone, Run, World, settle_turn};
use serde_json::{Value, json};

const QUEUE_V2: &str = "queue_v2_enabled";

#[test]
fn a_working_agent_needs_the_user_from_its_ask_until_the_ask_closes() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let (session, run) = working(&w, &app);

    let question = ask(&cli, &session, "Ship it?", true);
    app.set(QUEUE_V2, "true");
    let asked = app.await_session(&session, |s| asks(s) == [question.as_str()]);
    assert_eq!(
        (asked.turn_owed, asked.state.clone()),
        (None, SessionState::Working)
    );
    let told = ask(&cli, &session, "Version 2 is out", false);
    let both = app.await_session(&session, |s| asks(s) == [question.as_str(), told.as_str()]);
    assert_eq!(
        since(&both),
        since(&asked),
        "the oldest ask starts the wait"
    );

    answer(&app, &question);
    app.await_session(&session, |s| asks(s) == [told.as_str()]);
    forget_shown(&app);
    dismiss(&app, &told);
    app.await_session(&session, |s| s.needs_you.is_none());

    let last = ask(&cli, &session, "Tag it?", true);
    app.await_session(&session, |s| asks(s) == [last.as_str()]);
    forget_shown(&app);
    app.set(QUEUE_V2, "false");
    app.await_session(&session, |s| s.needs_you.is_none());
    drop(run);
}

#[test]
fn an_answer_leaves_a_stopped_agent_until_the_user_settles_it() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    app.set("queue_mode_enabled", "true");
    app.set(QUEUE_V2, "true");
    let (session, run) = working(&w, &app);
    let question = ask(&cli, &session, "Ship it?", true);
    let told = ask(&cli, &session, "Version 2 is out", false);
    run.reply("I sent you a question. <!-- attn:state=waiting_input -->");
    let stopped = app.await_session(&session, |s| {
        s.turn_owed == Some(true) && asks(s) == [question.as_str(), told.as_str()]
    });

    dismiss(&app, &told);
    answer(&app, &question);
    run.prompted();
    let working_on = app.await_state_after(&stopped, |s| {
        s.state == SessionState::Working && asks(s).is_empty()
    });
    assert_eq!(working_on.turn_owed, Some(true));
    assert_eq!(
        Some(since(&working_on)),
        working_on.turn_opened_at.as_deref()
    );
    run.reply("I read the answer. <!-- attn:state=waiting_input -->");
    let read = app.await_state_after(&working_on, |s| s.state != SessionState::Working);
    assert_eq!(read.turn_owed, Some(true));

    forget_shown(&app);
    settle_turn(&app, &session);
    app.await_session(&session, |s| s.needs_you.is_none());
}

#[test]
fn an_answer_settles_a_stopped_agent_with_queue_v2_off() {
    let mut w = World::new(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let (session, run) = working(&w, &app);
    let question = ask(&cli, &session, "Ship it?", true);
    run.reply("I sent you a question. <!-- attn:state=waiting_input -->");
    let owed = app.await_session(&session, |s| s.turn_owed == Some(true));
    assert!(owed.needs_you.is_none());
    answer(&app, &question);
    app.await_session(&session, |s| s.turn_settled_at > owed.turn_opened_at);
}

#[test]
fn a_phone_shows_why_the_queue_holds_an_agent_and_settles_it() {
    let mut w = World::with_cloud(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let phone = w.phone(&app);
    let (session, run) = working(&w, &app);
    let question = ask(&cli, &session, "Ship it?", true);
    app.set("queue_mode_enabled", "true");
    app.set(QUEUE_V2, "true");
    let needs = |told: &Value| {
        let sessions = told["sessions"].as_array().unwrap();
        let listed = sessions.iter().find(|s| s["id"] == session.as_str());
        listed.map_or(Value::Null, |listed| listed["needs_you"].clone())
    };
    let asked = phone.await_event("sessions", |told| !needs(told).is_null());
    assert_eq!(asked["queue_holds_asks"], true);
    assert_eq!(needs(&asked)["asks"], json!([question]));
    assert!(needs(&asked)["settles"].is_null(), "{asked}");

    run.reply("I sent you a question. <!-- attn:state=waiting_input -->");
    phone.await_event("sessions", |told| needs(told)["settles"] == true);
    let refused = settle(&phone, "s-elsewhere");
    assert!(
        refused["error"]
            .as_str()
            .is_some_and(|why| why.contains("s-elsewhere"))
    );
    answer(&app, &question);
    phone.await_event("sessions", |told| {
        needs(told)["asks"].is_null() && needs(told)["settles"] == true
    });
    assert!(settle(&phone, &session)["error"].is_null());
    phone.await_event("sessions", |told| needs(told).is_null());

    app.set(QUEUE_V2, "false");
    phone.await_event("sessions", |told| told["queue_holds_asks"].is_null());
}

#[test]
fn an_ask_that_opens_or_closes_while_no_app_runs_is_right_on_the_phone_and_in_the_next_app() {
    let mut w = World::with_cloud(&[CLAUDE]);
    let (app, cli) = (w.app(), w.client());
    let phone = w.phone(&app);
    app.set("queue_mode_enabled", "true");
    app.set(QUEUE_V2, "true");
    let (session, run) = working(&w, &app);

    w.close_apps();
    let first = ask(&cli, &session, "Ship it?", true);
    phone.await_event("sessions", |told| {
        told["sessions"][0]["needs_you"]["asks"] == json!([first])
    });
    let app = w.app();
    app.await_shown(&session, |s| asks(s) == [first.as_str()]);
    answer(&app, &first);
    app.await_session(&session, |s| s.needs_you.is_none());

    let second = ask(&cli, &session, "Tag it?", true);
    app.await_session(&session, |s| asks(s) == [second.as_str()]);
    w.close_apps();
    let answer = json!({
        "cmd": "ask_answer", "request_id": "tag", "ask_id": second,
        "answers": [{"key": "go", "picked": ["Yes"]}],
    });
    let answered = phone.request(&answer, "ask_answer_result", "tag");
    assert!(answered["error"].is_null(), "{answered}");
    let app = w.app();
    app.await_shown(&session, |s| s.needs_you.is_none());
    drop(run);
}

fn settle(phone: &Phone, session: &str) -> Value {
    let request = format!("settle-{session}");
    let settle = json!({"cmd": "session_settle", "request_id": request, "session_id": session});
    phone.request(&settle, "session_settle_result", &request)
}

pub(crate) fn working(w: &World, app: &App) -> (String, Run) {
    let session = w.spawn(app, CLAUDE, &w.path("shop"), |_| {});
    let run = w.launched(&session);
    app.type_line(&session, "release it");
    run.prompted();
    app.await_session(&session, |s| s.state == SessionState::Working);
    settle_turn(app, &session);
    forget_shown(app);
    (session, run)
}

/// Leaves only what the app is shown from now on for the next wait.
fn forget_shown(app: &App) {
    for event in [
        "session_registered",
        "session_state_changed",
        "sessions_updated",
    ] {
        app.take_events::<Value>(event);
    }
}

pub(crate) fn ask(cli: &Client, session: &str, subject: &str, question: bool) -> String {
    let markdown = match question {
        true => format!(":::question go\n{subject}\n- [ ] Yes\n- [ ] No\n:::\n"),
        false => format!("{subject}\n"),
    };
    let command = if question { "ask" } else { "tell" };
    let asked: Value = cli.run_as(
        session,
        command,
        json!({"markdown": markdown, "base_dir": "/"}),
    );
    asked["id"].as_str().unwrap().into()
}

pub(crate) fn answer(app: &App, ask: &str) {
    let answer = AskAnswerMessage {
        ask_id: ask.into(),
        answers: vec![AskAnswer {
            key: "go".into(),
            picked: vec!["Yes".into()],
            ..AskAnswer::default()
        }],
        request_id: ask.into(),
        ..AskAnswerMessage::new()
    };
    let given = |given: &AskAnswerResultMessage| given.request_id == ask;
    let given: AskAnswerResultMessage = app.request(&answer, "ask_answer_result", given);
    assert!(given.success, "{given:?}");
}

fn dismiss(app: &App, ask: &str) {
    let dismiss = AskDismissMessage {
        ask_id: ask.into(),
        request_id: ask.into(),
        ..AskDismissMessage::new()
    };
    let gone = |gone: &AskDismissResultMessage| gone.request_id == ask;
    let gone: AskDismissResultMessage = app.request(&dismiss, "ask_dismiss_result", gone);
    assert!(gone.success, "{gone:?}");
}

fn asks(s: &Session) -> Vec<&str> {
    let asks = s.needs_you.as_ref().and_then(|needs| needs.asks.as_ref());
    asks.into_iter().flatten().map(String::as_str).collect()
}

fn since(s: &Session) -> &str {
    &s.needs_you.as_ref().unwrap().since
}
