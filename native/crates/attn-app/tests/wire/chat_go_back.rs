use std::time::Duration;

use attn_testkit::{Answer, Daemon, Driver, Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::chat_pictures::{attached, composed, paste, png, taken};
use super::chat_tile::{
    COURIER, SESSION, chat_session, draft_saves, emit, focused, idle, press, press_chord, says,
    shown, start_as, talked, timeline,
};

const COMPOSER: &str = "tile.c.chat.composer";
const DECK: &str = "tile.c.chat.deck";

fn said(id: &str, entry: i64, text: &str) -> Value {
    json!({"_tag": "user", "id": id, "entry": entry, "text": text, "back": {"brings_back": true, "note": false}})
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
    row["withdrawn"] = json!([{"author": {"id": "ada", "name": "ada"}, "text": words}]);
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
    let mut world = summarizes(daemon, vec![Answer::Reply(wrote(TRIED))]);
    let all = shown(&world);
    types(&mut world, "Half a thought");
    go_back_to(&mut world, "u3");
    click(&mut world, ASK);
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
    holds(&mut world, 3, "c1", rows);
    assert!(says_anywhere(&world, why));
    assert_eq!(composed(&world), "Add a test for Picture 1 and a benchmark");
    assert_eq!(attached(&world), ["p1"]);
    assert_eq!(summary_said(&world).as_deref(), Some(TRIED));

    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), "Half a thought");
    assert_eq!(shown(&world)[..all.len()], all[..]);
}

#[test]
fn stashing_the_words_for_a_go_back_discards_no_picture_of_the_chat_or_of_the_draft_before() {
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", taken);
    daemon.on_file_open(|_| Ok(png(40, 30)));
    let mut world = opened(daemon);
    types(&mut world, "Half a thought");
    let mine = paste(&mut world, &png(40, 30));
    go_back_to(&mut world, "u3");
    let other = paste(&mut world, &png(40, 30));
    assert_eq!(attached(&world), ["p1", other.as_str()]);

    press_chord(&mut world, "mod+s");
    assert_eq!(composed(&world), "");
    let discarded = world.daemon.sent_of("attachment_discard");
    let discarded: Vec<&Value> = discarded.iter().map(|r| &r["attachment_id"]).collect();
    assert_eq!(discarded, [&json!(other)]);

    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), "Half a thought Picture 1 ");
    assert_eq!(attached(&world), [mine]);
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

const SUMMARY: &str = "tile.c.chat.summary";
const ASK: &str = "tile.c.chat.summary.ask";
const WORDS: &str = "tile.c.chat.summary.words";
const TRIED: &str = "The test ran in 40 ms.";

/// A chat whose agent can summarize, with these answers to each request for a summary in turn.
fn summarizes(daemon: Daemon, answers: Vec<Answer>) -> World {
    daemon.answer_in_turn("chat_note", answers);
    let mut world = opened(daemon);
    let mut rows = three_turns();
    for row in rows.iter_mut().filter(|row| row["_tag"] == "user") {
        row["back"]["note"] = json!(true);
    }
    holds(&mut world, 2, "c1", rows);
    world
}

fn wrote(note: &str) -> Value {
    json!({"event": "chat_result", "success": true, "note": note})
}

fn could_not_write(why: &str) -> Value {
    json!({"event": "chat_result", "success": false, "error": why})
}

fn summary_said(world: &World) -> Option<String> {
    (world.screen().find(Target::key(WORDS))).map(|node| node.value.clone().unwrap_or_default())
}

#[test]
fn a_summary_that_is_asked_for_can_be_edited_and_goes_with_the_message_that_goes_back() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = summarizes(daemon, vec![Answer::Hold]);
    go_back_to(&mut world, "u3");
    assert!(world.daemon.sent_of("chat_note").is_empty());

    click(&mut world, ASK);
    let asked = world.daemon.sent_of("chat_note").remove(0);
    assert_eq!(
        (&asked["session_id"], &asked["back_to"]),
        (&json!(SESSION), &json!(3))
    );
    assert!(has(&world, SUMMARY) && !has(&world, ASK));
    types(&mut world, " and a benchmark");
    press(&mut world, Key::Enter);
    assert!(
        world.daemon.sent_of("chat_send").is_empty(),
        "nothing is sent before the summary is there"
    );

    world.daemon.reply_to(&asked, wrote(TRIED));
    world.settle();
    assert_eq!(summary_said(&world).as_deref(), Some(TRIED));
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    click(&mut world, WORDS);
    press(&mut world, Key::End);
    types(&mut world, " It passed.");
    click(&mut world, "tile.c.chat.send");
    let sent = world.daemon.sent_of("chat_send").remove(0);
    assert_eq!(sent["note"], "The test ran in 40 ms. It passed.");
    assert_eq!(sent["back_to"], 3);

    let mut rows = after_going_back(true);
    rows[2]["note"] = sent["note"].clone();
    holds(&mut world, 3, "c2", rows);
    assert!(says(&world, "It passed."));
    draft_saves(&mut world);
    assert!(world.comes_to_rest());
}

#[test]
fn the_cards_that_fly_into_a_go_back_never_cover_its_words() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = opened(daemon);
    go_back_to(&mut world, "u3");
    press(&mut world, Key::Enter);
    let went_back = json!([{"_tag": "timeline", "timeline": {
        "conversation": "c2", "rows": after_going_back(true), "state": idle(),
    }}]);
    let rec = world.record(60.0, 0.6, |daemon, _| {
        daemon.deliver(COURIER, 2, true, &went_back);
    });
    let tracks = || rec.tracks.iter();
    let cards = || tracks().filter(|track| track.path.contains(".chat.aside.g7.deck."));
    let mut seen = 0;
    for words in tracks().filter(|track| track.text.as_deref() == Some("2 messages set aside")) {
        for (frame, at) in &words.frames {
            for card in cards().filter_map(|card| card.at(*frame)) {
                seen += 1;
                assert!(
                    at.draw_order > card.draw_order,
                    "a card covers the words in frame {frame}"
                );
            }
        }
    }
    assert!(seen > 0, "the go-back shows its words and its cards");
}

fn went_back_twice() -> Vec<Value> {
    let mut rows = after_going_back(true);
    rows[2]["turns"] = json!(1);
    rows[2]["said"] = json!("Add a test for [Picture 1]");
    rows[2]["note"] = json!(TRIED);
    let long: Vec<String> = (1..=5).map(|i| format!("- Finding {i}")).collect();
    let second = json!({"_tag": "went_back", "id": "g10", "entry": 10, "turns": 2,
                        "brings_back": true, "said": "Rename it", "note": long.join("\n")});
    rows.insert(3, second);
    rows
}

fn name_of(world: &World, key: &str) -> Option<String> {
    world.screen().get(Target::key(key.to_owned())).name
}

#[test]
fn go_backs_in_a_row_stand_as_one_card_and_each_opens_its_own_turns() {
    let daemon = Daemon::scripted();
    let aside = three_turns().split_off(4);
    daemon.answer_in_turn("chat_rows", [Answer::Rows(json!({"rows": aside}))]);
    let mut world = opened(daemon);
    holds(&mut world, 2, "c2", went_back_twice());
    for words in ["1 message set aside", "2 messages set aside", "· Rename it"] {
        assert!(says(&world, words), "{words}");
    }
    assert!(says(&world, "· Add a test for Picture 1"));
    let row = |id: &str| format!("chat.{SESSION}.{id}");
    let [_, y, _, height] = world.rect("tile.c.chat.summary.g7");
    let apart = world.rect(&row("g10"))[1] - (y + height);
    assert!(
        apart.abs() < 1.0,
        "one card holds both, but {apart} px part them"
    );

    click(&mut world, "tile.c.chat.aside.g7");
    assert_eq!(world.daemon.sent_of("chat_rows")[0]["aside"], 7);
    let rows = shown(&world);
    let at = |id: &str| rows.iter().position(|row| row == id).unwrap();
    assert!(
        at("g7") < at("g7/u5") && at("g7/a6") < at("g10"),
        "{rows:?}"
    );
    click(&mut world, "tile.c.chat.aside.g7");
    assert!(!says(&world, "Renamed."));

    let wide = world.rect("tile.c.chat.bring_back.g7")[2];
    world.resize((700.0, 900.0));
    world.settle();
    let narrow = world.rect("tile.c.chat.bring_back.g7")[2];
    assert!(narrow < wide / 2.0, "a narrow chat shows the icon alone");
    let names =
        ["tile.c.chat.aside.g7", "tile.c.chat.bring_back.g7"].map(|key| name_of(&world, key));
    assert_eq!(
        names,
        [Some("Read".to_owned()), Some("Bring back".to_owned())]
    );
    assert!(says(&world, "2 messages set aside"));
}

#[test]
fn a_long_summary_that_was_sent_shows_its_start_until_all_of_it_is_asked_for() {
    let mut world = opened(Daemon::scripted());
    holds(&mut world, 2, "c2", went_back_twice());
    let (short, long) = ("tile.c.chat.summary.g7", "tile.c.chat.summary.g10");
    assert!(has(&world, short) && !has(&world, &format!("{short}.all")));
    let height = |world: &mut World| world.rect(long)[3];
    let start = height(&mut world);
    click(&mut world, &format!("{long}.all"));
    assert!(height(&mut world) > start);
    click(&mut world, &format!("{long}.all"));
    assert_eq!(height(&mut world), start);
    draft_saves(&mut world);
    assert!(world.comes_to_rest());
}

#[test]
fn a_summary_that_fails_is_removed_or_is_not_offered_leaves_going_back_as_it_was() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let answers = vec![
        Answer::Reply(could_not_write("Claude Code did not answer")),
        Answer::Hold,
    ];
    let mut world = summarizes(daemon, answers);
    go_back_to(&mut world, "u3");
    click(&mut world, ASK);
    assert!(says_anywhere(&world, "Claude Code did not answer"));
    types(&mut world, "[");
    assert_eq!(shown(&world), ["fold"]);
    types(&mut world, "]");
    assert_eq!(shown(&world), ["u1", "a2", "fold"]);

    click(&mut world, ASK);
    let asked = world.daemon.sent_of("chat_note").remove(1);
    click(&mut world, "tile.c.chat.summary.remove");
    world.daemon.reply_to(&asked, wrote(TRIED));
    world.settle();
    assert!(
        summary_said(&world).is_none(),
        "a removed summary stays away"
    );

    press(&mut world, Key::Enter);
    let sent = world.daemon.sent_of("chat_send").remove(0);
    assert_eq!(sent["back_to"], 3);
    assert!(sent.get("note").is_none());

    let mut world = opened(Daemon::scripted());
    go_back_to(&mut world, "u3");
    assert!(has(&world, DECK) && !has(&world, ASK));
}

#[test]
fn a_refused_go_back_keeps_its_summary_and_escape_in_the_summary_cancels() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(refused("Not now"))]);
    let mut world = summarizes(daemon, vec![Answer::Reply(wrote(TRIED))]);
    types(&mut world, "Half a thought");
    go_back_to(&mut world, "u3");
    click(&mut world, ASK);
    press(&mut world, Key::Enter);
    assert!(says_anywhere(&world, "Not now"));
    assert_eq!(summary_said(&world).as_deref(), Some(TRIED));

    click(&mut world, WORDS);
    press(&mut world, Key::Escape);
    assert!(!has(&world, DECK) && !has(&world, SUMMARY));
    assert_eq!(composed(&world), "Half a thought");
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
}

#[test]
fn a_chat_that_changes_behind_a_covered_window_ends_the_summary_without_a_crash() {
    let mut world = summarizes(Daemon::scripted(), vec![Answer::Reply(wrote(TRIED))]);
    world.focus_window(true);
    go_back_to(&mut world, "u3");
    click(&mut world, ASK);
    click(&mut world, WORDS);
    assert_eq!(focused(&world).as_deref(), Some(WORDS));

    world.cover(true);
    let load = json!([{"_tag": "timeline", "timeline": {
        "conversation": "c2", "rows": after_going_back(true), "state": idle(),
    }}]);
    world.daemon.deliver(COURIER, 3, true, &load);
    world.wake_covered();
    world.focus_window(false);
    world.cover(false);
    world.focus_window(true);
    assert!(!has(&world, DECK) && !has(&world, SUMMARY));
    types(&mut world, "Go on");
    assert_eq!(composed(&world), "Go on");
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
    world.gesture(|app| app.move_to((5.0, 5.0)));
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

fn tall_turns() -> Vec<Value> {
    (0..6i64)
        .flat_map(|turn| {
            let long: Vec<String> = (0..9)
                .map(|line| format!("Line {line} of answer {turn}."))
                .collect();
            [
                said(
                    &format!("t{turn}"),
                    turn * 2 + 1,
                    &format!("Question {turn}"),
                ),
                answer(&format!("r{turn}"), turn * 2 + 2, &long.join("\n\n")),
            ]
        })
        .collect()
}

fn tall_line(turns: usize) -> Value {
    json!({"_tag": "went_back", "id": "g20", "entry": 20, "turns": turns, "brings_back": true})
}

fn tall_after_going_back() -> Vec<Value> {
    let mut rows = tall_turns();
    rows.truncate(8);
    rows.extend([
        tall_line(2),
        said("t8", 21, "Question 4 again"),
        answer("r8", 22, "Done."),
    ]);
    rows
}

fn tall_brought_back() -> Vec<Value> {
    let mut rows = tall_turns();
    rows.insert(8, tall_line(1));
    rows
}

fn scrolls_up(world: &mut World, points: f32) {
    world.gesture(|app| app.runtime.wheel(700.0, 300.0, points));
    world.settle();
}

/// Records `change` and holds that the first `stay` turns of the chat move in one direction, that
/// some of them show in each frame, and that all rest in its last quarter. With Reduce Motion they take
/// their new places in one step.
fn turns_that_stay_move_once(
    world: &mut World,
    (what, stay, reduced): (&str, usize, bool),
    change: impl FnOnce(&Daemon, &mut Driver),
) {
    let rec = world.record(30.0, 1.0, change);
    let staying: Vec<String> = (0..stay)
        .flat_map(|turn| ["t", "r"].map(|row| format!("/chat.{SESSION}.{row}{turn}")))
        .collect();
    let mut held = vec![false; rec.frames];
    let tracks = rec.tracks.iter();
    for track in tracks.filter(|track| staying.iter().any(|row| track.path.ends_with(row))) {
        let shows = track.frames.iter().filter(|(_, at)| at.vis[3] > 0.0);
        let tops: Vec<(usize, f32)> = shows.map(|(frame, at)| (*frame, at.rect[1])).collect();
        tops.iter().for_each(|(frame, _)| held[*frame] = true);
        let steps: Vec<(usize, f32)> = (tops.windows(2))
            .map(|pair| (pair[1].0, pair[1].1 - pair[0].1))
            .filter(|(_, step)| step.abs() > 0.01)
            .collect();
        let told = format!("{what}, Reduce Motion {reduced}: {} {tops:?}", track.path);
        assert!(
            steps.iter().all(|(_, step)| *step < 0.5) || steps.iter().all(|(_, step)| *step > -0.5),
            "a turn that stays turns around. {told}"
        );
        let big = || steps.iter().filter(|(_, step)| step.abs() > 0.5);
        assert!(
            big().all(|(frame, _)| *frame < rec.frames * 3 / 4),
            "a turn that stays is late to its place. {told}"
        );
        assert!(!reduced || big().count() <= 1, "a turn slides. {told}");
    }
    assert!(
        held.iter().all(|held| *held),
        "{what}: no turn that stays shows in {held:?}"
    );
}

fn tall_world(reduced: bool) -> World {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let swaps = [Answer::Reply(talked()), Answer::Reply(talked())];
    daemon.answer_in_turn("chat_bring_back", swaps);
    let mut world = opened(daemon);
    holds(&mut world, 2, "c2", tall_turns());
    if reduced {
        world.reduce_motion();
    }
    world
}

#[test]
fn choosing_moving_and_canceling_a_point_in_a_tall_chat_keep_the_turns_that_stay_in_view() {
    let foot = ("a message at the foot of the view", 860.0, 4, "back.t4");
    let starts = [
        (("the last message at the end", 0.0, 5, "back.t5"), false),
        (
            ("a message in the middle of the view", 700.0, 4, "back.t4"),
            false,
        ),
        (foot, false),
        (foot, true),
        (
            ("the last message from the start", 3000.0, 5, "back"),
            false,
        ),
    ];
    for ((from, up, stay, button), reduced) in starts {
        let mut world = tall_world(reduced);
        scrolls_up(&mut world, up);
        let button = format!("tile.c.chat.{button}");
        let moves = |world: &mut World, what: &str, stay, change: &dyn Fn(&mut Driver)| {
            let told = format!("{what} {from}");
            turns_that_stay_move_once(world, (&told, stay, reduced), |_, app| change(app));
        };
        moves(&mut world, "choose", stay, &|app| {
            app.click(Target::key(button.clone()));
        });
        assert!(has(&world, DECK), "{from}: the deck shows");
        assert!(!has(&world, "tile.c.chat.scroll_to_end"), "{from}");
        moves(&mut world, "[ after", stay - 1, &|app| app.type_text("["));
        moves(&mut world, "] after", stay - 1, &|app| app.type_text("]"));
        moves(&mut world, "cancel after", stay, &|app| app.press("escape"));
    }
}

#[test]
fn sending_and_bringing_back_in_a_tall_chat_keep_the_turns_that_stay_in_view() {
    for (up, reduced) in [(0.0, false), (120.0, false), (120.0, true)] {
        let mut world = tall_world(reduced);
        click(&mut world, "tile.c.chat.back");
        types(&mut world, "[");
        press(&mut world, Key::Enter);
        let takes = |world: &mut World, what: &str, n: i64, rows: Vec<Value>| {
            let load = json!([{"_tag": "timeline", "timeline": {
                "conversation": format!("c{n}"), "rows": rows, "state": idle(),
            }}]);
            let told = format!("{what}, scrolled up {up}");
            turns_that_stay_move_once(world, (&told, 4, reduced), |daemon, _| {
                daemon.deliver(COURIER, n, true, &load);
            });
        };
        takes(&mut world, "send", 3, tall_after_going_back());
        scrolls_up(&mut world, up);
        click(&mut world, "tile.c.chat.bring_back.g20");
        takes(&mut world, "bring back", 4, tall_brought_back());
        click(&mut world, "tile.c.chat.bring_back.g20");
        takes(&mut world, "bring back again", 5, tall_after_going_back());
    }
}

const FILES: &str = "tile.c.chat.deck.files";

fn files_since(changes: i64, left_out: i64) -> Value {
    json!({"event": "chat_result", "success": true,
           "files": {"changes": changes, "added": 6, "removed": 40, "left_out": left_out}})
}

fn asks_for_files(daemon: Daemon, answers: Vec<Answer>) -> World {
    daemon.answer_in_turn("chat_point_files", answers);
    opened(daemon)
}

#[test]
fn files_that_changed_since_the_message_go_back_with_it_once_the_person_says_so() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_send",
        [
            Answer::Reply(refused("another agent works in this folder")),
            Answer::Reply(talked()),
        ],
    );
    let answers = vec![Answer::Reply(files_since(3, 2)), Answer::Hold];
    let mut world = asks_for_files(daemon, answers);
    go_back_to(&mut world, "u3");
    let asked = world.daemon.sent_of("chat_point_files").remove(0);
    assert_eq!(
        (&asked["session_id"], &asked["back_to"]),
        (&json!(SESSION), &json!(3))
    );
    assert_eq!(name_of(&world, FILES).as_deref(), Some("3 files stay"));
    click(&mut world, FILES);
    assert_eq!(name_of(&world, FILES).as_deref(), Some("3 files go back"));
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));

    press(&mut world, Key::Enter);
    assert!(says_anywhere(&world, "another agent works in this folder"));
    assert_eq!(world.daemon.sent_of("chat_point_files").len(), 2);
    assert_eq!(
        name_of(&world, FILES).as_deref(),
        Some("Files go back"),
        "the choice stands while attn counts the files again"
    );

    press(&mut world, Key::Enter);
    let sent = world.daemon.sent_of("chat_send");
    assert_eq!(sent.len(), 2);
    for sent in &sent {
        assert_eq!(
            (&sent["back_to"], &sent["restore_files"]),
            (&json!(3), &json!(true))
        );
    }

    let mut rows = after_going_back(true);
    rows[2]["files"] = json!(3);
    holds(&mut world, 3, "c2", rows);
    assert!(says(&world, "2 messages and 3 files set aside"));
}

#[test]
fn files_that_were_to_go_back_still_do_after_a_picture_fails_to_upload() {
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", |_| Vec::<Value>::new());
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let since = || Answer::Reply(files_since(3, 0));
    let mut world = asks_for_files(daemon, vec![since(), since()]);
    go_back_to(&mut world, "u5");
    click(&mut world, FILES);
    paste(&mut world, &png(8, 8));
    press(&mut world, Key::Enter);
    assert!(world.daemon.sent_of("chat_send").is_empty());

    let put = world.daemon.sent_of("attachment_put").remove(0);
    world.daemon.reply_to(
        &put,
        json!({"event": "attachment_result", "success": false, "error": "no room",
               "profile_id": put["profile_id"]}),
    );
    world.settle();
    assert_eq!(world.daemon.sent_of("chat_point_files").len(), 2);
    assert_eq!(name_of(&world, FILES).as_deref(), Some("3 files go back"));
    press(&mut world, Key::Enter);
    let sent = world.daemon.sent_of("chat_send").remove(0);
    assert_eq!(
        (&sent["back_to"], &sent["restore_files"]),
        (&json!(5), &json!(true))
    );
}

#[test]
fn files_can_go_back_with_a_message_whose_agent_still_works_before_any_has_changed() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = asks_for_files(daemon, vec![Answer::Reply(files_since(0, 0))]);
    let works = timeline(json!(three_turns()), json!({"status": "working"}));
    emit(&mut world, 2, true, works);
    go_back_to(&mut world, "u5");
    assert_eq!(name_of(&world, FILES).as_deref(), Some("Files stay"));
    click(&mut world, FILES);
    assert_eq!(name_of(&world, FILES).as_deref(), Some("Files go back"));
    press(&mut world, Key::Enter);
    let sent = world.daemon.sent_of("chat_send").remove(0);
    assert_eq!(sent["restore_files"], true);
}

#[test]
fn files_that_stay_say_why_and_a_message_with_none_to_return_shows_no_control() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let answers = vec![
        Answer::Reply(refused("another agent works in this folder")),
        Answer::Reply(files_since(0, 0)),
        Answer::Reply(files_since(1, 0)),
    ];
    let mut world = asks_for_files(daemon, answers);
    go_back_to(&mut world, "u5");
    let button = world.screen().get(Target::key(FILES));
    assert!(button.is("disabled"));
    assert_eq!(
        button.description.as_deref(),
        Some("Another agent works in this folder")
    );
    types(&mut world, "[");
    assert!(has(&world, DECK) && !has(&world, FILES));
    types(&mut world, "[");
    assert_eq!(name_of(&world, FILES).as_deref(), Some("1 file stays"));
    draft_saves(&mut world);
    assert!(world.comes_to_rest());

    press(&mut world, Key::Enter);
    let sent = world.daemon.sent_of("chat_send").remove(0);
    assert_eq!(sent["back_to"], 1);
    assert!(sent.get("restore_files").is_none());
}
