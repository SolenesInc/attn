use attn_protocol::{Session, SessionStateChangedMessage};
use attn_testkit::{Answer, Daemon, Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::chat::{ended, outposts};
use super::chat_drafts::pop_out;
use super::chat_pictures::{attached, composed, paste, png, taken};
use super::chat_tile::{
    SESSION, chat_session, draft_saves, emit, focused, press, press_chord, refused, says, shown,
    start_as, talked,
};

const COMPOSER: &str = "tile.c.chat.composer";
const PANEL: &str = "tile.c.chat.place";
const FILES: &str = "tile.c.chat.place.files";
const SUMMARY: &str = "tile.c.chat.place.summary";
const TREE: &str = "tile.c.chat.tree";
const BRANCHES: &str = "tile.c.chat.tree.open";
const WHY_NOT: &str = "Codex no longer holds this branch, so you can only read it.";

/// The messages of the chat by the message that each follows. "Add a benchmark" is where the agent
/// is, and "Rename it" ends the branch that it left.
const SAID: [(i64, i64, &str); 4] = [
    (1, 0, "Fix the parser"),
    (3, 1, "Add a test"),
    (5, 3, "Rename it"),
    (8, 1, "Add a benchmark"),
];

fn tree(goes_on: bool) -> Value {
    let places = SAID.map(|(entry, after, said)| {
        let mut place = json!({"entry": entry, "after": after, "said": said, "goes_on": true});
        if entry == 5 && !goes_on {
            place["goes_on"] = json!(false);
            place["why_not"] = json!(WHY_NOT);
        }
        place
    });
    json!({"places": places})
}

fn rows_at(place: i64) -> Vec<Value> {
    let mut rows = Vec::new();
    let mut at = place;
    while let Some((entry, after, said)) = SAID.iter().find(|(entry, ..)| *entry == at) {
        let mut user =
            json!({"_tag": "user", "id": format!("u{entry}"), "entry": entry, "text": said});
        if *after == 1 {
            user["versions"] = json!([3, 8]);
        }
        if *entry == 3 {
            user["text"] = json!("Add a test for [Picture 1]");
            user["pictures"] =
                json!([{"id": "p1", "media_type": "image/png", "width": 40, "height": 30}]);
        }
        let id = format!("a{}", entry + 1);
        rows.push(json!({"_tag": "assistant", "id": id, "entry": entry + 1, "text": "Done."}));
        rows.push(user);
        at = *after;
    }
    rows.reverse();
    rows
}

fn holds(world: &mut World, n: i64, conversation: &str, (rows, state): (Vec<Value>, Value)) {
    let timeline = json!([{"_tag": "timeline", "timeline": {
        "conversation": conversation, "rows": rows, "state": state,
    }}]);
    emit(world, n, true, timeline);
}

fn stands(place: i64, status: &str) -> Value {
    json!({"status": status, "tokens": 1200, "place": place, "branches": 2, "writesNotes": true,
           "model": {"harness": "codex", "model": "gpt"}})
}

fn files(changes: i64) -> Value {
    let files: Vec<Value> = (0..changes)
        .map(|n| json!({"path": format!("src/f{n}.rs"), "added": 1, "removed": 2}))
        .collect();
    json!({"changes": changes, "added": changes, "removed": 2 * changes, "left_out": 0,
           "files": files, "commits": 0})
}

fn opened_with(daemon: Daemon, goes_on: bool, changes: i64) -> World {
    daemon.on("attachment_get", |_| Vec::<Value>::new());
    daemon.on_page("chat_tree", move |_| tree(goes_on));
    daemon.on_page(
        "chat_rows",
        |asked| json!({"rows": rows_at(asked["place"].as_i64().unwrap())}),
    );
    daemon.on_page("chat_point_files", move |_| files(changes));
    let mut world = start_as(daemon, chat_session(None));
    holds(&mut world, 1, "c1", (rows_at(8), stands(8, "idle")));
    world
}

fn opened(daemon: Daemon) -> World {
    opened_with(daemon, true, 0)
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key.to_owned())));
    world.settle();
}

fn types(world: &mut World, text: &str) {
    world.gesture(|app| app.type_text(text));
    world.settle();
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key.to_owned())).is_some()
}

fn looks_at(world: &mut World, place: i64) {
    if !has(world, TREE) {
        click(world, BRANCHES);
    }
    click(world, &format!("{TREE}.{place}"));
}

fn reads(world: &World) -> usize {
    world.daemon.sent_of("chat_rows").len()
}

fn sends(world: &World) -> Vec<Value> {
    world.daemon.sent_of("chat_send")
}

#[test]
fn looking_at_a_place_shows_its_branch_and_leaves_the_chat_where_it_is() {
    let mut world = opened(Daemon::scripted());
    let latest = shown(&world);
    types(&mut world, "Half a thought");
    assert!(!has(&world, PANEL));

    click(&mut world, BRANCHES);
    click(&mut world, &format!("{TREE}.5"));
    assert_eq!(shown(&world), ["u1", "a2", "u3", "a4", "u5", "a6"]);
    assert!(says(&world, "Go on in this branch"));
    assert_eq!(composed(&world), "Half a thought");
    press(&mut world, Key::Up);
    assert_eq!(shown(&world), ["u1", "a2", "u3", "a4"]);
    assert!(says(&world, "New branch from here"));
    let read = reads(&world);

    press(&mut world, Key::Escape);
    assert_eq!(shown(&world), latest);
    assert!(!has(&world, PANEL) && has(&world, TREE));
    press(&mut world, Key::Escape);
    assert!(!has(&world, TREE));
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    assert_eq!(composed(&world), "Half a thought");
    assert_eq!(reads(&world), read, "the latest place was never let go of");
    assert!(sends(&world).is_empty());
    draft_saves(&mut world);
    assert!(world.comes_to_rest());
}

#[test]
fn a_message_goes_on_from_the_place_on_the_screen_and_the_chat_follows_it_there() {
    for place in [3, 5] {
        let daemon = Daemon::scripted();
        daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
        let mut world = opened(daemon);
        looks_at(&mut world, place);
        let there = shown(&world);
        press(&mut world, Key::Enter);
        types(&mut world, "Now in here");
        press(&mut world, Key::Enter);
        let sent = sends(&world).remove(0);
        assert_eq!(
            (&sent["place"], &sent["text"]),
            (&json!(place), &json!("Now in here"))
        );
        assert!(sent.get("note").is_none() && sent.get("restore_files").is_none());
        assert_eq!(composed(&world), "");
        assert_eq!(
            shown(&world),
            there,
            "the screen stays until the chat moved"
        );

        let mut rows = rows_at(place);
        rows.push(json!({"_tag": "user", "id": "u9", "entry": 9, "text": "Now in here"}));
        holds(&mut world, 2, "c2", (rows, stands(9, "idle")));
        assert_eq!(shown(&world).last().map(String::as_str), Some("u9"));
        assert!(!has(&world, PANEL));
        types(&mut world, "And on");
        press(&mut world, Key::Escape);
        assert_eq!(composed(&world), "And on");
        draft_saves(&mut world);
        assert!(world.comes_to_rest());
    }
}

#[test]
fn an_edit_of_the_first_message_goes_on_from_the_start_and_esc_returns_the_draft() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = opened(daemon);
    types(&mut world, "Half a thought");
    click(&mut world, "tile.c.chat.edit.1");
    assert_eq!(composed(&world), "Fix the parser");
    assert!(shown(&world).is_empty());
    assert!(says(&world, "New version of “Fix the parser”"));
    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), "Half a thought");

    click(&mut world, "tile.c.chat.edit.1");
    types(&mut world, " and the lexer");
    press(&mut world, Key::Enter);
    let sent = sends(&world).remove(0);
    assert_eq!(
        (&sent["place"], &sent["text"]),
        (&json!(0), &json!("Fix the parser and the lexer"))
    );
    assert_eq!(composed(&world), "Half a thought");
}

#[test]
fn turning_a_sent_message_into_a_list_counts_as_an_edit_when_leaving_the_branch() {
    let mut world = opened(Daemon::scripted());
    click(&mut world, "tile.c.chat.edit.1");
    press_chord(&mut world, "mod+home");
    types(&mut world, "- ");
    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), "- Fix the parser");
}

#[test]
fn a_message_with_versions_shows_each_with_what_came_after_it() {
    let mut world = opened(Daemon::scripted());
    assert!(says(&world, "2 / 2") && says(&world, "New branch"));
    click(&mut world, "tile.c.chat.version.before.8");
    assert_eq!(shown(&world), ["u1", "a2", "u3", "a4", "u5", "a6"]);
    assert!(says(&world, "1 / 2"));
    click(&mut world, "tile.c.chat.version.next.3");
    assert_eq!(shown(&world), ["u1", "a2", "u8", "a9"]);
    assert!(!has(&world, PANEL));
}

#[test]
fn a_send_that_is_refused_or_fails_later_keeps_the_place_the_words_the_files_and_the_summary() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_send",
        [
            Answer::Reply(refused("Codex is not running")),
            Answer::Reply(talked()),
        ],
    );
    let note = "The test ran in 40 ms.";
    daemon.answer_in_turn(
        "chat_note",
        [Answer::Reply(
            json!({"event": "chat_result", "success": true, "note": note}),
        )],
    );
    let mut world = opened_with(daemon, true, 3);
    types(&mut world, "Half a thought");
    click(&mut world, "tile.c.chat.version.before.8");
    click(&mut world, "tile.c.chat.edit.3");
    assert!(says(&world, "3 files") && says(&world, "The agent forgets 1 message"));
    click(&mut world, &format!("{FILES}.restore"));
    click(&mut world, &format!("{SUMMARY}.ask"));
    click(&mut world, COMPOSER);
    types(&mut world, " and a benchmark");
    let words = "Add a test for Picture 1 and a benchmark";
    let keeps = |world: &World| {
        assert_eq!(composed(world), words);
        assert_eq!(attached(world), ["p1"]);
        assert_eq!(shown(world), ["u1", "a2"]);
        assert!(has(world, &format!("{SUMMARY}.edit")));
        assert!(says(world, "go back to this point"));
    };
    press(&mut world, Key::Enter);
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.c.chat.refused.says"))
            .and_then(|n| n.name),
        Some("Could not go back".to_owned()),
        "{}",
        world.screen()
    );
    click(&mut world, "tile.c.chat.refused.details");
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.c.chat.refused.error"))
            .and_then(|n| n.name),
        Some("Codex is not running".to_owned()),
        "{}",
        world.screen()
    );
    keeps(&world);

    click(&mut world, COMPOSER);
    press(&mut world, Key::Enter);
    let sent = sends(&world).remove(1);
    assert_eq!(
        (&sent["place"], &sent["note"], &sent["restore_files"]),
        (&json!(1), &json!(note), &json!(true))
    );
    let why = "The chat did not go on from there: the session is gone";
    let mut rows = rows_at(8);
    rows.push(json!({
        "_tag": "notice", "id": "stay/n10", "entry": 10, "event": "interrupted", "text": why,
        "author": {"id": "ada", "name": "ada"}, "requestId": sent["request_id"],
        "withdrawn": [{"author": {"id": "ada", "name": "ada"}, "text": sent["text"],
                       "pictures": rows_at(3)[2]["pictures"]}],
    }));
    holds(&mut world, 2, "c1", (rows, stands(8, "idle")));
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.c.chat.refused.says"))
            .and_then(|n| n.name),
        Some("Could not go back".to_owned()),
        "{}",
        world.screen()
    );
    assert!(
        !says(&world, why),
        "stay/ notice must not duplicate in timeline: {}",
        world.screen()
    );
    click(&mut world, "tile.c.chat.refused.details");
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.c.chat.refused.error"))
            .and_then(|n| n.name),
        Some("the session is gone".to_owned()),
        "{}",
        world.screen()
    );
    keeps(&world);
    click(&mut world, COMPOSER);
    press(&mut world, Key::Escape);
    assert!(
        !has(&world, "tile.c.chat.refused"),
        "first Escape closes press bar before leaving away branch"
    );
    keeps(&world);
    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), format!("{words}\n\nHalf a thought"));
}

#[test]
fn a_branch_that_cannot_go_on_is_read_and_says_why() {
    let mut world = opened_with(Daemon::scripted(), false, 3);
    looks_at(&mut world, 5);
    assert_eq!(shown(&world).len(), 6);
    assert!(says(&world, WHY_NOT));
    assert!(!has(&world, FILES) && !has(&world, SUMMARY));
    press(&mut world, Key::Enter);
    types(&mut world, "Go on");
    press(&mut world, Key::Enter);
    assert!(sends(&world).is_empty());
    assert_eq!(composed(&world), "Go on");
}

#[test]
fn while_the_agent_works_places_can_be_looked_at_and_the_composer_only_stops_it() {
    let mut world = opened_with(Daemon::scripted(), true, 3);
    holds(&mut world, 2, "c1", (rows_at(8), stands(8, "working")));
    looks_at(&mut world, 5);
    assert_eq!(shown(&world).len(), 6);
    assert!(has(&world, "tile.c.chat.stop") && !has(&world, "tile.c.chat.send"));
    assert!(!has(&world, FILES), "the agent still changes the files");
    press(&mut world, Key::Enter);
    types(&mut world, "Go on");
    press(&mut world, Key::Enter);
    assert!(sends(&world).is_empty());

    holds(&mut world, 3, "c1", (rows_at(8), stands(8, "idle")));
    assert_eq!(composed(&world), "Go on");
    assert!(has(&world, FILES) && has(&world, "tile.c.chat.send"));
}

#[test]
fn a_file_that_would_go_back_opens_to_its_changes_in_the_sheet_that_restores_it() {
    let daemon = Daemon::scripted();
    daemon.on_page(
        "chat_file_diff",
        |_| json!({"patch": "@@ -1,2 +1 @@\n-old line\n+new line"}),
    );
    let mut world = opened_with(daemon, true, 1000);
    looks_at(&mut world, 5);
    click(&mut world, &format!("{FILES}.view"));
    assert!(
        world
            .screen()
            .to_string()
            .contains("1000 files stay as they are now")
    );
    assert!(
        !has(&world, "chat.sheet.file.src/f7.rs"),
        "a long list starts folded"
    );
    types(&mut world, "f77.");
    click(&mut world, "chat.sheet.file.src/f77.rs");
    assert!(world.screen().to_string().contains("+new line"));
    let asked = world.daemon.sent_of("chat_file_diff").remove(0);
    assert_eq!(
        (&asked["session_id"], &asked["place"], &asked["path"]),
        (&json!(SESSION), &json!(5), &json!("src/f77.rs"))
    );
    click(&mut world, "chat.sheet.restore");
    assert!(!has(&world, "chat.sheet"));
    assert!(says(&world, "go back to this point"));
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    draft_saves(&mut world);
    assert!(world.comes_to_rest());
}

#[test]
fn stashing_the_words_of_an_edit_discards_no_picture_of_the_chat_or_of_the_draft_before() {
    let daemon = Daemon::scripted();
    daemon.on("attachment_put", taken);
    daemon.on_file_open(|_| Ok(png(40, 30)));
    let mut world = opened(daemon);
    types(&mut world, "Half a thought");
    let mine = paste(&mut world, &png(40, 30));
    click(&mut world, "tile.c.chat.version.before.8");
    click(&mut world, "tile.c.chat.edit.3");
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
fn escape_twice_opens_the_tree_or_edits_the_last_message_of_a_chat_with_one_branch() {
    let mut world = opened(Daemon::scripted());
    click(&mut world, COMPOSER);
    press(&mut world, Key::Escape);
    assert!(!has(&world, TREE));
    press(&mut world, Key::Escape);
    assert!(has(&world, TREE));
    press(&mut world, Key::Escape);

    let mut alone = stands(8, "idle");
    alone["branches"] = json!(1);
    holds(&mut world, 2, "c1", (rows_at(8), alone));
    assert!(!has(&world, BRANCHES));
    press(&mut world, Key::Escape);
    press(&mut world, Key::Escape);
    assert!(says(&world, "New version of “Add a benchmark”"));
    assert_eq!(composed(&world), "Add a benchmark");
}

#[test]
fn a_bots_chat_has_no_edit_no_tree_and_no_versions_and_escape_twice_changes_nothing() {
    let daemon = Daemon::scripted();
    daemon.on("attachment_get", |_| Vec::<Value>::new());
    let mut session = chat_session(None);
    session.bot = Some("ledger".into());
    let mut world = start_as(daemon, session);
    let state = json!({"status": "idle", "tokens": 1200, "bot": true,
                       "model": {"harness": "codex", "model": "gpt"}});
    holds(&mut world, 1, "c1", (rows_at(8), state));
    assert!(says(&world, "Add a benchmark"));
    let goes_back = |world: &World| {
        ["tile.c.chat.edit.8", "tile.c.chat.version.next.8", BRANCHES]
            .into_iter()
            .filter(|key| has(world, key))
            .collect::<Vec<_>>()
    };
    assert_eq!(goes_back(&world), Vec::<&str>::new());
    assert!(!says(&world, "New branch"));

    click(&mut world, COMPOSER);
    types(&mut world, "Half a thought");
    press(&mut world, Key::Escape);
    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), "Half a thought");
    assert!(!has(&world, TREE) && !has(&world, PANEL));
    assert_eq!(world.daemon.sent_of("chat_tree"), Vec::<Value>::new());
}

#[test]
fn a_choice_to_restore_goes_with_a_message_sent_before_the_files_are_read_again() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_send",
        [
            Answer::Reply(refused("Codex is not running")),
            Answer::Reply(talked()),
        ],
    );
    daemon.answer_in_turn("chat_point_files", [Answer::Rows(files(3)), Answer::Hold]);
    let mut world = opened(daemon);
    looks_at(&mut world, 5);
    click(&mut world, &format!("{FILES}.restore"));
    click(&mut world, COMPOSER);
    types(&mut world, "Go on");
    press(&mut world, Key::Enter);
    assert_eq!(composed(&world), "Go on");
    press(&mut world, Key::Enter);
    let restores: Vec<Value> = (sends(&world).iter())
        .map(|sent| sent["restore_files"].clone())
        .collect();
    assert_eq!(restores, [json!(true), json!(true)]);
}

#[test]
fn the_files_of_a_place_are_read_again_after_a_lost_connection() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_point_files", [Answer::Hold, Answer::Rows(files(3))]);
    let mut world = opened(daemon);
    looks_at(&mut world, 5);
    assert!(!has(&world, FILES));
    world.reconnect();
    holds(&mut world, 1, "c1", (rows_at(8), stands(8, "idle")));
    assert!(says(&world, "3 files") && says(&world, "stay as they are now"));
}

fn unreachable() -> Answer {
    Answer::Reply(json!({"event": "chat_rows_result", "success": false,
                         "error": "Studio is unreachable; this needs it now"}))
}

fn loses_its_outpost(world: &mut World) {
    ended(world, "the bridge to Studio closed", Some("studio"));
    outposts(world, "unreachable");
}

#[test]
fn a_chat_opened_as_its_outpost_went_away_has_its_tree_once_the_outpost_is_back() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_tree", [unreachable(), Answer::Rows(tree(true))]);
    let mut world = opened(daemon);
    loses_its_outpost(&mut world);
    click(&mut world, BRANCHES);
    assert!(!has(&world, &format!("{TREE}.5")));

    outposts(&mut world, "reachable");
    assert!(has(&world, &format!("{TREE}.5")));
}

#[test]
fn the_files_of_a_place_are_asked_for_again_once_the_outpost_is_back() {
    let daemon = Daemon::scripted();
    let answers = [
        unreachable(),
        Answer::Rows(files(3)),
        Answer::Rows(files(2)),
    ];
    daemon.answer_in_turn("chat_point_files", answers);
    let mut world = opened(daemon);
    looks_at(&mut world, 5);
    loses_its_outpost(&mut world);
    outposts(&mut world, "reachable");
    assert!(says(&world, "3 files") && says(&world, "stay as they are now"));

    loses_its_outpost(&mut world);
    click(&mut world, &format!("{TREE}.3"));
    assert_eq!(world.daemon.sent_of("chat_point_files").len(), 2);
    outposts(&mut world, "reachable");
    assert!(says(&world, "2 files"));
}

#[test]
fn the_key_that_retries_a_failed_run_sends_from_another_place() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = opened(daemon);
    let mut rows = rows_at(8);
    rows.push(json!({"_tag": "end", "id": "e10", "entry": 10, "outcome": "interrupted"}));
    holds(&mut world, 2, "c1", (rows, stands(8, "idle")));
    looks_at(&mut world, 5);
    click(&mut world, COMPOSER);
    types(&mut world, "Go on");
    press_chord(&mut world, "mod+enter");
    assert!(world.daemon.sent_of("chat_continue").is_empty());
    let sent = sends(&world).remove(0);
    assert_eq!(
        (&sent["place"], &sent["text"]),
        (&json!(5), &json!("Go on"))
    );
}

#[test]
fn a_picture_that_an_edit_left_in_the_draft_stays_when_the_same_message_is_edited_again() {
    let mut world = opened(Daemon::scripted());
    let edits = |world: &mut World| {
        click(world, "tile.c.chat.version.before.8");
        click(world, "tile.c.chat.edit.3");
    };
    edits(&mut world);
    types(&mut world, " and a benchmark");
    press(&mut world, Key::Escape);
    let draft = "Add a test for Picture 1 and a benchmark";
    assert_eq!(composed(&world), draft);
    edits(&mut world);
    press(&mut world, Key::Escape);
    assert_eq!(composed(&world), draft);
    assert_eq!(attached(&world), ["p1"]);
}

#[test]
fn a_chat_that_moves_to_its_own_window_stays_at_its_place_with_the_choice_about_files() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = opened_with(daemon, true, 3);
    looks_at(&mut world, 5);
    click(&mut world, &format!("{FILES}.restore"));
    draft_saves(&mut world);

    let window = pop_out(&mut world);
    let screen = world.tile_screen(&window).to_string();
    assert!(screen.contains("Go on in this branch"), "{screen}");
    assert!(screen.contains("go back to this point"), "{screen}");
    world.tile_gesture(&window, |app| {
        app.click(Target::key(COMPOSER));
        app.type_text("Go on");
        app.press("enter");
    });
    world.settle();
    let sent = sends(&world).remove(0);
    assert_eq!(
        (&sent["place"], &sent["restore_files"]),
        (&json!(5), &json!(true))
    );
}

#[test]
fn a_summary_is_offered_only_while_the_agent_of_the_chat_writes_them() {
    let mut world = opened(Daemon::scripted());
    click(&mut world, "tile.c.chat.edit.8");
    let ask = format!("{SUMMARY}.ask");
    assert!(has(&world, &ask));

    let mut cannot = stands(8, "idle");
    cannot["writesNotes"] = json!(false);
    holds(&mut world, 2, "c1", (rows_at(8), cannot));
    assert!(says(&world, "The agent forgets") && !has(&world, &ask));

    holds(&mut world, 3, "c1", (rows_at(8), stands(8, "idle")));
    assert!(has(&world, &ask));
}

#[test]
fn a_failure_stays_in_sight_at_another_place_and_its_key_sends_from_there() {
    const BAR: &str = "tile.c.chat.failure";
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Reply(talked())]);
    let mut world = opened(daemon);
    let mut rows = rows_at(8);
    rows.push(
        json!({"_tag": "end", "id": "end", "entry": 10, "outcome": "failed",
                     "failure": {"kind": "overloaded", "text": "", "details": "", "steps": []}}),
    );
    holds(&mut world, 2, "c1", (rows, stands(8, "idle")));
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            agent: "codex".into(),
            state: attn_protocol::SessionState::Idle,
            failure: Some(attn_protocol::ChatFailureKind::Overloaded),
            ..chat_session(None)
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    assert!(!has(&world, BAR), "the card tells of it");

    looks_at(&mut world, 5);
    assert!(has(&world, BAR) && has(&world, PANEL), "{}", world.screen());
    let [_, bar, ..] = world.rect(BAR);
    let [_, panel, ..] = world.rect(PANEL);
    assert!(bar < panel, "the bar stands over the panel");
    press(&mut world, Key::Enter);
    types(&mut world, "Now in here");
    press_chord(&mut world, "mod+enter");
    assert!(world.daemon.sent_of("chat_continue").is_empty());
    assert_eq!(sends(&world)[0]["place"], json!(5));

    world.daemon.on("chat_dismiss_failure", |_| talked());
    click(&mut world, &format!("{BAR}.dismiss"));
    assert_eq!(world.daemon.sent_of("chat_dismiss_failure").len(), 1);
    draft_saves(&mut world);
}

#[test]
fn a_failed_start_that_is_all_of_the_live_branch_gives_way_to_the_place_that_the_person_looks_at() {
    let mut world = opened(Daemon::scripted());
    let failed = json!({"_tag": "end", "id": "end", "entry": 10, "outcome": "failed",
                        "notStarted": true, "harness": "codex",
                        "failure": {"kind": "not_started", "text": "", "details": "", "steps": []}});
    holds(&mut world, 2, "c2", (vec![failed], stands(0, "idle")));
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            agent: "codex".into(),
            state: attn_protocol::SessionState::Idle,
            failure: Some(attn_protocol::ChatFailureKind::NotStarted),
            ..chat_session(None)
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    let card = "tile.c.chat.failed.end.card";
    assert!(has(&world, card), "{}", world.screen());

    looks_at(&mut world, 5);
    assert!(
        says(&world, "Rename it") && says(&world, "Done.") && !has(&world, card),
        "{}",
        world.screen()
    );
    press(&mut world, Key::Escape);
    assert!(has(&world, card) && !says(&world, "Done."));
}
