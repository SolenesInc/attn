use std::time::Duration;

use attn_protocol::{
    ChatRowsResultMessage, CourierEndedEvent, Desktop, DesktopPane, InitialStateMessage,
    LaunchStep, OutpostInfo, OutpostsUpdatedMessage, Profile, ProfileArrangementChangedMessage,
    Session, SessionLaunch, SessionStateChangedMessage,
};
use attn_testkit::tree::{pane, row as split};
use attn_testkit::{Answer, Daemon, Target, World, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

const DESKTOP: &str = "work/desktop_1";
const SESSION: &str = "sess-chat";
const COURIER: &str = "wire-client/sess-chat";
const VIEW: &str = "tile.c.chat";

fn press(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
    world.settle();
}

fn row(item: &str) -> String {
    format!("chat.{SESSION}.{item}")
}

fn desktop(tree: Value, revision: i64) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: "work".into(),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: "c".into(),
        panes: vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "c".into(),
            session_id: SESSION.into(),
            kind: "chat".into(),
            ..DesktopPane::default()
        }],
        revision,
        ..Desktop::default()
    }
}

fn arrange(world: &mut World, tree: Value, revision: i64) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![desktop(tree, revision)],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

fn sigma(launch: Option<SessionLaunch>) -> Session {
    Session {
        id: SESSION.into(),
        label: "Chat".into(),
        directory: "/work/a".into(),
        profile_id: "work".into(),
        agent: "sigma".into(),
        launch,
        ..Session::default()
    }
}

fn start(daemon: Daemon) -> World {
    start_as(daemon, sigma(None))
}

fn start_as(daemon: Daemon, session: Session) -> World {
    let daemon = daemon.state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        sessions: Some(vec![session]),
        desktops: Some(vec![desktop(pane("c"), 1)]),
        ..InitialStateMessage::new()
    });
    let mut world = World::start_sized(daemon, (1400.0, 900.0));
    world.open_desktop();
    world
}

fn emit(world: &mut World, n: i64, fresh: bool, load: Value) {
    world.daemon.deliver(COURIER, n, fresh, &load);
    world.settle();
}

fn timeline(rows: Value, state: Value) -> Value {
    json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": rows, "state": state}}])
}

fn idle() -> Value {
    json!({"status": "idle", "tokens": 1200, "approvals": [], "model": {"provider": "script", "model": "script-code-mode"}})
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

fn cut_call(id: &str, entry: i64, kind: &str, diff: Option<Value>, output: &str) -> Value {
    let mut call = json!({"_tag": "call", "id": id, "entry": entry, "kind": kind, "name": kind,
                          "status": "done", "subject": "src/main.rs", "ms": 900,
                          "output": {"text": output, "truncated": true}});
    if let Some(diff) = diff {
        call["diff"] = diff;
    }
    call
}

fn said_in(world: &World, key: &str) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key(row(key)))
        .into_iter()
        .filter_map(|node| node.name.or(node.value))
        .collect()
}

fn rows() -> Value {
    json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Fix the bug"},
        work_row(),
        {"_tag": "assistant", "id": "a1", "entry": 4, "text": "Fixed it."},
    ])
}

fn shown(world: &World) -> Vec<String> {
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

fn says(world: &World, words: &str) -> bool {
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

/// A chat on a shown desktop with its rows held and nothing streaming.
fn opened(daemon: Daemon) -> World {
    let mut world = start(daemon);
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
}

#[test]
fn a_chat_pane_on_the_shown_desktop_watches_its_chat_and_lists_its_rows() {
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
        "read 1 file · 3 edits in 2 files · ran 1 command"
    ));
    assert!(says(&world, "Ready"));
    assert!(says(&world, "1.2k tokens"));
    assert!(world.runtime_is_at_rest(), "an idle chat draws nothing");
}

#[test]
fn an_answer_streams_into_its_row_and_the_strip_says_the_run_works() {
    let mut world = opened(Daemon::scripted());

    let streaming =
        json!({"_tag": "assistant", "id": "a2", "entry": 5, "text": "Look", "streaming": true});
    let ops = json!([
        ["s", ["rows", 3], streaming],
        ["s", ["state", "status"], "working"]
    ]);
    emit(
        &mut world,
        2,
        false,
        json!([{"_tag": "change", "ops": ops}]),
    );
    assert_eq!(shown(&world), ["u1", "w1", "a1", "a2"]);
    assert!(says(&world, "Working"));

    let ops = json!([["s", ["rows", 3, "text"], "Looks good to me"]]);
    emit(
        &mut world,
        3,
        false,
        json!([{"_tag": "change", "ops": ops}]),
    );
    assert!(says(&world, "Looks good to me"));
}

#[test]
fn a_working_chat_counts_its_seconds_only_while_its_tile_shows() {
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

    world.gesture(|app| app.click(Target::key("sidebar.home")));
    world.advance(Duration::from_secs(1));

    assert!(
        world.runtime_rests_for(Duration::from_secs(2)),
        "nothing counts a strip that Home covers"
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
fn a_work_row_whose_calls_cannot_be_read_says_so_and_reads_them_when_opened_again() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_rows",
        [
            Answer::Reply(message(ChatRowsResultMessage {
                error: "the owner is gone".into(),
                ..ChatRowsResultMessage::new()
            })),
            Answer::Rows(json!({"rows": [call("c1", 2)]})),
        ],
    );
    let mut world = opened(daemon);
    press(&mut world, Key::Down);
    press(&mut world, Key::Up);

    press(&mut world, Key::Enter);
    assert!(
        says(&world, "Couldn't read its calls"),
        "{}",
        world.screen()
    );
    assert!(!says(&world, "Reading"));

    press(&mut world, Key::Enter);
    press(&mut world, Key::Enter);
    assert_eq!(world.daemon.sent_of("chat_rows").len(), 2);
    assert_eq!(shown(&world), ["u1", "w1", "w1/c1", "a1"]);
    assert!(!says(&world, "Couldn't read its calls"));
}

#[test]
fn keys_move_along_the_rows_and_enter_unfolds_a_work_row_into_its_calls() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_rows",
        [Answer::Rows(
            json!({"rows": [call("c1", 2), call("c2", 3)]}),
        )],
    );
    let mut world = opened(daemon);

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
    assert_eq!(shown(&world), ["u1", "w1", "w1/c1", "w1/c2", "a1"]);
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
        1,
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
fn a_chat_whose_link_drops_shows_what_the_app_held_marked_not_live() {
    let mut world = opened(Daemon::scripted());

    world.daemon.disconnect();
    world.settle();

    assert_eq!(shown(&world), ["u1", "w1", "a1"]);
    assert!(says(&world, "Not live"));
}

#[test]
fn a_chat_whose_outpost_went_away_names_the_outpost_it_waits_for() {
    let mut world = opened(Daemon::scripted());

    world.daemon.emit(OutpostsUpdatedMessage {
        outposts: vec![OutpostInfo {
            id: "studio".into(),
            name: "Studio".into(),
            destination: "studio:7777".into(),
            state: "lost".into(),
            reach: "unreachable".into(),
            state_since: "2026-11-30T12:00:00Z".into(),
            ..OutpostInfo::default()
        }],
        ..OutpostsUpdatedMessage::new()
    });
    world.daemon.emit(CourierEndedEvent {
        courier: COURIER.into(),
        reason: "the bridge to Studio closed".into(),
        outpost: Some("studio".into()),
        ..CourierEndedEvent::new()
    });
    world.settle();

    assert_eq!(shown(&world), ["u1", "w1", "a1"]);
    assert!(
        says(&world, "Not live: Studio can't be reached"),
        "{}",
        world.screen()
    );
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
            kind: "harness".into(),
            label: "Start Sigma".into(),
            state: "running".into(),
            ..LaunchStep::default()
        }],
        ..SessionLaunch::default()
    };
    let mut world = start_as(Daemon::scripted(), sigma(Some(starting)));
    assert!(world.daemon.sent_of("chat_watch").is_empty());

    world.daemon.emit(SessionStateChangedMessage {
        session: sigma(None),
        ..SessionStateChangedMessage::new()
    });
    world.settle();

    assert_eq!(
        world.daemon.sent_of("chat_watch"),
        [json!({"cmd": "chat_watch", "session_id": SESSION, "courier": COURIER})]
    );
}

#[test]
fn an_open_call_says_when_sigma_cut_its_change_or_output_and_which_part_it_kept() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_rows",
        [Answer::Rows(json!({"rows": [
            cut_call("c1", 2, "edit",
                     Some(json!({"added": 300, "removed": 0, "patch": "+first kept line", "truncated": true})),
                     "first printed line"),
            cut_call("c2", 3, "execute", None, "last printed line"),
            call("c3", 3),
        ]}))],
    );
    let mut world = opened(daemon);
    press(&mut world, Key::Down);
    press(&mut world, Key::Up);
    press(&mut world, Key::Enter);
    assert_eq!(shown(&world), ["u1", "w1", "w1/c1", "w1/c2", "w1/c3", "a1"]);

    press(&mut world, Key::Down);
    press(&mut world, Key::Text(" ".into()));
    let edit = said_in(&world, "w1/c1");
    let at = |words: &str, said: &[String]| said.iter().position(|s| s == words);
    assert!(
        at("+first kept line", &edit) < at("Only the start of this change is shown.", &edit),
        "a cut change keeps its first lines and says the rest is missing after them: {edit:?}"
    );
    assert!(
        at("first printed line", &edit) < at("Only the start of the output is shown.", &edit),
        "a cut output of a call that is not a command keeps its start: {edit:?}"
    );
    press(&mut world, Key::Text(" ".into()));

    press(&mut world, Key::Down);
    press(&mut world, Key::Text(" ".into()));
    let command = said_in(&world, "w1/c2");
    let notice = at("Only the end of the output is shown.", &command);
    assert!(
        notice.is_some() && notice < at("last printed line", &command),
        "a command's cut output keeps its last lines and says so above them: {command:?}"
    );
    press(&mut world, Key::Text(" ".into()));

    press(&mut world, Key::Down);
    press(&mut world, Key::Text(" ".into()));
    assert!(
        says(&world, "edited src/main.rs"),
        "a whole call shows its output"
    );
    assert!(!says(&world, "Only the"), "and says nothing is missing");
}
