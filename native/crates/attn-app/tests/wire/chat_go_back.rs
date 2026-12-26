use std::time::Duration;

use attn_testkit::{Answer, Daemon, Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::chat_pictures::{attached, composed};
use super::chat_tile::{
    COURIER, SESSION, chat_session, draft_saves, emit, focused, idle, press, says, shown, start_as,
    talked,
};

const COMPOSER: &str = "tile.c.chat.composer";
const DECK: &str = "tile.c.chat.deck";

fn said(id: &str, entry: i64, text: &str) -> Value {
    json!({"_tag": "user", "id": id, "entry": entry, "text": text, "back": {"brings_back": true}})
}

fn answer(id: &str, entry: i64, text: &str) -> Value {
    json!({"_tag": "assistant", "id": id, "entry": entry, "text": text})
}

fn three_turns() -> Vec<Value> {
    let mut second = said("u3", 3, "Add a test for [Picture 1]");
    second["pictures"] =
        json!([{"id": "p1", "media_type": "image/png", "width": 40, "height": 30}]);
    vec![
        said("u1", 1, "Fix the parser"),
        answer("a2", 2, "The parser is fixed."),
        second,
        answer("a4", 4, "The test is there."),
        said("u5", 5, "Rename it"),
        answer("a6", 6, "Renamed."),
    ]
}

fn withdrew(mut rows: Vec<Value>, request: &Value, words: &str) -> Vec<Value> {
    let row = (rows.iter_mut().find(|row| row["_tag"] == "went_back")).unwrap();
    row["requestId"] = request.clone();
    row["withdrawn"] = json!([{"text": words}]);
    rows
}

fn went_back(turns: usize, brings_back: bool) -> Value {
    json!({"_tag": "went_back", "id": "g7", "entry": 7, "turns": turns, "brings_back": brings_back})
}

fn after_going_back(brings_back: bool) -> Vec<Value> {
    let mut rows = three_turns();
    rows.truncate(2);
    rows.extend([
        went_back(2, brings_back),
        said("u8", 8, "Add a benchmark"),
        answer("a9", 9, "The benchmark runs."),
    ]);
    rows
}

fn holds(world: &mut World, n: i64, conversation: &str, rows: Vec<Value>) {
    let timeline = json!([{"_tag": "timeline", "timeline": {
        "conversation": conversation, "rows": rows, "state": idle(),
    }}]);
    emit(world, n, true, timeline);
}

fn opened(daemon: Daemon) -> World {
    daemon.on("attachment_get", |_| Vec::<Value>::new());
    let mut world = start_as(daemon, chat_session(None));
    holds(&mut world, 1, "c1", three_turns());
    world
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key.to_owned())));
    world.settle();
}

fn go_back_to(world: &mut World, row: &str) {
    click(world, &format!("tile.c.chat.back.{row}"));
}

fn types(world: &mut World, text: &str) {
    world.gesture(|app| app.type_text(text));
    world.settle();
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key.to_owned())).is_some()
}

fn refused(why: &str) -> Value {
    json!({"event": "chat_result", "success": false, "error": why})
}

#[test]
fn going_back_folds_the_turns_that_leave_cancel_returns_the_draft_and_the_swap_brings_the_turns_back()
 {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    daemon.answer_in_turn("chat_bring_back", [Answer::Reply(talked())]);
    let mut world = opened(daemon);
    let all = shown(&world);
    types(&mut world, "Half a thought");

    go_back_to(&mut world, "u3");
    assert_eq!(shown(&world), ["u1", "a2", "fold"]);
    assert_eq!(composed(&world), "Add a test for Picture 1");
    assert_eq!(attached(&world), ["p1"]);
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));

    press(&mut world, Key::Escape);
    assert_eq!(shown(&world), all);
    assert_eq!(composed(&world), "Half a thought");
    assert!(attached(&world).is_empty());

    go_back_to(&mut world, "u3");
    types(&mut world, " and a benchmark");
    click(&mut world, "tile.c.chat.send");
    let sent = world.daemon.sent_of("chat_send");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["back_to"], 3);
    assert_eq!(
        sent[0]["text"],
        "Add a test for [Picture 1] and a benchmark"
    );
    assert_eq!(sent[0]["pictures"], json!(["p1"]));
    assert_eq!(composed(&world), "Half a thought");
    assert_eq!(shown(&world), ["u1", "a2", "fold"]);
    assert!(!has(&world, "tile.c.chat.deck.cancel"));

    holds(&mut world, 2, "c2", after_going_back(true));
    assert_eq!(shown(&world), ["u1", "a2", "g7", "u8", "a9"]);
    draft_saves(&mut world);
    assert!(world.comes_to_rest());

    click(&mut world, "tile.c.chat.bring_back.g7");
    let brought = world.daemon.sent_of("chat_bring_back");
    assert_eq!(brought.len(), 1);
    assert_eq!(brought[0]["session_id"], SESSION);
    assert_eq!(brought[0]["go_back"], 7);
    let mut rows = three_turns();
    rows.insert(2, went_back(1, true));
    holds(&mut world, 3, "c3", rows);
    assert_eq!(
        shown(&world),
        ["u1", "a2", "g7", "u3", "a4", "u5", "a6"],
        "the turns are back and their deck holds the turn they replaced"
    );
    assert!(world.comes_to_rest());
}

/// The left edges that the part keyed `key` passed through while the chat took `rows`.
fn slides(
    world: &mut World,
    key: &str,
    (n, conversation): (i64, &str),
    rows: Vec<Value>,
) -> Vec<f32> {
    let load = json!([{"_tag": "timeline", "timeline": {
        "conversation": conversation, "rows": rows, "state": idle(),
    }}]);
    let rec = world.record(60.0, 1.0, |daemon, _| {
        daemon.deliver(COURIER, n, true, &load)
    });
    let track = (rec.tracks.iter())
        .find(|track| track.path.ends_with(key))
        .unwrap_or_else(|| panic!("{key} is drawn"));
    track.frames.iter().map(|(_, at)| at.rect[0]).collect()
}

#[test]
fn the_turns_fly_into_the_line_when_the_chat_goes_back_and_hold_still_under_reduce_motion() {
    for reduced in [false, true] {
        let daemon = Daemon::scripted();
        daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
        let mut world = opened(daemon);
        if reduced {
            world.reduce_motion();
        }
        go_back_to(&mut world, "u3");
        press(&mut world, Key::Enter);

        let card = "tile.c.chat.aside.g7.chat.sess-chat.u3.turn";
        let lefts = slides(&mut world, card, (2, "c2"), after_going_back(true));
        let (from, to) = (lefts[0], lefts[lefts.len() - 1]);
        let between = from.min(to) + 1.0..from.max(to) - 1.0;
        assert_eq!(
            lefts.iter().any(|left| between.contains(left)),
            !reduced,
            "with Reduce Motion {reduced}: {lefts:?}"
        );
    }
}

#[test]
fn a_refused_go_back_keeps_the_words_the_pictures_and_the_draft_that_was_there() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_send",
        [Answer::Reply(refused("Claude Code is not running"))],
    );
    let mut world = opened(daemon);
    types(&mut world, "Half a thought");
    go_back_to(&mut world, "u3");
    types(&mut world, " and a benchmark");
    press(&mut world, Key::Enter);

    assert!(says_anywhere(&world, "Claude Code is not running"));
    assert_eq!(composed(&world), "Add a test for Picture 1 and a benchmark");
    assert_eq!(attached(&world), ["p1"]);
    assert_eq!(shown(&world), ["u1", "a2", "fold"]);

    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), "Half a thought");
    assert_eq!(shown(&world).len(), 6);
}

#[test]
fn a_go_back_that_fails_after_it_was_taken_keeps_the_words_and_says_why() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = opened(daemon);
    let all = shown(&world);
    types(&mut world, "Half a thought");
    go_back_to(&mut world, "u3");
    types(&mut world, " and a benchmark");
    press(&mut world, Key::Enter);
    let sent = world.daemon.sent_of("chat_send").remove(0);

    let why = "The chat did not go back: the session is gone";
    let mut rows = three_turns();
    rows.push(json!({
        "_tag": "notice", "id": "n7", "entry": 7, "event": "interrupted", "text": why,
        "author": {"id": "ada", "name": "ada"}, "requestId": sent["request_id"],
        "withdrawn": [{"author": {"id": "ada", "name": "ada"}, "text": sent["text"],
                       "pictures": three_turns()[2]["pictures"]}],
    }));
    holds(&mut world, 2, "c1", rows);
    assert!(says_anywhere(&world, why));
    assert_eq!(composed(&world), "Add a test for Picture 1 and a benchmark");
    assert_eq!(attached(&world), ["p1"]);

    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), "Half a thought");
    assert_eq!(shown(&world)[..all.len()], all[..]);
}

#[test]
fn words_that_waited_when_the_chat_went_back_come_back_to_the_composer_once() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = opened(daemon);
    go_back_to(&mut world, "u5");
    press(&mut world, Key::Enter);
    let request = world.daemon.sent_of("chat_send")[0]["request_id"].clone();

    let rows = withdrew(after_going_back(true), &request, "And update the docs");
    holds(&mut world, 2, "c2", rows.clone());
    assert_eq!(composed(&world), "And update the docs");
    holds(&mut world, 3, "c2", rows);
    assert_eq!(composed(&world), "And update the docs");
}

#[test]
fn a_final_go_back_has_no_way_back_and_its_deck_opens_the_turns_to_read() {
    let daemon = Daemon::scripted();
    let aside = three_turns().split_off(2);
    daemon.answer_in_turn("chat_rows", [Answer::Rows(json!({"rows": aside}))]);
    let mut world = opened(daemon);
    holds(&mut world, 2, "c2", after_going_back(false));
    assert!(!has(&world, "tile.c.chat.bring_back.g7"));

    click(&mut world, "tile.c.chat.aside.g7");
    let read = world.daemon.sent_of("chat_rows");
    assert_eq!(read.len(), 1);
    assert_eq!(
        (&read[0]["aside"], &read[0]["from"]),
        (&json!(7), &json!(1))
    );
    assert!(read[0].get("to").is_none() && read[0].get("work").is_none());
    assert!(says(&world, "The test is there."));
    assert!(
        !has(&world, "tile.c.chat.back.u3"),
        "a turn that was set aside is only there to read"
    );

    click(&mut world, "tile.c.chat.aside.g7");
    assert!(!says(&world, "The test is there."));
    assert!(world.comes_to_rest());
}

#[test]
fn escape_twice_goes_back_to_the_last_message_and_the_brackets_move_the_point() {
    let mut world = opened(Daemon::scripted());
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();

    press(&mut world, Key::Escape);
    world.advance(Duration::from_secs(1));
    press(&mut world, Key::Escape);
    assert!(!has(&world, DECK), "two slow presses do not go back");
    press(&mut world, Key::Escape);
    assert_eq!(shown(&world), ["u1", "a2", "u3", "a4", "fold"]);
    assert_eq!(composed(&world), "Rename it");

    types(&mut world, "[");
    assert_eq!(shown(&world), ["u1", "a2", "fold"]);
    types(&mut world, "]");
    assert_eq!(composed(&world), "Rename it");
    types(&mut world, " [soon]");
    assert_eq!(composed(&world), "Rename it [soon]");
    draft_saves(&mut world);
    assert!(world.comes_to_rest());
}

fn says_anywhere(world: &World, words: &str) -> bool {
    world.screen().to_string().contains(words)
}
