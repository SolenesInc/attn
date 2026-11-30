use std::sync::Arc;

use attn_client::{Chat, Live};
use attn_protocol::{
    ChatRowsResultMessage, CourierEndedEvent, CourierEvent, OutpostInfo, OutpostsUpdatedMessage,
};
use attn_testkit::{Daemon, World, message};
use serde_json::{Value, json};

const SESSION: &str = "sess-chat";
const COURIER: &str = "wire-client/sess-chat";

fn courier(n: i64, fresh: bool, load: Value) -> CourierEvent {
    CourierEvent {
        courier: COURIER.into(),
        n,
        fresh: fresh.then_some(true),
        load,
        ..CourierEvent::new()
    }
}

fn timeline(rows: Value, before: Option<i64>) -> Value {
    let mut timeline = json!({
        "conversation": "c1",
        "rows": rows,
        "state": {"status": "idle", "tokens": 0, "approvals": []},
    });
    if let Some(before) = before {
        timeline["before"] = json!(before);
    }
    json!([{"_tag": "timeline", "timeline": timeline}])
}

fn change(ops: Value) -> Value {
    json!([{"_tag": "change", "ops": ops}])
}

fn user(id: &str, entry: i64, text: &str) -> Value {
    json!({"_tag": "user", "id": id, "entry": entry, "text": text})
}

fn answer(id: &str, entry: i64, text: &str) -> Value {
    json!({"_tag": "assistant", "id": id, "entry": entry, "text": text})
}

fn chat(world: &World) -> Arc<Chat> {
    world.chat(SESSION).expect("the app holds the chat")
}

fn held(world: &World) -> Vec<Value> {
    chat(world).rows().map(|row| row.value().clone()).collect()
}

fn ids(world: &World) -> Vec<String> {
    chat(world).rows().map(|row| row.id().to_owned()).collect()
}

fn acks(world: &World) -> Vec<i64> {
    world
        .daemon
        .sent_of("courier_ack")
        .iter()
        .map(|ack| {
            assert_eq!(ack["courier"], COURIER);
            ack["applied"].as_i64().expect("an ack names a number")
        })
        .collect()
}

fn watches(world: &World) -> Vec<Value> {
    world.daemon.sent_of("chat_watch")
}

fn open(world: &mut World) {
    world.link().commands().open_chat(SESSION);
    world.settle();
}

fn emit(world: &mut World, messages: impl IntoIterator<Item = CourierEvent>) {
    for message in messages {
        world.daemon.emit(message);
    }
    world.settle();
}

/// A chat open on a timeline of one user row and one answer.
fn opened() -> World {
    let mut world = World::start(Daemon::scripted());
    open(&mut world);
    let rows = json!([user("u1", 1, "hi"), answer("a1", 2, "hello")]);
    emit(&mut world, [courier(1, true, timeline(rows, None))]);
    world
}

#[test]
fn opening_a_chat_watches_its_courier_and_acknowledges_each_message_applied() {
    let mut world = World::start(Daemon::scripted());
    open(&mut world);

    assert_eq!(
        watches(&world),
        [json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER})],
        "the first watch asks for a fresh timeline"
    );
    let rows = json!([user("u1", 1, "hi")]);
    emit(&mut world, [courier(1, true, timeline(rows, None))]);

    assert_eq!(ids(&world), ["u1"]);
    assert_eq!(chat(&world).live(), &Live::Watching);
    assert_eq!(chat(&world).state().unwrap()["status"], "idle");
    assert_eq!(acks(&world), [1]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_fresh_message_replaces_the_timeline() {
    let mut world = opened();

    let rows = json!([answer("b1", 9, "anew")]);
    emit(&mut world, [courier(2, true, timeline(rows, None))]);

    assert_eq!(ids(&world), ["b1"], "a fresh message replaces every row");
    assert_eq!(acks(&world), [1, 2]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn each_op_kind_applies_in_the_order_it_was_sent() {
    type Holds = fn(&Chat);
    let cases: [(&str, Value, Holds); 5] = [
        (
            "s sets a field",
            json!([["s", ["state", "status"], "working"]]),
            |chat| assert_eq!(chat.state().unwrap()["status"], "working"),
        ),
        (
            "d deletes a field",
            json!([["d", ["rows", 1, "text"]]]),
            |chat| assert!(chat.rows().nth(1).unwrap().value().get("text").is_none()),
        ),
        (
            "a appends text",
            json!([["a", ["rows", 1, "text"], " there"]]),
            |chat| assert_eq!(chat.rows().nth(1).unwrap().value()["text"], "hello there"),
        ),
        (
            "p splices rows",
            json!([[
                "p",
                ["rows"],
                1,
                1,
                [user("u2", 3, "again"), answer("a2", 4, "yes")]
            ]]),
            |chat| {
                let ids: Vec<_> = chat.rows().map(|row| row.id()).collect();
                assert_eq!(ids, ["u1", "u2", "a2"]);
            },
        ),
        (
            "ops apply in order",
            json!([
                ["p", ["rows"], 2, 0, [answer("live.0", 0, "I'll")]],
                ["a", ["rows", 2, "text"], " look"],
                ["s", ["rows", 2, "id"], "a3"],
            ]),
            |chat| {
                let last = chat.rows().last().unwrap();
                assert_eq!(
                    (last.id(), &last.value()["text"]),
                    ("a3", &json!("I'll look"))
                );
            },
        ),
    ];
    for (case, ops, holds) in cases {
        let mut world = opened();
        emit(&mut world, [courier(2, false, change(ops))]);
        holds(&chat(&world));
        assert_eq!(acks(&world), [1, 2], "{case}");
        assert!(world.runtime_is_at_rest());
    }
}

/// Seed s-b7122f's three recorded Claude Code runs (`link-lab-data.json`): each run's first
/// timeline and its changes as Sigma's `timeline/watch` sent them, the timeline Sigma's own
/// applier (`packages/delta`) ends at, and the rows the window let go as it moved on.
const RECORDED_RUNS: &str = include_str!("../fixtures/chat/link-lab-runs.json");

#[test]
fn the_recorded_runs_replay_to_the_timeline_they_end_at() {
    let corpus: Value = serde_json::from_str(RECORDED_RUNS).unwrap();
    for run in corpus["runs"].as_array().unwrap() {
        let mut world = World::start(Daemon::scripted());
        open(&mut world);
        let first = json!([{"_tag": "timeline", "timeline": run["first"]}]);
        let changes = run["changes"].as_array().unwrap();
        let messages = changes
            .iter()
            .zip(2..)
            .map(|(ops, n)| courier(n, false, change(ops.clone())));
        emit(
            &mut world,
            std::iter::once(courier(1, true, first)).chain(messages),
        );

        let id = &run["id"];
        let end = &run["end"];
        let left = run["left"].as_array().unwrap();
        let whole: Vec<Value> = left
            .iter()
            .chain(end["rows"].as_array().unwrap())
            .cloned()
            .collect();
        assert_eq!(
            held(&world),
            whole,
            "{id}: the rows the window let go, then the window"
        );
        assert_eq!(chat(&world).state(), Some(&end["state"]), "{id}");
        assert_eq!(
            chat(&world).conversation(),
            end["conversation"].as_str(),
            "{id}"
        );
        assert_eq!(
            acks(&world).len(),
            changes.len() + 1,
            "{id}: every message applied"
        );
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn a_message_out_of_order_is_not_applied_and_the_app_watches_again() {
    let mut world = opened();
    let grow =
        |n: i64, text: &str| courier(n, false, change(json!([["a", ["rows", 1, "text"], text]])));

    emit(&mut world, [grow(3, " three"), grow(4, " four")]);

    assert_eq!(
        held(&world)[1]["text"],
        "hello",
        "nothing past the gap applies"
    );
    assert_eq!(acks(&world), [1]);
    assert_eq!(
        watches(&world).last().unwrap(),
        &json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER, "resume": 1}),
        "the app watches again from the last message it applied"
    );
    assert_eq!(
        watches(&world).len(),
        2,
        "and asks once, not for each message past the gap"
    );

    emit(&mut world, [grow(2, " two"), grow(3, " three")]);

    assert_eq!(held(&world)[1]["text"], "hello two three");
    assert_eq!(acks(&world), [1, 2, 3]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn after_a_reconnect_the_app_watches_again_from_the_last_message_applied() {
    let mut world = opened();
    let grow =
        |n: i64, text: &str| courier(n, false, change(json!([["a", ["rows", 1, "text"], text]])));
    emit(&mut world, [grow(2, " two")]);

    world.reconnect();

    assert_eq!(
        watches(&world).last().unwrap(),
        &json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER, "resume": 2})
    );
    emit(&mut world, [grow(3, " three"), grow(4, " four")]);
    assert_eq!(
        held(&world)[1]["text"],
        "hello two three four",
        "the gap applies"
    );
    assert_eq!(acks(&world), [1, 2, 3, 4]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_message_it_cannot_apply_makes_it_watch_for_a_fresh_timeline() {
    let mut world = opened();

    let truncate = json!([
        ["a", ["rows", 0, "text"], "!"],
        ["t", ["rows", 1, "text"], 2]
    ]);
    emit(&mut world, [courier(2, false, change(truncate))]);

    assert_eq!(
        held(&world)[0]["text"],
        "hi",
        "a message applies whole or not at all"
    );
    assert_eq!(acks(&world), [1]);
    assert_eq!(
        watches(&world).last().unwrap(),
        &json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER}),
        "the app asks for a fresh timeline"
    );

    let rows = json!([user("u1", 1, "hi!")]);
    emit(
        &mut world,
        [
            courier(2, false, change(json!([]))),
            courier(3, true, timeline(rows, None)),
        ],
    );
    assert_eq!(ids(&world), ["u1"]);
    assert_eq!(acks(&world), [1, 3], "only the fresh timeline applies");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn right_after_its_first_timeline_the_app_reads_older_rows_until_it_holds_the_whole_chat() {
    let world = World::start(Daemon::scripted());
    let pages = |to: i64| match to {
        100 => json!({"rows": [user("u3", 70, "third"), answer("a3", 71, "3")], "before": 60}),
        60 => json!({"rows": [user("u2", 40, "second")], "before": 20}),
        20 => json!({"rows": [user("u1", 1, "first")]}),
        _ => panic!("read to {to}"),
    };
    world.daemon.on("chat_rows", move |request| {
        message(ChatRowsResultMessage {
            success: true,
            page: Some(pages(request["to"].as_i64().unwrap())),
            ..ChatRowsResultMessage::new()
        })
    });
    let mut world = world;
    open(&mut world);
    let rows = json!([user("u4", 101, "now")]);
    emit(&mut world, [courier(1, true, timeline(rows, Some(100)))]);

    let reads: Vec<_> = world
        .daemon
        .sent_of("chat_rows")
        .iter()
        .map(|read| {
            (
                read["session_id"].clone(),
                read["to"].clone(),
                read["limit"].clone(),
            )
        })
        .collect();
    assert_eq!(
        reads,
        [
            (json!(SESSION), json!(100), json!(40)),
            (json!(SESSION), json!(60), json!(80)),
            (json!(SESSION), json!(20), json!(160)),
        ],
        "each read goes on from where the last ended, asking for twice as many rows"
    );
    assert_eq!(ids(&world), ["u1", "u2", "u3", "a3", "u4"]);
    assert!(chat(&world).whole());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_chat_closed_while_it_read_older_rows_reads_on_when_it_opens_again() {
    use attn_testkit::Answer;
    let world = World::start(Daemon::scripted());
    let page = message(ChatRowsResultMessage {
        success: true,
        page: Some(json!({"rows": [user("u1", 1, "first")]})),
        ..ChatRowsResultMessage::new()
    });
    world
        .daemon
        .answer_in_turn("chat_rows", [Answer::Hold, Answer::Reply(page)]);
    let mut world = world;
    open(&mut world);
    let window = || timeline(json!([user("u2", 5, "now")]), Some(4));
    emit(&mut world, [courier(1, true, window())]);
    world.link().commands().close_chat(SESSION);
    world.settle();
    world.reconnect();

    open(&mut world);
    emit(&mut world, [courier(1, true, window())]);

    assert_eq!(
        world.daemon.sent_of("chat_rows").len(),
        2,
        "the read lost with the connection is asked again"
    );
    assert_eq!(ids(&world), ["u1", "u2"]);
    assert!(chat(&world).whole());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_fresh_timeline_that_starts_inside_what_the_app_held_shows_it_while_reading_it_again() {
    use attn_testkit::Answer;
    let world = World::start(Daemon::scripted());
    world.daemon.answer_in_turn("chat_rows", [Answer::Hold]);
    let mut world = world;
    open(&mut world);
    let rows = json!([
        user("u1", 1, "hi"),
        answer("a1", 2, "hello"),
        user("u2", 3, "more"),
        answer("a2", 4, "yes")
    ]);
    emit(&mut world, [courier(1, true, timeline(rows, None))]);

    let rows = json!([
        user("u2", 3, "more"),
        answer("a2", 4, "yes"),
        user("u3", 5, "on")
    ]);
    emit(&mut world, [courier(1, true, timeline(rows, Some(2)))]);

    assert_eq!(
        ids(&world),
        ["u1", "a1", "u2", "a2", "u3"],
        "an owner that restarted sends a shorter window"
    );
    let reads = world.daemon.sent_of("chat_rows");
    assert_eq!(reads.len(), 1);
    assert_eq!(
        (&reads[0]["from"], &reads[0]["to"]),
        (&json!(1), &json!(2)),
        "what the window no longer holds may have changed since the app last saw it"
    );
    assert!(!chat(&world).whole());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_fresh_timeline_past_what_the_app_held_reads_the_rows_it_held_and_those_after() {
    use attn_testkit::Answer;
    let world = World::start(Daemon::scripted());
    let running = json!({"_tag": "call", "id": "c2", "entry": 2, "kind": "shell", "name": "bash", "status": "running"});
    let done = json!({"_tag": "call", "id": "c2", "entry": 2, "kind": "shell", "name": "bash", "status": "done"});
    let span = message(ChatRowsResultMessage {
        success: true,
        page: Some(json!({"rows": [
            user("u1", 1, "hi"), done, answer("a3", 3, "ran it"),
            user("u5", 5, "away"), answer("a5", 6, "done")
        ]})),
        ..ChatRowsResultMessage::new()
    });
    world
        .daemon
        .answer_in_turn("chat_rows", [Answer::Reply(span)]);
    let mut world = world;
    open(&mut world);
    let rows = json!([user("u1", 1, "hi"), running, answer("a3", 3, "ran it")]);
    emit(&mut world, [courier(1, true, timeline(rows, None))]);
    world.link().commands().close_chat(SESSION);
    world.settle();
    open(&mut world);

    let rows = json!([user("u7", 7, "back")]);
    emit(&mut world, [courier(1, true, timeline(rows, Some(6)))]);

    assert_eq!(ids(&world), ["u1", "c2", "a3", "u5", "a5", "u7"]);
    let call = chat(&world)
        .rows()
        .nth(1)
        .expect("the call")
        .value()
        .clone();
    assert_eq!(call["status"], "done", "a call the app last saw running");
    let reads = world.daemon.sent_of("chat_rows");
    assert_eq!(
        reads.len(),
        1,
        "the history before the chat is not read again"
    );
    assert_eq!((&reads[0]["from"], &reads[0]["to"]), (&json!(1), &json!(6)));
    assert!(
        reads[0].get("limit").is_none_or(Value::is_null),
        "a span is read whole"
    );
    assert!(chat(&world).whole());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_thought_that_leaves_the_window_stays_before_the_answer_it_led_to() {
    let mut world = World::start(Daemon::scripted());
    open(&mut world);
    let thought = json!({"_tag": "reasoning", "id": "r2", "text": "they greeted me"});
    let rows = json!([
        user("u1", 1, "hi"),
        thought,
        answer("a2", 2, "hello"),
        user("u3", 3, "bye")
    ]);
    emit(&mut world, [courier(1, true, timeline(rows, None))]);

    let slide = json!([["p", ["rows"], 0, 3, []], ["s", ["before"], 2]]);
    emit(&mut world, [courier(2, false, change(slide))]);
    let rows = json!([user("u3", 3, "bye"), answer("a3", 4, "see you")]);
    emit(&mut world, [courier(3, true, timeline(rows, Some(2)))]);

    assert_eq!(ids(&world), ["u1", "r2", "a2", "u3", "a3"]);
    assert!(chat(&world).whole());
    assert!(
        world.daemon.sent_of("chat_rows").is_empty(),
        "nothing the app holds is read again"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_window_that_moves_into_a_run_reads_again_the_calls_it_no_longer_shows() {
    use attn_testkit::Answer;
    let world = World::start(Daemon::scripted());
    let first_calls = json!({"_tag": "work", "id": "w10", "from": 10, "to": 25});
    let page = message(ChatRowsResultMessage {
        success: true,
        page: Some(json!({"rows": [first_calls], "before": 1})),
        ..ChatRowsResultMessage::new()
    });
    world
        .daemon
        .answer_in_turn("chat_rows", [Answer::Reply(page)]);
    let mut world = world;
    open(&mut world);
    let run = json!({"_tag": "work", "id": "w10-40", "from": 10, "to": 40});
    let rows = json!([user("u1", 1, "go"), run, answer("a41", 41, "done")]);
    emit(&mut world, [courier(1, true, timeline(rows, None))]);

    let rest = json!({"_tag": "work", "id": "w26", "from": 26, "to": 40});
    let slide = json!([["p", ["rows"], 0, 2, [rest]], ["s", ["before"], 25]]);
    emit(&mut world, [courier(2, false, change(slide))]);

    assert_eq!(ids(&world), ["u1", "w10", "w26", "a41"]);
    let reads = world.daemon.sent_of("chat_rows");
    assert_eq!(reads.len(), 1);
    assert_eq!(
        (&reads[0]["from"], &reads[0]["to"]),
        (&json!(10), &json!(25))
    );
    assert!(chat(&world).whole());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_read_lost_with_the_connection_is_asked_again_on_the_next() {
    use attn_testkit::Answer;
    let world = World::start(Daemon::scripted());
    let page = message(ChatRowsResultMessage {
        success: true,
        page: Some(json!({"rows": [user("u1", 1, "first")]})),
        ..ChatRowsResultMessage::new()
    });
    world
        .daemon
        .answer_in_turn("chat_rows", [Answer::Hold, Answer::Reply(page)]);
    let mut world = world;
    open(&mut world);
    emit(
        &mut world,
        [courier(
            1,
            true,
            timeline(json!([user("u2", 5, "now")]), Some(4)),
        )],
    );

    world.reconnect();

    assert_eq!(watches(&world).last().expect("a watch")["resume"], 1);
    assert_eq!(world.daemon.sent_of("chat_rows").len(), 2);
    assert_eq!(ids(&world), ["u1", "u2"]);
    assert!(chat(&world).whole());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_row_kind_it_does_not_know_is_skipped() {
    let mut world = World::start(Daemon::scripted());
    open(&mut world);
    let sticker = json!({"_tag": "sticker", "id": "x1", "entry": 2});
    let rows = json!([user("u1", 1, "hi"), sticker, answer("a1", 3, "hello")]);
    emit(&mut world, [courier(1, true, timeline(rows, None))]);
    emit(
        &mut world,
        [courier(
            2,
            false,
            change(json!([["a", ["rows", 2, "text"], "!"]])),
        )],
    );

    assert_eq!(ids(&world), ["u1", "a1"]);
    assert_eq!(
        held(&world)[1]["text"],
        "hello!",
        "ops still find their rows past it"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_closed_chat_reopens_with_what_it_held_until_its_courier_answers() {
    let mut world = opened();

    world.link().commands().close_chat(SESSION);
    world.settle();

    assert_eq!(
        world.daemon.sent_of("courier_close"),
        [json!({"cmd": "courier_close", "courier": COURIER})]
    );
    assert_eq!(chat(&world).live(), &Live::Closed);
    assert_eq!(ids(&world), ["u1", "a1"], "the app keeps what it held");

    open(&mut world);

    assert_eq!(ids(&world), ["u1", "a1"], "before its courier answers");
    assert_eq!(chat(&world).live(), &Live::Watching);
    assert_eq!(
        watches(&world).last().unwrap(),
        &json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER}),
        "the owner ended the courier, so the app asks for a fresh timeline"
    );
    let rows = json!([
        user("u1", 1, "hi"),
        answer("a1", 2, "hello"),
        user("u2", 3, "more")
    ]);
    emit(&mut world, [courier(1, true, timeline(rows, None))]);
    assert_eq!(ids(&world), ["u1", "a1", "u2"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_ended_courier_leaves_what_the_chat_held_until_it_opens_again() {
    let mut world = opened();

    world.daemon.emit(CourierEndedEvent {
        courier: COURIER.into(),
        reason: "the session closed".into(),
        ..CourierEndedEvent::new()
    });
    world.settle();

    assert_eq!(
        chat(&world).live(),
        &Live::Ended("the session closed".into())
    );
    assert_eq!(ids(&world), ["u1", "a1"]);
    world.reconnect();
    assert_eq!(
        watches(&world).len(),
        1,
        "an ended chat does not watch again on its own"
    );

    open(&mut world);
    assert_eq!(watches(&world).len(), 2);
    assert!(world.runtime_is_at_rest());
}

fn outpost(reach: &str) -> OutpostInfo {
    OutpostInfo {
        id: "studio".into(),
        name: "Studio".into(),
        destination: "studio:7777".into(),
        state: if reach == "reachable" {
            "connected"
        } else {
            "lost"
        }
        .into(),
        reach: reach.into(),
        state_since: "2026-11-30T12:00:00Z".into(),
        ..OutpostInfo::default()
    }
}

fn outposts(world: &mut World, reach: &str) {
    world.daemon.emit(OutpostsUpdatedMessage {
        outposts: vec![outpost(reach)],
        ..OutpostsUpdatedMessage::new()
    });
    world.settle();
}

fn ended(world: &mut World, reason: &str, outpost: Option<&str>) {
    world.daemon.emit(CourierEndedEvent {
        courier: COURIER.into(),
        reason: reason.into(),
        outpost: outpost.map(Into::into),
        ..CourierEndedEvent::new()
    });
    world.settle();
}

/// A chat at n 2 whose courier the home ended as the bridge to its outpost, Studio, closed.
fn away() -> World {
    let mut world = opened();
    let grow = courier(
        2,
        false,
        change(json!([["a", ["rows", 1, "text"], " two"]])),
    );
    emit(&mut world, [grow]);
    ended(&mut world, "the bridge to Studio closed", Some("studio"));
    outposts(&mut world, "unreachable");
    world
}

#[test]
fn a_chat_whose_outpost_went_away_watches_again_from_its_number_once_the_outpost_is_reachable() {
    let mut world = away();

    assert_eq!(
        chat(&world).live(),
        &Live::Away("studio".into()),
        "the app shows what it held as not live"
    );
    assert_eq!(ids(&world), ["u1", "a1"], "the app keeps what it held");
    assert_eq!(
        watches(&world).len(),
        1,
        "nothing watches while Studio is unreachable"
    );

    outposts(&mut world, "reachable");

    assert_eq!(
        watches(&world).last().unwrap(),
        &json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER, "resume": 2}),
        "the app watches again from the last message it applied"
    );
    assert_eq!(chat(&world).live(), &Live::Watching);
    let gap = courier(
        3,
        false,
        change(json!([["a", ["rows", 1, "text"], " three"]])),
    );
    emit(&mut world, [gap]);
    assert_eq!(
        held(&world)[1]["text"],
        "hello two three",
        "the gap applies"
    );
    assert_eq!(acks(&world), [1, 2, 3]);
    outposts(&mut world, "reachable");
    assert_eq!(
        watches(&world).len(),
        2,
        "a watching chat does not watch again"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_chat_whose_outpost_went_away_takes_a_fresh_timeline_when_the_owner_no_longer_keeps_it() {
    let mut world = away();
    outposts(&mut world, "reachable");

    let rows = json!([
        user("u1", 1, "hi"),
        answer("a1", 2, "hello two"),
        user("u2", 3, "more")
    ]);
    emit(&mut world, [courier(1, true, timeline(rows, None))]);

    assert_eq!(ids(&world), ["u1", "a1", "u2"]);
    assert_eq!(acks(&world), [1, 2, 1]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_chat_closed_while_its_outpost_was_away_does_not_watch_again_when_it_returns() {
    let mut world = away();

    world.link().commands().close_chat(SESSION);
    world.settle();
    outposts(&mut world, "reachable");
    world.reconnect();

    assert_eq!(chat(&world).live(), &Live::Closed);
    assert_eq!(watches(&world).len(), 1);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_chat_whose_session_closed_does_not_watch_again_when_its_outpost_is_reachable() {
    let mut world = opened();

    ended(&mut world, "the session closed", None);
    outposts(&mut world, "unreachable");
    outposts(&mut world, "reachable");

    assert_eq!(
        chat(&world).live(),
        &Live::Ended("the session closed".into())
    );
    assert_eq!(watches(&world).len(), 1);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_chat_whose_outpost_went_away_watches_again_on_a_new_connection() {
    let mut world = away();

    world.reconnect();

    assert_eq!(
        watches(&world).last().unwrap(),
        &json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER, "resume": 2}),
        "the home says again whether Studio is reachable"
    );
    assert!(world.runtime_is_at_rest());
}
