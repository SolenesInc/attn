#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::process::Command;
use std::time::Duration;

use attn_protocol::{
    ChatApprovalChoice, ChatApproveMessage, ChatPermissionMode, ChatPermissionModeMessage,
    ChatResultMessage, CrewStartResult, Session, SessionClosedMessage, SessionID, SessionKind,
    SessionRegisteredMessage, SessionReopen, SessionState,
};
use attn_testworld::{
    App, Asked, Held, HeldAnswer, Pause, Reply, World, called, said, settle_turn,
};
use rusqlite::Connection;
use serde_json::{Value, json};

use crate::attnx_server::{chat_on, rests, says, told, with_server};
use crate::bot_branches::a_bot_and_its_routine_on;
use crate::bot_worker_rules::{closes, reopens};
use crate::connections::idle_attnx_chat;

pub(crate) fn spawns(id: &str, name: &str, task: &str) -> Reply {
    Reply::Whole(called(id, "agent", &json!({"name": name, "task": task})))
}

pub(crate) fn await_agent(app: &App, parent: &Session, name: &str) -> Session {
    let is_it = |m: &SessionRegisteredMessage| {
        m.session.label == name && m.session.dispatcher_session_id.as_ref() == Some(&parent.id)
    };
    app.await_event("session_registered", is_it).session
}

fn is_open(w: &World, session: &SessionID) -> bool {
    w.client().query().iter().any(|open| open.id == *session)
}

#[test]
fn an_agent_that_attnx_starts_is_a_chat_of_its_own_and_reports_to_the_one_above() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (reply, held) = Reply::held(said("Counting"));
    w.model().answers(
        "ask a helper",
        vec![
            spawns("spawn", "Counter", "count the shelves"),
            Reply::Whole(said("Asked.")),
            Reply::Whole(said("There are forty.")),
        ],
    );
    w.model().answers("count the shelves", vec![reply]);
    let main = idle_attnx_chat(&w, &app);
    let mut above = app.watch_chat(main.id.as_str());
    let working = says(&app, &main, "ask a helper");

    let agent = await_agent(&app, &main, "Counter");
    assert_eq!(agent.hidden, Some(true));
    let mut screen = app.watch_chat(agent.id.as_str());
    let counting = app.await_session(agent.id.as_str(), |s| s.state == SessionState::Working);
    screen.await_row(|row| row["text"] == "Counting");
    let task = screen.await_row(|row| row["text"] == "count the shelves");
    assert_eq!(task["from"]["name"], "main", "{task}");
    let asked = rests(&app, &working);

    held.finish(said(" done: forty."));
    rests(&app, &counting);
    above.await_row(|row: &Value| row["text"] == "There are forty.");
    let reported = app.await_state_after(&asked, |s| s.state == SessionState::Idle);
    assert!(reported.failure.is_none(), "{:?}", reported.failure);
    assert_eq!(w.attnx_servers().len(), 1);
}

/// An agent reports to a chat above that had read all there was when attnd went away.
fn reports_while_attn_is_away(meanwhile: impl FnOnce(&World)) {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (counts, held) = Reply::held(said("For"));
    let replies = vec![
        spawns("spawn", "Counter", "count the shelves"),
        Reply::Whole(said("Asked.")),
        Reply::Whole(said("There are forty.")),
        Reply::Whole(said("There are forty.")),
    ];
    w.model().answers("ask a helper", replies);
    w.model().answers("count the shelves", vec![counts]);
    let main = idle_attnx_chat(&w, &app);
    let working = says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Counter");
    app.await_session(agent.id.as_str(), |s| s.state == SessionState::Working);
    rests(&app, &working);

    w.stop();
    held.finish(said("ty."));
    w.model().await_asked("ask a helper", 3);
    meanwhile(&w);
    w.start();
    let app = w.app();
    let mut screen = app.watch_chat(main.id.as_str());
    screen.await_row(|row| row["text"] == "There are forty.");
    app.await_session(main.id.as_str(), |s| s.state == SessionState::Idle);
}

#[test]
fn a_chat_shows_what_its_agent_reported_while_attn_was_away() {
    reports_while_attn_is_away(|_| {});
}

#[test]
fn a_chat_shows_what_its_agent_reported_before_the_server_was_killed() {
    reports_while_attn_is_away(|w| w.attnx_server().kill());
}

/// A chat that attn ends because it was quiet, while an agent reports to it and its model begins to answer.
struct Resting {
    app: App,
    main: Session,
    stops: Held,
    stopping: Pause,
    answer: HeldAnswer,
    w: World,
}

fn rests_as_its_agent_reports() -> Resting {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (counts, held) = Reply::held(said("For"));
    let (thanks, answer) = Reply::held(vec![]);
    let replies = vec![
        spawns("spawn", "Counter", "count the shelves"),
        Reply::Whole(said("Asked.")),
        thanks,
        Reply::Whole(said("There are forty.")),
    ];
    w.model().answers("ask a helper", replies);
    w.model().answers("count the shelves", vec![counts]);
    let main = idle_attnx_chat(&w, &app);
    let working = says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Counter");
    app.await_session(agent.id.as_str(), |s| s.state == SessionState::Working);
    let main = rests(&app, &working);

    let stopping = w.pause_at("chat-agent-stopping");
    w.advance(Duration::from_mins(15));
    let stops = stopping.held();
    held.finish(said("ty."));
    w.model().await_asked("ask a helper", 3);
    Resting {
        app,
        main,
        stops,
        stopping,
        answer,
        w,
    }
}

fn hears_of_the_report(resting: Resting) {
    let Resting { app, main, w, .. } = resting;
    resting.stops.release();
    resting.stopping.disarm();
    w.settle();
    resting.answer.finish(said("There are forty."));
    let mut screen = app.watch_chat(main.id.as_str());
    let rows = screen.await_rows(|rows| rows.iter().any(|row| row["text"] == "There are forty."));
    assert!(rows.iter().all(|row| row["_tag"] != "end"), "{rows:?}");
    app.await_session(main.id.as_str(), |s| s.state == SessionState::Idle);
}

#[test]
fn a_chat_hears_of_an_agent_that_reports_as_the_chat_ends_its_run() {
    hears_of_the_report(rests_as_its_agent_reports());
}

#[test]
fn a_chat_hears_of_an_agent_that_reports_before_the_server_is_killed() {
    let resting = rests_as_its_agent_reports();
    resting.w.attnx_server().kill();
    hears_of_the_report(resting);
}

#[test]
fn a_chat_that_closes_as_its_agent_reports_answers_nothing() {
    let resting = rests_as_its_agent_reports();
    let (app, main) = (&resting.app, resting.main.id.as_str());
    closes(app, main);
    resting.stops.release();
    resting.stopping.disarm();
    resting.w.settle();
    resting.answer.finish(said("There are forty."));
    reopens(app, main);
    let mut screen = app.watch_chat(main);
    screen.await_row(|row| row["outcome"] == "interrupted");
}

/// What the tool call handed back.
fn handed(asked: &Asked, call: &str) -> Value {
    let mut items = asked.body["input"].as_array().unwrap().iter();
    let is_it = |item: &&Value| item["type"] == "function_call_output" && item["call_id"] == call;
    let output = &items.find(is_it).unwrap()["output"];
    let text = output.as_str().or(output[0]["text"].as_str()).unwrap();
    serde_json::from_str(text).unwrap()
}

/// A chat at rest whose agent "Counter" has told it "Forty.", and what that chat's model says to its next words.
struct Counted {
    main: Session,
    agent: Session,
    id: String,
    next: HeldAnswer,
}

fn has_counted(w: &World, app: &App, counter: Vec<Reply>, main: Vec<Reply>) -> Counted {
    let (next, held_next) = Reply::held(vec![]);
    let (counts, held) = Reply::held(vec![]);
    let mut replies = vec![
        spawns("spawn", "Counter", "count the shelves"),
        Reply::Whole(said("Asked.")),
        Reply::Whole(said("Thanks.")),
        next,
    ];
    replies.extend(main);
    w.model().answers("ask a helper", replies);
    let counter = [vec![counts], counter].into_iter().flatten().collect();
    w.model().answers("count the shelves", counter);
    let main = idle_attnx_chat(w, app);
    let working = says(app, &main, "ask a helper");
    let agent = await_agent(app, &main, "Counter");
    let counting = app.await_session(agent.id.as_str(), |s| s.state == SessionState::Working);
    let asked = rests(app, &working);
    held.finish(said("Forty."));
    let agent = rests(app, &counting);
    let reported = app.await_state_after(&asked, |s| s.state == SessionState::Working);
    let main = rests(app, &reported);
    let spawned = handed(&w.model().await_asked("ask a helper", 2), "spawn");
    Counted {
        main,
        agent,
        id: spawned["id"].as_str().unwrap().into(),
        next: held_next,
    }
}

fn decides(
    chat: &Session,
    call: &Value,
    choice: ChatApprovalChoice,
    request_id: &str,
) -> ChatApproveMessage {
    ChatApproveMessage {
        request_id: request_id.into(),
        session_id: chat.id.clone(),
        call: call["id"].as_str().unwrap().into(),
        choice,
        ..ChatApproveMessage::new()
    }
}

#[test]
fn a_call_that_changes_an_agent_by_its_id_shows_the_name_and_the_changes() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let main = vec![Reply::Whole(said("Changed."))];
    let counted = has_counted(&w, &app, vec![], main);
    let careful = ChatPermissionModeMessage {
        request_id: "careful".into(),
        session_id: counted.main.id.clone(),
        mode: ChatPermissionMode::AcceptEdits,
        ..ChatPermissionModeMessage::new()
    };
    app.request(&careful, "chat_result", |r: &ChatResultMessage| {
        r.request_id == "careful"
    });
    says(&app, &counted.main, "let it do more");
    let change = json!({
        "action": "update",
        "name": {"id": counted.id},
        "model": null,
        "tools": ["read", "bash"],
    });
    counted.next.finish(called("change", "agent", &change));
    let mut screen = app.watch_chat(counted.main.id.as_str());
    let asks = screen.await_row(|row| row["approval"]["state"] == "waiting");
    assert_eq!(asks["summary"], "update Counter");
    let changes = "model: inherited\ntools: read, bash";
    assert_eq!(asks["approval"]["command"], changes);
    app.send(&decides(
        &counted.main,
        &asks,
        ChatApprovalChoice::Now,
        "yes",
    ));
    screen.await_row(|row| row["text"] == "Changed.");
}

#[test]
fn two_that_decide_a_late_call_of_one_agent_at_once_run_it_as_the_first_says() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let other = w.app();
    let main = vec![
        spawns("first", "Counter", "count the shelves"),
        spawns("second", "Packer", "pack the boxes"),
        Reply::Whole(said("Asked.")),
        Reply::Whole(said("The shelves are counted.")),
        Reply::Whole(said("That is all.")),
    ];
    w.model().answers("ask two helpers", main);
    let (counts, counted) = Reply::held(vec![]);
    w.model().answers("count the shelves", vec![counts]);
    let packs = json!({"command": "echo packed >> packed"});
    let packer = vec![
        Reply::Whole(called("pack", "bash", &packs)),
        Reply::Whole(said("I am done.")),
    ];
    w.model().answers("pack the boxes", packer);
    let main = w.spawn(&app, "attnx", &w.path("shop"), |m| {
        m.kind = Some(SessionKind::Chat);
        m.model = Some("openai/gpt-6.1-terra".into());
        m.yolo_mode = Some(false);
    });
    let main = app.await_session(&main, |s| s.state == SessionState::Idle);
    let mut screen = app.watch_chat(main.id.as_str());
    says(&app, &main, "ask two helpers");
    let starts = [
        ("Counter", "count the shelves"),
        ("Packer", "pack the boxes"),
    ];
    for (name, task) in starts {
        let start =
            screen.await_row(|row| row["approval"]["state"] == "waiting" && row["summary"] == name);
        assert_eq!(
            (&start["kind"], &start["subject"]),
            (&json!("agent"), &json!(task))
        );
        app.send(&decides(&main, &start, ChatApprovalChoice::Now, name));
    }
    let packer = await_agent(&app, &main, "Packer");
    let asks = |s: &Session| s.state == SessionState::PendingApproval;
    app.await_session(packer.id.as_str(), asks);
    screen.await_row(|row| row["text"] == "Asked.");
    counted.finish(said("Forty."));
    screen.await_row(|row| row["text"] == "The shelves are counted.");

    let mut asking = app.watch_chat(packer.id.as_str());
    let call = asking.await_row(|row| row["approval"]["state"] == "waiting");
    other.send(&decides(
        &packer,
        &call,
        ChatApprovalChoice::Refuse,
        "refuse",
    ));
    let allow = decides(&packer, &call, ChatApprovalChoice::Now, "allow");
    let allowed: ChatResultMessage = app.request(&allow, "chat_result", |r: &ChatResultMessage| {
        r.request_id == "allow"
    });
    let refused: ChatResultMessage = other.await_event("chat_result", |r: &ChatResultMessage| {
        r.request_id == "refuse"
    });
    assert_ne!(allowed.success, refused.success, "{allowed:?} {refused:?}");

    let rows = screen.rows_once(|row| row["text"] == "That is all.");
    let last = rows.iter().filter(|row| row["text"] == "That is all.");
    assert_eq!(last.count(), 1);
    let packed = fs::read_to_string(w.path("shop").join("packed")).unwrap_or_default();
    assert_eq!(packed, if allowed.success { "packed\n" } else { "" });
}

#[test]
fn closing_a_chat_leaves_the_agents_that_it_started_at_work() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (counts, held) = Reply::held(said("For"));
    let replies = vec![
        spawns("spawn", "Counter", "count the shelves"),
        Reply::Whole(said("Asked.")),
    ];
    w.model().answers("ask a helper", replies);
    w.model().answers(
        "count the shelves",
        vec![counts, Reply::Whole(said("Still forty."))],
    );
    let main = idle_attnx_chat(&w, &app);
    let working = says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Counter");
    let counting = app.await_session(agent.id.as_str(), |s| s.state == SessionState::Working);
    rests(&app, &working);

    closes(&app, main.id.as_str());
    w.settle();
    held.finish(said("ty."));
    let agent = rests(&app, &counting);
    assert_eq!(agent.turn_owed, Some(true), "nobody above hears of it");
    told(&app, &agent, "how many?", "Still forty.");
}

#[test]
fn an_agent_whose_chat_was_closed_comes_back_when_the_one_above_writes_to_it() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let counter = vec![Reply::Whole(said("Forty-one."))];
    let main = vec![
        Reply::Whole(said("Sent.")),
        Reply::Whole(said("One more now.")),
    ];
    let counted = has_counted(&w, &app, counter, main);
    let (main, agent) = (&counted.main, &counted.agent);
    closes(&app, agent.id.as_str());
    w.settle();

    let mut above = app.watch_chat(main.id.as_str());
    says(&app, main, "ask again");
    let again = json!({"action": "send", "to": {"id": counted.id}, "message": "count again"});
    counted.next.finish(called("send", "agent", &again));
    let back = await_agent(&app, main, "Counter");
    assert_eq!(back.id, agent.id);
    let mut screen = app.watch_chat(back.id.as_str());
    screen.await_rows(|rows| {
        let has = |text: &str| rows.iter().any(|row| row["text"] == text);
        ["Forty.", "count again", "Forty-one."].into_iter().all(has)
    });
    above.await_row(|row| row["text"] == "One more now.");
}

#[test]
fn an_agent_whose_chat_was_closed_comes_back_also_when_attn_was_away_as_it_was_written_to() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let counter = vec![Reply::Whole(said("Forty-one."))];
    let counted = has_counted(&w, &app, counter, vec![Reply::Whole(said("Sent."))]);
    closes(&app, counted.agent.id.as_str());
    w.settle();
    says(&app, &counted.main, "ask again");
    w.model().await_asked("ask a helper", 4);

    w.stop();
    let again = json!({"action": "send", "to": {"id": counted.id}, "message": "count again"});
    counted.next.finish(called("send", "agent", &again));
    w.model().await_asked("count again", 1);
    w.start();
    let app = w.app();
    w.settle();
    assert!(is_open(&w, &counted.agent.id));
    let mut screen = app.watch_chat(counted.agent.id.as_str());
    screen.await_rows(|rows| {
        let has = |text: &str| rows.iter().any(|row| row["text"] == text);
        ["Forty.", "count again", "Forty-one."].into_iter().all(has)
    });
}

#[test]
fn a_resumed_agent_goes_on_also_when_another_has_its_name_now() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let counter = vec![Reply::Whole(said("Still forty."))];
    let main = vec![Reply::Whole(said("Asked.")), Reply::Whole(said("Thanks."))];
    let counted = has_counted(&w, &app, counter, main);
    closes(&app, counted.agent.id.as_str());
    w.settle();
    says(&app, &counted.main, "ask another");
    let other = json!({"name": "Counter", "task": "count the boxes"});
    counted.next.finish(called("other", "agent", &other));
    let other = await_agent(&app, &counted.main, "Counter");
    assert_ne!(other.id, counted.agent.id);
    app.await_session(other.id.as_str(), |s| s.state == SessionState::Idle);

    reopens(&app, counted.agent.id.as_str());
    let agent = app.await_session(counted.agent.id.as_str(), |s| s.state == SessionState::Idle);
    told(&app, &agent, "how many?", "Still forty.");
    let asked = w.model().await_asked("how many?", 1);
    assert!(
        asked.body.to_string().contains("count the shelves"),
        "{asked:?}"
    );
}

#[test]
fn a_closed_agent_leaves_the_database_after_thirty_days() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let counted = has_counted(&w, &app, vec![], vec![]);
    let database = w.attnx_databases().remove(0);
    let is_kept = || {
        let database = Connection::open(&database).unwrap();
        let query = "SELECT count(*) FROM conversations WHERE id = ?";
        let count = database.query_row(query, [&counted.id], |row| row.get::<_, i64>(0));
        count.unwrap() == 1
    };
    closes(&app, counted.agent.id.as_str());
    w.advance(Duration::from_hours(29 * 24));
    let main = says(&app, &counted.main, "still there?");
    counted.next.finish(said("Yes."));
    let main = rests(&app, &main);
    w.settle();
    assert!(is_kept());
    assert!(may_reopen(&w, &counted.agent));

    w.advance(Duration::from_hours(25));
    told(&app, &main, "and now?", "Fine.");
    w.settle();
    assert!(!is_kept());
    assert!(!may_reopen(&w, &counted.agent));
}

fn may_reopen(w: &World, closed: &Session) -> bool {
    let shown: Value = w.client().run("session show", json!({"id": closed.id}));
    let verdict: SessionReopen = serde_json::from_value(shown["reopen"].clone()).unwrap();
    verdict.reopenable
}

/// An agent that attnx archives once its task is done.
fn spawns_once(id: &str, name: &str, task: &str) -> Reply {
    let spawn = json!({"name": name, "task": task, "once": true});
    Reply::Whole(called(id, "agent", &spawn))
}

fn await_closed(app: &App, session: &SessionID) {
    let is_it = |m: &SessionClosedMessage| m.session_ledger_entry.id == *session;
    app.await_event("session_closed", is_it);
}

#[test]
fn an_agent_for_one_task_closes_after_it_and_keeps_its_chat() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let replies = vec![
        spawns_once("spawn", "Counter", "count the shelves"),
        Reply::Whole(said("There are forty.")),
    ];
    w.model().answers("ask a helper", replies);
    let counter = vec![
        Reply::Whole(said("Forty.")),
        Reply::Whole(said("Still forty.")),
    ];
    w.model().answers("count the shelves", counter);
    let main = idle_attnx_chat(&w, &app);
    let working = says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Counter");
    await_closed(&app, &agent.id);
    rests(&app, &working);
    w.settle();
    assert!(is_open(&w, &main.id));
    assert!(!is_open(&w, &agent.id));

    reopens(&app, agent.id.as_str());
    let mut screen = app.watch_chat(agent.id.as_str());
    screen.await_row(|row| row["text"] == "Forty.");
    w.settle();
    assert!(is_open(&w, &agent.id));
    let agent = app.await_session(agent.id.as_str(), |s| s.state == SessionState::Idle);
    told(&app, &agent, "how many?", "Still forty.");
}

/// An agent for one task, at work on it, whose chat above is closed.
struct Orphan {
    main: Session,
    agent: Session,
    counts: HeldAnswer,
}

fn orphan(w: &World, app: &App, next: Vec<Reply>) -> Orphan {
    let (reply, counts) = Reply::held(said("For"));
    let one_below = vec![spawns_once("spawn", "Counter", "count the shelves")];
    let helper = vec![
        spawns("spawn", "Helper", "ask one below"),
        Reply::Whole(said("Asked.")),
    ];
    w.model().answers("ask a helper", helper);
    w.model().answers("ask one below", one_below);
    let counter = [vec![reply], next].into_iter().flatten().collect();
    w.model().answers("count the shelves", counter);
    let main = idle_attnx_chat(w, app);
    says(app, &main, "ask a helper");
    let helper = await_agent(app, &main, "Helper");
    let agent = await_agent(app, &helper, "Counter");
    let agent = app.await_session(agent.id.as_str(), |s| s.state == SessionState::Working);
    closes(app, helper.id.as_str());
    w.settle();
    assert!(is_open(w, &agent.id));
    Orphan {
        main,
        agent,
        counts,
    }
}

#[test]
fn an_agent_for_one_task_closes_after_it_also_when_the_one_above_is_closed() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let orphan = orphan(&w, &app, vec![]);
    orphan.counts.finish(said("ty."));
    await_closed(&app, &orphan.agent.id);
    assert!(is_open(&w, &orphan.main.id));
}

#[test]
fn an_agent_for_one_task_stays_open_while_it_tends_a_seed_that_only_it_can_finish() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let orphan = orphan(&w, &app, vec![Reply::Whole(said("Ten."))]);
    let (cli, agent) = (w.client(), orphan.agent.id.as_str());
    let seed: Value = cli.run_as(agent, "seed plant", json!({"title": "Count the boxes"}));
    let _: Value = cli.run_as(agent, "seed tend", json!({"seed": seed["id"]}));

    let refused = w.pause_at("ended-agent-stays-open");
    orphan.counts.finish(said("ty."));
    let rested = rests(&app, &orphan.agent);
    refused.held().release();
    refused.disarm();
    assert!(is_open(&w, &orphan.agent.id));
    told(&app, &rested, "and the boxes?", "Ten.");
}

#[test]
fn an_agent_for_one_task_stays_open_for_what_the_user_wrote_to_it_meanwhile() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let orphan = orphan(&w, &app, vec![Reply::Whole(said("Ten."))]);
    let agent = orphan.agent.id.as_str();
    app.say_to_chat(agent, "and the boxes?");
    w.settle();
    orphan.counts.finish(said("ty."));
    let mut screen = app.watch_chat(agent);
    screen.await_row(|row| row["text"] == "Ten.");
}

#[test]
fn an_agent_that_ended_while_attn_was_away_closes_when_it_is_back() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (counts, held) = Reply::held(said("For"));
    let (next, asked) = Reply::held(said("There"));
    let replies = vec![spawns_once("spawn", "Counter", "count the shelves"), next];
    w.model().answers("ask a helper", replies);
    w.model().answers("count the shelves", vec![counts]);
    let main = idle_attnx_chat(&w, &app);
    says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Counter");
    app.await_session(agent.id.as_str(), |s| s.state == SessionState::Working);

    w.stop();
    held.finish(said("ty."));
    w.model().await_asked("ask a helper", 2);
    asked.finish(said(" are forty."));
    w.start();
    let app = w.app();
    await_closed(&app, &agent.id);
    w.settle();
    assert!(is_open(&w, &main.id));

    reopens(&app, agent.id.as_str());
    let mut screen = app.watch_chat(agent.id.as_str());
    screen.await_row(|row| row["_tag"] == "turn");
    screen.await_rows(|rows| {
        let said = rows.iter().filter(|row| row["_tag"] == "assistant");
        said.filter_map(|row| row["text"].as_str())
            .collect::<String>()
            == "Forty."
    });
}

#[test]
fn an_agent_for_one_task_on_an_outpost_closes_after_it() {
    let mut outpost = World::with_attnx_server();
    with_server(&mut outpost);
    let mut home = World::with_attnx_server();
    let app = with_server(&mut home);
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let replies = vec![
        spawns_once("spawn", "Counter", "count the shelves"),
        Reply::Whole(said("There are forty.")),
    ];
    outpost.model().answers("ask a helper", replies);
    let main = chat_on(&home, &app, &outpost, &paired, "");
    says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Counter");
    await_closed(&app, &agent.id);
    assert!(is_open(&home, &main.id));
}

#[test]
fn an_agent_on_an_outpost_begins_once_the_home_is_back() {
    let mut outpost = World::with_attnx_server();
    with_server(&mut outpost);
    let mut home = World::with_attnx_server();
    let app = with_server(&mut home);
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let (spawn, held) = Reply::held(vec![]);
    let replies = vec![spawn, Reply::Whole(said("Asked."))];
    outpost.model().answers("ask a helper", replies);
    let shelves = vec![Reply::Whole(said("Forty."))];
    outpost.model().answers("count the shelves", shelves);
    let main = chat_on(&home, &app, &outpost, &paired, "");
    says(&app, &main, "ask a helper");
    outpost.model().await_asked("ask a helper", 1);

    let deferred = outpost.pause_at("outpost-start-deferred");
    paired.drop_link(&app);
    let task = json!({"name": "Counter", "task": "count the shelves"});
    held.finish(called("spawn", "agent", &task));
    deferred.held().release();
    deferred.disarm();
    assert_eq!(outpost.model().times_asked("count the shelves"), 0);
    outpost.advance(Duration::from_mins(1));
    paired.restore_link(&app);
    let agent = await_agent(&app, &main, "Counter");
    outpost.model().await_asked("count the shelves", 1);
    let mut screen = app.watch_chat(agent.id.as_str());
    screen.await_row(|row| row["text"] == "Forty.");
}

fn tools_of_attn(asked: &Asked) -> Vec<String> {
    let tools = asked.body["tools"].as_array().unwrap().iter();
    let names = tools.filter_map(|tool| tool["name"].as_str()?.strip_prefix("mcp__attn__"));
    let mut names: Vec<String> = names.map(String::from).collect();
    names.sort();
    names
}

#[test]
fn a_bot_its_routine_and_its_agents_share_the_server_and_each_has_its_own_tools() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let cli = w.client();
    let model = w.model();
    let note = json!({"markdown": "The rent is **due**."});
    model.answers(
        "tell me about the rent",
        vec![
            Reply::Whole(called("say", "mcp__attn__say", &note)),
            spawns("spawn", "Counter", "count the shelves"),
            Reply::Whole(said("")),
        ],
    );
    app.set("new_chat_harness", "attnx");
    app.set("new_chat_model", "openai/gpt-6.1-terra");
    let [bot, routine] = a_bot_and_its_routine_on(&w, &app, &cli, "attnx");
    let plain = idle_attnx_chat(&w, &app);
    let server = w.attnx_server();

    let mut screen = app.watch_chat(&bot);
    let idle = |id: &str| app.await_session(id, |s| s.state == SessionState::Idle);
    says(&app, &idle(&bot), "tell me about the rent");
    screen.await_row(|row| row.to_string().contains("The rent is **due**."));
    let agent = app.await_event("session_registered", |m: &SessionRegisteredMessage| {
        m.session.label == "Counter"
    });
    let of_bot = idle(&bot).bot;
    assert!(of_bot.is_some());
    assert_eq!(agent.session.worker_of, of_bot);
    says(&app, &idle(&routine), "and the routine?");
    told(&app, &plain, "and the chat?", "Fine.");

    let all = ["ask", "attn_do", "attn_record", "skill", "tell"];
    let with = |more: &[&'static str]| {
        let mut names = [&all[..], more].concat();
        names.sort();
        names
    };
    let bots = with(&["ask_answer", "ask_pass", "bot_msg", "react", "say"]);
    for (words, tools) in [
        ("tell me about the rent", bots),
        ("and the routine?", with(&["ask_answer", "ask_pass"])),
        ("and the chat?", with(&[])),
        ("count the shelves", with(&[])),
    ] {
        assert_eq!(
            tools_of_attn(&model.await_asked(words, 1)),
            tools,
            "{words}"
        );
    }
    assert_eq!(w.attnx_server(), server);
}

#[test]
fn an_agent_that_reports_above_opens_a_turn_only_once_the_user_wrote_to_it() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let counter = vec![
        Reply::Whole(said("I looked twice.")),
        Reply::Whole(said("Forty-one.")),
    ];
    let counted = has_counted(&w, &app, counter, vec![Reply::Whole(said("Sent."))]);
    assert_eq!(counted.agent.turn_owed, None, "its result went above");
    assert_eq!(counted.main.turn_owed, Some(true));

    let agent = told(&app, &counted.agent, "are you sure?", "I looked twice.");
    assert_eq!(agent.turn_owed, Some(true));
    settle_turn(&app, agent.id.as_str());
    let settled = app.await_session(agent.id.as_str(), |s| s.turn_owed.is_none());

    says(&app, &counted.main, "ask again");
    let again = json!({"action": "send", "to": {"id": counted.id}, "message": "count again"});
    counted.next.finish(called("send", "agent", &again));
    let counting = app.await_state_after(&settled, |s| s.state == SessionState::Working);
    assert_eq!(rests(&app, &counting).turn_owed, None);
}

/// The user and then the agent above write to an agent, which begins on the words from above as soon as it has answered the
/// user. Its chat reads of both only after that, and the agent still works when `meanwhile` and `then` are over.
fn answers_the_user_and_then_the_one_above(
    meanwhile: impl FnOnce(&mut World),
    then: impl FnOnce(&mut World, &SessionID),
) {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (looks, looked) = Reply::held(said("I looked"));
    let (counts, recounted) = Reply::held(said("Forty"));
    let above = vec![Reply::Whole(said("Sent."))];
    let counted = has_counted(&w, &app, vec![looks, counts], above);
    let agent = counted.agent.id.clone();

    let written = w.pause_at("chat-line-written");
    says(&app, &counted.agent, "are you sure?");
    let held = written.held();
    w.model().await_asked("count the shelves", 2);
    says(&app, &counted.main, "ask again");
    let again = json!({"action": "send", "to": {"id": counted.id}, "message": "count again"});
    counted.next.finish(called("send", "agent", &again));
    w.model().await_asked("ask a helper", 5);
    meanwhile(&mut w);
    looked.finish(said(" twice."));
    w.model().await_asked("count the shelves", 3);
    held.release();
    then(&mut w, &agent);

    let app = w.app();
    let mut screen = app.watch_chat(agent.as_str());
    screen.await_row(|row| row["text"] == "count again");
    recounted.finish(said("-one."));
    screen.await_rows(|rows| rows.iter().filter(|row| row["_tag"] == "turn").count() == 3);
    app.await_session(agent.as_str(), |s| s.state == SessionState::Idle);
    w.settle();
    let now = w.client().query().into_iter().find(|s| s.id == agent);
    assert_eq!(now.unwrap().turn_owed, Some(true));
}

#[test]
fn an_answer_to_the_user_opens_a_turn_though_the_one_above_wrote_meanwhile() {
    answers_the_user_and_then_the_one_above(|_| {}, |_, _| {});
}

#[test]
fn an_answer_to_the_user_while_attn_was_away_opens_a_turn_though_the_one_above_wrote_meanwhile() {
    answers_the_user_and_then_the_one_above(World::stop, |w, _| w.start());
}

#[test]
fn an_answer_to_the_user_opens_a_turn_though_attn_restarts_while_the_next_run_goes_on() {
    answers_the_user_and_then_the_one_above(
        |_| {},
        |w, agent| {
            let mut screen = w.app().watch_chat(agent.as_str());
            screen.await_row(|row| row["text"] == "count again");
            w.settle();
            w.restart();
        },
    );
}

#[test]
fn an_answer_that_the_user_put_away_opens_no_turn_again_after_a_restart() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let (counts, recounted) = Reply::held(said("Forty"));
    let counter = vec![Reply::Whole(said("I looked twice.")), counts];
    let counted = has_counted(&w, &app, counter, vec![Reply::Whole(said("Sent."))]);
    let agent = told(&app, &counted.agent, "are you sure?", "I looked twice.");
    settle_turn(&app, agent.id.as_str());
    app.await_session(agent.id.as_str(), |s| s.turn_owed.is_none());
    says(&app, &counted.main, "ask again");
    let again = json!({"action": "send", "to": {"id": counted.id}, "message": "count again"});
    counted.next.finish(called("send", "agent", &again));
    let mut screen = app.watch_chat(agent.id.as_str());
    screen.await_row(|row| row["text"] == "count again");
    w.restart();

    let app = w.app();
    let working = app.await_session(agent.id.as_str(), |s| s.state == SessionState::Working);
    recounted.finish(said("-one."));
    assert_eq!(rests(&app, &working).turn_owed, None);
}

/// A program in the background that runs until the test writes to the file `built` of the folder.
fn builds(w: &World) -> Reply {
    let built = w.path("shop").join("built");
    fs::create_dir_all(w.path("shop")).unwrap();
    let made = Command::new("mkfifo").arg(&built).status().unwrap();
    assert!(made.success());
    let program = json!({
        "code": format!("return await tools.bash({{command: 'cat {}'}});", built.display()),
        "description": "Watch the build",
        "background": true,
    });
    Reply::Whole(called("build", "codemode", &program))
}

#[test]
fn what_an_agent_finds_out_in_the_background_for_the_user_opens_its_turn() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let counter = vec![
        builds(&w),
        Reply::Whole(said("I will tell you.")),
        Reply::Whole(said("The build is fine.")),
    ];
    let counted = has_counted(&w, &app, counter, Vec::new());
    let mut screen = app.watch_chat(counted.agent.id.as_str());
    says(&app, &counted.agent, "does it build?");
    screen.await_row(|row| row["text"] == "I will tell you.");
    w.settle();

    fs::write(w.path("shop").join("built"), "yes").unwrap();
    screen.await_row(|row| row["text"] == "The build is fine.");
    w.advance(Duration::from_mins(1));
    app.await_session(counted.agent.id.as_str(), |s| {
        s.state == SessionState::Idle && s.turn_owed == Some(true)
    });
}

#[test]
fn an_agent_that_works_in_the_background_for_the_one_above_opens_no_turn() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let replies = vec![
        spawns("spawn", "Counter", "count the shelves"),
        Reply::Whole(said("Asked.")),
    ];
    w.model().answers("ask a helper", replies);
    let counter = vec![
        builds(&w),
        Reply::Whole(said("It builds.")),
        Reply::Whole(said("The build is fine.")),
    ];
    w.model().answers("count the shelves", counter);
    let main = idle_attnx_chat(&w, &app);
    says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Counter");
    let mut screen = app.watch_chat(agent.id.as_str());
    screen.await_row(|row| row["text"] == "It builds.");
    w.advance(Duration::from_mins(31));
    let parked = app.await_session(agent.id.as_str(), |s| s.state == SessionState::Idle);
    assert_eq!(parked.turn_owed, None);

    fs::write(w.path("shop").join("built"), "yes").unwrap();
    screen.await_row(|row| row["text"] == "The build is fine.");
    w.advance(Duration::from_mins(1));
    let rested = app.await_state_after(&parked, |s| s.state == SessionState::Idle);
    assert_eq!(rested.turn_owed, None);
}

#[test]
fn a_chief_at_work_in_the_background_opens_no_turn_again_for_a_failure_put_away() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let cli = w.client();
    let model = "openai/gpt-6.1-terra";
    let chosen = json!({"member": "chief", "agent": "attnx", "model": model, "chat": true});
    let _: Value = cli.run("crew set", chosen);
    let started: CrewStartResult = cli.run("crew start", json!({"member": "chief"}));
    let chief = started.session_id;
    let replies = vec![builds(&w), Reply::Whole(said("I will tell you."))];
    w.model().answers("does it build?", replies);
    let idle = app.await_session(chief.as_str(), |s| s.state == SessionState::Idle);
    let working = says(&app, &idle, "does it build?");
    assert_eq!(rests(&app, &working).turn_owed, Some(true));
    settle_turn(&app, chief.as_str());
    app.await_session(chief.as_str(), |s| s.turn_owed.is_none());

    app.dismiss_failure(chief.as_str());
    w.settle();
    let now = cli.query().into_iter().find(|s| s.id == chief);
    let now = now.expect("the Chief is open");
    assert_eq!(now.turn_owed, None);
}

#[test]
fn an_agent_whose_run_fails_opens_a_turn() {
    let mut w = World::with_attnx_server();
    let app = with_server(&mut w);
    let replies = vec![
        spawns("spawn", "Counter", "count the shelves"),
        Reply::Whole(said("Asked.")),
    ];
    w.model().answers("ask a helper", replies);
    let refused = json!({"error": {"message": "No such model.", "type": "invalid_request_error"}});
    w.model()
        .answers("count the shelves", vec![Reply::Refused(400, refused)]);
    let main = idle_attnx_chat(&w, &app);
    says(&app, &main, "ask a helper");
    let agent = await_agent(&app, &main, "Counter");
    app.await_session(agent.id.as_str(), |s| {
        s.failure.is_some() && s.turn_owed == Some(true)
    });
}
