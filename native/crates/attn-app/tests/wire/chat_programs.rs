//! What the person does with one running call of a chat: stop it, or move it to the background.

use attn_testkit::{Answer, Daemon, Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::chat_tile::{
    COMPOSER, SESSION, change, chat_session, emit, focused, idle, press, refused, says, shown,
    start_as, talked, timeline,
};

const MOVE: &str = "tile.c.chat.call.background.p1";
const STOP: &str = "tile.c.chat.call.stop.p1";
const OVER: &str = "This call is no longer running.";

fn program(status: &str, can: &Value) -> Value {
    let mut row = json!({"_tag": "call", "id": "p1", "entry": 2, "kind": "execute", "name": "codemode",
        "subject": "return await tools.bash({command: 'make all'});", "summary": "Watch the build",
        "status": status});
    if !can.is_null() {
        row["can"] = can.clone();
    }
    row
}

fn user() -> Value {
    json!({"_tag": "user", "id": "u1", "entry": 1, "text": "Build it"})
}

fn working() -> Value {
    let mut state = idle();
    state["status"] = json!("working");
    state["stopTarget"] = json!({"conversation": "c1", "entry": 1});
    state
}

/// A chat at work whose program can be moved and stopped.
fn watching(daemon: Daemon) -> World {
    let mut world = start_as(daemon, chat_session(None));
    let rows = json!([user(), program("running", &json!(["stop", "background"]))]);
    emit(&mut world, 1, true, timeline(rows, working()));
    world
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key)));
    world.settle();
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

/// What the app asked with `cmd`, without the ids of the requests.
fn asked(world: &World, cmd: &str) -> Vec<Value> {
    let mut requests = world.daemon.sent_of(cmd);
    for request in &mut requests {
        request.as_object_mut().unwrap().remove("request_id");
    }
    requests
}

#[test]
fn a_program_moved_to_the_background_offers_only_stop_from_then_on() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_background", [Answer::Reply(talked())]);
    let mut world = watching(daemon);
    assert_eq!(shown(&world), ["u1", "p1"], "{}", world.screen());

    click(&mut world, MOVE);
    assert_eq!(
        asked(&world, "chat_background"),
        [json!({"cmd": "chat_background", "session_id": SESSION, "call": "p1"})]
    );
    change(
        &mut world,
        2,
        json!([["s", ["rows", 1], program("running", &json!(["stop"]))]]),
    );
    assert!(!has(&world, MOVE), "{}", world.screen());
    assert!(!world.screen().get(Target::key(STOP)).is("disabled"));
}

#[test]
fn a_program_stopped_in_front_is_named_alone_and_its_run_goes_on() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_stop", [Answer::Reply(talked())]);
    let mut world = watching(daemon);

    click(&mut world, STOP);
    assert_eq!(
        asked(&world, "chat_stop"),
        [json!({"cmd": "chat_stop", "session_id": SESSION, "call": "p1"})]
    );
    assert!(
        !world
            .screen()
            .get(Target::key("tile.c.chat.stop"))
            .is("disabled")
    );
    change(
        &mut world,
        2,
        json!([["s", ["rows", 1], program("interrupted", &json!(null))]]),
    );
    assert!(
        !has(&world, STOP) && !has(&world, MOVE),
        "{}",
        world.screen()
    );
}

#[test]
fn a_program_in_the_background_keeps_its_stop_after_its_call_answered() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_stop", [Answer::Reply(talked())]);
    let mut world = start_as(daemon, chat_session(None));
    let stop = json!(["stop"]);
    let mut state = idle();
    state["background"] = json!([in_background("p1", "Watch the build", &stop)]);
    let rows = json!([user(), program("done", &stop)]);
    emit(&mut world, 1, true, timeline(rows, state));

    assert!(!has(&world, MOVE), "{}", world.screen());
    assert!(
        world.runtime_is_at_rest(),
        "a program the person can stop draws nothing while the chat is idle"
    );
    click(&mut world, STOP);
    assert_eq!(
        asked(&world, "chat_stop"),
        [json!({"cmd": "chat_stop", "session_id": SESSION, "call": "p1"})]
    );
}

#[test]
fn a_stop_that_comes_too_late_says_why_in_homes_words_and_can_be_pressed_again() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_stop", [Answer::Reply(refused(OVER))]);
    let mut world = watching(daemon);

    click(&mut world, STOP);
    assert!(says(&world, OVER), "{}", world.screen());
    assert!(!world.screen().get(Target::key(STOP)).is("disabled"));
    assert!(!world.screen().get(Target::key(MOVE)).is("disabled"));
}

#[test]
fn a_row_that_home_no_longer_sends_says_that_its_program_is_over_when_its_stop_is_pressed() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_stop", [Answer::Reply(refused(OVER))]);
    let mut world = start_as(daemon, chat_session(None));
    let rows = json!([
        user(),
        program("done", &json!(["stop"])),
        {"_tag": "assistant", "id": "a1", "entry": 3, "text": "It is watched."},
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));
    change(
        &mut world,
        2,
        json!([["p", ["rows"], 0, 2, []], ["s", ["before"], 2]]),
    );
    assert_eq!(shown(&world), ["u1", "p1", "a1"], "{}", world.screen());

    click(&mut world, STOP);
    assert!(says(&world, OVER), "{}", world.screen());
}

#[test]
fn a_second_press_asks_nothing_until_home_answers_and_the_row_changes() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_background", [Answer::Hold]);
    let mut world = watching(daemon);

    click(&mut world, MOVE);
    click(&mut world, MOVE);
    click(&mut world, STOP);
    let request = world.daemon.sent_of("chat_background").remove(0);
    world.daemon.reply_to(&request, talked());
    world.settle();
    click(&mut world, MOVE);
    for key in [MOVE, STOP] {
        assert!(world.screen().get(Target::key(key)).is("disabled"), "{key}");
    }
    assert_eq!(world.daemon.sent_of("chat_background").len(), 1);
    assert!(world.daemon.sent_of("chat_stop").is_empty());
}

#[test]
fn a_call_that_offers_nothing_has_no_button_whatever_its_status_says() {
    let mut world = start_as(Daemon::scripted(), chat_session(None));
    let rows = json!([user(), program("running", &json!(null))]);
    emit(&mut world, 1, true, timeline(rows, working()));
    click(&mut world, "tile.c.chat.live_calls");
    assert_eq!(shown(&world), ["u1", "p1"], "{}", world.screen());
    assert!(
        !has(&world, STOP) && !has(&world, MOVE),
        "{}",
        world.screen()
    );
}

#[test]
fn tab_reaches_both_buttons_which_say_their_call_and_typing_then_goes_to_the_composer() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_stop", [Answer::Reply(talked())]);
    let mut world = watching(daemon);
    for (key, name) in [
        (MOVE, "Move to background: Watch the build"),
        (STOP, "Stop: Watch the build"),
    ] {
        let node = world.screen().get(Target::key(key));
        assert_eq!(node.role, "button", "{key}");
        assert_eq!(node.name.as_deref(), Some(name));
    }

    let mut stops = Vec::new();
    while focused(&world).as_deref() != Some(STOP) {
        press(&mut world, Key::Tab);
        let stop = focused(&world);
        assert!(!stops.contains(&stop), "{stops:?} repeat before {STOP}");
        stops.push(stop);
    }
    assert!(stops.contains(&Some(MOVE.to_owned())), "{stops:?}");
    press(&mut world, Key::Text(" ".into()));
    assert_eq!(asked(&world, "chat_stop").len(), 1);
    change(
        &mut world,
        2,
        json!([["s", ["rows", 1], program("interrupted", &json!(null))]]),
    );
    world.gesture(|app| app.type_text("next"));
    world.settle();
    let composer = world.screen().get(Target::key(COMPOSER));
    assert_eq!(composer.value.as_deref(), Some("next"));
}

fn in_background(id: &str, said: &str, can: &Value) -> Value {
    let mut task = json!({"id": id, "call": id, "kind": "command", "description": said,
                          "since": attn_testkit::WALL_START_MS});
    if !can.is_null() {
        task["can"] = can.clone();
    }
    task
}

#[test]
fn the_list_of_work_in_the_background_stops_a_program_whose_row_is_not_loaded() {
    const LISTED: &str = "tile.c.chat.background.stop.p1";
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_stop",
        [Answer::Reply(refused(OVER)), Answer::Reply(talked())],
    );
    let mut world = start_as(daemon, chat_session(None));
    let watch = in_background("p1", "Watch the build", &json!(["stop"]));
    let mut state = idle();
    state["background"] = json!([watch, in_background("c2", "Run the tests", &json!(null))]);
    emit(&mut world, 1, true, timeline(json!([user()]), state));
    click(&mut world, "tile.c.chat.background");

    assert!(!has(&world, "tile.c.chat.background.stop.c2"));
    let stop = world.screen().get(Target::key(LISTED));
    assert_eq!(stop.name.as_deref(), Some("Stop: Watch the build"));
    click(&mut world, LISTED);
    assert!(says(&world, OVER), "{}", world.screen());
    click(&mut world, LISTED);
    let stop = json!({"cmd": "chat_stop", "session_id": SESSION, "call": "p1"});
    assert_eq!(asked(&world, "chat_stop"), [stop.clone(), stop]);

    change(
        &mut world,
        2,
        json!([["s", ["state", "background"], [watch]]]),
    );
    assert!(
        world.screen().get(Target::key(LISTED)).is("disabled"),
        "the one task left keeps its button, which waits for the program to end"
    );
}

#[test]
fn a_stop_asked_in_the_list_holds_the_button_of_the_row_too() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_stop", [Answer::Hold]);
    let mut world = start_as(daemon, chat_session(None));
    let stop = json!(["stop"]);
    let mut state = idle();
    state["background"] = json!([in_background("p1", "Watch the build", &stop)]);
    let rows = json!([user(), program("done", &stop)]);
    emit(&mut world, 1, true, timeline(rows, state));

    click(&mut world, "tile.c.chat.background.stop.p1");
    click(&mut world, STOP);
    assert_eq!(asked(&world, "chat_stop").len(), 1);
    assert!(world.screen().get(Target::key(STOP)).is("disabled"));
}

#[test]
fn a_program_moved_from_a_row_that_home_no_longer_sends_can_be_stopped_in_the_list() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_background", [Answer::Reply(talked())]);
    let mut world = watching(daemon);
    let said = json!({"_tag": "assistant", "id": "a1", "entry": 3, "text": "Still building."});
    change(
        &mut world,
        2,
        json!([["p", ["rows"], 0, 2, [said]], ["s", ["before"], 3]]),
    );

    click(&mut world, MOVE);
    assert_eq!(asked(&world, "chat_background").len(), 1);
    let watch = in_background("p1", "Watch the build", &json!(["stop"]));
    change(
        &mut world,
        3,
        json!([["s", ["state", "background"], [watch]]]),
    );
    let stop = world
        .screen()
        .get(Target::key("tile.c.chat.background.stop.p1"));
    assert!(!stop.is("disabled"), "{}", world.screen());
}
