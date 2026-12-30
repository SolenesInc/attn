use attn_testkit::{Daemon, Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::chat_tile::{
    SESSION, change, chat_session, emit, press, press_chord, start_as, talked, timeline,
};

const CHIP: &str = "tile.c.chat.permission";
const COMPOSER: &str = "tile.c.chat.composer";
const CHORD: &str = "mod+alt+y";
const EVERY_MODE: [&str; 3] = ["accept_edits", "auto", "yolo"];

fn state(mode: &str, modes: &[&str]) -> Value {
    json!({"status": "idle", "model": {"harness": "opencode", "model": "script-code-mode"},
           "permission": {"mode": mode, "modes": modes}})
}

/// A chat on `mode` whose harness has `modes`, with `calls` after the person's words.
fn chat_on(mode: &str, modes: &[&str], calls: &[Value]) -> World {
    let daemon = Daemon::scripted();
    daemon.on("chat_permission_mode", |_| talked());
    let mut world = start_as(daemon, chat_session(None));
    let mut rows = vec![json!({"_tag": "user", "id": "u1", "entry": 1, "text": "Ship it"})];
    rows.extend(calls.iter().cloned());
    emit(
        &mut world,
        1,
        true,
        timeline(Value::Array(rows), state(mode, modes)),
    );
    world
}

fn waiting() -> Value {
    json!({"_tag": "call", "id": "c1", "entry": 2, "kind": "execute", "name": "Bash",
           "status": "running", "subject": "git push", "summary": "Run git push?",
           "approval": {"state": "waiting"}})
}

fn chip(world: &World) -> String {
    world
        .screen()
        .get(Target::key(CHIP))
        .value
        .unwrap_or_default()
}

fn offered(world: &World) -> Vec<String> {
    EVERY_MODE
        .iter()
        .filter_map(|mode| {
            world
                .screen()
                .find(Target::key(format!("{CHIP}.{mode}")))?
                .name
        })
        .collect()
}

fn picked(world: &World) -> Vec<Value> {
    (world.daemon.sent_of("chat_permission_mode").iter())
        .map(|sent| json!([sent["session_id"], sent["mode"]]))
        .collect()
}

#[test]
fn the_permission_chip_names_the_chat_s_mode_and_its_menu_switches_it() {
    let mut world = chat_on("yolo", &EVERY_MODE, &[]);
    assert_eq!(chip(&world), "YOLO");

    world.gesture(|app| app.click(Target::key(CHIP)));
    world.settle();
    assert_eq!(offered(&world), ["Accept edits", "Auto", "YOLO"]);
    world.gesture(|app| app.click(Target::key(format!("{CHIP}.accept_edits"))));
    world.settle();
    assert_eq!(picked(&world), [json!([SESSION, "accept_edits"])]);
    assert!(offered(&world).is_empty(), "a pick closes the menu");
    assert_eq!(
        world
            .screen()
            .focused()
            .and_then(|node| node.key)
            .as_deref(),
        Some(COMPOSER),
        "a pick gives the keyboard to the composer"
    );

    change(
        &mut world,
        2,
        json!([["s", ["state", "permission", "mode"], "accept_edits"]]),
    );
    assert_eq!(chip(&world), "Accept edits");
}

#[test]
fn the_permission_chord_opens_the_menu_from_the_composer_and_escape_closes_it_with_no_pick() {
    let mut world = chat_on("accept_edits", &["accept_edits", "yolo"], &[]);
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    press_chord(&mut world, CHORD);
    world.settle();
    assert_eq!(
        offered(&world),
        ["Accept edits", "YOLO"],
        "the menu lists the modes the chat's harness has"
    );
    press(&mut world, Key::Escape);
    assert!(offered(&world).is_empty());
    assert!(picked(&world).is_empty());
}

#[test]
fn a_chat_whose_harness_has_one_mode_names_it_and_opens_no_menu() {
    let mut world = chat_on("yolo", &["yolo"], &[]);
    let said = world.screen().get(Target::key(CHIP)).name;
    assert_eq!(said.as_deref(), Some("Permission mode: YOLO"));
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    press_chord(&mut world, CHORD);
    world.settle();
    assert!(offered(&world).is_empty());
}

#[test]
fn a_waiting_card_switches_its_chat_to_yolo() {
    let mut world = chat_on("accept_edits", &EVERY_MODE, &[waiting()]);
    world.gesture(|app| app.click(Target::key("tile.c.chat.card.yolo")));
    world.settle();
    assert_eq!(picked(&world), [json!([SESSION, "yolo"])]);
    assert!(
        world.daemon.sent_of("chat_approve").is_empty(),
        "the daemon answers the waiting calls when the mode changes"
    );
}

#[test]
fn a_refused_mode_says_why() {
    let daemon = Daemon::scripted();
    daemon.on("chat_permission_mode", |_| {
        super::chat_tile::refused("OpenCode has no Auto")
    });
    let mut world = start_as(daemon, chat_session(None));
    emit(
        &mut world,
        1,
        true,
        timeline(json!([]), state("accept_edits", &["accept_edits", "auto"])),
    );
    world.gesture(|app| app.click(Target::key(CHIP)));
    world.settle();
    world.gesture(|app| app.click(Target::key(format!("{CHIP}.auto"))));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.c.chat.refused.says"))
            .and_then(|n| n.name),
        Some("Could not change the mode".to_owned()),
        "{}",
        world.screen()
    );
    world.gesture(|app| app.click(Target::key("tile.c.chat.refused.details")));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.c.chat.refused.error"))
            .and_then(|n| n.name),
        Some("OpenCode has no Auto".to_owned()),
        "{}",
        world.screen()
    );
}
