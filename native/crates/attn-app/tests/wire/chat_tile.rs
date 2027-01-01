use std::time::Duration;

use attn_protocol::{
    ChatRowsResultMessage, Desktop, DesktopPane, InitialStateMessage, LaunchStep, Profile,
    ProfileArrangementChangedMessage, ProfileID, Session, SessionLaunch,
    SessionStateChangedMessage, TileRequestMessage,
};
use attn_testkit::tree::{pane, row as split};
use attn_testkit::{Answer, Daemon, Target, World, built_in_harnesses, key_event, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

const DESKTOP: &str = "work/desktop_1";
pub(super) const SESSION: &str = "sess-chat";
pub(super) const COURIER: &str = "wire-client/sess-chat";
const VIEW: &str = "tile.c.chat";

pub(super) fn press(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
    world.settle();
}

pub(crate) fn press_chord(world: &mut World, spec: &str) {
    let chord = rune::Chord::parse(spec).expect("a test chord parses");
    world.gesture(|app| app.key(key_event(&chord)));
    world.settle();
}

fn row(item: &str) -> String {
    format!("chat.{SESSION}.{item}")
}

fn desktop(tree: Value, revision: i64) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new("work"),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: "c".into(),
        panes: vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "c".into(),
            session_id: attn_protocol::SessionID::new(SESSION),
            kind: attn_protocol::LayoutPaneKind::Chat,
            ..DesktopPane::default()
        }],
        revision,
        ..Desktop::default()
    }
}

pub(super) fn arrange(world: &mut World, tree: Value, revision: i64) {
    world.daemon.emit(arranged(tree, revision));
    world.settle();
}

pub(super) fn arranged(tree: Value, revision: i64) -> ProfileArrangementChangedMessage {
    ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![desktop(tree, revision)],
        ..ProfileArrangementChangedMessage::new()
    }
}

pub(super) fn chat_session(launch: Option<SessionLaunch>) -> Session {
    Session {
        id: attn_protocol::SessionID::new(SESSION),
        label: "Chat".into(),
        directory: "/work/a".into(),
        profile_id: ProfileID::new("work"),
        agent: "opencode".into(),
        launch,
        ..Session::default()
    }
}

fn start(daemon: Daemon) -> World {
    start_as(daemon, chat_session(None))
}

pub(super) fn start_as(daemon: Daemon, session: Session) -> World {
    let mut world = start_with(daemon, session, |state| state);
    world.open_desktop();
    world
}

pub(super) fn start_with(
    daemon: Daemon,
    session: Session,
    shape: impl FnOnce(InitialStateMessage) -> InitialStateMessage,
) -> World {
    World::start_sized(with_chat(daemon, session, shape), (1400.0, 900.0))
}

pub(super) fn with_chat(
    daemon: Daemon,
    session: Session,
    shape: impl FnOnce(InitialStateMessage) -> InitialStateMessage,
) -> Daemon {
    daemon.state(shape(chat_state(session)))
}

pub(super) fn chat_state(session: Session) -> InitialStateMessage {
    InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        sessions: Some(vec![session]),
        desktops: Some(vec![desktop(pane("c"), 1)]),
        ..InitialStateMessage::new()
    }
}

pub(super) fn emit(world: &mut World, n: i64, fresh: bool, load: Value) {
    world.daemon.deliver(COURIER, n, fresh, &load);
    world.settle();
}

/// Lets the pause after the last edit pass, so the composer has nothing left to save.
pub(super) fn draft_saves(world: &mut World) {
    world.advance(Duration::from_millis(400));
    world.settle();
}

pub(super) fn timeline(rows: Value, state: Value) -> Value {
    json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": rows, "state": state}}])
}

pub(super) fn idle() -> Value {
    json!({"status": "idle", "tokens": 1200, "model": {"harness": "opencode", "model": "script-code-mode"}})
}

fn work_row() -> Value {
    json!({"_tag": "work", "id": "w1", "from": 2, "to": 3,
           "ms": 16000, "calls": {"read": 1, "edit": 3, "execute": 1}, "files": 2})
}

fn call(id: &str, entry: i64) -> Value {
    json!({"_tag": "call", "id": id, "entry": entry, "kind": "edit", "name": "edit",
           "status": "done", "subject": "src/main.rs", "ms": 900,
           "diff": {"added": 1, "removed": 1, "patch": "-old line\n+new line"},
           "output": {"text": "edited src/main.rs"}})
}

pub(super) fn rows() -> Value {
    json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Fix the bug"},
        work_row(),
        {"_tag": "assistant", "id": "a1", "entry": 4, "text": "Fixed it."},
    ])
}

pub(super) fn shown(world: &World) -> Vec<String> {
    let prefix = row("");
    let mut keys: Vec<String> = world
        .screen()
        .descendants(Target::key(VIEW))
        .into_iter()
        .filter_map(|node| node.key)
        .filter_map(|key| key.strip_prefix(&prefix).map(str::to_owned))
        .collect();
    keys.dedup();
    keys
}

fn selected(world: &World) -> Option<String> {
    world.screen().get(Target::key(VIEW)).active_descendant
}

pub(super) fn says(world: &World, words: &str) -> bool {
    world
        .screen()
        .descendants(Target::key("tile.c"))
        .iter()
        .any(|node| {
            [&node.name, &node.value]
                .into_iter()
                .flatten()
                .any(|said| said.contains(words))
        })
}

fn slash_menu_says(world: &World, words: &str) -> bool {
    world
        .screen()
        .descendants(Target::key("tile.c.chat.commands"))
        .iter()
        .any(|node| {
            [&node.name, &node.value]
                .into_iter()
                .flatten()
                .any(|said| said.contains(words))
        })
}

/// What the chat's composer model chip reads.
fn model_chip(world: &World) -> String {
    world
        .screen()
        .get(Target::key(format!("settings.route.chat.{SESSION}")))
        .value
        .unwrap_or_default()
}

/// A chat on a shown desktop with its rows held and nothing streaming.
fn opened(daemon: Daemon) -> World {
    let mut world = start(daemon);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
}

#[test]
fn a_chat_pane_on_the_shown_desktop_lists_its_chat_s_rows_and_keeps_them_when_the_link_drops() {
    let mut world = start(Daemon::scripted());
    assert_eq!(
        world.daemon.sent_of("chat_watch"),
        [json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER})]
    );
    assert!(says(&world, "Opening the chat"));

    emit(&mut world, 1, true, timeline(rows(), idle()));

    assert_eq!(shown(&world), ["u1", "w1", "a1"]);
    assert!(says(&world, "Fixed it."));
    assert!(says(&world, "Worked for 16s"));
    assert!(says(
        &world,
        "3 edits in 2 files · ran 1 command · read 1 file"
    ));
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.status"))
            .is_none(),
        "an idle chat renders no bottom status strip"
    );
    assert!(world.runtime_is_at_rest(), "an idle chat draws nothing");

    world.daemon.disconnect();
    world.settle();

    assert_eq!(shown(&world), ["u1", "w1", "a1"]);
    assert!(says(&world, "Not live"));
}

/// Longer than a moving line waits for its next frame, shorter than the clock's next second.
const BETWEEN_FRAMES: Duration = Duration::from_millis(100);

#[test]
fn a_working_chat_moves_unless_motion_is_reduced_and_counts_its_seconds_while_its_tile_shows() {
    let mut world = opened(Daemon::scripted());
    let ops = json!([
        ["s", ["state", "status"], "working"],
        ["s", ["state", "since"], 0]
    ]);
    emit(
        &mut world,
        2,
        false,
        json!([{"_tag": "change", "ops": ops}]),
    );
    assert!(says(&world, "Working for"));
    assert!(
        !world.runtime_rests_for(Duration::from_secs(2)),
        "the strip counts the run's seconds"
    );
    assert!(!world.runtime_rests_for(BETWEEN_FRAMES));
    world.reduce_motion();
    assert!(
        world.runtime_rests_for(BETWEEN_FRAMES),
        "a working chat holds still for someone who asked for less motion"
    );

    current(&mut world, "work/desktop_2", 2);
    world.advance(Duration::from_secs(1));

    assert!(
        world.runtime_rests_for(Duration::from_secs(2)),
        "nothing counts a strip on another desktop"
    );
}

#[test]
fn a_working_chat_rests_while_covered_and_moves_and_counts_again_once_its_tile_shows() {
    use attn_app::Action;
    let garden = || vec![Action::BoardOpen, Action::BoardOpen];
    let desktop = || Action::GoToDesktop {
        desktop: DESKTOP.into(),
    };
    for (covers, key, uncovers) in [
        (garden(), Some("escape"), None),
        (garden(), None, Some(Action::BoardOpen)),
        (vec![Action::DesktopOverview], Some("enter"), None),
        (vec![Action::UiOpenSettings], Some("escape"), None),
        (vec![Action::SessionGoToDashboard], None, Some(desktop())),
    ] {
        let mut world = World::start_sized(
            super::queue::with_home_switching(Daemon::scripted(), chat_state(chat_session(None))),
            (1400.0, 900.0),
        );
        world.open_desktop();
        emit(&mut world, 1, true, timeline(rows(), idle()));
        let ops = json!([
            ["s", ["state", "status"], "working"],
            ["s", ["state", "since"], attn_testkit::WALL_START_MS]
        ]);
        change(&mut world, 2, ops);
        let run = |world: &mut World, action: Action| {
            world.gesture(|app| {
                app.update(move |state, tx| {
                    attn_app::dispatch(state, action, tx);
                })
            });
            world.settle();
        };
        for action in covers.clone() {
            run(&mut world, action);
        }
        world.advance(Duration::from_secs(2));
        assert!(
            world.runtime_rests_for(Duration::from_secs(2)),
            "a chat under {covers:?} holds still"
        );
        if let Some(key) = key {
            world.gesture(|app| app.press(key));
            world.settle();
        }
        if let Some(action) = uncovers {
            run(&mut world, action);
        }
        world.advance(Duration::from_secs(3));
        assert!(
            says(&world, "Working for 5s"),
            "after {covers:?}: {}",
            world.screen()
        );
        assert!(!world.runtime_rests_for(BETWEEN_FRAMES), "after {covers:?}");
    }
}

#[test]
fn a_working_chat_folds_its_calls_into_one_line_that_shows_the_latest_and_opens_by_key_or_press() {
    fn ran(id: &str, entry: i64, said: &str, command: &str, status: &str) -> Value {
        json!({"_tag": "call", "id": id, "entry": entry, "kind": "execute", "name": "Bash",
               "subject": command, "summary": said, "status": status, "ms": 40})
    }
    const LINE: &str = "tile.c.chat.live_calls";
    let mut world = start(Daemon::scripted());
    let mut tests = ran("c3", 5, "Run the parser's tests", "cargo test", "running");
    tests["command"] = json!({"text": "cargo test\n  --package parser"});
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Fix the parser"},
        ran("c1", 2, "List the sources", "ls src", "done"),
        {"_tag": "reasoning", "id": "t1", "entry": 3, "text": "The loop stops early in `parse_line`."},
        ran("c2", 4, "rg parse_line", "/bin/zsh -lc 'rg parse_line'", "failed"),
        tests,
    ]);
    let mut state = idle();
    state["status"] = json!("working");
    emit(&mut world, 1, true, timeline(rows, state));

    assert_eq!(shown(&world), ["u1", "t1"], "{}", world.screen());
    for words in ["Run the parser's tests", "3 calls", "1 failed"] {
        assert!(says(&world, words), "no {words}: {}", world.screen());
    }
    assert!(!says(&world, "List the sources"));
    assert!(
        !says(&world, "Thinking"),
        "a thought that calls came after is over"
    );

    change(
        &mut world,
        2,
        json!([
            ["s", ["rows", 4, "status"], "done"],
            [
                "s",
                ["rows", 5],
                ran("c4", 6, "Check the format", "cargo fmt --check", "running")
            ]
        ]),
    );
    assert!(says(&world, "Check the format") && says(&world, "4 calls"));
    assert!(!says(&world, "Run the parser's tests"));

    change(
        &mut world,
        3,
        json!([["s", ["rows", 6], {"_tag": "notice", "id": "n1", "entry": 7, "event": "compacting", "text": "Compacting when full…"}]]),
    );
    assert_eq!(
        shown(&world),
        ["u1", "t1", "n1"],
        "a notice leaves the calls before it folded"
    );
    assert!(says(&world, "4 calls"));

    press_chord(&mut world, "mod+alt+c");
    assert_eq!(shown(&world), ["u1", "c1", "t1", "c2", "c3", "c4", "n1"]);
    assert!(world.screen().get(Target::key(LINE)).is("expanded"));
    assert!(
        says(&world, "Ran rg parse_line"),
        "a title that is the command without its shell reads as a command: {}",
        world.screen()
    );
    world.gesture(|app| app.click(Target::key(row("c3"))));
    world.settle();
    assert!(
        says(&world, "--package parser"),
        "an open command shows all of itself: {}",
        world.screen()
    );

    world.gesture(|app| app.click(Target::key(LINE)));
    world.settle();
    assert_eq!(shown(&world), ["u1", "t1", "n1"]);

    change(
        &mut world,
        4,
        json!([["s", ["rows", 5, "approval"], {"state": "waiting"}]]),
    );
    assert_eq!(
        shown(&world),
        ["u1", "t1", "c4", "n1"],
        "a call that waits on the person shows while the others are folded"
    );
    assert!(says(&world, "cargo fmt --check"));

    change(
        &mut world,
        5,
        json!([
            ["s", ["rows", 5, "approval"], {"state": "allowed", "choice": "now"}],
            ["s", ["rows", 5, "status"], "done"],
            ["s", ["state", "status"], "idle"]
        ]),
    );
    assert!(world.screen().find(Target::key(LINE)).is_none());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_working_chat_folds_heading_only_thoughts_into_the_live_line_until_opened_while_prose_stays_visible()
 {
    fn ran(id: &str, entry: i64, said: &str, command: &str, status: &str) -> Value {
        json!({"_tag": "call", "id": id, "entry": entry, "kind": "execute", "name": "Bash",
               "subject": command, "summary": said, "status": status, "ms": 40})
    }
    const LINE: &str = "tile.c.chat.live_calls";
    let mut world = start(Daemon::scripted());
    let mut state = idle();
    state["status"] = json!("working");
    state["stopTarget"] = json!({"conversation": "c1", "entry": 5});

    emit(
        &mut world,
        1,
        true,
        timeline(
            json!([
                {"_tag": "user", "id": "u0", "entry": 1, "text": "Prior request"},
                {"_tag": "reasoning", "id": "r0", "entry": 2, "text": "**Prior heading stub**"},
                {"_tag": "assistant", "id": "a0", "entry": 3, "text": "Prior answer."},
                {"_tag": "user", "id": "u1", "entry": 5, "text": "Fix the cleanup race"},
                {"_tag": "reasoning", "id": "t1", "entry": 6, "text": "**", "streaming": true},
            ]),
            state,
        ),
    );
    assert_eq!(
        shown(&world),
        ["u0", "r0", "a0", "u1"],
        "prior turn stays untouched while current run stub folds: {}",
        world.screen()
    );
    assert!(says(&world, "Prior heading stub"));
    assert_eq!(
        world.screen().get(Target::key(LINE)).name.as_deref(),
        Some("Show thoughts")
    );
    assert!(says(&world, "1 thought"), "{}", world.screen());

    change(
        &mut world,
        2,
        json!([["s", ["rows", 4, "text"], "**Verifying race-condition"]]),
    );
    assert_eq!(
        shown(&world),
        ["u0", "r0", "a0", "u1"],
        "streaming stub must not flash in timeline"
    );
    assert!(
        says(&world, "Verifying race-condition"),
        "{}",
        world.screen()
    );

    change(
        &mut world,
        3,
        json!([[
            "s",
            ["rows", 4, "text"],
            "**Verifying race-condition behavior**\n\n**Guarding helper"
        ]]),
    );
    assert_eq!(
        shown(&world),
        ["u0", "r0", "a0", "u1"],
        "multi-heading streaming stub stays folded"
    );
    assert!(says(&world, "Guarding helper"), "{}", world.screen());
    assert!(!says(&world, "Verifying race-condition behavior"));

    change(
        &mut world,
        4,
        json!([
            [
                "s",
                ["rows", 4, "text"],
                "**Verifying race-condition behavior**\n\n**Guarding helper termination**"
            ],
            ["s", ["rows", 4, "streaming"], false]
        ]),
    );
    assert_eq!(shown(&world), ["u0", "r0", "a0", "u1"]);
    assert!(
        says(&world, "Guarding helper termination"),
        "{}",
        world.screen()
    );

    world.gesture(|app| app.click(Target::key(LINE)));
    world.settle();
    assert!(world.screen().get(Target::key(LINE)).is("expanded"));
    assert_eq!(
        world.screen().get(Target::key(LINE)).name.as_deref(),
        Some("Hide thoughts")
    );
    assert_eq!(shown(&world), ["u0", "r0", "a0", "u1", "t1"]);
    assert!(
        says(&world, "Verifying race-condition behavior …"),
        "expanded stub renders as a compact thought row: {}",
        world.screen()
    );

    press_chord(&mut world, "mod+alt+c");
    assert!(!world.screen().get(Target::key(LINE)).is("expanded"));
    assert_eq!(shown(&world), ["u0", "r0", "a0", "u1"]);

    change(
        &mut world,
        5,
        json!([
            ["s", ["rows", 5], ran("c0", 7, "List repo root", "ls", "done")],
            ["s", ["rows", 6], {"_tag": "assistant", "id": "a1", "entry": 8, "text": "I found a stale result. Checking both paths."}]
        ]),
    );
    assert_eq!(
        shown(&world),
        ["u0", "r0", "a0", "u1", "c0", "a1"],
        "heading-only stub before commentary stays folded while calls keep the commentary boundary"
    );
    assert_eq!(
        world.screen().get(Target::key(LINE)).name.as_deref(),
        Some("Show thoughts")
    );
    assert!(says(&world, "1 thought"));
    assert!(says(&world, "Guarding helper termination"));

    world.gesture(|app| app.click(Target::key(LINE)));
    world.settle();
    assert_eq!(shown(&world), ["u0", "r0", "a0", "u1", "t1", "c0", "a1"]);
    assert_eq!(
        world.screen().get(Target::key(LINE)).name.as_deref(),
        Some("Hide thoughts")
    );
    press_chord(&mut world, "mod+alt+c");
    assert_eq!(shown(&world), ["u0", "r0", "a0", "u1", "c0", "a1"]);

    change(
        &mut world,
        6,
        json!([
            ["s", ["rows", 7], ran("c1", 9, "Inspect env exports", "env", "done")],
            ["s", ["rows", 8], {"_tag": "reasoning", "id": "t2", "entry": 10, "text": "**Checking process IDs**"}],
            ["s", ["rows", 9], ran("c2", 11, "Check port contention", "lsof -i", "failed")],
            ["s", ["rows", 10], ran("c3", 12, "Inspect PIDs on ai-sandbox", "ps aux", "running")]
        ]),
    );
    assert_eq!(shown(&world), ["u0", "r0", "a0", "u1", "c0", "a1"]);
    assert_eq!(
        world.screen().get(Target::key(LINE)).name.as_deref(),
        Some("Show calls")
    );
    for words in [
        "3 calls · 2 thoughts",
        "1 failed",
        "Checking process IDs",
        "Inspect PIDs on ai-sandbox",
    ] {
        assert!(says(&world, words), "no {words}: {}", world.screen());
    }

    press_chord(&mut world, "mod+alt+c");
    assert_eq!(
        shown(&world),
        [
            "u0", "r0", "a0", "u1", "t1", "c0", "a1", "c1", "t2", "c2", "c3"
        ]
    );
    assert_eq!(
        world.screen().get(Target::key(LINE)).name.as_deref(),
        Some("Hide calls")
    );
    world.gesture(|app| app.click(Target::key(LINE)));
    world.settle();
    assert_eq!(shown(&world), ["u0", "r0", "a0", "u1", "c0", "a1"]);

    change(
        &mut world,
        7,
        json!([[
            "s",
            ["rows", 11],
            {"_tag": "reasoning", "id": "t3", "entry": 13, "text": "The loop stops early in `parse_line`."}
        ]]),
    );
    assert_eq!(
        shown(&world),
        ["u0", "r0", "a0", "u1", "c0", "a1", "t3"],
        "prose thought stays visible in the timeline"
    );
    assert!(says(&world, "The loop stops early in parse_line."));
    assert!(
        !says(&world, "Checking process IDs"),
        "a visible prose thought clears the stale stub pulse: {}",
        world.screen()
    );
    assert!(says(&world, "3 calls · 2 thoughts"));

    change(
        &mut world,
        8,
        json!([[
            "s",
            ["rows", 12],
            {"_tag": "reasoning", "id": "t4", "entry": 14, "text": "**Confirming final checks**"}
        ]]),
    );
    assert_eq!(shown(&world), ["u0", "r0", "a0", "u1", "c0", "a1", "t3"]);
    assert!(says(&world, "3 calls · 3 thoughts"));
    assert!(says(&world, "Confirming final checks"));

    change(
        &mut world,
        9,
        json!([
            ["s", ["rows", 10, "status"], "done"],
            ["s", ["state", "status"], "idle"]
        ]),
    );
    assert!(world.screen().find(Target::key(LINE)).is_none());
    assert!(world.runtime_is_at_rest());
}

/// Chats at work with what the live card says of each, which the phone app's tests read too.
const LIVE_WORK: &str = include_str!("../fixtures/chat/live-work.json");

#[test]
fn the_live_card_says_what_the_phones_card_says_of_the_same_chats() {
    const LINE: &str = "tile.c.chat.live_calls";
    const STATUS: &str = "tile.c.chat.status";
    let cases: Vec<Value> = serde_json::from_str(LIVE_WORK).unwrap();
    assert!(!cases.is_empty());
    for case in &cases {
        let id = &case["id"];
        let said = |part: &str, field: &str| case[part][field].as_str().unwrap_or_default();
        let mut world = start(Daemon::scripted());
        emit(
            &mut world,
            1,
            true,
            timeline(case["rows"].clone(), case["state"].clone()),
        );

        let folded = case["live"]["folded"].as_array();
        let stay: Vec<&str> = case["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| !folded.is_some_and(|folded| folded.contains(&row["id"])))
            .filter_map(|row| row["id"].as_str())
            .collect();
        assert_eq!(shown(&world), stay, "{id}");

        let live = !case["live"].is_null();
        let status = world.screen().find(Target::key(STATUS)).is_some();
        assert_eq!(status, live, "{id}: {}", world.screen());
        let line = crate::wire::drawn_words(&world, LINE).unwrap_or_default();
        for field in ["count", "thought", "current"] {
            assert!(line.contains(said("live", field)), "{id}: {field}: {line}");
        }
        let failed = case["live"]["failed"].as_i64();
        let failures = failed.map(|n| format!("{n} failed")).unwrap_or_default();
        assert!(line.contains(&failures), "{id}: {line}");
        assert_eq!(failed.is_some(), line.contains("failed"), "{id}: {line}");

        for field in ["count", "newest"] {
            let words = said("background", field);
            assert!(says(&world, words), "{id}: {words}: {}", world.screen());
        }
        let heading = match live {
            true => " in the background",
            false => "Running in the background",
        };
        assert_eq!(
            says(&world, heading),
            !case["background"].is_null(),
            "{id}: {}",
            world.screen()
        );
    }
}

#[test]
fn a_chat_names_what_it_runs_in_the_background_until_it_ends_and_lists_it_by_key_or_press() {
    const LINE: &str = "tile.c.chat.background";
    const LIVE_CALLS: &str = "tile.c.chat.live_calls";
    let ran = |id: &str, said: &str| json!({"id": id, "kind": "command", "description": said, "since": attn_testkit::WALL_START_MS});
    let mut world = start(Daemon::scripted());
    let mut state = idle();
    state["background"] = json!([
        ran("unit", "Run the unit tests"),
        ran("wire", "Run the wire tests")
    ]);
    emit(&mut world, 1, true, timeline(rows(), state));

    for words in [
        "Running in the background",
        "2 commands",
        "Run the wire tests",
    ] {
        assert!(says(&world, words), "no {words}: {}", world.screen());
    }
    assert!(!says(&world, "Run the unit tests"));
    assert!(
        world.runtime_rests_for(Duration::from_secs(120)),
        "a chat that waits on its commands draws nothing"
    );

    press_chord(&mut world, "mod+alt+shift+c");
    assert!(world.screen().get(Target::key(LINE)).is("expanded"));
    for words in ["Run the unit tests, since", "Run the wire tests, since"] {
        assert!(says(&world, words), "no {words}: {}", world.screen());
    }
    world.gesture(|app| app.click(Target::key(LINE)));
    world.settle();
    assert!(!says(&world, "Run the unit tests"));

    change(
        &mut world,
        2,
        json!([
            ["s", ["state", "status"], "working"],
            ["s", ["state", "since"], attn_testkit::WALL_START_MS]
        ]),
    );
    for words in ["Working for", "2 in the background"] {
        assert!(says(&world, words), "no {words}: {}", world.screen());
    }
    world.gesture(|app| app.click(Target::key(LINE)));
    world.settle();
    assert!(says(&world, "Run the unit tests, since"));

    let linked = json!({
        "id": "task-1",
        "call": "c1",
        "kind": "command",
        "description": "Run the unit tests",
        "since": attn_testkit::WALL_START_MS
    });
    change(
        &mut world,
        3,
        json!([
            ["s", ["rows", 3], {
                "_tag": "call", "id": "c1", "entry": 10, "kind": "execute", "name": "execute",
                "summary": "Run the unit tests", "subject": "cargo test", "status": "running"
            }],
            ["s", ["rows", 4], {
                "_tag": "reasoning", "id": "r1", "entry": 11,
                "text": "Checking status while tests run"
            }],
            ["s", ["state", "background"], [linked]]
        ]),
    );
    assert!(
        world.screen().find(Target::key(LINE)).is_none(),
        "one command while working shows inline with no list to open: {}",
        world.screen()
    );
    for words in [
        "Working for",
        "1 in the background",
        "since",
        "Run the unit tests",
    ] {
        assert!(says(&world, words), "no {words}: {}", world.screen());
    }
    assert!(
        !world.screen().get(Target::key(LIVE_CALLS)).is("button"),
        "a backgrounded call linked by call id is not also folded into live_calls: {}",
        world.screen()
    );
    assert!(
        world.screen().find(Target::key(row("c1"))).is_some(),
        "the backgrounded call stays visible in the timeline: {}",
        world.screen()
    );

    change(
        &mut world,
        4,
        json!([
            ["s", ["rows", 5], {
                "_tag": "call", "id": "c2", "entry": 12, "kind": "read", "name": "read",
                "summary": "Read status.rs", "subject": "status.rs", "status": "running"
            }]
        ]),
    );
    let live_calls_words = crate::wire::drawn_words(&world, LIVE_CALLS).unwrap_or_default();
    assert!(
        live_calls_words.contains("1 call") && !live_calls_words.contains("2 calls"),
        "only the foreground call counts in live_calls: {live_calls_words}"
    );
    assert!(says(&world, "Run the unit tests"));

    change(
        &mut world,
        5,
        json!([
            ["s", ["state", "status"], "idle"],
            [
                "s",
                ["state", "background"],
                [ran("unit", "Run the unit tests")]
            ]
        ]),
    );
    assert!(
        world.screen().find(Target::key(LINE)).is_none(),
        "one command has no list to open: {}",
        world.screen()
    );
    for words in ["Running in the background", "since", "Run the unit tests"] {
        assert!(says(&world, words), "no {words}: {}", world.screen());
    }

    change(&mut world, 6, json!([["d", ["state", "background"]]]));
    assert!(
        !says(&world, "Running in the background"),
        "{}",
        world.screen()
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_program_that_moves_to_the_background_keeps_its_row_and_a_stop_ends_only_the_run_shown() {
    const LIVE_CALLS: &str = "tile.c.chat.live_calls";
    let program = |status: &str| {
        json!({"_tag": "call", "id": "p1", "entry": 2, "kind": "execute", "name": "codemode",
               "subject": "return await tools.bash({command: 'make all'});", "summary": "Watch the build",
               "calls": {"execute": 2, "read": 1}, "to": 5, "status": status})
    };
    let read = json!({"_tag": "call", "id": "c6", "entry": 6, "kind": "read", "name": "read",
                      "subject": "build.log", "status": "running"});
    let mut state = idle();
    state["status"] = json!("working");
    state["stopTarget"] = json!({"conversation": "v1", "entry": 1});
    let user = json!({"_tag": "user", "id": "u1", "entry": 1, "text": "Build it"});
    let mut world = start(Daemon::scripted());
    emit(
        &mut world,
        1,
        true,
        timeline(json!([user, program("running"), read]), state),
    );
    let live = |world: &World| crate::wire::drawn_words(world, LIVE_CALLS).unwrap_or_default();
    assert_eq!(shown(&world), ["u1", "p1"], "{}", world.screen());
    assert!(live(&world).contains("2 calls"), "{}", live(&world));

    let moved = json!([{"id": "p1", "call": "p1", "kind": "command",
                        "description": "Watch the build", "since": attn_testkit::WALL_START_MS}]);
    change(
        &mut world,
        2,
        json!([
            ["s", ["rows", 1], program("done")],
            ["s", ["state", "background"], moved]
        ]),
    );
    assert_eq!(shown(&world), ["u1", "p1"], "{}", world.screen());
    assert!(live(&world).contains("1 call"), "{}", live(&world));
    for words in [
        "Watch the build",
        "ran 2 commands · read 1 file",
        "1 in the background",
    ] {
        assert!(says(&world, words), "no {words}: {}", world.screen());
    }

    world.gesture(|app| app.click(Target::key("tile.c.chat.stop")));
    world.settle();
    assert_eq!(
        sent(&world, "chat_stop"),
        [json!({"cmd": "chat_stop", "session_id": SESSION,
                "target": {"conversation": "v1", "entry": 1}})]
    );
}

#[test]
fn a_chat_tile_brought_back_from_its_own_window_keeps_watching_its_chat() {
    let mut world = opened(Daemon::scripted());
    let popped = || {
        let mut chat = pane("c");
        chat["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
        chat
    };
    arrange(&mut world, split(vec![pane("a"), popped()]), 2);
    assert_eq!(world.tile_windows().len(), 1, "{:?}", world.tile_windows());

    let watched = world.daemon.sent_of("chat_watch").len();
    arrange(&mut world, split(vec![pane("a"), pane("c")]), 3);
    assert_eq!(
        world.daemon.sent_of("chat_watch").len(),
        watched + 1,
        "the window it came back to watches the chat again"
    );
    let rows = json!([{"_tag": "assistant", "id": "a1", "entry": 4, "text": "Still live"}]);
    emit(&mut world, 1, true, timeline(rows, idle()));

    assert!(says(&world, "Still live"), "{}", world.screen());
    assert!(!says(&world, "Not live"), "{}", world.screen());
}

#[test]
fn switching_desktops_lets_go_of_the_chat_and_coming_back_shows_its_words_and_draft_at_once() {
    let mut world = opened(Daemon::scripted());
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.type_text("half a thought"));
    world.settle();
    let watched = world.daemon.sent_of("chat_watch").len();

    current(&mut world, "work/desktop_2", 2);
    world.settle();
    assert_eq!(
        world.daemon.sent_of("courier_close"),
        [json!({"cmd": "courier_close", "courier": COURIER})]
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());

    current(&mut world, DESKTOP, 3);
    world.settle();
    assert_eq!(world.daemon.sent_of("chat_watch").len(), watched + 1);
    assert_eq!(shown(&world), ["u1", "w1", "a1"]);
    assert_eq!(composed(&world), "half a thought");

    let late = json!([{"_tag": "assistant", "id": "a2", "entry": 5, "text": "Said while away"}]);
    emit(&mut world, 1, true, timeline(late, idle()));
    assert!(says(&world, "Said while away"));
}

#[test]
fn a_chat_in_its_own_window_stays_live_while_another_desktop_is_shown() {
    let mut world = opened(Daemon::scripted());
    let mut popped = pane("c");
    popped["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    let tree = split(vec![pane("a"), popped]);
    arrange(&mut world, tree.clone(), 2);
    let window = world.tile_windows()[0].key.clone();
    let closed = world.daemon.sent_of("courier_close").len();

    current_beside(&mut world, "work/desktop_2", tree, 3);

    assert_eq!(world.daemon.sent_of("courier_close").len(), closed);
    let rows = json!([{"_tag": "assistant", "id": "a1", "entry": 4, "text": "Still live"}]);
    emit(&mut world, 1, true, timeline(rows, idle()));
    let screen = world.tile_screen(&window);
    assert!(screen.to_string().contains("Still live"), "{screen}");
}

#[test]
fn a_chat_on_the_home_desktop_in_front_is_followed() {
    let world = start_with(Daemon::scripted(), chat_session(None), |mut state| {
        for desktop in state.desktops.iter_mut().flatten() {
            desktop.kind = attn_protocol::DesktopKind::Home;
        }
        state
    });

    assert_eq!(
        world.daemon.sent_of("chat_watch"),
        [json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER})]
    );
    assert!(world.daemon.sent_of("courier_close").is_empty());
}

#[test]
fn keys_walk_the_rows_and_enter_unfolds_a_work_row_into_its_calls_or_says_they_cannot_be_read() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_rows",
        [
            Answer::Reply(message(ChatRowsResultMessage {
                error: "the owner is gone".into(),
                ..ChatRowsResultMessage::new()
            })),
            Answer::Rows(json!({"rows": [call("c1", 2), call("c2", 3)]})),
        ],
    );
    let mut world = opened(daemon);

    press(&mut world, Key::Escape);
    press(&mut world, Key::Down);
    assert_eq!(
        selected(&world).as_deref(),
        Some(row("a1").as_str()),
        "the first step lands on the newest row"
    );
    press(&mut world, Key::Up);
    assert_eq!(selected(&world).as_deref(), Some(row("w1").as_str()));

    press(&mut world, Key::Enter);
    assert_eq!(
        world.daemon.sent_of("chat_rows").len(),
        1,
        "opening a work row reads its calls"
    );
    assert!(
        says(&world, "Couldn't read its calls"),
        "{}",
        world.screen()
    );
    assert!(!says(&world, "Reading"));

    press(&mut world, Key::Enter);
    press(&mut world, Key::Enter);
    assert_eq!(
        world.daemon.sent_of("chat_rows").len(),
        2,
        "opening it again reads its calls again"
    );
    assert_eq!(shown(&world), ["u1", "w1", "w1/c1", "w1/c2", "a1"]);
    assert!(!says(&world, "Couldn't read its calls"));
    assert!(world.screen().get(Target::key(row("w1"))).is("expanded"));

    press(&mut world, Key::Down);
    press(&mut world, Key::Text(" ".into()));
    assert!(says(&world, "+new line"), "an open call shows its change");
    assert!(says(&world, "edited src/main.rs"), "and what it printed");

    press(&mut world, Key::Up);
    press(&mut world, Key::Enter);
    assert_eq!(
        shown(&world),
        ["u1", "w1", "a1"],
        "closing the work row folds its calls away"
    );
    press(&mut world, Key::Enter);
    assert_eq!(
        world.daemon.sent_of("chat_rows").len(),
        2,
        "a work row read once is not read again"
    );
    assert_eq!(shown(&world), ["u1", "w1", "w1/c1", "w1/c2", "a1"]);

    press(&mut world, Key::Home);
    assert_eq!(selected(&world).as_deref(), Some(row("u1").as_str()));
    press(&mut world, Key::End);
    assert_eq!(selected(&world).as_deref(), Some(row("a1").as_str()));
    press(&mut world, Key::Escape);
    assert_eq!(selected(&world), None);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_subagent_s_row_says_what_its_calls_did_and_unfolds_them_beside_the_notices_and_limit_the_sdk_adds()
 {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_rows",
        [Answer::Rows(json!({"rows": [
            {"_tag": "call", "id": "c3", "entry": 3, "kind": "read", "name": "Read", "status": "done", "subject": "README.md"},
            {"_tag": "call", "id": "c5", "entry": 5, "kind": "execute", "name": "Bash", "status": "done", "subject": "wc -l README.md"},
        ]}))],
    );
    let mut world = start(daemon);
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Ask a subagent about the readme"},
        {"_tag": "call", "id": "c2", "entry": 2, "kind": "agent", "name": "Agent", "status": "done",
         "subject": "Read the readme", "summary": "Reading the readme", "ms": 84,
         "output": {"text": "The readme is one line long."}, "calls": {"read": 1, "execute": 1}, "to": 5},
        {"_tag": "notice", "id": "n6", "entry": 6, "event": "compacted", "text": "Claude compacted the context"},
        {"_tag": "notice", "id": "n7", "entry": 7, "event": "background", "text": "Build in the background finished"},
        {"_tag": "notice", "id": "n8", "entry": 8, "event": "info", "text": "Opus 5.5's safeguards stopped the response above"},
        {"_tag": "end", "id": "e9", "entry": 9, "outcome": "failed",
         "failure": {"kind": "rate_limited", "text": "The agent reached a usage limit.", "steps": ["wait", "switch_model"],
                     "details": "Claude Code ended the run: Usage limit reached",
                     "limit": "5-hour limit", "resets_at": 4102444800i64}},
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));

    assert!(
        says(&world, "Reading the readme · ran 1 command · read 1 file"),
        "{}",
        world.screen()
    );
    for notice in [
        "Claude compacted the context",
        "Build in the background finished",
        "Opus 5.5's safeguards stopped the response above",
    ] {
        assert!(says(&world, notice), "the chat shows the notice {notice:?}");
    }
    assert!(
        says(&world, "5-hour limit reached until "),
        "{}",
        world.screen()
    );

    press(&mut world, Key::Escape);
    press(&mut world, Key::Down);
    press(&mut world, Key::Up);
    press(&mut world, Key::Up);
    press(&mut world, Key::Up);
    press(&mut world, Key::Up);
    assert_eq!(selected(&world).as_deref(), Some(row("c2").as_str()));
    press(&mut world, Key::Enter);
    let read = world.daemon.sent_of("chat_rows");
    assert_eq!(read.len(), 1, "opening the subagent's row reads its calls");
    assert_eq!(
        (&read[0]["work"], &read[0]["from"], &read[0]["to"]),
        (&json!("c2"), &json!(2), &json!(5))
    );
    assert_eq!(
        shown(&world),
        ["u1", "c2", "c2/c3", "c2/c5", "n6", "n7", "n8", "e9"]
    );
    assert!(
        says(&world, "The readme is one line long."),
        "the open row shows the subagent's report"
    );
    press(&mut world, Key::Enter);
    assert_eq!(
        shown(&world),
        ["u1", "c2", "n6", "n7", "n8", "e9"],
        "closing it folds the calls away"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_newest_failed_run_ends_on_a_card_and_an_earlier_or_a_stopped_one_on_a_line() {
    let end = |id: &str, entry: i64, outcome: &str, failure: Value| json!({"_tag": "end", "id": id, "entry": entry, "outcome": outcome, "failure": failure});
    let exited = json!({"kind": "agent_exited", "text": "The agent stopped before it answered.", "steps": ["retry", "details"]});
    let said =
        |id: &str, entry: i64| json!({"_tag": "user", "id": id, "entry": entry, "text": "Go on"});
    let session = Session {
        failure: Some(attn_protocol::ChatFailureKind::AgentExited),
        ..chat_session(None)
    };
    let mut world = start_as(Daemon::scripted(), session);
    let spent = failure(
        "no_credit",
        "The account has no credit left.",
        "the first error",
    );
    let rows = json!([
        said("u1", 1),
        json!({"_tag": "end", "id": "e2", "entry": 2, "outcome": "interrupted"}),
        said("u3", 3),
        end("e4", 4, "failed", spent),
        said("u5", 5),
        end("e6", 6, "cut_short", exited),
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));

    let part = |world: &World, id: &str, part: &str| {
        let key = Target::key(format!("tile.c.chat.failed.{id}.{part}"));
        world.screen().find(key).and_then(|node| node.name)
    };
    assert!(says(&world, "Stopped before it answered"));
    assert_eq!(part(&world, "e2", "card"), None);
    assert_eq!(part(&world, "e4", "card"), None);
    let earlier = part(&world, "e4", "fold");
    assert_eq!(earlier.as_deref(), Some("Account is out of credit"));
    let newest = part(&world, "e6", "card");
    assert_eq!(newest.as_deref(), Some("Agent stopped unexpectedly"));

    let ops = json!([
        ["s", ["state", "status"], "working"],
        ["s", ["state", "since"], 0]
    ]);
    let working = json!([{"_tag": "change", "ops": ops}]);
    emit(&mut world, 2, false, working);
    assert_eq!(part(&world, "e6", "card"), None);
    let went_on = part(&world, "e6", "fold");
    assert_eq!(went_on.as_deref(), Some("Agent stopped unexpectedly"));
}

#[test]
fn a_start_that_a_signed_out_agent_refused_says_who_is_signed_out() {
    let refused = json!({"_tag": "end", "id": "e2", "entry": 2, "outcome": "failed", "notStarted": true, "harness": "opencode",
        "failure": failure("signed_out", "The agent is signed out.", "Authentication required")});
    let session = Session {
        failure: Some(attn_protocol::ChatFailureKind::SignedOut),
        ..chat_session(None)
    };
    let mut world = start_as(Daemon::scripted(), session);
    let rows = json!([{"_tag": "user", "id": "u1", "entry": 1, "text": "Go on"}, refused]);
    emit(&mut world, 1, true, timeline(rows, idle()));

    let named = |part: &str| {
        let key = Target::key(format!("tile.c.chat.failed.e2.{part}"));
        world.screen().get(key).name.unwrap_or_default()
    };
    assert_eq!(named("card"), "You are not signed in");
    assert_eq!(named("error"), "Authentication required");
}

#[test]
fn failed_starts_that_the_chat_went_on_from_are_lines_that_open_to_their_errors() {
    let said =
        |id: &str, entry: i64| json!({"_tag": "user", "id": id, "entry": entry, "text": "Go on"});
    let failed = |id: &str, entry: i64, why: &str| {
        json!({"_tag": "end", "id": id, "entry": entry, "outcome": "failed", "notStarted": true, "harness": "opencode",
        "failure": failure("not_started", "The agent did not start.", why)})
    };
    let part = |id: &str, part: &str| Target::key(format!("tile.c.chat.failed.{id}.{part}"));
    let session = Session {
        failure: Some(attn_protocol::ChatFailureKind::NotStarted),
        ..chat_session(None)
    };
    let mut world = start_as(Daemon::scripted(), session);
    let rows = json!([
        said("u1", 1),
        failed("e2", 2, "the first error"),
        said("u3", 3),
        failed("e4", 4, "the second error"),
        said("u5", 5),
        failed("e6", 6, "the third error"),
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));
    for id in ["e2", "e4"] {
        let line = world.screen().get(part(id, "fold"));
        assert_eq!(line.name.as_deref(), Some("Agent did not start"));
        assert!(line.is("collapsed") && world.screen().find(part(id, "card")).is_none());
        assert!(world.screen().find(part(id, "error")).is_none());
    }
    assert!(world.screen().find(part("e6", "card")).is_some());

    let error = |world: &World| {
        world
            .screen()
            .find(part("e4", "error"))
            .and_then(|well| well.name)
    };
    world.gesture(|app| app.click(part("e4", "fold")));
    world.settle();
    assert_eq!(error(&world).as_deref(), Some("the second error"));
    assert!(world.screen().find(part("e2", "error")).is_none());
    world.gesture(|app| app.click(part("e4", "fold")));
    world.settle();
    assert_eq!(error(&world), None);

    let mut stops = Vec::new();
    while !world.screen().get(part("e4", "fold")).is("focused") {
        world.gesture(|app| app.press("tab"));
        let stop = world.screen().focused().and_then(|node| node.key);
        assert!(
            !stops.contains(&stop),
            "Tab never reaches the line: {stops:?}"
        );
        stops.push(stop);
    }
    for shown in [Some("the second error"), None] {
        world.gesture(|app| app.press("space"));
        world.settle();
        assert_eq!(error(&world).as_deref(), shown);
    }
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_open_subagent_s_row_reads_its_calls_again_as_the_subagent_makes_and_ends_them() {
    fn read(id: &str, entry: i64, kind: &str, status: &str, subject: &str) -> Value {
        json!({"_tag": "call", "id": id, "entry": entry, "kind": kind, "name": "Tool",
               "status": status, "subject": subject})
    }
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_rows",
        [
            Answer::Rows(json!({"rows": [read("c3", 3, "read", "running", "README.md")]})),
            Answer::Rows(json!({"rows": [
                read("c3", 3, "read", "done", "README.md"),
                read("c4", 4, "execute", "running", "wc -l README.md"),
            ]})),
            Answer::Rows(json!({"rows": [
                read("c3", 3, "read", "done", "README.md"),
                read("c4", 4, "execute", "done", "wc -l README.md"),
            ]})),
        ],
    );
    let mut world = start(daemon);
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Ask a subagent about the readme"},
        {"_tag": "call", "id": "c2", "entry": 2, "kind": "agent", "name": "Agent", "status": "running",
         "subject": "Read the readme", "calls": {"read": 1}, "to": 3},
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));
    press(&mut world, Key::Escape);
    press(&mut world, Key::Down);
    assert_eq!(selected(&world).as_deref(), Some(row("c2").as_str()));
    press(&mut world, Key::Enter);
    assert_eq!(shown(&world), ["u1", "c2", "c2/c3"]);

    change(
        &mut world,
        2,
        json!([["s", ["rows", 1, "calls"], {"read": 1, "execute": 1}], ["s", ["rows", 1, "to"], 4]]),
    );
    assert_eq!(
        shown(&world),
        ["u1", "c2", "c2/c3", "c2/c4"],
        "the open row shows the call the subagent made since it was read"
    );
    change(&mut world, 3, json!([["s", ["rows", 1, "status"], "done"]]));

    let reads = world.daemon.sent_of("chat_rows");
    assert_eq!(
        reads
            .iter()
            .map(|r| (&r["from"], &r["to"]))
            .collect::<Vec<_>>(),
        [
            (&json!(2), &json!(3)),
            (&json!(2), &json!(4)),
            (&json!(2), &json!(4))
        ],
        "each change to the open row reads its calls again, through its newest"
    );
    press(&mut world, Key::Enter);
    press(&mut world, Key::Enter);
    assert_eq!(
        world.daemon.sent_of("chat_rows").len(),
        3,
        "a row unchanged since its read is not read again"
    );
    assert_eq!(shown(&world), ["u1", "c2", "c2/c3", "c2/c4"]);
    assert!(world.runtime_is_at_rest());
}

fn said(n: i64) -> Value {
    match n % 2 {
        0 => {
            json!({"_tag": "user", "id": format!("u{n}"), "entry": n, "text": format!("Question {n}")})
        }
        _ => {
            json!({"_tag": "assistant", "id": format!("a{n}"), "entry": n, "text": format!("Answer {n}, which runs on long enough to take a second line in a narrow tile.")})
        }
    }
}

#[test]
fn older_rows_arriving_above_leave_the_row_being_read_where_it_stands() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_rows", [Answer::Hold]);
    let mut world = start(daemon);
    let rows: Vec<Value> = (100..140).map(said).collect();
    let load = json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": rows, "state": idle(), "before": 100}}]);
    emit(&mut world, 1, true, load);
    press(&mut world, Key::Escape);
    for _ in 0..20 {
        press(&mut world, Key::Up);
    }
    let reading = selected(&world).expect("the keys chose a row");
    let before = world
        .screen()
        .bounds(Target::key(reading.as_str()))
        .expect("the row being read shows");

    let read = world
        .daemon
        .sent()
        .into_iter()
        .find(|request| request["cmd"] == "chat_rows")
        .expect("the app reads the rows before its window");
    let older: Vec<Value> = (60..100).map(said).collect();
    world.daemon.reply_rows(&read, &json!({"rows": older}));
    world.settle();

    assert_eq!(selected(&world).as_deref(), Some(reading.as_str()));
    let after = world
        .screen()
        .bounds(Target::key(reading.as_str()))
        .expect("the row being read still shows");
    assert!(
        (after[1] - before[1]).abs() < 0.5,
        "it stays put: {before:?}, then {after:?}"
    );
    press(&mut world, Key::Home);
    assert_eq!(
        selected(&world),
        Some(row("u60")),
        "Home goes to the first row the app now holds"
    );
    assert!(
        world
            .screen()
            .bounds(Target::key(row("u60").as_str()))
            .is_some(),
        "and shows it"
    );
}

#[test]
fn a_chat_still_launching_is_watched_once_its_launch_ends() {
    let starting = SessionLaunch {
        steps: vec![LaunchStep {
            kind: attn_protocol::LaunchStepKind::Harness,
            label: "Start OpenCode".into(),
            state: attn_protocol::LaunchStepState::Running,
            ..LaunchStep::default()
        }],
        ..SessionLaunch::default()
    };
    let mut world = start_as(Daemon::scripted(), chat_session(Some(starting)));
    assert!(world.daemon.sent_of("chat_watch").is_empty());

    world.daemon.emit(SessionStateChangedMessage {
        session: chat_session(None),
        ..SessionStateChangedMessage::new()
    });
    world.settle();

    assert_eq!(
        world.daemon.sent_of("chat_watch"),
        [json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER})]
    );
}

pub(super) const COMPOSER: &str = "tile.c.chat.composer";

pub(crate) fn talked() -> Value {
    json!({"event": "chat_result", "success": true})
}

/// A failure as the daemon sends it.
pub(super) fn failure(kind: &str, text: &str, details: &str) -> Value {
    json!({"kind": kind, "text": text, "details": details, "steps": ["retry", "details"]})
}

/// Whether each of `words` is on screen and drawn in the error ink of the theme that the app shows.
pub(super) fn in_error_ink(world: &World, words: &[&str], dark: bool) {
    let error = attn_ui::colors::scheme_for(None).colors(dark).ui.error;
    for said in words {
        let inks: Vec<_> = (world.runtime().elements().into_iter())
            .filter(|e| e.text.as_deref() == Some(*said))
            .map(|e| e.text_color)
            .collect();
        assert!(!inks.is_empty(), "{said} is not shown: {}", world.screen());
        assert!(
            inks.iter().all(|ink| *ink == Some(error)),
            "{said} in {inks:?}, not {error:?}"
        );
    }
}

/// Settings that show the app in its dark or light theme.
pub(super) fn themed(mut state: InitialStateMessage, dark: bool) -> InitialStateMessage {
    let theme = if dark { "dark" } else { "light" };
    (state.settings.get_or_insert_default()).insert("theme".into(), theme.into());
    state
}

/// The answer of a chat that did not do what the app asked.
pub(super) fn refused(why: &str) -> Value {
    json!({"event": "chat_result", "success": false,
           "failure": failure("unknown", "Something went wrong.", why)})
}

pub(super) fn change(world: &mut World, n: i64, ops: Value) {
    emit(world, n, false, json!([{"_tag": "change", "ops": ops}]));
}

fn sent(world: &World, cmd: &str) -> Vec<Value> {
    world
        .daemon
        .sent_of(cmd)
        .into_iter()
        .map(|mut request| {
            if let Some(o) = request.as_object_mut() {
                o.remove("request_id");
            }
            request
        })
        .collect()
}

fn composed(world: &World) -> String {
    world
        .screen()
        .get(Target::key(COMPOSER))
        .value
        .unwrap_or_default()
}

pub(super) fn focused(world: &World) -> Option<String> {
    world.screen().focused().and_then(|node| node.key)
}

#[test]
fn words_typed_in_a_chat_are_sent_to_it_and_sent_again_under_their_request_after_the_daemon_hangs_up()
 {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Hold, Answer::Reply(talked())]);
    let mut world = opened(daemon);

    world.gesture(|app| app.type_text("Fix the flaky test"));
    world.settle();
    assert_eq!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "typing in a chat writes to it"
    );
    assert_eq!(composed(&world), "Fix the flaky test");
    press(&mut world, Key::Enter);

    assert_eq!(
        sent(&world, "chat_send"),
        [json!({"cmd": "chat_send", "session_id": SESSION, "text": "Fix the flaky test"})]
    );
    assert_eq!(composed(&world), "", "the words left the composer");
    let tray_texts = |world: &World, item: usize| -> Vec<String> {
        world
            .screen()
            .descendants(Target::key(format!("tile.c.chat.queue_tray.{item}")))
            .iter()
            .filter_map(|node| node.name.clone().or(node.value.clone()))
            .collect()
    };
    assert_eq!(
        tray_texts(&world, 0),
        ["Sending", "Fix the flaky test"],
        "dispatched message shows as Sending in the queue tray while awaiting its answer"
    );

    world.daemon.disconnect();
    world.settle();
    assert_eq!(
        world.daemon.sent_of("chat_send").len(),
        1,
        "nothing goes while the app is away"
    );
    world.advance(Duration::from_millis(1000));
    world.settle();
    let sends = world.daemon.sent_of("chat_send");
    assert_eq!(
        sends.len(),
        2,
        "the words unanswered when the daemon hung up go again"
    );
    assert_eq!(sends[0]["request_id"], sends[1]["request_id"]);
    assert_eq!(sends[1]["text"], "Fix the flaky test");

    world.settle();
    assert_eq!(
        world.daemon.sent_of("chat_send").len(),
        2,
        "answered words go once"
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.queue_tray"))
            .is_none(),
        "settled message leaves the queue tray"
    );
}

#[test]
fn two_messages_show_sending_and_queued_and_keep_order_through_a_drop_and_lost_reply() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_send",
        [
            Answer::Hold,
            Answer::Reply(talked()),
            Answer::Hold,
            Answer::Reply(talked()),
        ],
    );
    let mut world = opened(daemon);
    let tray = |world: &World, item: usize| -> Vec<String> {
        world
            .screen()
            .descendants(Target::key(format!("tile.c.chat.queue_tray.{item}")))
            .iter()
            .filter_map(|node| node.name.clone().or(node.value.clone()))
            .collect()
    };

    world.gesture(|app| app.type_text("first before drop"));
    world.settle();
    press(&mut world, Key::Enter);
    world.gesture(|app| app.type_text("second waits in order"));
    world.settle();
    press(&mut world, Key::Enter);

    assert_eq!(world.daemon.sent_of("chat_send").len(), 1);
    assert_eq!(tray(&world, 0), ["Sending", "first before drop"]);
    assert_eq!(tray(&world, 1), ["Queued", "second waits in order"]);

    let mut with_first = rows().as_array().cloned().unwrap();
    with_first.push(json!({"_tag": "user", "id": "u3", "entry": 3, "text": "first before drop"}));
    emit(
        &mut world,
        2,
        true,
        timeline(Value::Array(with_first), idle()),
    );

    world.daemon.disconnect();
    world.settle();
    world.advance(Duration::from_millis(1000));
    world.settle();

    let sends = world.daemon.sent_of("chat_send");
    assert_eq!(
        sends.len(),
        3,
        "first resends and settles, then second dispatches"
    );
    assert_eq!(sends[0]["request_id"], sends[1]["request_id"]);
    assert_eq!(sends[1]["text"], "first before drop");
    assert_eq!(sends[2]["text"], "second waits in order");
    assert_ne!(sends[2]["request_id"], sends[0]["request_id"]);
    assert_eq!(tray(&world, 0), ["Sending", "second waits in order"]);
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.queue_tray.1"))
            .is_none()
    );
    assert!(world.screen().find(Target::key(row("u3"))).is_some());
    let first_shown = world
        .screen()
        .descendants(Target::key(VIEW))
        .iter()
        .filter(|node| {
            node.name
                .as_deref()
                .is_some_and(|name| name.contains("first before drop"))
        })
        .count();
    assert_eq!(
        first_shown, 1,
        "first message appears once in the chat after leaving the tray"
    );

    world.daemon.disconnect();
    world.settle();
    world.advance(Duration::from_millis(1000));
    world.settle();

    let sends = world.daemon.sent_of("chat_send");
    assert_eq!(sends.len(), 4);
    assert_eq!(sends[2]["request_id"], sends[3]["request_id"]);
    assert_eq!(sends[3]["text"], "second waits in order");
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.queue_tray"))
            .is_none(),
        "both messages leave the queue tray once answered"
    );
    assert!(world.runtime_is_at_rest());
}

/// The interrupted row of the stop `request`.
fn interrupted(request: &str) -> Value {
    json!({"_tag": "notice", "id": "e5", "entry": 5, "event": "interrupted",
           "author": {"id": "ada", "name": "ada"}, "text": "ada interrupted",
           "requestId": request})
}

fn stop_request(world: &World) -> String {
    world.daemon.sent_of("chat_stop")[0]["request_id"]
        .as_str()
        .expect("a chat_stop names its request")
        .to_owned()
}

#[test]
fn a_send_the_chat_refuses_puts_its_words_back_ahead_of_the_words_typed_meanwhile() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_send", [Answer::Hold]);
    let mut world = opened(daemon);
    world.gesture(|app| app.type_text("first message"));
    world.settle();
    press(&mut world, Key::Enter);
    let request = world.daemon.sent_of("chat_send").remove(0);
    world.gesture(|app| app.type_text("second draft"));
    world.settle();

    world
        .daemon
        .reply_to(&request, refused("studio is unreachable"));
    world.settle();
    assert_eq!(composed(&world), "first message\n\nsecond draft");
}

#[test]
fn a_stop_whose_answer_the_dropped_link_lost_gets_its_words_from_the_chats_draft() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_stop", [Answer::Hold]);
    daemon.on("draft_save", |request| {
        let coming: attn_protocol::Draft =
            serde_json::from_value(request["draft"].clone()).unwrap();
        let written = coming
            .chat
            .as_ref()
            .map_or("", |chat| chat.text.as_str())
            .to_owned();
        let merged = if written.is_empty() {
            "only the payment step".to_owned()
        } else {
            format!("only the payment step\n\n{written}")
        };
        let result = attn_testkit::message(attn_protocol::DraftSaveResultMessage {
            request_id: request["request_id"].as_str().unwrap().into(),
            success: true,
            generation: coming.generation,
            ..attn_protocol::DraftSaveResultMessage::new()
        });
        let updated = attn_testkit::push(attn_protocol::DraftUpdatedMessage {
            profile_id: ProfileID::new("work"),
            draft: attn_protocol::Draft {
                owner: coming.owner,
                generation: (1 << 20) + coming.generation,
                chat: Some(attn_protocol::ChatDraft {
                    text: merged,
                    ..attn_protocol::ChatDraft::default()
                }),
                ..attn_protocol::Draft::default()
            },
            ..attn_protocol::DraftUpdatedMessage::new()
        });
        vec![result, updated]
    });
    let mut world = opened(daemon);
    change(
        &mut world,
        2,
        json!([["s", ["state", "status"], "working"]]),
    );
    world.gesture(|app| app.type_text("and the cart"));
    world.settle();
    press(&mut world, Key::Escape);
    assert_eq!(
        sent(&world, "chat_stop"),
        [json!({"cmd": "chat_stop", "session_id": SESSION})]
    );
    let request = stop_request(&world);

    world.daemon.disconnect();
    world.settle();
    world.advance(Duration::from_millis(1000));
    world.settle();
    let mut after = rows().as_array().cloned().unwrap_or_default();
    after.push(interrupted(&request));
    emit(
        &mut world,
        1,
        true,
        timeline(Value::Array(after.clone()), idle()),
    );
    draft_saves(&mut world);
    assert_eq!(composed(&world), "only the payment step\n\nand the cart");

    emit(&mut world, 1, true, timeline(Value::Array(after), idle()));
    assert_eq!(composed(&world), "only the payment step\n\nand the cart");
}

/// Makes `desktop_id` the profile's current desktop, beside the chat's own desktop and a second one.
pub(super) fn current(world: &mut World, desktop_id: &str, revision: i64) {
    current_beside(world, desktop_id, pane("c"), revision);
}

/// Shows `desktop_id` while the chat's desktop holds `tree`.
fn current_beside(world: &mut World, desktop_id: &str, tree: Value, revision: i64) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: desktop_id.into(),
            ..Profile::default()
        },
        desktops: vec![
            desktop(tree, revision),
            Desktop {
                id: "work/desktop_2".into(),
                profile_id: ProfileID::new("work"),
                name: "Desktop 2".into(),
                shortcut_slot: Some(2),
                order_key: "2".into(),
                revision,
                ..Desktop::default()
            },
        ],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

#[test]
fn words_being_written_stay_in_the_composer_while_the_chat_leaves_the_desktop() {
    let mut world = opened(Daemon::scripted());
    world.gesture(|app| app.type_text("half a thought"));
    world.settle();

    current(&mut world, "work/desktop_2", 2);
    assert!(
        world.screen().find(Target::key(COMPOSER)).is_none(),
        "the chat left the screen"
    );
    current(&mut world, DESKTOP, 3);
    emit(&mut world, 1, true, timeline(rows(), idle()));

    assert_eq!(composed(&world), "half a thought");
}

/// Makes `shown` the profile's current desktop, beside desktop 1 with its two chats and `d` active.
fn beside_a_second_chat(world: &mut World, shown: &str, revision: i64) {
    let second = Desktop {
        id: "work/desktop_2".into(),
        profile_id: ProfileID::new("work"),
        name: "Desktop 2".into(),
        shortcut_slot: Some(2),
        order_key: "2".into(),
        revision,
        ..Desktop::default()
    };
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: shown.into(),
            ..Profile::default()
        },
        desktops: vec![two_panes("d", revision), second],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

#[test]
fn a_chat_left_while_writing_does_not_take_the_keyboard_back_from_the_chat_beside_it() {
    let mut world = two_chats(Daemon::scripted());
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.type_text("half a thought"));
    world.settle();
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));

    beside_a_second_chat(&mut world, "work/desktop_2", 2);
    beside_a_second_chat(&mut world, DESKTOP, 3);
    emit(&mut world, 1, true, timeline(rows(), idle()));

    assert_ne!(focused(&world).as_deref(), Some(COMPOSER));
    world.gesture(|app| app.type_text(" more"));
    world.settle();
    assert_eq!(composed(&world), "half a thought");
}

#[test]
fn a_chat_on_a_model_its_catalog_does_not_list_names_its_harness_and_picks_that_model() {
    use super::settings::harness_catalogs::{model, options};
    let mut opencode = built_in_harnesses()[0].clone();
    opencode.id = "opencode".into();
    opencode.name = "OpenCode".into();
    opencode.terminal.as_mut().unwrap().options.discovery = true;
    opencode.chat = opencode.terminal.take();
    let daemon = Daemon::scripted().harnesses(vec![opencode]);
    daemon.on("harness_models", |_| {
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: vec![attn_protocol::HarnessModel {
                provider: "openai".into(),
                tier_name: Some("gpt-5.5".into()),
                ..model(
                    "opencode",
                    "openai/gpt-5.5",
                    "GPT-5.5",
                    None,
                    &["low", "high"],
                )
            }],
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_providers", move |_| {
        message(attn_protocol::ChatProvidersResultMessage {
            agent: "opencode".into(),
            provider: Some(attn_protocol::ChatProvider {
                id: "opencode".into(),
                name: "OpenCode".into(),
                kind: "opencode".into(),
                status: attn_protocol::ChatProviderStatus::Ready,
                ..attn_protocol::ChatProvider::default()
            }),
            success: true,
            ..attn_protocol::ChatProvidersResultMessage::new()
        })
    });
    let mut world = start(daemon);
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows(),
            json!({"status": "idle", "model": {"harness": "opencode", "model": "default"}}),
        ),
    );
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    let chip = world
        .screen()
        .get(Target::key(format!("settings.route.chat.{SESSION}")))
        .value
        .unwrap_or_default();
    assert_eq!(chip, "OpenCode › default");
    assert_eq!(
        model_chip(&world),
        "OpenCode › default",
        "the chip names an unlisted model by the server's own name"
    );
    press_chord(&mut world, "mod+shift+m");
    let selected: Vec<String> = (options(&world, "sources").into_iter())
        .filter(|(_, selected, _)| *selected)
        .map(|(name, ..)| name)
        .collect();
    assert_eq!(
        selected,
        ["OpenCode"],
        "the picker opens on the chat's harness"
    );
    let models = options(&world, "models");
    assert!(
        models
            .iter()
            .any(|(name, selected, _)| name.starts_with("default") && *selected)
            && !models
                .iter()
                .any(|(name, _, _)| name.starts_with("OpenCode default")),
        "the picker shows the model the chat runs on as its pick, and offers no harness default: {models:?}"
    );

    world.daemon.on("harness_models", |request| {
        let mut models = vec![attn_protocol::HarnessModel {
            provider: "openai".into(),
            tier_name: Some("gpt-5.5".into()),
            ..model(
                "opencode",
                "openai/gpt-5.5",
                "GPT-5.5",
                None,
                &["low", "high"],
            )
        }];
        if request["renew"] == true {
            models.push(attn_protocol::HarnessModel {
                provider: "acme".into(),
                tier_name: Some("m2".into()),
                ..model("opencode", "acme/m2", "Acme M2", None, &[])
            });
        }
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models,
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    press(&mut world, Key::Escape);
    press_chord(&mut world, "mod+shift+m");
    let refreshed = options(&world, "models");
    assert!(
        refreshed
            .iter()
            .any(|(name, _, _)| name.starts_with("Acme M2")),
        "reopening a chat's model picker refreshes cached models: {refreshed:?}"
    );
}

#[test]
fn the_chat_s_model_picker_walks_and_searches_harnesses_keeps_the_model_for_an_effort_alone() {
    use super::settings::harness_catalogs::{model, options, pick_effort, picker_open};
    let chat_only = |id: &str, name: &str| {
        let mut harness = built_in_harnesses()[0].clone();
        harness.id = id.into();
        harness.name = name.into();
        harness.terminal.as_mut().unwrap().options.discovery = true;
        harness.chat = harness.terminal.take();
        harness
    };
    let daemon = Daemon::scripted().harnesses(vec![
        chat_only("opencode", "OpenCode"),
        chat_only("pi", "Pi"),
    ]);
    let listed = |harness: &str, id: &str, name: &str, default_effort: Option<&str>| {
        attn_protocol::HarnessModel {
            tier_name: Some(name.to_lowercase()),
            default_effort: default_effort.map(str::to_owned),
            ..model(harness, id, name, None, &["low", "medium", "high"])
        }
    };
    daemon.on("harness_models", move |request| {
        let models = match request["harness"].as_str() {
            Some("pi") => vec![listed("pi", "claude/claude-opus-5-5", "Opus", None)],
            _ => vec![listed(
                "opencode",
                "openai/gpt-5.5",
                "GPT-5.5",
                Some("medium"),
            )],
        };
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models,
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_providers", move |request| {
        let agent = request["agent"].as_str().unwrap_or_default().to_owned();
        message(attn_protocol::ChatProvidersResultMessage {
            host: String::new(),
            agent: agent.clone(),
            provider: Some(attn_protocol::ChatProvider {
                id: agent.clone(),
                name: agent.clone(),
                kind: agent,
                status: attn_protocol::ChatProviderStatus::Ready,
                ..attn_protocol::ChatProvider::default()
            }),
            success: true,
            ..attn_protocol::ChatProvidersResultMessage::new()
        })
    });
    daemon.on("chat_model", |_| talked());
    let mut world = start(daemon);
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows(),
            json!({"status": "idle", "model": {"harness": "opencode", "model": "openai/gpt-5.5"}}),
        ),
    );
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    let active = |world: &World| {
        world
            .screen()
            .active_option()
            .and_then(|n| n.name)
            .unwrap_or_default()
    };
    let names = |world: &World, column: &str| -> Vec<String> {
        options(world, column)
            .into_iter()
            .map(|(name, ..)| name)
            .collect()
    };

    let chip = world
        .screen()
        .get(Target::key(format!("settings.route.chat.{SESSION}")))
        .value
        .unwrap_or_default();
    assert_eq!(
        chip, "OpenCode › GPT-5.5 · medium",
        "the chip names the harness, the catalog's name for the model and the effort it reports as its default"
    );
    press_chord(&mut world, "mod+shift+m");
    assert_eq!(names(&world, "sources"), ["OpenCode", "Pi"]);
    assert!(
        world.runtime_is_at_rest(),
        "the open picker draws nothing while it sits"
    );
    assert_eq!(
        active(&world),
        "GPT-5.5",
        "the picker opens on the model the chat runs"
    );
    assert_eq!(names(&world, "models"), ["GPT-5.5"]);
    press(&mut world, Key::Right);
    assert_eq!(
        active(&world),
        "medium",
        "the effort the model reports as its default is the one highlighted, with no Default row"
    );
    press(&mut world, Key::Left);
    press(&mut world, Key::Left);
    assert_eq!(active(&world), "OpenCode");
    press(&mut world, Key::Down);
    assert_eq!(active(&world), "Pi");
    press(&mut world, Key::Right);
    assert_eq!(active(&world), "Opus");
    press_chord(&mut world, "mod+up");
    assert_eq!(
        names(&world, "models"),
        ["GPT-5.5"],
        "Command-Up moves to the harness above"
    );

    world.gesture(|app| app.type_text("opus"));
    world.settle();
    assert_eq!(
        names(&world, "found"),
        ["Opus"],
        "the search finds every harness's models and offers no typed id for a chat"
    );
    press(&mut world, Key::Escape);
    assert!(picker_open(&world), "the first Escape clears the search");
    assert_eq!(names(&world, "models"), ["GPT-5.5"]);
    press(&mut world, Key::Escape);
    assert!(!picker_open(&world));
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(COMPOSER),
        "closing gives the keyboard back to the composer"
    );

    press_chord(&mut world, "mod+shift+m");
    pick_effort(&mut world, "high");
    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "model": "", "effort": "high"})],
        "an effort picked alone keeps the model the chat runs on"
    );
    emit(
        &mut world,
        2,
        false,
        json!([{"_tag": "change", "ops": [["s", ["state", "model", "effort"], "high"]]}]),
    );
    assert_eq!(
        model_chip(&world),
        "OpenCode › GPT-5.5 · high",
        "the chip names the effort the chat runs at"
    );

    press_chord(&mut world, "mod+shift+m");
    world.gesture(|app| app.type_text("opus"));
    press(&mut world, Key::Enter);
    assert!(!picker_open(&world));
    let picked: Vec<(Value, Value)> = (world.daemon.sent_of("chat_model").iter())
        .map(|sent| (sent["model"].clone(), sent["harness"].clone()))
        .collect();
    assert_eq!(
        picked[1],
        (json!("claude/claude-opus-5-5"), json!("pi")),
        "{picked:?}"
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(COMPOSER)
    );

    let chip = format!("settings.route.chat.{SESSION}");
    world.gesture(|app| app.click(Target::key(chip)));
    world.gesture(|app| app.type_text("opus"));
    press(&mut world, Key::Enter);
    assert!(!picker_open(&world));
    world.gesture(|app| app.type_text("hello"));
    world.settle();
    assert_eq!(
        composed(&world),
        "hello",
        "a pick made from the chip leaves the keyboard in the composer"
    );
}

#[test]
fn a_chat_s_picker_lists_the_harnesses_that_run_chats_then_their_models_on_the_reported_defaults_and_shows_a_refused_switch()
 {
    use super::settings::harness_catalogs::{model, options, picker_open};
    let mut harnesses = built_in_harnesses();
    for h in &mut harnesses {
        let chat = h.chat.as_mut().unwrap();
        chat.offered = true;
        chat.options.discovery = true;
    }
    let daemon = Daemon::scripted().harnesses(harnesses);
    daemon.on("harness_models", |r| {
        let harness = r["harness"].as_str().unwrap_or_default().to_owned();
        let offered = |id: &str, name: &str, default: bool| attn_protocol::HarnessModel {
            provider: harness.clone(),
            default: default.then_some(true),
            default_effort: default.then(|| "medium".to_owned()),
            ..model(&harness, id, name, None, &["low", "medium", "high"])
        };
        let runs_by_default = |id: &str, name: &str| attn_protocol::HarnessModel {
            default: Some(true),
            default_effort: None,
            ..offered(id, name, true)
        };
        let models = match (harness.as_str(), r["kind"].as_str()) {
            ("claude", Some("chat")) => vec![
                offered("claude-haiku-5-5", "Haiku 5.5", false),
                runs_by_default("claude-opus-5-5", "Opus 5.5"),
            ],
            ("codex", Some("chat")) => vec![
                offered("gpt-a", "GPT A", false),
                offered("gpt-b", "GPT B", true),
            ],
            _ => vec![offered("terminal-only", "Terminal only", true)],
        };
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models,
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_providers", |r| {
        message(attn_protocol::ChatProvidersResultMessage {
            agent: r["agent"].as_str().unwrap_or_default().into(),
            success: false,
            error: Some("lists no accounts".into()),
            ..attn_protocol::ChatProvidersResultMessage::new()
        })
    });
    daemon.on("chat_model", |_| {
        refused("a chat cannot switch to codex: not offered")
    });
    let mut world = start_as(
        daemon,
        Session {
            agent: "claude".into(),
            ..chat_session(None)
        },
    );
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows(),
            json!({"status": "idle", "model": {"harness": "claude", "model": "claude-opus-5-5"}}),
        ),
    );
    let names = |world: &World, column: &str| -> Vec<String> {
        options(world, column)
            .into_iter()
            .map(|(name, ..)| name)
            .collect()
    };
    let picked = |world: &World, column: &str| -> Vec<String> {
        options(world, column)
            .into_iter()
            .filter(|(_, selected, _)| *selected)
            .map(|(name, ..)| name)
            .collect()
    };
    let active = |world: &World| world.screen().active_option().and_then(|n| n.name);

    world.settle();
    let chip = model_chip(&world);
    assert!(
        chip.ends_with("Opus 5.5"),
        "a chat on the agent's stand-in names the model it runs and no effort: chip {chip:?}"
    );
    press_chord(&mut world, "mod+shift+m");
    world.settle();
    assert_eq!(names(&world, "sources"), ["Claude Code", "Codex"]);
    assert_eq!(picked(&world, "sources"), ["Claude Code"]);
    assert_eq!(names(&world, "models"), ["Haiku 5.5", "Opus 5.5"]);
    assert_eq!(
        picked(&world, "models"),
        ["Opus 5.5"],
        "the model the stand-in runs is the one selected"
    );
    assert_eq!(active(&world).as_deref(), Some("Opus 5.5"));
    press(&mut world, Key::Right);
    assert_eq!(names(&world, "efforts"), ["low", "medium", "high"]);
    assert!(
        picked(&world, "efforts").is_empty(),
        "an agent that names no effort for its stand-in has none selected: {:?}",
        picked(&world, "efforts")
    );
    for column in ["sources", "models", "efforts"] {
        assert!(
            !names(&world, column)
                .iter()
                .any(|n| n.to_lowercase().starts_with("default")),
            "no row in {column} is named Default: {:?}",
            names(&world, column)
        );
    }

    press(&mut world, Key::Left);
    press(&mut world, Key::Left);
    press(&mut world, Key::Down);
    assert_eq!(active(&world).as_deref(), Some("Codex"));
    press(&mut world, Key::Right);
    assert_eq!(names(&world, "models"), ["GPT A", "GPT B"]);
    assert_eq!(
        active(&world).as_deref(),
        Some("GPT B"),
        "another harness opens on the model it reports as its default"
    );
    press(&mut world, Key::Enter);
    assert!(!picker_open(&world));
    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "harness": "codex", "model": "gpt-b"})],
        "a model of another harness names its harness"
    );
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.c.chat.refused.says"))
            .and_then(|n| n.name),
        Some("Could not switch the model".to_owned()),
        "the picker's refusal shows:\n{}",
        world.screen()
    );
    world.gesture(|app| app.click(Target::key("tile.c.chat.refused.details")));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::key("tile.c.chat.refused.error"))
            .and_then(|n| n.name),
        Some("a chat cannot switch to codex: not offered".to_owned()),
        "the picker's refusal details show:\n{}",
        world.screen()
    );
}

#[test]
fn a_chat_with_no_model_yet_shows_the_default_its_harness_reports_and_a_pick_of_it_sends_that_model()
 {
    use super::settings::harness_catalogs::{model, options};
    let mut claude = built_in_harnesses()[0].clone();
    claude.terminal.as_mut().unwrap().options.discovery = true;
    claude.chat = claude.terminal.clone();
    let daemon = Daemon::scripted().harnesses(vec![claude]);
    daemon.on("harness_models", |_| {
        let offered = |id: &str, name: &str| model("claude", id, name, None, &["low", "high"]);
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: vec![
                offered("claude-haiku-5-5", "Haiku 5.5"),
                attn_protocol::HarnessModel {
                    default: Some(true),
                    ..offered("claude-opus-5-6", "Opus 5.6")
                },
            ],
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    let mut world = start_as(
        daemon,
        Session {
            agent: "claude".into(),
            ..chat_session(None)
        },
    );
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows(),
            json!({"status": "idle", "model": {"harness": "claude"}}),
        ),
    );
    assert!(
        model_chip(&world).ends_with("Opus 5.6"),
        "{}",
        model_chip(&world)
    );
    world.daemon.on("chat_model", |_| talked());
    press_chord(&mut world, "mod+shift+m");
    let selected: Vec<String> = (options(&world, "models").into_iter())
        .filter(|(_, selected, _)| *selected)
        .map(|(name, ..)| name)
        .collect();
    assert_eq!(selected, ["Opus 5.6"]);
    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "model": "claude-opus-5-6"})]
    );
    emit(
        &mut world,
        2,
        true,
        timeline(
            rows(),
            json!({"status": "idle", "model": {"harness": "claude", "model": "claude-opus-5-6"}}),
        ),
    );
    assert!(
        model_chip(&world).ends_with("Opus 5.6"),
        "the name stays once the agent reports its model: {}",
        model_chip(&world)
    );
}

#[test]
fn a_chat_s_picker_shows_the_harness_a_waiting_switch_names_and_a_pick_back_sends_no_harness() {
    use super::settings::harness_catalogs::{model, options};
    let mut harnesses = built_in_harnesses();
    for h in &mut harnesses {
        let chat = h.chat.as_mut().unwrap();
        chat.offered = true;
        chat.options.discovery = true;
    }
    let daemon = Daemon::scripted().harnesses(harnesses);
    daemon.on("harness_models", |r| {
        let harness = r["harness"].as_str().unwrap_or_default().to_owned();
        let offered = |id: &str, name: &str| attn_protocol::HarnessModel {
            provider: harness.clone(),
            ..model(&harness, id, name, None, &["low", "high"])
        };
        let models = match harness.as_str() {
            "codex" => vec![offered("gpt-a", "GPT A"), offered("gpt-b", "GPT B")],
            _ => vec![
                offered("claude-opus-5-5", "Opus"),
                offered("claude-sonnet-5-5", "Sonnet"),
            ],
        };
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models,
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_model", |_| talked());
    let mut world = start_as(
        daemon,
        Session {
            agent: "claude".into(),
            ..chat_session(None)
        },
    );
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows(),
            json!({"status": "working", "model": {"harness": "codex", "model": "gpt-b"}}),
        ),
    );
    let picked = |world: &World, column: &str| -> Vec<String> {
        options(world, column)
            .into_iter()
            .filter(|(_, selected, _)| *selected)
            .map(|(name, ..)| name)
            .collect()
    };

    press_chord(&mut world, "mod+shift+m");
    world.settle();
    assert_eq!(picked(&world, "sources"), ["Codex"]);
    assert_eq!(picked(&world, "models"), ["GPT B"]);

    press(&mut world, Key::Left);
    press(&mut world, Key::Up);
    press(&mut world, Key::Right);
    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "model": "claude-sonnet-5-5"})],
        "a pick of the harness the chat runs names no harness, so the waiting switch is dropped"
    );
}

#[test]
fn the_model_chord_of_a_chat_picks_from_its_chat_adapter_s_models_and_gives_the_keyboard_to_the_composer()
 {
    use super::settings::harness_catalogs::{model, options, picker_open};
    let mut claude = built_in_harnesses()[0].clone();
    claude.id = "claude".into();
    claude.name = "Claude Code".into();
    claude.terminal.as_mut().unwrap().options.discovery = true;
    claude.chat = claude.terminal.clone();
    let daemon = Daemon::scripted().harnesses(vec![claude]);
    daemon.on("harness_models", |r| {
        let offered = |id: &str, name: &str| attn_protocol::HarnessModel {
            provider: "claude".into(),
            ..model("claude", id, name, None, &["default", "low", "high"])
        };
        let models = if r["kind"] == "chat" {
            vec![
                offered("claude-sonnet-5-5", "Sonnet"),
                offered("claude-haiku-5-5", "Haiku"),
            ]
        } else {
            vec![offered("claude-opus-5-5", "Opus")]
        };
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models,
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_providers", |_| {
        message(attn_protocol::ChatProvidersResultMessage {
            agent: "claude".into(),
            success: false,
            error: Some("Claude Code lists no accounts".into()),
            ..attn_protocol::ChatProvidersResultMessage::new()
        })
    });
    daemon.on("chat_model", |_| talked());
    let mut world = start_as(
        daemon,
        Session {
            agent: "claude".into(),
            ..chat_session(None)
        },
    );
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows(),
            json!({"status": "idle", "model": {"harness": "claude", "model": "claude-sonnet-5-5"}}),
        ),
    );
    press_chord(&mut world, "mod+shift+m");
    let listed: Vec<String> = options(&world, "models")
        .into_iter()
        .map(|(name, _, _)| name)
        .collect();
    assert!(
        listed.iter().any(|name| name.starts_with("Haiku"))
            && !listed.iter().any(|name| name.starts_with("Opus")),
        "the chat lists what its chat adapter offers, not its terminal's: {listed:?}"
    );
    world.gesture(|app| app.type_text("haiku"));
    press(&mut world, Key::Enter);
    assert!(!picker_open(&world));
    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "model": "claude-haiku-5-5"})],
        "the pick names the model by the id the harness lists"
    );
    assert_eq!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "closing the picker gives the keyboard to the composer, where the chat's chords work"
    );
    press_chord(&mut world, "mod+shift+m");
    assert!(
        picker_open(&world),
        "the model chord opens the picker again"
    );
}

#[test]
fn the_picker_of_a_chat_on_an_outpost_lists_the_outpost_s_models_and_never_asks_the_home() {
    let mut harness = built_in_harnesses()[0].clone();
    harness.id = "opencode".into();
    harness.name = "OpenCode".into();
    harness.terminal.as_mut().unwrap().options.discovery = true;
    harness.chat = harness.terminal.take();
    let daemon = Daemon::scripted().harnesses(vec![harness]);
    let reply = |name: &str| {
        let models = vec![attn_protocol::HarnessModel {
            provider: "openai".into(),
            tier_name: Some("gpt-5.5".into()),
            ..super::settings::harness_catalogs::model(
                "opencode",
                "openai/gpt-5.5",
                name,
                None,
                &[],
            )
        }];
        message(attn_protocol::AgentCatalogResultMessage {
            success: true,
            host: "studio".into(),
            catalog: Some(attn_protocol::AgentCatalogResult {
                machine: "studio".into(),
                models: Some(models),
                ..attn_protocol::AgentCatalogResult::default()
            }),
            ..attn_protocol::AgentCatalogResultMessage::new()
        })
    };
    daemon.on("agent_catalog", move |_| reply("Studio GPT-5.5"));
    daemon.on("chat_model", |_| talked());
    let mut world = start_as(
        daemon,
        Session {
            host: Some("studio".into()),
            ..chat_session(None)
        },
    );
    emit(&mut world, 1, true, timeline(rows(), idle()));

    press_chord(&mut world, "mod+shift+m");
    assert!(
        super::settings::harness_catalogs::options(&world, "models")
            .iter()
            .any(|(name, _, _)| name.starts_with("Studio GPT-5.5")),
        "the picker lists the outpost's models: {:?}",
        super::settings::harness_catalogs::options(&world, "models")
    );
    super::settings::harness_catalogs::pick_model(&mut world, "Studio GPT-5.5");

    assert_eq!(
        sent(&world, "agent_catalog"),
        [
            json!({"cmd": "agent_catalog", "host": "studio", "models_for": "opencode", "models_kind": "chat"}),
            json!({"cmd": "agent_catalog", "host": "studio", "models_for": "opencode", "models_kind": "chat", "renew_models": true}),
        ],
        "the chat's models are asked of its outpost"
    );
    assert_eq!(sent(&world, "harness_models"), Vec::<Value>::new());
    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "model": "openai/gpt-5.5"})]
    );
    emit(
        &mut world,
        2,
        false,
        json!([{"_tag": "change", "ops": [["s", ["state", "model"], {"harness": "opencode", "model": "openai/gpt-5.5"}]]}]),
    );
    let chip = model_chip(&world);
    assert!(
        chip.ends_with("› Studio GPT-5.5"),
        "the chip names the model by the outpost's catalog: {chip}"
    );

    world
        .daemon
        .on("agent_catalog", move |_| reply("Studio Luna"));
    world
        .daemon
        .emit(attn_protocol::HarnessModelsChangedMessage {
            harness: "opencode".into(),
            kind: attn_protocol::SessionKind::Chat,
            ..attn_protocol::HarnessModelsChangedMessage::new()
        });
    world.settle();
    assert!(model_chip(&world).ends_with("› Studio Luna"));
    assert!(sent(&world, "harness_models").is_empty());
    assert!(world.runtime_is_at_rest());
}

fn long_prompt(lines: usize) -> String {
    (1..=lines)
        .map(|i| format!("Line {i}: checking the full timeline details across this long prompt."))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn desktop_switch_preserves_open_work_selection_and_user_fold() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_rows",
        [
            Answer::Rows(json!({"rows": [call("c1", 2)]})),
            Answer::Rows(json!({"rows": [call("c1", 2)]})),
        ],
    );
    let mut world = start(daemon);
    let tall = long_prompt(32);
    let initial_rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": tall},
        work_row(),
        {"_tag": "assistant", "id": "a1", "entry": 4, "text": "Fixed it."},
    ]);
    emit(&mut world, 1, true, timeline(initial_rows.clone(), idle()));

    assert!(says(&world, "Show more"), "{}", world.screen());
    world.gesture(|app| app.click(Target::key("tile.c.chat.fold.u1")));
    world.settle();
    assert!(says(&world, "Show less"), "{}", world.screen());

    press(&mut world, Key::Escape);
    world.gesture(|app| app.click(Target::key(row("w1"))));
    world.settle();
    assert_eq!(shown(&world), ["u1", "w1", "w1/c1", "a1"]);

    press(&mut world, Key::Down);
    press(&mut world, Key::Down);
    assert_eq!(selected(&world).as_deref(), Some(row("a1").as_str()));

    let switch = |world: &mut World, desktop_id: &str, revision: i64| {
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: desktop_id.into(),
                ..Profile::default()
            },
            desktops: vec![
                desktop(pane("c"), revision),
                Desktop {
                    id: "work/desktop_2".into(),
                    profile_id: ProfileID::new("work"),
                    name: "Desktop 2".into(),
                    shortcut_slot: Some(2),
                    order_key: "2".into(),
                    revision,
                    ..Desktop::default()
                },
            ],
            ..ProfileArrangementChangedMessage::new()
        });
        world.settle();
    };
    switch(&mut world, "work/desktop_2", 2);
    switch(&mut world, DESKTOP, 3);
    emit(&mut world, 1, true, timeline(initial_rows, idle()));

    assert!(says(&world, "Show less"), "user fold toggle stays expanded");
    assert_eq!(shown(&world), ["u1", "w1", "w1/c1", "a1"]);
    assert_eq!(selected(&world).as_deref(), Some(row("a1").as_str()));
    assert!(world.runtime_is_at_rest());
}

pub(super) const OTHER_SESSION: &str = "sess-chat-2";

/// Desktop 1 with `SESSION`'s chat in pane `c` and `OTHER_SESSION`'s in pane `d`.
fn two_panes(active: &str, revision: i64) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new("work"),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: split(vec![pane("c"), pane("d")]).to_string(),
        active_pane_id: active.into(),
        panes: vec![
            DesktopPane {
                desktop_id: DESKTOP.into(),
                pane_id: "c".into(),
                session_id: attn_protocol::SessionID::new(SESSION),
                kind: attn_protocol::LayoutPaneKind::Chat,
                ..DesktopPane::default()
            },
            DesktopPane {
                desktop_id: DESKTOP.into(),
                pane_id: "d".into(),
                session_id: attn_protocol::SessionID::new(OTHER_SESSION),
                kind: attn_protocol::LayoutPaneKind::Chat,
                ..DesktopPane::default()
            },
        ],
        revision,
        ..Desktop::default()
    }
}

/// A desktop with two idle chats: `SESSION` in pane `c` and `OTHER_SESSION` in pane `d`.
pub(super) fn two_chats(daemon: Daemon) -> World {
    two_chats_with(daemon, |state| state)
}

pub(super) fn two_chats_with(
    daemon: Daemon,
    with: impl FnOnce(InitialStateMessage) -> InitialStateMessage,
) -> World {
    let daemon = daemon.state(with(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        sessions: Some(vec![
            chat_session(None),
            Session {
                id: attn_protocol::SessionID::new(OTHER_SESSION),
                label: "Chat 2".into(),
                ..chat_session(None)
            },
        ]),
        desktops: Some(vec![two_panes("c", 1)]),
        ..InitialStateMessage::new()
    }));
    let mut world = World::start_sized(daemon, (1800.0, 900.0));
    world.open_desktop();
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world.daemon.deliver(
        "wire-client/sess-chat-2",
        1,
        true,
        &timeline(rows(), idle()),
    );
    world.settle();
    world
}

#[test]
fn smart_stash_saves_pops_opens_menu_and_shares_across_chat_tiles() {
    let mut world = two_chats(Daemon::scripted());
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.type_text("first draft"));
    world.settle();
    press_chord(&mut world, "mod+s");
    assert_eq!(composed(&world), "");
    assert!(says(&world, "Stash · 1"), "{}", world.screen());

    press_chord(&mut world, "mod+s");
    assert_eq!(composed(&world), "first draft");
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.stash_badge"))
            .is_none(),
        "single stash pops directly"
    );

    press_chord(&mut world, "mod+s");
    world.gesture(|app| app.type_text("second draft"));
    world.settle();
    press_chord(&mut world, "mod+s");
    assert!(says(&world, "Stash · 2"), "{}", world.screen());

    press_chord(&mut world, "mod+s");
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.stash_menu"))
            .is_some(),
        "multiple stashes open keyboard-navigable stash menu"
    );
    press(&mut world, Key::Down);
    press_chord(&mut world, "mod+backspace");
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.stash_menu"))
            .is_some(),
        "menu stays open while entries remain"
    );
    press(&mut world, Key::Escape);
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.stash_menu"))
            .is_none(),
        "escape closes stash menu"
    );
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));

    world.gesture(|app| app.click(Target::key("tile.d.chat.composer")));
    world.settle();
    press_chord(&mut world, "mod+s");
    let other_text = world
        .screen()
        .get(Target::key("tile.d.chat.composer"))
        .value
        .unwrap_or_default();
    assert_eq!(other_text, "second draft");
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn prompt_history_cycles_when_empty_preserves_draft_on_arrows_and_ctrl_r_searches() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = opened(daemon);

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.type_text("alpha build"));
    world.settle();
    press(&mut world, Key::Enter);
    change(
        &mut world,
        2,
        json!([["s", ["rows", 3], {"_tag": "user", "id": "u_alpha", "entry": 10, "text": "alpha build"}]]),
    );
    world.gesture(|app| app.type_text("beta deploy"));
    world.settle();
    press(&mut world, Key::Enter);
    change(
        &mut world,
        3,
        json!([["s", ["rows", 4], {"_tag": "user", "id": "u_beta", "entry": 11, "text": "beta deploy"}]]),
    );

    press(&mut world, Key::Up);
    assert_eq!(composed(&world), "beta deploy");
    press(&mut world, Key::Up);
    assert_eq!(composed(&world), "alpha build");
    press(&mut world, Key::Up);
    assert_eq!(
        composed(&world),
        "Fix the bug",
        "echoed prompts are not duplicated in prompt history"
    );
    press(&mut world, Key::Down);
    assert_eq!(composed(&world), "alpha build");
    press(&mut world, Key::Down);
    assert_eq!(composed(&world), "beta deploy");
    press(&mut world, Key::Down);
    assert_eq!(composed(&world), "");

    world.gesture(|app| {
        app.type_text(
            "A long wrapped draft sentence that spans more than a single visual line so arrow navigation must never wipe it",
        )
    });
    world.settle();
    let draft = composed(&world);
    press(&mut world, Key::Up);
    assert_eq!(
        composed(&world),
        draft,
        "plain Up in a non-empty draft moves the caret instead of hijacking into history"
    );
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Up,
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        })
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.history.popover"))
            .is_none(),
        "upward selection with text selects instead of popping history"
    );
    assert_eq!(composed(&world), draft);

    press_chord(&mut world, "ctrl+r");
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.history.popover"))
            .is_some(),
        "history search chord opens searchable history popover even with a draft"
    );
    world.gesture(|app| app.type_text("alpha"));
    world.settle();
    let preview = world
        .screen()
        .descendants(Target::key("tile.c.chat.history.preview"))
        .into_iter()
        .filter_map(|n| n.name.or(n.value))
        .collect::<Vec<_>>()
        .join(" ");
    assert!(preview.contains("alpha build"), "{preview:?}");

    press(&mut world, Key::Escape);
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.history.popover"))
            .is_none()
    );
    assert_eq!(composed(&world), draft);
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));

    press_chord(&mut world, "ctrl+r");
    world.gesture(|app| app.type_text("beta"));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(composed(&world), "beta deploy");
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());
    assert!(world.runtime_rests_for(Duration::from_secs(3)));
}

#[test]
fn a_working_chat_steers_on_return_queues_on_mod_return_and_says_which_waits() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = start(daemon);
    emit(
        &mut world,
        1,
        true,
        timeline(rows(), json!({"status": "working"})),
    );

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.type_text("use the other branch"));
    world.settle();
    press(&mut world, Key::Enter);
    world.gesture(|app| app.type_text("then run clippy"));
    world.settle();
    press_chord(&mut world, "mod+enter");
    assert_eq!(
        sent(&world, "chat_send"),
        [
            json!({"cmd": "chat_send", "session_id": SESSION, "text": "use the other branch"}),
            json!({"cmd": "chat_send", "session_id": SESSION, "text": "then run clippy", "after_turn": true}),
        ]
    );
    assert_eq!(composed(&world), "");

    change(
        &mut world,
        2,
        json!([["s", ["state", "inbox"], [
            {"input": "i1", "text": "use the other branch", "steer": true},
            {"input": "i2", "text": "then run clippy", "steer": false},
            {"input": "i3", "text": "match [Picture 1]", "steer": false,
             "pictures": [{"id": "p1", "media_type": "image/png", "width": 40, "height": 30}]},
        ]]]),
    );
    for (item, standing, words) in [
        (0, "Steering", "use the other branch"),
        (1, "Queued", "then run clippy"),
        (2, "Queued", "match Picture 1"),
    ] {
        let said: Vec<String> = world
            .screen()
            .descendants(Target::key(format!("tile.c.chat.queue_tray.{item}")))
            .iter()
            .filter_map(|node| node.name.clone().or(node.value.clone()))
            .collect();
        assert_eq!(said, [standing, words]);
    }
}

#[test]
fn working_footer_keeps_steer_beside_stop_guards_post_stop_click_paste_focuses_and_effort_chord_jumps()
 {
    let mut harness = built_in_harnesses()[0].clone();
    harness.id = "opencode".into();
    harness.name = "OpenCode".into();
    harness.terminal.as_mut().unwrap().options.discovery = true;
    harness.chat = harness.terminal.take();
    let daemon = Daemon::scripted().harnesses(vec![harness]);
    let models = vec![attn_protocol::HarnessModel {
        provider: "openai".into(),
        tier_name: Some("gpt-5.5".into()),
        ..super::settings::harness_catalogs::model(
            "opencode",
            "openai/gpt-5.5",
            "GPT-5.5",
            None,
            &["low", "high"],
        )
    }];
    daemon.on("harness_models", move |_| {
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: models.clone(),
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_send", |_| talked());
    daemon.on("chat_stop", |_| talked());
    daemon.on("chat_model", |_| talked());
    let mut world = start(daemon);
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows(),
            json!({"status": "working", "model": {"harness": "opencode", "model": "openai/gpt-5.5", "effort": "low"}}),
        ),
    );

    let steer_btn = world.screen().get(Target::key("tile.c.chat.send"));
    let stop_btn = world.screen().get(Target::key("tile.c.chat.stop"));
    let steer_rect = world
        .screen()
        .bounds(Target::key("tile.c.chat.send"))
        .unwrap();
    let stop_rect = world
        .screen()
        .bounds(Target::key("tile.c.chat.stop"))
        .unwrap();
    assert_eq!(steer_btn.name.as_deref(), Some("Steer"));
    assert_eq!(stop_btn.name.as_deref(), Some("Stop"));
    assert!(
        stop_rect[0] > steer_rect[0],
        "Stop stays pinned right of Steer: stop={stop_rect:?} steer={steer_rect:?}"
    );

    world.gesture(|app| app.click(Target::key("tile.c.chat.stop")));
    world.settle();
    change(&mut world, 2, json!([["s", ["state", "status"], "idle"]]));

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.type_text("quick follow up"));
    world.settle();
    world.gesture(|app| app.click(Target::key("tile.c.chat.send")));
    world.settle();
    assert!(
        sent(&world, "chat_send").is_empty(),
        "post-stop click misclick guard blocks Send within 500ms"
    );
    assert_eq!(composed(&world), "quick follow up");

    world.advance(Duration::from_millis(500));
    world.gesture(|app| app.click(Target::key("tile.c.chat.send")));
    world.settle();
    assert_eq!(
        sent(&world, "chat_send"),
        [json!({"cmd": "chat_send", "session_id": SESSION, "text": "quick follow up"})]
    );

    press(&mut world, Key::Escape);
    assert_ne!(focused(&world).as_deref(), Some(COMPOSER));
    world.gesture(|app| app.runtime.paste("pasted into chat".to_owned()));
    world.settle();
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    assert_eq!(composed(&world), "pasted into chat");

    press_chord(&mut world, "mod+alt+f");
    assert_eq!(
        focused(&world).as_deref(),
        Some("settings.route-picker.filter")
    );
    let active_after_chord = world
        .screen()
        .active_option()
        .and_then(|n| n.key)
        .unwrap_or_default();
    assert!(
        active_after_chord.starts_with("settings.route-picker.effort."),
        "mod+alt+f jumps directly to effort selection, got {active_after_chord:?}"
    );
    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "model": "", "effort": "high"})]
    );
    assert!(world.runtime_is_at_rest());
}

fn many_turns(count: usize) -> Vec<Value> {
    let mut out = Vec::new();
    let mut entry = 1i64;
    for i in 1..=count {
        out.push(json!({"_tag": "user", "id": format!("u{i}"), "entry": entry, "text": format!("Prior question {i} with enough text to fill the scrollback cleanly.")}));
        entry += 1;
        out.push(json!({"_tag": "assistant", "id": format!("a{i}"), "entry": entry, "text": format!("Prior answer {i} giving a thorough multi-line explanation of the context.\n\nSecond paragraph for turn {i}.")}));
        entry += 1;
    }
    out
}

#[test]
fn the_settle_chord_settles_the_chat_from_its_composer_and_the_chat_chords_leave_it_alone() {
    let owed = Session {
        turn_owed: Some(true),
        ..chat_session(None)
    };
    let mut world = start_with(Daemon::scripted(), owed, super::queue::queue);
    world.gesture(|app| app.click(Target::key("queue.desktop.1")));
    world.settle();
    emit(&mut world, 1, true, timeline(rows(), idle()));

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.key(super::sidebar::chord(attn_app::Action::SessionSettle)));
    world.settle();

    assert_eq!(super::queue::sent_ids(&world, "settle_turn"), [SESSION]);
    assert_ne!(
        focused(&world).as_deref(),
        Some("settings.route-picker.filter"),
        "the settle chord does not open the model picker"
    );
}

/// Whether the element keyed `key` draws a pixel in the ink `of` picks from the window's scheme.
fn drawn_in(world: &mut World, key: &str, of: fn(&attn_ui::Tokens) -> rune::Color) -> bool {
    let dark = world.runtime().env.system_dark;
    let ink = of(&attn_ui::colors::scheme_for(None).colors(dark).ui);
    let want = [ink.r, ink.g, ink.b].map(|c| (rune::theme::srgb_encode(c) * 255.0).round() as i32);
    let pixels = world.pixels_when(key, |_| true);
    pixels.rgba().as_chunks::<4>().0.iter().any(|[r, g, b, a]| {
        *a == 255
            && [*r, *g, *b]
                .iter()
                .zip(want)
                .all(|(got, want)| (i32::from(*got) - want).abs() <= 2)
    })
}

/// Where the meter's tick stands along its bar, as a share of the bar from 0 to 1: the middle of
/// the columns drawn in the rows that the bar itself leaves empty.
fn tick_at(world: &mut World) -> Option<f32> {
    let pixels = world.pixels_when("tile.c.chat.meter.bar", |_| true);
    let (width, height) = pixels.size();
    let rgba = pixels.rgba();
    let drawn = |y: u32| -> Vec<u32> {
        (0..width)
            .filter(|x| rgba[((y * width + x) * 4 + 3) as usize] > 128)
            .collect()
    };
    let tick: Vec<u32> = (0..height)
        .map(drawn)
        .filter(|row| !row.is_empty() && (row.len() as u32) < width / 2)
        .flatten()
        .collect();
    let (first, last) = (tick.iter().min()?, tick.iter().max()?);
    Some((first + last + 1) as f32 / 2.0 / width as f32)
}

#[test]
fn a_compaction_shows_as_its_line_in_the_ink_of_how_it_went() {
    let mut world = start(Daemon::scripted());
    let compaction = |event: &str, text: &str| json!({"_tag": "notice", "id": "k1", "entry": 3, "event": event, "text": text, "at": 1_766_232_000_000i64});
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Book the dentist"},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "Booked for Tuesday."},
        compaction("compacted", "Compacted while idle · 412k → 38k tokens"),
        {"_tag": "notice", "id": "n4", "entry": 4, "event": "model", "text": "Switched to Opus 5.5"},
        {"_tag": "user", "id": "u5", "entry": 5, "text": "What's on Tuesday?"},
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));

    let line = row("k1");
    let shown = shown(&world);
    assert!(
        shown.contains(&"k1".to_owned()),
        "the compaction divider shows: {shown:?}"
    );
    assert!(says(&world, "Compacted while idle · 412k → 38k tokens"));
    let clock = world
        .screen()
        .descendants(Target::key(line.clone()))
        .into_iter()
        .filter_map(|node| node.name)
        .find(|said| {
            said.split_once(':').is_some_and(|(hours, rest)| {
                hours.parse::<u8>().is_ok()
                    && rest.get(..2).is_some_and(|m| m.parse::<u8>().is_ok())
            })
        });
    assert!(
        clock.is_some(),
        "the line says when it happened: {}",
        world.screen()
    );
    assert!(
        drawn_in(&mut world, &line, |t| t.text_tertiary),
        "a compaction that ended is grey"
    );
    assert!(!drawn_in(&mut world, &line, |t| t.state_working));

    change(
        &mut world,
        2,
        json!([[
            "s",
            ["rows", 2],
            compaction("compacting", "Compacting when full…")
        ]]),
    );
    assert!(says(&world, "Compacting when full…"));
    assert!(
        drawn_in(&mut world, &line, |t| t.state_working),
        "a running compaction takes the working ink"
    );

    change(
        &mut world,
        3,
        json!([[
            "s",
            ["rows", 2],
            compaction("compaction_failed", "Compaction failed: prompt is too long")
        ]]),
    );
    assert!(says(&world, "Compaction failed: prompt is too long"));
    assert!(
        drawn_in(&mut world, &line, |t| t.error),
        "a failed compaction takes the error ink"
    );
    assert!(!drawn_in(&mut world, &line, |t| t.state_working));
    assert!(world.runtime_is_at_rest());
}

fn minutes(count: i64) -> i64 {
    count * 60_000
}

fn hours(count: i64) -> i64 {
    minutes(60 * count)
}

const LIMITS: &str = "tile.c.limits";
const LIMITS_CARD: &str = "tile.c.limits.popover";

fn now_ms(world: &World) -> i64 {
    attn_testkit::WALL_START_MS + world.now().as_millis() as i64
}

/// A limit by its name, the length of its period, the percentage used and the time left until its reset.
fn limit(world: &World, (name, period): (&str, i64), percent: i64, left: i64) -> Value {
    json!({"name": name, "serves": [], "percent": percent, "minutes": period / minutes(1),
           "resets_at": (now_ms(world) + left) / 1000})
}

const FIVE_HOURS: (&str, i64) = ("5-hour", 5 * 60 * 60_000);
const WEEK: (&str, i64) = ("weekly", 7 * 24 * 60 * 60_000);
const MONTH: (&str, i64) = ("monthly", 30 * 24 * 60 * 60_000);

fn set_limits(world: &mut World, seq: i64, limits: Value) {
    change(world, seq, json!([["s", ["state", "limits"], limits]]));
}

fn said_of(world: &World, key: &str) -> Option<String> {
    world
        .screen()
        .find(Target::key(key))
        .and_then(|node| node.name)
}

fn card_says(world: &World, words: &str) -> bool {
    let card = world.screen().find(Target::key(LIMITS_CARD));
    card.is_some()
        && (world.screen().descendants(Target::key(LIMITS_CARD)).iter()).any(|node| {
            node.name
                .as_deref()
                .is_some_and(|said| said.contains(words))
        })
}

fn with_two_limits() -> World {
    let mut world = start(Daemon::scripted());
    emit(&mut world, 1, true, timeline(rows(), idle()));
    let limits = json!([
        limit(&world, FIVE_HOURS, 62, hours(1) + minutes(48)),
        limit(&world, WEEK, 47, hours(4 * 24 + 6)),
    ]);
    set_limits(&mut world, 2, limits);
    world
}

#[test]
fn the_composer_shows_a_column_for_each_limit_that_still_runs() {
    let mut world = start(Daemon::scripted());
    emit(&mut world, 1, true, timeline(rows(), idle()));
    assert_eq!(
        said_of(&world, LIMITS),
        None,
        "no known limit shows nothing"
    );

    let week = json!([limit(&world, WEEK, 47, hours(4 * 24 + 6))]);
    set_limits(&mut world, 2, week);
    assert_eq!(
        said_of(&world, LIMITS).as_deref(),
        Some("Weekly limit 47% used, resets in 4d 6h")
    );
    let one = world.rect(LIMITS)[2];
    assert!(!drawn_in(&mut world, LIMITS, |t| t.warning));

    let three = json!([
        limit(&world, FIVE_HOURS, 100, hours(2)),
        limit(&world, WEEK, 70, hours(4 * 24 + 6)),
        limit(&world, MONTH, 22, hours(12 * 24)),
    ]);
    set_limits(&mut world, 3, three);
    assert_eq!(
        said_of(&world, LIMITS).as_deref(),
        Some(
            "5-hour limit 100% used, resets in 2h 0m. Weekly limit 70% used, resets in 4d 6h. \
             Monthly limit 22% used, resets in 12d 0h"
        )
    );
    assert!(world.rect(LIMITS)[2] > one, "a column for each limit");
    assert!(drawn_in(&mut world, LIMITS, |t| t.warning));
    assert!(
        drawn_in(&mut world, LIMITS, |t| t.error),
        "a limit that is reached keeps a red foot"
    );

    world.advance(Duration::from_secs(2 * 3600));
    assert!(
        !said_of(&world, LIMITS).unwrap().contains("5-hour"),
        "a period that is over says nothing of the next"
    );
    assert!(!drawn_in(&mut world, LIMITS, |t| t.error));
    world.advance(Duration::from_secs(12 * 24 * 3600));
    assert_eq!(said_of(&world, LIMITS), None);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_limits_wake_an_idle_window_only_to_move_a_line() {
    let mut world = start(Daemon::scripted());
    emit(&mut world, 1, true, timeline(rows(), idle()));
    let drawn = |world: &mut World| world.pixels_when(LIMITS, |_| true).rgba().to_vec();
    let day = Duration::from_secs(24 * 3600);
    let half_a_step = Duration::from_millis(WEEK.1 as u64 / (2 * 14) / 2);

    let week = json!([limit(&world, WEEK, 47, hours(4 * 24))]);
    set_limits(&mut world, 2, week);
    world.advance(day);
    let before = drawn(&mut world);
    world.advance(day);
    assert_ne!(
        drawn(&mut world),
        before,
        "a day later the line stands lower"
    );

    let at_the_foot = json!([limit(&world, WEEK, 47, minutes(200))]);
    set_limits(&mut world, 3, at_the_foot);
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_rests_for(Duration::from_secs(190 * 60)),
        "a line at the foot of its column stays there until the reset"
    );

    let just_moved = json!([limit(&world, WEEK, 47, WEEK.1 / 2 + 1_000)]);
    set_limits(&mut world, 4, just_moved);
    let wake = world.runtime().wake_deadline().expect("the line moves on");
    world.advance(Duration::from_secs_f64(
        wake - world.now().as_secs_f64() + 1.0,
    ));
    assert!(
        world.runtime_rests_for(half_a_step),
        "between two steps of the line the window rests"
    );
}

#[test]
fn a_tile_300_wide_keeps_the_limits_and_the_context_figures_whole() {
    let mut world = with_two_limits();
    change(
        &mut world,
        3,
        json!([
            ["s", ["state", "context"], 209_000],
            ["s", ["state", "contextWindow"], 1_000_000],
            ["s", ["state", "permission"], {"mode": "yolo", "modes": ["accept_edits", "yolo"]}]
        ]),
    );
    let wide = |world: &mut World| [LIMITS, "tile.c.chat.meter"].map(|key| world.rect(key)[2]);
    let whole = wide(&mut world);
    let [width, height] = [world.rect("window")[2], world.rect("window")[3]];
    let beside = width - world.rect("tile.c")[2];
    world.resize(((beside + 300.0) as f32, height as f32));
    world.settle();
    let tile = world.rect("tile.c")[2];
    assert!((300.0..=345.0).contains(&tile), "the tile is {tile} wide");
    for (now, whole) in wide(&mut world).into_iter().zip(whole) {
        assert!((now - whole).abs() < 0.5, "{now} of {whole}");
    }
    let card = world.rect("tile.c.chat.composer.card");
    let send = world.rect("tile.c.chat.send");
    assert!(
        send[0] + send[2] <= card[0] + card[2],
        "Send {send:?} stays in the composer {card:?}"
    );
}

#[test]
fn the_keyboard_opens_the_limits_card_and_escape_goes_back_to_the_message() {
    let mut world = with_two_limits();
    world.gesture(|app| app.click(Target::key("tile.c.chat.composer")));
    while !world.screen().get(Target::key(LIMITS)).is("focused") {
        world.gesture(|app| app.press("tab"));
    }
    assert_eq!(said_of(&world, LIMITS_CARD), None);
    world.gesture(|app| app.press("space"));
    world.settle();
    for said in [
        "5-hour limit",
        "38% left",
        "1h 48m to the reset",
        "Lasts until the reset at this pace",
        "Weekly limit",
        "53% left",
        "4d 6h to the reset",
    ] {
        assert!(card_says(&world, said), "{said}: {}", world.screen());
    }
    assert!(
        card_says(&world, "Runs out "),
        "47% in 2d 18h does not last a week"
    );
    let (card, composer) = (
        world.rect(LIMITS_CARD),
        world.rect("tile.c.chat.composer.card"),
    );
    assert!(
        card[1] + card[3] <= composer[1],
        "the card {card:?} stands above the message field {composer:?}"
    );
    assert!((card[0] + card[2] - composer[0] - composer[2]).abs() < 1.0);

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert_eq!(said_of(&world, LIMITS_CARD), None);
    let focused = world.screen().focused().and_then(|node| node.key);
    assert_eq!(focused.as_deref(), Some("tile.c.chat.composer"));
}

#[test]
fn the_limits_card_opens_in_the_window_of_a_chat_that_has_its_own() {
    let mut world = with_two_limits();
    let mut popped = pane("c");
    popped["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    arrange(&mut world, split(vec![pane("a"), popped]), 2);
    let window = world.tile_windows()[0].key.clone();

    world.tile_gesture(&window, |app| app.click(Target::key(LIMITS)));
    world.settle();

    let there = world.tile_screen(&window);
    assert!(there.find(Target::key(LIMITS_CARD)).is_some(), "{there}");
    assert_eq!(said_of(&world, LIMITS_CARD), None);
}

#[test]
fn pointing_at_the_limits_opens_their_card_and_moves_nothing() {
    let mut world = with_two_limits();
    let before = (world.rect(LIMITS), world.rect("tile.c.chat.composer.card"));
    let [x, y, w, h] = before.0;
    world.gesture(|app| app.move_to(((x + w / 2.0) as f32, (y + h / 2.0) as f32)));
    world.advance(Duration::from_secs(1));
    assert!(card_says(&world, "38% left"), "{}", world.screen());
    let after = (world.rect(LIMITS), world.rect("tile.c.chat.composer.card"));
    assert_eq!(after, before);

    world.gesture(|app| app.move_to((2.0, 2.0)));
    world.advance(Duration::from_secs(1));
    assert_eq!(said_of(&world, LIMITS_CARD), None);
}

#[test]
fn a_limit_shows_its_pace_only_while_it_can_tell() {
    let mut world = start(Daemon::scripted());
    emit(&mut world, 1, true, timeline(rows(), idle()));
    let of = [
        ("a reached limit", 100, hours(2), false),
        ("a limit that nobody used", 0, hours(2), false),
        (
            "the first tenth of a period",
            3,
            hours(4) + minutes(40),
            false,
        ),
        ("the time after it", 3, hours(4) + minutes(20), true),
    ];
    let first = json!([limit(&world, FIVE_HOURS, 50, hours(2))]);
    set_limits(&mut world, 2, first);
    world.gesture(|app| app.click(Target::key(LIMITS)));
    world.settle();
    for (seq, (when, percent, left, tells)) in (3..).zip(of) {
        let five = json!([limit(&world, FIVE_HOURS, percent, left)]);
        set_limits(&mut world, seq, five);
        world.settle();
        assert!(
            card_says(&world, "to the reset"),
            "{when}: {}",
            world.screen()
        );
        assert_eq!(card_says(&world, "at this pace"), tells, "{when}");
    }
}

#[test]
fn the_composer_meter_shows_context_fullness_and_inline_status_counts_a_compaction_s_seconds() {
    let mut world = start(Daemon::scripted());
    let mut state = idle();
    state["tokens"] = json!(2_400_000);
    state["context"] = json!(38_000);
    state["contextWindow"] = json!(1_000_000);
    state["compactThreshold"] = json!(967_000);
    emit(&mut world, 1, true, timeline(rows(), state));

    assert!(says(&world, "38k / 1m"), "{}", world.screen());
    let meter = world.rect("tile.c.chat.meter");
    let send = world.rect("tile.c.chat.send");
    assert!(
        meter[0] + meter[2] <= send[0],
        "the meter {meter:?} stands left of the composer action {send:?}"
    );
    let tick = tick_at(&mut world).expect("the meter marks where the chat compacts itself");
    assert!(
        (tick - 0.967).abs() < 0.04,
        "the tick stands at {tick} of the bar"
    );
    assert!(
        world.runtime_is_at_rest(),
        "an idle chat with its meter shown draws nothing"
    );

    change(&mut world, 2, json!([["d", ["state", "compactThreshold"]]]));
    assert!(says(&world, "38k / 1m"));
    assert_eq!(
        tick_at(&mut world),
        None,
        "a chat whose harness keeps its compaction point to itself has no tick"
    );

    change(
        &mut world,
        3,
        json!([
            ["s", ["state", "status"], "compacting"],
            ["s", ["state", "since"], 0]
        ]),
    );
    assert!(says(&world, "Compacting for"), "{}", world.screen());
    assert!(drawn_in(&mut world, "tile.c.chat.status", |t| t.state_working));
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.stop"))
            .is_some(),
        "a compacting chat can be stopped, as a working one can"
    );
    let now = world.now().as_secs_f64();
    let rt = world.runtime();
    let wake = rt
        .wake_deadline()
        .expect("the inline status counts the compaction's seconds");
    assert!(!rt.animating, "nothing animates while a chat compacts");
    assert!(
        wake - now > 0.0 && wake - now <= 1.0,
        "the inline status next draws {}s from now, within a second",
        wake - now
    );
    let said = |world: &World| world.screen().get(Target::key("tile.c.chat.status")).name;
    let before = said(&world);
    world.advance(Duration::from_secs(1));
    assert_ne!(said(&world), before, "a second later the count moved on");

    change(
        &mut world,
        4,
        json!([
            ["s", ["state", "status"], "idle"],
            ["d", ["state", "since"]]
        ]),
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.status"))
            .is_none(),
        "returning to idle removes the inline status line"
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.stop"))
            .is_none()
    );
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_is_at_rest(),
        "the inline status stops counting once the compaction ends"
    );
}

#[test]
fn the_palette_shows_compact_this_chat_only_while_a_chat_tile_is_active_and_sends_slash_compact() {
    let daemon = Daemon::scripted();
    daemon.on("get_command_usage", |r| {
        message(attn_protocol::GetCommandUsageResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            profile_id: ProfileID::new(r["profile_id"].as_str().unwrap()),
            success: true,
            entries: Vec::new(),
            ..attn_protocol::GetCommandUsageResultMessage::new()
        })
    });
    daemon.on("record_command_usage", |r| {
        message(attn_protocol::RecordCommandUsageResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            ..attn_protocol::RecordCommandUsageResultMessage::new()
        })
    });
    daemon.on("chat_send", |r| {
        message(attn_protocol::ChatResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            ..attn_protocol::ChatResultMessage::new()
        })
    });
    let terminal_session = Session {
        id: attn_protocol::SessionID::new("sess-term"),
        label: "Terminal".into(),
        directory: "/work/a".into(),
        profile_id: ProfileID::new("work"),
        agent: "claude".into(),
        ..Session::default()
    };
    let two_panes = Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new("work"),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: split(vec![pane("c"), pane("t")]).to_string(),
        active_pane_id: "c".into(),
        panes: vec![
            DesktopPane {
                desktop_id: DESKTOP.into(),
                pane_id: "c".into(),
                session_id: attn_protocol::SessionID::new(SESSION),
                kind: attn_protocol::LayoutPaneKind::Chat,
                ..DesktopPane::default()
            },
            DesktopPane {
                desktop_id: DESKTOP.into(),
                pane_id: "t".into(),
                session_id: attn_protocol::SessionID::new("sess-term"),
                kind: attn_protocol::LayoutPaneKind::from_wire("terminal"),
                ..DesktopPane::default()
            },
        ],
        revision: 1,
        ..Desktop::default()
    };
    let mut world = start_with(daemon, chat_session(None), |mut state| {
        state.sessions.as_mut().unwrap().push(terminal_session);
        state.desktops = Some(vec![two_panes.clone()]);
        state
    });
    world.open_desktop();
    emit(&mut world, 1, true, timeline(rows(), idle()));

    world.gesture(|app| app.key(super::palette::chord(attn_app::Action::UiCommandPalette)));
    world.settle();
    world.gesture(|app| app.type_text("shorten"));
    world.settle();
    let row = world
        .screen()
        .find(Target::key("palette.row.command:chat-compact"))
        .expect("the palette lists Compact this chat while a chat tile is active");
    assert!(
        row.name
            .as_deref()
            .is_some_and(|n| n.contains("Compact this chat")),
        "unexpected palette row name: {:?}",
        row.name
    );
    press(&mut world, Key::Enter);
    let sent = world.daemon.sent_of("chat_send");
    assert_eq!(sent.len(), 1, "sent chat_send messages: {sent:?}");
    assert_eq!(sent[0]["session_id"], SESSION);
    assert_eq!(sent[0]["text"], "/compact");

    let mut terminal_active = two_panes;
    terminal_active.active_pane_id = "t".into();
    terminal_active.revision = 2;
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![terminal_active],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    world.gesture(|app| app.key(super::palette::chord(attn_app::Action::UiCommandPalette)));
    world.settle();
    world.gesture(|app| app.type_text("Compact this chat"));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("palette.row.command:chat-compact"))
            .is_none(),
        "the palette must not show Compact this chat while a terminal tile is active"
    );
    press(&mut world, Key::Escape);
}

#[test]
fn slash_command_drawer_filters_completes_and_dismisses_without_stopping_working_chat() {
    let daemon = Daemon::scripted();
    daemon.on("chat_stop", |_| talked());
    let mut world = start(daemon);
    let mut history: Vec<Value> = (0..30)
        .map(|entry| {
            json!({"_tag": "assistant", "id": format!("a{entry}"), "entry": entry + 1,
                   "text": format!("Line {entry} of a full chat.")})
        })
        .collect();
    history.push(
        json!({"_tag": "call", "id": "c1", "entry": 31, "kind": "read",
                        "name": "read", "status": "running", "subject": "src/main.rs"}),
    );
    let mut state = json!({"status": "working"});
    state["commands"] = json!([
        {"name": "compact", "description": "Summarize the conversation", "hint": "<instructions>"},
        {"name": "clear", "description": "Start a new conversation"},
        {"name": "review", "description": "Review current diff", "hint": "[branch]"},
    ]);
    emit(&mut world, 1, true, timeline(json!(history), state));

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    let stage_before = world.rect("tile.c.chat.stage");
    let dock_before = world.rect("tile.c.chat.dock");
    let card_before = world.rect("tile.c.chat.composer.card");
    let last_row = row("a29");
    let last_before = world.rect(&last_row);
    let live_before = world.rect("tile.c.chat.live_calls");
    let assert_nothing_moved = |world: &mut World, when: &str| {
        assert_eq!(
            world.rect("tile.c.chat.stage"),
            stage_before,
            "{when}: stage moved"
        );
        assert_eq!(
            world.rect("tile.c.chat.dock"),
            dock_before,
            "{when}: dock moved"
        );
        assert_eq!(
            world.rect("tile.c.chat.composer.card"),
            card_before,
            "{when}: composer card moved"
        );
        assert_eq!(
            world.rect(&last_row),
            last_before,
            "{when}: conversation moved"
        );
        assert_eq!(
            world.rect("tile.c.chat.live_calls"),
            live_before,
            "{when}: live card moved"
        );
    };
    let assert_still_every_frame = |rec: &rune::motion_gate::Recording, when: &str| {
        for (key, expected) in [
            ("tile.c.chat.stage", stage_before),
            ("tile.c.chat.dock", dock_before),
            ("tile.c.chat.composer.card", card_before),
            (last_row.as_str(), last_before),
            ("tile.c.chat.live_calls", live_before),
        ] {
            let track = rec
                .tracks
                .iter()
                .find(|track| track.path.ends_with(key))
                .unwrap_or_else(|| panic!("{when}: missing track for {key}"));
            for (frame, snap) in &track.frames {
                let moved = (0..4).any(|i| (f64::from(snap.rect[i]) - expected[i]).abs() > 0.5);
                assert!(
                    !moved,
                    "{when}: {key} moved on frame {frame}: got {:?}, expected {expected:?}",
                    snap.rect
                );
            }
        }
    };

    let open_rec = world.record(60.0, 0.5, |_, app| app.type_text("/"));
    assert_still_every_frame(&open_rec, "opening slash popup");
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_some(),
        "typing / opens the slash command drawer"
    );
    assert!(slash_menu_says(&world, "/compact"));
    assert!(slash_menu_says(&world, "/review"));
    assert_nothing_moved(&mut world, "opening slash popup");
    let menu = world.rect("tile.c.chat.commands");
    assert!(
        (menu[0] - card_before[0]).abs() < 1.0 && (menu[2] - card_before[2]).abs() < 1.0,
        "slash popup aligns with composer card width: menu={menu:?} card={card_before:?}"
    );
    assert!(
        menu[1] + menu[3] < card_before[1],
        "slash popup floats above composer card: menu={menu:?} card={card_before:?}"
    );
    assert!(
        menu[1] < live_before[1] + live_before[3],
        "slash popup overlays elements above the composer: menu={menu:?} live={live_before:?}"
    );

    let filter_rec = world.record(60.0, 0.35, |_, app| app.type_text("rev"));
    assert_still_every_frame(&filter_rec, "filtering slash popup");
    assert!(slash_menu_says(&world, "/review"));
    assert!(!slash_menu_says(&world, "/compact"));
    assert_nothing_moved(&mut world, "filtering slash popup");
    let highlighted = |world: &mut World| drawn_in(world, COMPOSER, |t| t.accent);
    assert!(!highlighted(&mut world), "/rev names no command");

    let complete_rec = world.record(60.0, 0.35, |_, app| {
        app.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        })
    });
    assert_still_every_frame(&complete_rec, "closing slash popup after completion");
    assert_eq!(composed(&world), "/review ");
    assert!(highlighted(&mut world), "the picked command stands out");
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_none(),
        "completing a command closes the drawer"
    );
    assert_nothing_moved(&mut world, "closing slash popup after completion");

    world.gesture(|app| app.press("mod+a"));
    world.settle();
    press(&mut world, Key::Backspace);
    world.gesture(|app| app.type_text("/"));
    world.settle();
    let menu = world.rect("tile.c.chat.commands");
    let row_over_live = world.rect("tile.c.chat.commands.item.2");
    let pad_x = (menu[0] + 2.0).max(live_before[0] + 1.0);
    let pad_y = live_before[1] + live_before[3] / 2.0;
    assert!(
        pad_x < row_over_live[0]
            && pad_x < live_before[0] + live_before[2]
            && pad_y >= menu[1]
            && pad_y <= menu[1] + menu[3],
        "background test point ({pad_x}, {pad_y}) must lie inside popup inset and live card: menu={menu:?} row={row_over_live:?} live={live_before:?}"
    );
    world.gesture(|app| app.click_at((pad_x as f32, pad_y as f32)));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_some(),
        "clicking popup padding keeps the slash popup open"
    );
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    assert!(
        !shown(&world).iter().any(|id| id == "c1"),
        "clicking popup padding over the live card must not click through to unfold it"
    );
    assert!(
        row_over_live[1] + row_over_live[3] > live_before[1]
            && row_over_live[1] < live_before[1] + live_before[3],
        "clicked slash row must overlap live card: row={row_over_live:?} live={live_before:?}"
    );
    world.gesture(|app| app.click(Target::key("tile.c.chat.commands.item.2")));
    world.settle();
    assert_eq!(composed(&world), "/review ");
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_none(),
        "clicking a command completes it and closes the popup"
    );
    assert!(
        !shown(&world).iter().any(|id| id == "c1"),
        "clicking a command overlaid on the live card must not click through to unfold it"
    );
    assert_nothing_moved(&mut world, "clicking a slash command");

    world.gesture(|app| app.press("mod+a"));
    world.settle();
    press(&mut world, Key::Backspace);
    world.gesture(|app| app.type_text("/"));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_some()
    );
    let [vx, vy, _, _] = world.rect(VIEW);
    world.gesture(|app| app.click_at(((vx + 24.0) as f32, (vy + 24.0) as f32)));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_none(),
        "clicking outside the popup dismisses it"
    );
    assert_nothing_moved(&mut world, "clicking outside slash popup");

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.type_text("/reviews the parser"));
    world.settle();
    assert!(!highlighted(&mut world), "/reviews names no command");

    world.gesture(|app| app.press("mod+a"));
    world.settle();
    press(&mut world, Key::Backspace);
    world.gesture(|app| app.type_text("/c"));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_some()
    );
    let esc_rec = world.record(60.0, 0.35, |_, app| {
        app.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        })
    });
    assert_still_every_frame(&esc_rec, "dismissing slash popup with Escape");
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_none(),
        "Escape dismisses the slash drawer"
    );
    assert_nothing_moved(&mut world, "dismissing slash popup with Escape");
    assert!(
        sent(&world, "chat_stop").is_empty(),
        "dismissing the slash drawer must not stop the working chat"
    );
}

#[test]
fn a_command_completes_and_is_highlighted_inside_a_prompt() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = start(daemon);
    let mut state = idle();
    state["commands"] = json!([
        {"name": "compact", "kind": "command", "description": "Summarize the conversation"},
        {"name": "review", "kind": "skill", "description": "Fetch the diff and review it"},
        {"name": "goal", "description": "Set a goal"},
    ]);
    emit(&mut world, 1, true, timeline(rows(), state));
    let drawer = |world: &World| {
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_some()
    };
    let highlighted = |world: &mut World| drawn_in(world, COMPOSER, |t| t.accent);

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.type_text("fix it and then"));
    world.gesture(|app| {
        for _ in 0.." and then".len() {
            app.press("left");
        }
    });
    world.gesture(|app| app.type_text(" /"));
    world.settle();
    world.advance(Duration::from_secs(2));
    assert!(
        world.runtime_is_at_rest(),
        "an open slash popup on an idle chat stops repainting"
    );
    assert!(
        world.runtime_rests_for(Duration::from_secs(3)),
        "an open slash popup does not wake the runtime while idle"
    );
    let kinds: Vec<_> = (0..3)
        .map(|i| {
            let row = Target::key(format!("tile.c.chat.commands.item.{i}"));
            let row = world.screen().find(row).expect("a row for each command");
            row.description.clone()
        })
        .collect();
    assert_eq!(
        kinds,
        [Some("Command".to_owned()), Some("Skill".to_owned()), None],
        "each row says what its harness says it is"
    );

    world.gesture(|app| app.type_text("rev"));
    world.settle();
    assert!(!highlighted(&mut world), "/rev names no command");
    press(&mut world, Key::Enter);
    assert_eq!(composed(&world), "fix it /review and then");
    assert!(
        highlighted(&mut world),
        "a command in the middle stands out"
    );
    assert!(!drawer(&world), "a pick closes the drawer");

    world.gesture(|app| app.type_text("in /etc"));
    world.settle();
    assert!(!drawer(&world), "a path opens no drawer by a description");

    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.type_text("the bug"));
    world.gesture(|app| {
        for _ in 0.."the bug".len() {
            app.press("left");
        }
    });
    world.gesture(|app| app.type_text("/rev"));
    press(&mut world, Key::Enter);
    assert_eq!(
        composed(&world),
        "/review the bug",
        "a pick leaves the words after the caret"
    );

    world.gesture(|app| app.press("mod+a"));
    press(&mut world, Key::Backspace);
    press(&mut world, Key::Escape);
    world.gesture(|app| app.type_text("/"));
    world.settle();
    assert_eq!(composed(&world), "/");
    assert!(drawer(&world), "typing on the tile opens the drawer too");

    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.type_text("first line"));
    press_chord(&mut world, "shift+enter");
    world.gesture(|app| app.type_text("/review"));
    press(&mut world, Key::Escape);
    press_chord(&mut world, "shift+enter");
    world.gesture(|app| app.type_text("the last"));
    press(&mut world, Key::Up);
    assert!(
        !drawer(&world),
        "a caret that moves into a command leaves the drawer closed"
    );

    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_send")[0]["text"],
        "first line\n/review\nthe last"
    );
    world.advance(Duration::from_secs(2));
    assert!(
        world.runtime_is_at_rest(),
        "closing the slash popup leaves the chat at rest"
    );

    let mut many = idle();
    many["commands"] = Value::Array(
        (0..15)
            .map(|i| json!({"name": format!("cmd-{i:02}"), "description": format!("Command {i}")}))
            .collect(),
    );
    emit(&mut world, 2, true, timeline(rows(), many));
    let mut popped = pane("c");
    popped["window"] = json!({"x": 60.0, "y": 60.0, "width": 520.0, "height": 260.0});
    arrange(&mut world, split(vec![pane("a"), popped]), 2);
    let window = world.tile_windows()[0].key.clone();
    let tile_rect = |world: &World, key: &str| {
        world
            .tile_runtime(&window)
            .elements()
            .into_iter()
            .find(|el| el.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("tile window missing {key}"))
            .rect
    };
    let pop_stage_before = tile_rect(&world, "tile.c.chat.stage");
    let pop_dock_before = tile_rect(&world, "tile.c.chat.dock");
    let pop_card_before = tile_rect(&world, "tile.c.chat.composer.card");
    world.tile_gesture(&window, |app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.tile_gesture(&window, |app| app.type_text("/"));
    world.settle();
    assert!(
        world
            .tile_screen(&window)
            .find(Target::key("tile.c.chat.commands"))
            .is_some(),
        "typing / opens the floating slash popup in a popped-out chat window"
    );
    let pop_menu = tile_rect(&world, "tile.c.chat.commands");
    assert_eq!(tile_rect(&world, "tile.c.chat.stage"), pop_stage_before);
    assert_eq!(tile_rect(&world, "tile.c.chat.dock"), pop_dock_before);
    assert_eq!(
        tile_rect(&world, "tile.c.chat.composer.card"),
        pop_card_before
    );
    assert!(
        (pop_menu[0] - pop_card_before[0]).abs() < 1.0
            && (pop_menu[2] - pop_card_before[2]).abs() < 1.0,
        "slash popup matches composer card width in popped-out window: {pop_menu:?} vs {pop_card_before:?}"
    );
    assert!(
        pop_menu[1] >= 0.0 && pop_menu[1] + pop_menu[3] < pop_card_before[1],
        "slash popup shrinks to fit inside a short popped-out window above the composer: {pop_menu:?} vs {pop_card_before:?}"
    );
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn bare_effort_and_model_slash_commands_open_pickers_clear_synced_draft_and_send_arguments_directly()
 {
    use super::drafts::Drafts;
    use super::settings::harness_catalogs::{chat_harness, model, picker_open};
    use attn_protocol::{
        ChatConnection, ChatPayer, ChatProvider, ChatProvidersResultMessage, HarnessModel,
        HarnessModelsResultMessage,
    };

    let (held, data) = (Drafts::default(), tempfile::tempdir().unwrap());
    let mut attnx = chat_harness("attnx", "Attnx");
    attnx.chat.as_mut().unwrap().options.discovery = true;
    let models = vec![
        HarnessModel {
            provider: "openai".into(),
            default_effort: Some("medium".into()),
            ..model(
                "attnx",
                "openai/gpt-6.1-terra",
                "GPT-6.1 Terra",
                Some("standard"),
                &["low", "medium", "high", "xhigh"],
            )
        },
        HarnessModel {
            provider: "openai".into(),
            ..model(
                "attnx",
                "openai/gpt-6.1-mini",
                "GPT-6.1 Mini",
                Some("light"),
                &[],
            )
        },
    ];
    let daemon = Daemon::scripted().harnesses(vec![attnx]);
    held.keep(&daemon);
    daemon.on("harness_models", move |_| {
        message(HarnessModelsResultMessage {
            success: true,
            models: models.clone(),
            ..HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_providers", |_| {
        message(ChatProvidersResultMessage {
            host: String::new(),
            agent: "attnx".into(),
            success: true,
            provider: Some(ChatProvider {
                id: "attnx".into(),
                name: "Attnx".into(),
                kind: "attnx".into(),
                status: attn_protocol::ChatProviderStatus::Ready,
                connections: Some(vec![ChatConnection {
                    id: "openai".into(),
                    name: "OpenAI".into(),
                    state: "connected".into(),
                    serves: vec!["openai".into()],
                    payer: Some("OpenAI".into()),
                    payers: Some(vec![ChatPayer {
                        serves: "openai".into(),
                        name: "Your OpenAI".into(),
                        label: "OpenAI".into(),
                        short: "key".into(),
                        per_token: true,
                        detail: None,
                    }]),
                    ..ChatConnection::default()
                }]),
                ..ChatProvider::default()
            }),
            ..ChatProvidersResultMessage::new()
        })
    });
    daemon.on("chat_send", |_| talked());
    daemon.on("chat_model", |_| talked());

    let session = Session {
        agent: "attnx".into(),
        ..chat_session(None)
    };
    let drafts = Some(held.all());
    let daemon = with_chat(daemon, session, |state| InitialStateMessage {
        drafts,
        ..state
    });
    let mut world = World::start_with_data_dir(daemon, data.path().to_owned());
    world.resize((1400.0, 900.0));
    world.open_desktop();

    let state = json!({
        "status": "idle",
        "model": {"harness": "attnx", "model": "openai/gpt-6.1-terra", "effort": "high"},
        "commands": [
            {"name": "compact", "kind": "command", "description": "Compact the conversation context"},
            {"name": "effort", "kind": "command", "description": "Change reasoning effort", "hint": "[low|medium|high|xhigh]"},
            {"name": "model", "kind": "command", "description": "Switch model", "hint": "[id]"},
            {"name": "verify-harness", "kind": "skill", "description": "Check harness changes"},
        ],
    });
    emit(&mut world, 1, true, timeline(rows(), state));

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.type_text("/"));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_some(),
        "typing / opens the slash drawer"
    );
    let kinds: Vec<_> = (0..4)
        .map(|i| {
            let row = Target::key(format!("tile.c.chat.commands.item.{i}"));
            world
                .screen()
                .find(row)
                .expect("a row for each builtin and skill")
                .description
                .clone()
        })
        .collect();
    assert_eq!(
        kinds,
        [
            Some("Command".to_owned()),
            Some("Command".to_owned()),
            Some("Command".to_owned()),
            Some("Skill".to_owned()),
        ],
        "builtins show as Command and attnx skills show as Skill"
    );
    for expected in [
        "/compact",
        "/effort",
        "[low|medium|high|xhigh]",
        "/model",
        "/verify-harness",
    ] {
        assert!(
            slash_menu_says(&world, expected),
            "drawer missing {expected}"
        );
    }

    world.gesture(|app| app.type_text("ef"));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(composed(&world), "/effort ");
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.commands"))
            .is_none(),
        "completing /ef closes the slash drawer without opening an argument drawer"
    );
    assert!(
        !picker_open(&world),
        "first Enter after /ef completes only and does not open the picker yet"
    );
    draft_saves(&mut world);
    assert_eq!(
        held.get("chat", SESSION)
            .and_then(|d| d.chat)
            .map(|c| c.text),
        Some("/effort ".to_owned()),
        "completed /effort draft syncs before the second Enter"
    );

    press(&mut world, Key::Enter);
    assert!(
        held.get("chat", SESSION).and_then(|d| d.chat).is_none(),
        "bare /effort clears the synchronized draft immediately"
    );
    assert!(
        sent(&world, "chat_send").is_empty(),
        "bare /effort does not send chat_send"
    );
    assert_eq!(
        focused(&world).as_deref(),
        Some("settings.route-picker.filter")
    );
    let active_effort = world
        .screen()
        .active_option()
        .expect("effort picker highlights the current effort");
    assert_eq!(
        active_effort.key.as_deref(),
        Some("settings.route-picker.effort.2"),
        "effort picker centers on the current effort (high)"
    );
    assert_eq!(active_effort.name.as_deref(), Some("high"));

    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);
    assert!(!picker_open(&world));
    assert_eq!(composed(&world), "", "bare /effort clears the draft");
    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "model": "", "effort": "xhigh"})]
    );
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    assert!(world.runtime_is_at_rest());

    world.gesture(|app| app.type_text("/effort high"));
    world.settle();
    press(&mut world, Key::Enter);
    assert!(
        !picker_open(&world),
        "/effort high must not open the picker"
    );
    assert_eq!(
        sent(&world, "chat_send"),
        [json!({"cmd": "chat_send", "session_id": SESSION, "text": "/effort high"})]
    );

    change(
        &mut world,
        2,
        json!([
            ["s", ["state", "model"], {"harness": "attnx", "model": "openai/gpt-6.1-mini"}],
            ["s", ["state", "commands"], [
                {"name": "compact", "kind": "command", "description": "Compact the conversation context"},
                {"name": "model", "kind": "command", "description": "Switch model", "hint": "[id]"},
            ]]
        ]),
    );
    world.gesture(|app| app.type_text("/effort "));
    world.settle();
    press(&mut world, Key::Enter);
    assert_eq!(
        composed(&world),
        "",
        "bare /effort on an unsupported model still clears the draft"
    );
    assert!(
        !picker_open(&world),
        "bare /effort on an unsupported model does not open the picker"
    );
    assert_eq!(
        sent(&world, "chat_send").len(),
        1,
        "bare /effort on an unsupported model does not send chat_send"
    );
    let screen = world.screen().to_string();
    assert!(
        screen.contains("Effort is not configurable"),
        "expected unsupported-effort notification on screen:\n{screen}"
    );
    world.advance(Duration::from_secs(7));
    assert!(world.runtime_is_at_rest());

    world.gesture(|app| app.type_text("/model "));
    world.settle();
    draft_saves(&mut world);
    assert_eq!(
        held.get("chat", SESSION)
            .and_then(|d| d.chat)
            .map(|c| c.text),
        Some("/model ".to_owned()),
        "/model draft syncs before Enter"
    );
    press(&mut world, Key::Enter);
    assert!(picker_open(&world), "bare /model opens the model picker");
    assert!(
        held.get("chat", SESSION).and_then(|d| d.chat).is_none(),
        "bare /model clears the synchronized draft immediately"
    );
    assert_eq!(
        sent(&world, "chat_send").len(),
        1,
        "bare /model does not send chat_send"
    );
    let active_model = world
        .screen()
        .active_option()
        .and_then(|n| n.key)
        .unwrap_or_default();
    assert!(
        active_model.starts_with("settings.route-picker.model."),
        "bare /model lands on the model column, got {active_model:?}"
    );
    press(&mut world, Key::Escape);
    assert!(!picker_open(&world));
    assert_eq!(composed(&world), "", "bare /model clears the draft");
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn bare_model_opens_picker_before_sign_in_and_bare_effort_with_picture_or_go_back_falls_through() {
    use super::chat_pictures::{paste, png, taken};
    use super::settings::harness_catalogs::{chat_harness, model, picker_open};
    use attn_protocol::{
        ChatProvider, ChatProvidersResultMessage, HarnessModel, HarnessModelsResultMessage,
    };

    let codex_daemon = || {
        let mut codex = chat_harness("codex", "Codex");
        codex.chat.as_mut().unwrap().options.discovery = true;
        Daemon::scripted().harnesses(vec![codex])
    };
    let codex_session = || Session {
        agent: "codex".into(),
        ..chat_session(None)
    };

    {
        let daemon = codex_daemon();
        daemon.on("chat_providers", |_| {
            message(ChatProvidersResultMessage {
                host: String::new(),
                agent: "codex".into(),
                success: true,
                provider: Some(ChatProvider {
                    id: "codex".into(),
                    name: "Codex".into(),
                    kind: "codex".into(),
                    status: attn_protocol::ChatProviderStatus::SignedOut,
                    sign_in: vec!["terminal".into()],
                    ..ChatProvider::default()
                }),
                ..ChatProvidersResultMessage::new()
            })
        });
        daemon.on("chat_send", |_| talked());
        let mut world = start_as(daemon, codex_session());
        emit(
            &mut world,
            1,
            true,
            timeline(
                rows(),
                json!({"status": "idle", "model": {"harness": "codex", "model": "gpt-6.2-sol"}}),
            ),
        );

        world.gesture(|app| app.click(Target::key(COMPOSER)));
        world.settle();
        world.gesture(|app| app.type_text("/model "));
        world.settle();
        press(&mut world, Key::Enter);

        assert!(
            picker_open(&world),
            "bare /model opens the model picker even before sign-in"
        );
        assert!(
            sent(&world, "chat_send").is_empty(),
            "bare /model before sign-in does not send chat_send"
        );
        press(&mut world, Key::Escape);
        assert!(!picker_open(&world));
        assert_eq!(
            composed(&world),
            "",
            "bare /model before sign-in clears the draft"
        );

        world.gesture(|app| app.type_text("/effort "));
        world.settle();
        press(&mut world, Key::Enter);
        assert!(
            picker_open(&world),
            "bare /effort while catalog is unready opens the picker instead of falsely reporting unsupported"
        );
        assert!(
            !world
                .screen()
                .to_string()
                .contains("Effort is not configurable"),
            "unready catalog must not show unsupported-effort notice"
        );
        assert!(
            sent(&world, "chat_send").is_empty(),
            "bare /effort before sign-in does not send chat_send"
        );
        press(&mut world, Key::Escape);
        assert!(!picker_open(&world));
        assert_eq!(composed(&world), "");
    }

    {
        let daemon = codex_daemon();
        let models = vec![HarnessModel {
            ..model(
                "codex",
                "gpt-6.2-sol",
                "GPT-6.2 Sol",
                None,
                &["low", "high"],
            )
        }];
        daemon.on("harness_models", move |_| {
            message(HarnessModelsResultMessage {
                success: true,
                models: models.clone(),
                ..HarnessModelsResultMessage::new()
            })
        });
        daemon.on("attachment_put", taken);
        daemon.on("attachment_get", |_| Vec::<Value>::new());
        daemon.on_page("chat_tree", |_| {
            json!({"places": [
                {"entry": 1, "after": 0, "said": "Fix the bug", "goes_on": true},
                {"entry": 4, "after": 1, "said": "Follow up", "goes_on": true},
            ]})
        });
        daemon.on_page("chat_rows", |_| {
            json!({"rows": [
                {"_tag": "user", "id": "u1", "entry": 1, "text": "Fix the bug"},
                {"_tag": "assistant", "id": "a1", "entry": 2, "text": "Fixed it."},
            ]})
        });
        daemon.on_page("chat_point_files", |_| {
            json!({"changes": 0, "added": 0, "removed": 0, "left_out": 0, "files": [], "commits": 0})
        });
        daemon.answer_in_turn(
            "chat_send",
            [
                Answer::Reply(refused("/effort takes no pictures")),
                Answer::Reply(refused("/effort goes on only from where the chat is")),
            ],
        );

        let mut world = start_as(daemon, codex_session());
        emit(
            &mut world,
            1,
            true,
            timeline(
                rows(),
                json!({
                    "status": "idle",
                    "place": 4,
                    "branches": 2,
                    "model": {"harness": "codex", "model": "gpt-6.2-sol", "effort": "low"},
                }),
            ),
        );

        world.gesture(|app| app.click(Target::key(COMPOSER)));
        world.settle();
        world.gesture(|app| app.type_text("/effort "));
        world.settle();
        let picture = paste(&mut world, &png(40, 30));
        press(&mut world, Key::Enter);

        assert!(
            !picker_open(&world),
            "bare /effort with a picture must not open the picker"
        );
        let sends = sent(&world, "chat_send");
        assert_eq!(sends.len(), 1);
        assert_eq!(sends[0]["text"], json!("/effort [Picture 1]"));
        assert_eq!(sends[0]["pictures"], json!([picture]));

        world.gesture(|app| app.press("mod+a"));
        press(&mut world, Key::Backspace);
        world.gesture(|app| app.click(Target::key("tile.c.chat.tree.open")));
        world.settle();
        world.gesture(|app| app.click(Target::key("tile.c.chat.tree.1")));
        world.settle();
        world.gesture(|app| app.click(Target::key(COMPOSER)));
        world.settle();
        world.gesture(|app| app.type_text("/effort "));
        world.settle();
        press(&mut world, Key::Enter);

        assert!(
            !picker_open(&world),
            "bare /effort while branching must not open the picker"
        );
        let sends = sent(&world, "chat_send");
        assert_eq!(sends.len(), 2);
        assert_eq!(sends[1]["place"], json!(1));
        assert_eq!(sends[1]["text"], json!("/effort"));
    }
}

#[test]
fn undo_goes_back_past_words_the_composer_made_bold() {
    let mut world = opened(Daemon::scripted());
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.type_text("hello "));
    world.gesture(|app| app.type_text("**world**"));
    world.settle();
    assert_eq!(composed(&world), "hello world");

    press_chord(&mut world, "mod+z");
    let typed = composed(&world);
    assert!(typed.starts_with("hello **world"), "{typed}");
    for _ in 0..typed.len() {
        press_chord(&mut world, "mod+z");
    }
    assert_eq!(composed(&world), "");
}

#[test]
fn list_markers_before_existing_words_after_prose_continue_the_list_on_shift_enter() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = opened(daemon);
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    for (marker, next) in [("- ", "- "), ("1. ", "2. ")] {
        world.gesture(|app| app.type_text("Check"));
        press_chord(&mut world, "shift+enter");
        world.gesture(|app| app.type_text("**one**"));
        for _ in "one".chars() {
            press(&mut world, Key::Left);
        }
        world.gesture(|app| app.type_text(marker));
        assert_eq!(composed(&world), "Check\none");
        world.gesture(|app| app.press("end"));
        press_chord(&mut world, "shift+enter");
        world.gesture(|app| app.type_text("two"));
        press(&mut world, Key::Enter);
        assert_eq!(
            sent(&world, "chat_send").last().unwrap()["text"],
            format!("Check\n{marker}**one**\n{next}two")
        );
    }
}

#[test]
fn a_list_marker_committed_with_its_words_keeps_the_caret_after_them() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = opened(daemon);
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.type_text("Check"));
    press_chord(&mut world, "shift+enter");
    world.gesture(|app| app.runtime.ime(rune::Ime::Commit("- 一".into())));
    world.gesture(|app| app.type_text("!"));
    press_chord(&mut world, "shift+enter");
    world.gesture(|app| app.type_text("two"));
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_send")[0]["text"], "Check\n- 一!\n- two");
}

#[test]
fn deleting_a_whole_draft_also_removes_its_leading_divider() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = opened(daemon);
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.type_text("--- draft"));
    press_chord(&mut world, "mod+a");
    press(&mut world, Key::Backspace);
    press(&mut world, Key::Enter);
    assert!(sent(&world, "chat_send").is_empty());

    world.gesture(|app| app.type_text("--- "));
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_send")[0]["text"], "---");
}

#[test]
fn a_fenced_example_typed_with_shift_enter_leaves_the_following_question_outside_the_code() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = opened(daemon);
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    for line in ["```", "---", "- **name**", "```"] {
        world.gesture(|app| app.type_text(line));
        press_chord(&mut world, "shift+enter");
    }
    world.gesture(|app| app.type_text("Why?"));
    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_send")[0]["text"],
        "```\n---\n- **name**\n```\nWhy?"
    );
}

#[test]
fn rich_composer_auto_formats_markdown_and_serializes_clean_markdown_on_send() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = opened(daemon);

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.type_text("- "));
    world.settle();
    press(&mut world, Key::Enter);
    assert!(
        sent(&world, "chat_send").is_empty(),
        "empty rich bullet block must not submit bare markdown sigil"
    );

    world.gesture(|app| app.type_text("- Check **parser** and `lexer`"));
    world.settle();
    assert_eq!(
        composed(&world),
        "Check parser and lexer",
        "live markdown removes raw delimiters while formatting the draft"
    );

    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_send"),
        [json!({
            "cmd": "chat_send",
            "session_id": SESSION,
            "text": "- Check **parser** and `lexer`"
        })]
    );
    assert_eq!(composed(&world), "");

    world.gesture(|app| app.type_text("1. first"));
    world.settle();
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Enter,
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        })
    });
    world.settle();
    world.gesture(|app| app.type_text("second"));
    world.settle();
    press(&mut world, Key::Enter);

    world.gesture(|app| app.type_text("# Title"));
    world.settle();
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Enter,
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
        })
    });
    world.settle();
    world.gesture(|app| app.type_text("body"));
    world.settle();
    press(&mut world, Key::Enter);

    world.gesture(|app| app.type_text("Improve a few things"));
    press_chord(&mut world, "shift+enter");
    world.gesture(|app| app.type_text("1. the first"));
    press_chord(&mut world, "shift+enter");
    world.gesture(|app| app.type_text("the second"));
    world.settle();
    press(&mut world, Key::Enter);

    assert_eq!(
        sent(&world, "chat_send"),
        [
            json!({
                "cmd": "chat_send",
                "session_id": SESSION,
                "text": "- Check **parser** and `lexer`"
            }),
            json!({
                "cmd": "chat_send",
                "session_id": SESSION,
                "text": "1. first\n2. second"
            }),
            json!({
                "cmd": "chat_send",
                "session_id": SESSION,
                "text": "# Title\nbody"
            }),
            json!({
                "cmd": "chat_send",
                "session_id": SESSION,
                "text": "Improve a few things\n1. the first\n2. the second"
            }),
        ]
    );
}

fn caret(world: &World) -> (u64, u64) {
    let [anchor, focus] = world
        .screen()
        .get(Target::key(COMPOSER))
        .selection
        .expect("the composer shows a caret");
    assert_eq!(anchor, focus, "nothing is selected");
    focus
}

pub(super) fn assert_draft_caret_visible(world: &World) {
    let screen = world.screen();
    let bounds = |key| screen.bounds(Target::key(key)).unwrap();
    let [left, top, width, _] = bounds("tile.c.chat.composer.card");
    let [_, toolbar, _, _] = bounds("tile.c.chat.send");
    let [x, y, _, h] = world.runtime().input_caret(COMPOSER).unwrap();
    assert!(
        (left..=left + width).contains(&x) && y >= top && y + h <= toolbar,
        "draft caret ({x}, {y}..{}) outside the writing area ({left}..{}, {top}..{toolbar})",
        y + h,
        left + width,
    );
}

#[test]
fn a_long_draft_scrolls_to_the_typing_and_back_to_the_first_line() {
    let mut world = opened(Daemon::scripted());
    world.resize((800.0, 600.0));
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    let card = "tile.c.chat.composer.card";
    let empty = world.rect(card)[3];
    world.clipboard.set_text(&"Check this\n".repeat(20));
    world.gesture(|app| app.press("mod+v"));
    let grown = world.rect(card)[3];
    assert!(grown > empty);
    world.gesture(|app| app.type_text("Last"));
    assert_draft_caret_visible(&world);

    let [x, y, _, h] = world.runtime().input_caret(COMPOSER).unwrap();
    let field = |world: &World| world.screen().bounds(Target::key(COMPOSER)).unwrap();
    let height = field(&world)[3];
    world.gesture(|app| app.runtime.wheel(x, y + h / 2.0, height));
    let [left, top, _, _] = field(&world);
    world.gesture(|app| app.click_at((left, top + h / 2.0)));
    assert_eq!(caret(&world), (0, 0));
    assert_draft_caret_visible(&world);

    world.gesture(|app| app.press("mod+end"));
    assert_eq!(caret(&world), (20, 4));
    for _ in 0..5 {
        press(&mut world, Key::Up);
    }
    let writing_at = caret(&world);
    world.resize((800.0, 250.0));
    assert_eq!(caret(&world), writing_at);
    assert_draft_caret_visible(&world);
    world.gesture(|app| app.press("mod+end"));
    assert_draft_caret_visible(&world);
    assert!(world.rect(VIEW)[3] > 0.0, "the draft hid the conversation");
    let [_, y, _, h] = world.rect("tile.c.chat.send");
    assert!(y + h <= 250.0, "the toolbar left the tile");
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());

    world.gesture(|app| {
        app.press("mod+a");
        app.press("backspace");
    });
    assert_eq!(world.rect(card)[3], empty);
}

#[test]
fn a_pasted_word_wider_than_the_chat_wraps_without_changing_the_message() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = opened(daemon);
    let url = format!("https://example.com/{}", "folder".repeat(300));
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.clipboard.set_text(&url);
    world.gesture(|app| app.press("mod+v"));
    assert_draft_caret_visible(&world);
    press(&mut world, Key::Enter);
    assert_eq!(sent(&world, "chat_send")[0]["text"], url);
}

#[test]
fn a_click_and_the_arrows_move_the_caret_shown_in_a_draft_of_several_lines() {
    let mut world = opened(Daemon::scripted());
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.type_text("first line"));
    press_chord(&mut world, "shift+enter");
    world.gesture(|app| app.type_text("second line"));
    press_chord(&mut world, "shift+enter");
    world.gesture(|app| app.type_text("third line"));
    world.settle();
    assert_eq!(caret(&world).0, 2);

    press(&mut world, Key::Up);
    assert_eq!(caret(&world).0, 1, "Up shows the caret a line higher");
    press(&mut world, Key::Up);
    assert_eq!(caret(&world).0, 0);
    press(&mut world, Key::Down);
    assert_eq!(caret(&world).0, 1, "Down shows it a line lower");

    let [x, y, _, _] = world.screen().bounds(Target::key(COMPOSER)).unwrap();
    world.gesture(|app| app.click_at((x + 1.0, y + 6.0)));
    world.settle();
    assert_eq!(
        caret(&world),
        (0, 0),
        "a click shows the caret where it lands"
    );

    world.gesture(|app| app.press("shift+down"));
    world.settle();
    assert_eq!(
        world.screen().get(Target::key(COMPOSER)).selection,
        Some([(0, 0), (1, 0)]),
        "a selection made with the keyboard shows"
    );
    draft_saves(&mut world);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_message_sent_after_a_long_answer_leaves_the_answer_s_end_on_screen_as_its_turn_runs() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = start(daemon);
    let mut history = many_turns(18);
    emit(
        &mut world,
        1,
        true,
        timeline(Value::Array(history.clone()), idle()),
    );
    let answer_shows = |world: &World, when: &str| {
        let [_, top, _, height] = world.screen().bounds(Target::key(VIEW)).unwrap();
        let [_, y, _, h] = world
            .screen()
            .bounds(Target::key(row("a18")))
            .unwrap_or_else(|| panic!("the last answer is not drawn {when}"));
        assert!(
            y >= top && y + h <= top + height,
            "the last answer left the screen {when}: {y}..{} in {top}..{}",
            y + h,
            top + height
        );
    };

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.type_text("Now fix it"));
    world.settle();
    press(&mut world, Key::Enter);
    answer_shows(&world, "as the message is sent");

    for (n, new) in [
        json!({"_tag": "user", "id": "u_new", "entry": 100, "text": "Now fix it"}),
        json!({"_tag": "reasoning", "id": "t_new", "entry": 101, "text": "Checking cause"}),
        json!({"_tag": "call", "id": "c_new", "entry": 102, "kind": "execute", "name": "bash",
               "status": "running", "subject": "cargo test"}),
    ]
    .into_iter()
    .enumerate()
    {
        let id = new["id"].as_str().unwrap().to_owned();
        change(
            &mut world,
            n as i64 + 2,
            json!([
                ["s", ["rows", history.len()], new.clone()],
                ["s", ["state", "status"], "working"]
            ]),
        );
        history.push(new);
        answer_shows(&world, &format!("as {id} arrives"));
    }
    let [_, top, _, height] = world.screen().bounds(Target::key(VIEW)).unwrap();
    let [_, y, _, h] = world.screen().bounds(Target::key(row("u_new"))).unwrap();
    assert!(y >= top && y + h <= top + height, "the message shows");

    world.gesture(|app| app.click(Target::key(row("a18"))));
    world.settle();
    press(&mut world, Key::Home);
    assert!(world.screen().bounds(Target::key(row("u_new"))).is_none());
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.gesture(|app| app.type_text("And test it"));
    world.settle();
    press(&mut world, Key::Enter);
    world.advance(Duration::from_secs(2));
    answer_shows(&world, "once a message is sent from further up");
    change(&mut world, 5, json!([["s", ["state", "status"], "idle"]]));
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn scroll_to_end_pill_appears_when_scrolled_away_and_clears_on_click() {
    let daemon = Daemon::scripted();
    let mut world = opened(daemon);
    emit(
        &mut world,
        1,
        true,
        timeline(Value::Array(many_turns(18)), idle()),
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.scroll_to_end"))
            .is_none(),
        "pill stays hidden while at bottom"
    );

    world.gesture(|app| app.click(Target::key(row("a18"))));
    world.settle();
    press(&mut world, Key::Home);
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.scroll_to_end"))
            .is_some(),
        "pill appears when scrolled away from bottom"
    );

    world.gesture(|app| app.click(Target::key("tile.c.chat.scroll_to_end")));
    world.settle();
    world.advance(Duration::from_secs(2));
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.scroll_to_end"))
            .is_none(),
        "pill hides cleanly after gliding to bottom"
    );
    assert!(world.runtime_is_at_rest());
    assert!(world.runtime_rests_for(Duration::from_secs(2)));
}

#[test]
fn assistant_markdown_tables_break_out_full_width_and_expanded_calls_clean_mcp_and_dedup_titles() {
    let daemon = Daemon::scripted();
    let calls = json!([
        {"_tag": "call", "id": "c_read", "entry": 2, "kind": "read", "name": "Read", "status": "done",
         "subject": "src/parser.rs", "summary": "Read src/parser.rs",
         "output": {"text": "fn parse() {}\nfn main() {}", "first_line": 42}},
        {"_tag": "call", "id": "c_mcp", "entry": 3, "kind": "other", "name": "mcp__attn__seed_show", "status": "done",
         "server": "attn", "summary": "seed_show", "subject": "s-3k2fy5",
         "output": {"text": "{\"id\":\"s-3k2fy5\",\"status\":\"growing\"}"}},
        {"_tag": "call", "id": "c_run", "entry": 4, "kind": "execute", "name": "Bash", "status": "done",
         "subject": "cargo test", "output": {"text": "test result: ok. 12 passed"}},
        {"_tag": "call", "id": "c_edit", "entry": 5, "kind": "edit", "name": "Edit", "status": "done",
         "subject": "src/parser.rs",
         "diff": {"added": 1, "removed": 1, "patch": "@@ -1,2 +1,2 @@\n-fn parse() {}\n+fn parse() -> bool { true }\n fn main() {}"}},
    ]);
    daemon.answer_in_turn("chat_rows", [Answer::Rows(json!({"rows": calls}))]);
    let wide_table = "Intro paragraph stays at reading measure.\n\n| Column Alpha | Column Beta | Column Gamma | Column Delta | Column Epsilon | Column Zeta |\n| --- | --- | --- | --- | --- | --- |\n| value-one-alpha | value-two-beta | value-three-gamma | value-four-delta | value-five-epsilon | value-six-zeta |\n";
    let mut world = World::start_sized(
        daemon.state(InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: DESKTOP.into(),
                ..Profile::default()
            }]),
            sessions: Some(vec![chat_session(None)]),
            desktops: Some(vec![desktop(pane("c"), 1)]),
            ..InitialStateMessage::new()
        }),
        (1400.0, 900.0),
    );
    world.open_desktop();
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Inspect and fix"},
        work_row(),
        {"_tag": "assistant", "id": "a1", "entry": 6, "text": wide_table},
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));

    let a1_rect = world.rect(&row("a1"));
    assert!(
        a1_rect[2] > f64::from(attn_ui::blocks::CHAT_MEASURE + 100.0),
        "assistant row expands across viewport for wide tables: {a1_rect:?}"
    );

    world.gesture(|app| app.click(Target::key(row("w1"))));
    world.settle();
    assert!(says(&world, "attn seed_show"), "{}", world.screen());
    assert!(
        says(&world, "s-3k2fy5"),
        "MCP subject is preserved beside server and tool: {}",
        world.screen()
    );
    assert!(
        !says(&world, "mcp__attn__seed_show"),
        "raw MCP prefix is cleaned up"
    );

    for id in ["w1/c_read", "w1/c_mcp", "w1/c_run", "w1/c_edit"] {
        world.gesture(|app| app.click(Target::key(row(id))));
        world.settle();
    }
    assert!(says(&world, "$") && says(&world, "Copy command and output"));
    assert!(says(&world, "test result: ok. 12 passed"));
    assert!(says(&world, "fn parse() -> bool { true }"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_agents_picture_of_a_chat_leaves_it_where_the_person_scrolled_it_back_to() {
    let mut world = start(Daemon::scripted());
    let rows: Vec<Value> = (0..60)
        .map(|entry| {
            json!({"_tag": "assistant", "id": format!("a{entry}"), "entry": entry,
                   "text": format!("Message {entry} of a long chat.")})
        })
        .collect();
    emit(&mut world, 1, true, timeline(json!(rows), idle()));
    let [x, y, _, height] = world.rect(VIEW);
    world.gesture(|app| {
        app.runtime
            .wheel((x + 16.0) as f32, (y + height / 2.0) as f32, 400.0)
    });
    world.settle();
    let message = row("a45");
    let before = world.rect(&message);

    world.agent_asks(TileRequestMessage {
        action: attn_protocol::TileAction::Shot,
        request_id: "picture".into(),
        desktop_id: DESKTOP.into(),
        tile_id: "c".into(),
        ..TileRequestMessage::new()
    });
    world.present();
    assert_eq!(world.daemon.sent_of("tile_result")[0]["success"], true);
    assert_eq!(world.rect(&message), before);
}

#[test]
fn a_text_in_an_opened_work_row_keeps_the_row_s_width_and_is_not_the_turn_s_reply() {
    let daemon = Daemon::scripted();
    let folded =
        "Noted for myself.\n\n| Bill | Due | Paid |\n| --- | --- | --- |\n| Rent | 1 May | Yes |\n";
    daemon.answer_in_turn(
        "chat_rows",
        [Answer::Rows(json!({"rows": [
            {"_tag": "assistant", "id": "t1", "entry": 3, "text": folded},
        ]}))],
    );
    let mut world = start(daemon);
    let rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Pay the rent"},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "The rent is paid."},
        {"_tag": "work", "id": "w1", "from": 3, "to": 3, "ms": 4000, "calls": {}, "files": 0},
        {"_tag": "user", "id": "u2", "entry": 5, "text": "Thanks"},
    ]);
    emit(&mut world, 1, true, timeline(rows, idle()));
    assert!(says(&world, "Worked for 4s"), "{}", world.screen());

    world.gesture(|app| app.click(Target::key(row("w1"))));
    world.settle();
    assert_eq!(shown(&world), ["u1", "a1", "w1", "w1/t1", "u2"]);
    assert!(says(&world, "Noted for myself."), "{}", world.screen());
    let text = world.rect(&row("w1/t1"));
    let last_column = world.rect("c2");
    assert!(
        last_column[0] + last_column[2] <= text[0] + text[2],
        "a small table in a work row fits the row: {last_column:?} in {text:?}"
    );

    let [x, y, w, h] = world.rect("tile.c.chat.minimap.tick.0");
    world.gesture(|app| app.move_to(((x + w / 2.0) as f32, (y + h / 2.0) as f32)));
    world.settle();
    let preview = world
        .screen()
        .descendants(Target::key("tile.c.chat.minimap.preview"));
    let reads = |words: &str| {
        preview.iter().any(|node| {
            [&node.name, &node.value]
                .into_iter()
                .flatten()
                .any(|said| said.contains(words))
        })
    };
    assert!(reads("The rent is paid."), "{}", world.screen());
    assert!(!reads("Noted for myself."), "{}", world.screen());
}
