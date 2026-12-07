use std::time::Duration;

use attn_protocol::{
    ChatRowsResultMessage, CourierEndedEvent, Desktop, DesktopPane, InitialStateMessage,
    LaunchStep, OutpostInfo, OutpostsUpdatedMessage, Profile, ProfileArrangementChangedMessage,
    Session, SessionLaunch, SessionStateChangedMessage,
};
use attn_testkit::tree::{pane, row as split};
use attn_testkit::{Answer, Daemon, Target, World, built_in_harnesses, key_event, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

const DESKTOP: &str = "work/desktop_1";
pub(super) const SESSION: &str = "sess-chat";
const COURIER: &str = "wire-client/sess-chat";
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

pub(super) fn sigma(launch: Option<SessionLaunch>) -> Session {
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

pub(super) fn start_as(daemon: Daemon, session: Session) -> World {
    let mut world = start_with(daemon, session, |state| state);
    world.open_desktop();
    world
}

fn start_with(
    daemon: Daemon,
    session: Session,
    shape: impl FnOnce(InitialStateMessage) -> InitialStateMessage,
) -> World {
    let daemon = daemon.state(shape(InitialStateMessage {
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
    }));
    World::start_sized(daemon, (1400.0, 900.0))
}

pub(super) fn emit(world: &mut World, n: i64, fresh: bool, load: Value) {
    world.daemon.deliver(COURIER, n, fresh, &load);
    world.settle();
}

pub(super) fn timeline(rows: Value, state: Value) -> Value {
    json!([{"_tag": "timeline", "timeline": {"conversation": "c1", "rows": rows, "state": state}}])
}

pub(super) fn idle() -> Value {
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

pub(super) fn rows() -> Value {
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

/// What the chat's strip names its model, and what its model chip reads.
fn strip_and_chip(world: &World) -> (String, String) {
    let screen = world.screen();
    let strip = screen.get(Target::key("tile.c.chat.model")).name;
    let chip = (screen.get(Target::key(format!("settings.route.chat.{SESSION}")))).value;
    (strip.unwrap_or_default(), chip.unwrap_or_default())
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
    assert!(says(&world, "Ready"));
    assert!(says(&world, "1.2k tokens"));
    assert!(world.runtime_is_at_rest(), "an idle chat draws nothing");

    world.daemon.disconnect();
    world.settle();

    assert_eq!(shown(&world), ["u1", "w1", "a1"]);
    assert!(says(&world, "Not live"));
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

const COMPOSER: &str = "tile.c.chat.composer";
const ASK: &str = "tile.c.chat.ask";

pub(crate) fn talked() -> Value {
    json!({"event": "chat_result", "success": true})
}

fn accepted() -> Value {
    json!({"event": "chat_result", "success": true, "accepted": true})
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

fn focused(world: &World) -> Option<String> {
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
}

/// The interrupted row of the stop `request`, which took back `withdrawn` as `[author, text]`.
fn interrupted(request: &str, withdrawn: &[(&str, &str)]) -> Value {
    let withdrawn: Vec<Value> = withdrawn
        .iter()
        .map(|(author, text)| json!({"requestId": format!("r-{text}"), "author": {"id": author, "name": author}, "text": text}))
        .collect();
    json!({"_tag": "notice", "id": "e5", "entry": 5, "event": "interrupted",
           "author": {"id": "ada", "name": "ada"}, "text": "ada interrupted",
           "requestId": request, "withdrawn": withdrawn})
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

    world.daemon.reply_to(
        &request,
        json!({"event": "chat_result", "success": false, "error": "studio is unreachable"}),
    );
    world.settle();
    assert_eq!(composed(&world), "first message\n\nsecond draft");
}

#[test]
fn a_stop_whose_answer_the_dropped_link_lost_gives_back_its_words_from_the_chat_s_row() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn("chat_stop", [Answer::Hold]);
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
    after.push(interrupted(
        &request,
        &[("ada", "only the payment step"), ("attn", "📬 mail")],
    ));
    emit(
        &mut world,
        1,
        true,
        timeline(Value::Array(after.clone()), idle()),
    );
    assert_eq!(composed(&world), "only the payment step\n\nand the cart");

    emit(&mut world, 1, true, timeline(Value::Array(after), idle()));
    assert_eq!(composed(&world), "only the payment step\n\nand the cart");
}

const BACKGROUND: &str = "tile.c.chat.background";

fn command(id: &str, status: &str, background: Option<&str>) -> Value {
    let mut call = json!({"_tag": "call", "id": id, "entry": 5, "kind": "execute", "name": "bash",
                          "status": status, "subject": "cargo test"});
    if let Some(background) = background {
        call["background"] = background.into();
    }
    call
}

fn moved_notices(world: &World) -> Vec<String> {
    (world.screen().all(Target::role("status")).into_iter())
        .filter_map(|node| node.name)
        .filter(|said| said.contains("background"))
        .collect()
}

#[test]
fn a_command_the_run_waits_on_moves_to_the_background_from_its_button_or_its_key_and_a_move_of_nothing_says_why()
 {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_background",
        [
            Answer::Reply(json!({"event": "chat_result", "success": true,
                                 "moved": [{"call": "c9", "job": "1"}]})),
            Answer::Reply(json!({"event": "chat_result", "success": true,
                                 "held": [{"call": "c9", "reason": "Claude Code cannot move a running call"}]})),
        ],
    );
    let mut world = opened(daemon);
    change(
        &mut world,
        2,
        json!([["s", ["state", "status"], "working"]]),
    );
    assert!(
        world.screen().find(Target::key(BACKGROUND)).is_none(),
        "a run that waits on no command offers no move"
    );

    let running = json!([["p", ["rows"], 3, 0, [command("c9", "running", None)]]]);
    change(&mut world, 3, running);
    assert!(says(&world, "Running"));
    world.gesture(|app| app.click(Target::key(BACKGROUND)));
    world.settle();
    assert_eq!(
        sent(&world, "chat_background"),
        [json!({"cmd": "chat_background", "session_id": SESSION})]
    );
    assert_eq!(
        moved_notices(&world),
        [] as [&str; 0],
        "a command that moved needs no notice"
    );

    let in_background =
        |state: &str| json!([["p", ["rows"], 3, 1, [command("c9", "done", Some(state))]]]);
    change(&mut world, 4, in_background("working"));
    assert!(says(&world, "Running in the background"));
    assert!(
        world.screen().find(Target::key(BACKGROUND)).is_none(),
        "the run waits on nothing once its command moved"
    );
    change(&mut world, 5, in_background("stopped"));
    assert!(says(&world, "Ran in the background") && says(&world, "stopped"));

    let again = json!([["p", ["rows"], 3, 1, [command("c9", "running", None)]]]);
    change(&mut world, 6, again);
    press_chord(&mut world, "ctrl+b");
    assert_eq!(world.daemon.sent_of("chat_background").len(), 2);
    assert_eq!(
        moved_notices(&world),
        ["Nothing moved to the background: Claude Code cannot move a running call"],
        "a move that moved nothing says why in the words of the chat's server"
    );
    assert!(
        world.screen().find(Target::key(BACKGROUND)).is_some(),
        "the command still holds the run, so the move stays offered"
    );
}

const JOBS: &str = "tile.c.chat.jobs";
const STOP_ALL: &str = "tile.c.chat.jobs.stop_all";

fn job(id: &str, by: &str, kind: &str, title: &str) -> Value {
    json!({"id": id, "by": by, "kind": kind, "title": title, "call": format!("call-{id}")})
}

fn job_line(id: &str) -> String {
    format!("tile.c.chat.job.{id}")
}

fn jobs_listed(world: &World) -> Vec<String> {
    (world.screen().children(Target::key(JOBS)).into_iter())
        .filter_map(|line| line.name)
        .collect()
}

#[test]
fn a_chat_lists_its_background_jobs_and_stops_one_by_key_or_from_its_line_and_all_of_them_while_idle()
 {
    const REFUSED: &str =
        "agy cannot stop one job alone, only all of a conversation's jobs at once";
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_job_stop",
        [
            Answer::Reply(json!({"event": "chat_result", "success": false, "error": REFUSED})),
            Answer::Reply(talked()),
            Answer::Reply(talked()),
            Answer::Reply(talked()),
        ],
    );
    daemon.answer_in_turn(
        "chat_rows",
        [Answer::Rows(json!({"rows": [call("c1", 2)]}))],
    );
    let mut world = opened(daemon);
    assert!(
        world.screen().find(Target::key(JOBS)).is_none(),
        "a chat that left nothing running lists no jobs"
    );

    let dev = job("1", "sigma", "command", "bun run dev");
    let search = job("t-9", "agy", "agent", "search the docs");
    let scout = job("/root/scout", "sigma", "agent", "scout");
    let running = |jobs: Value, status: &str| {
        json!([
            ["s", ["state", "jobs"], jobs],
            ["s", ["state", "status"], status]
        ])
    };
    change(
        &mut world,
        2,
        running(json!([dev, search, scout]), "working"),
    );
    assert_eq!(
        jobs_listed(&world),
        ["bun run dev", "search the docs", "scout"]
    );
    assert!(says(&world, "3 jobs in the background"));
    let names = |world: &World, who: &str| {
        (world.screen().descendants(Target::key(JOBS)).iter())
            .any(|node| [&node.name, &node.value].contains(&&Some(who.to_owned())))
    };
    assert!(
        names(&world, "agy"),
        "a job another harness runs names that harness"
    );
    assert!(
        !names(&world, "sigma"),
        "a job the chat's own harness runs names no one"
    );
    assert!(
        world.screen().find(Target::key(STOP_ALL)).is_none(),
        "a stop while the chat works stops its run, not its jobs"
    );

    press(&mut world, Key::Up);
    assert_eq!(selected(&world), Some(job_line("/root/scout")));
    press(&mut world, Key::Up);
    assert_eq!(selected(&world), Some(job_line("t-9")));
    press_chord(&mut world, "mod+backspace");
    assert_eq!(
        sent(&world, "chat_job_stop"),
        [json!({"cmd": "chat_job_stop", "session_id": SESSION, "job": "t-9"})]
    );
    let refusals: Vec<String> = (world.screen().all(Target::role("status")).into_iter())
        .filter_map(|node| node.name)
        .filter(|said| said.contains("stop the job"))
        .collect();
    assert_eq!(
        refusals,
        [format!("Could not stop the job: {REFUSED}")],
        "a stop the chat's server refuses says why in its words"
    );

    press(&mut world, Key::Up);
    press(&mut world, Key::Up);
    assert_eq!(
        selected(&world),
        Some(row("a1")),
        "above the first job stands the chat's newest row"
    );
    press(&mut world, Key::Down);
    assert_eq!(selected(&world), Some(job_line("1")));

    world.gesture(|app| app.click(Target::key(row("w1"))));
    world.settle();
    assert_eq!(
        selected(&world),
        Some(row("w1")),
        "a row clicked takes the keyboard from the job"
    );
    press_chord(&mut world, "mod+backspace");
    assert_eq!(
        sent(&world, "chat_job_stop").len(),
        1,
        "the stop key stops no job while the keyboard is on a row"
    );
    world.gesture(|app| app.click(Target::key(row("w1"))));
    world.settle();
    press(&mut world, Key::Down);
    press(&mut world, Key::Down);
    assert_eq!(selected(&world), Some(job_line("1")));

    world.gesture(|app| app.click(Target::key(format!("{}.stop", job_line("1")))));
    world.settle();
    assert_eq!(
        sent(&world, "chat_job_stop")[1],
        json!({"cmd": "chat_job_stop", "session_id": SESSION, "job": "1"})
    );
    change(&mut world, 3, running(json!([search, scout]), "waiting"));
    assert_eq!(jobs_listed(&world), ["search the docs", "scout"]);
    assert_eq!(
        selected(&world),
        Some(job_line("t-9")),
        "the keyboard stays in the list, on the job that took the stopped one's place"
    );
    assert!(
        world.screen().find(Target::key(STOP_ALL)).is_none(),
        "a stop while the chat's run waits for an answer would stop that run, not its jobs"
    );

    change(&mut world, 4, running(json!([search, scout]), "idle"));
    world.gesture(|app| app.click(Target::key(STOP_ALL)));
    world.settle();
    assert_eq!(
        sent(&world, "chat_job_stop")[2..],
        [
            json!({"cmd": "chat_job_stop", "session_id": SESSION}),
            json!({"cmd": "chat_job_stop", "session_id": SESSION, "job": "/root/scout"}),
        ],
        "an idle chat stops its jobs at once, and by itself its worker, which that stop does not reach"
    );
    world.advance(Duration::from_secs(60));
    world.settle();
    assert!(
        world.runtime_is_at_rest(),
        "an idle chat's jobs draw nothing once the refusal's notice has gone"
    );
    change(&mut world, 5, running(json!([]), "idle"));
    assert!(world.screen().find(Target::key(JOBS)).is_none());
    assert_eq!(selected(&world), None);
}

#[test]
fn a_call_the_chat_asks_about_waits_for_the_words_being_written_then_return_allows_it_and_escape_denies_the_next()
 {
    let daemon = Daemon::scripted();
    daemon.on("chat_approve", |_| accepted());
    daemon.on("chat_send", |_| talked());
    let mut world = opened(daemon);
    world.gesture(|app| app.type_text("half a thought"));
    world.settle();

    let asks = |id: &str| {
        json!([
            ["s", ["state", "status"], "waiting"],
            ["s", ["state", "approvals"], [{"approval": id, "call": id, "kind": "execute", "name": "bash", "subject": "cargo test", "at": 1}]]
        ])
    };
    change(&mut world, 2, asks("ap1"));
    assert!(
        !says(&world, "Allow bash on cargo test?"),
        "an approval arriving while typing stays held during the typing guard:\n{}",
        world.screen()
    );
    assert_eq!(
        focused(&world).as_deref(),
        Some(COMPOSER),
        "a call asked while the user writes leaves the keyboard in the composer"
    );
    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_send"),
        [json!({"cmd": "chat_send", "session_id": SESSION, "text": "half a thought"})]
    );
    assert!(
        sent(&world, "chat_approve").is_empty(),
        "Return meant for the words never answers the call"
    );
    assert!(
        says(&world, "Allow bash on cargo test?"),
        "sending releases the held approval so it docks above the composer:\n{}",
        world.screen()
    );

    press(&mut world, Key::Escape);
    assert_eq!(focused(&world).as_deref(), Some(ASK));
    press(&mut world, Key::Enter);
    assert_eq!(
        sent(&world, "chat_approve"),
        [json!({"cmd": "chat_approve", "session_id": SESSION, "approval": "ap1", "allow": true})]
    );
    assert!(!says(&world, "Allow bash"), "an answered call stops asking");
    world.gesture(|app| app.type_text("more"));
    world.settle();
    assert_eq!(
        composed(&world),
        "more",
        "typing writes in the composer again once no call waits"
    );
    press(&mut world, Key::Escape);

    change(&mut world, 3, asks("ap2"));
    assert_eq!(
        focused(&world).as_deref(),
        Some(ASK),
        "a call asked while the user writes nothing takes the keyboard"
    );
    press(&mut world, Key::Escape);
    assert_eq!(
        sent(&world, "chat_approve")[1],
        json!({"cmd": "chat_approve", "session_id": SESSION, "approval": "ap2", "allow": false})
    );
    press(&mut world, Key::Escape);
    assert_eq!(
        sent(&world, "chat_approve").len(),
        2,
        "a call answered is answered once"
    );
    world.advance(Duration::from_millis(1500));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn words_being_written_stay_in_the_composer_while_the_chat_leaves_the_desktop() {
    let mut world = opened(Daemon::scripted());
    world.gesture(|app| app.type_text("half a thought"));
    world.settle();

    let current = |world: &mut World, desktop_id: &str, revision: i64| {
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: Profile {
                id: "work".into(),
                name: "Work".into(),
                current_desktop_id: desktop_id.into(),
                ..Profile::default()
            },
            desktops: vec![
                desktop(pane("c"), revision),
                Desktop {
                    id: "work/desktop_2".into(),
                    profile_id: "work".into(),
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
    current(&mut world, "work/desktop_2", 2);
    assert!(
        world.screen().find(Target::key(COMPOSER)).is_none(),
        "the chat left the screen"
    );
    current(&mut world, DESKTOP, 3);
    emit(&mut world, 1, true, timeline(rows(), idle()));

    assert_eq!(composed(&world), "half a thought");
}

#[test]
fn a_chat_on_a_model_its_catalog_does_not_list_names_its_own_provider_and_picks_that_model() {
    use super::settings::harness_catalogs::{model, options};
    let mut sigma = built_in_harnesses()[0].clone();
    sigma.id = "sigma".into();
    sigma.name = "Sigma".into();
    sigma.chat = true;
    sigma.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![sigma]);
    daemon.on("harness_models", |_| {
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: vec![attn_protocol::HarnessModel {
                provider: "openai".into(),
                family: Some("gpt-5.5".into()),
                ..model("sigma", "openai/gpt-5.5", "GPT-5.5", None, &["low", "high"])
            }],
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    let provider = |id: &str, name: &str| attn_protocol::ChatProvider {
        id: id.into(),
        name: name.into(),
        kind: id.into(),
        status: "ready".into(),
        ..attn_protocol::ChatProvider::default()
    };
    daemon.on("chat_providers", move |_| {
        message(attn_protocol::ChatProvidersResultMessage {
            agent: "sigma".into(),
            providers: Some(vec![
                provider("openai", "OpenAI"),
                provider("claude", "Claude"),
            ]),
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
            json!({"status": "idle", "approvals": [], "model": {"provider": "claude", "model": "default"}}),
        ),
    );
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    let chip = world
        .screen()
        .get(Target::key(format!("settings.route.chat.{SESSION}")))
        .value
        .unwrap_or_default();
    assert_eq!(chip, "Claude › default");
    assert_eq!(
        strip_and_chip(&world),
        ("default".into(), "Claude › default".into()),
        "the strip names an unlisted model by the server's own name, as the chip does"
    );
    press_chord(&mut world, "mod+shift+m");
    let selected: Vec<String> = (options(&world, "sources").into_iter())
        .filter(|(_, selected, _)| *selected)
        .map(|(name, ..)| name)
        .collect();
    assert_eq!(
        selected,
        ["Claude"],
        "the picker opens on the chat's provider"
    );
    let models = options(&world, "models");
    assert!(
        models
            .iter()
            .any(|(name, selected, _)| name.starts_with("default") && *selected)
            && !models
                .iter()
                .any(|(name, _, _)| name.starts_with("Sigma default")),
        "the picker shows the model the chat runs on as its pick, and offers no harness default: {models:?}"
    );
}

#[test]
fn the_chat_s_model_picker_walks_and_searches_providers_keeps_the_model_for_an_effort_alone() {
    use super::settings::harness_catalogs::{model, options, pick_effort, picker_open};
    let mut sigma = built_in_harnesses()[0].clone();
    sigma.id = "sigma".into();
    sigma.name = "Sigma".into();
    sigma.chat = true;
    sigma.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![sigma]);
    let listed = |provider: &str, id: &str, name: &str, default_effort: Option<&str>| {
        attn_protocol::HarnessModel {
            provider: provider.into(),
            family: Some(name.to_lowercase()),
            default_effort: default_effort.map(str::to_owned),
            ..model("sigma", id, name, None, &["low", "medium", "high"])
        }
    };
    let models = vec![
        listed("openai", "openai/gpt-5.5", "GPT-5.5", Some("medium")),
        listed("claude", "claude/opus", "Opus", None),
    ];
    daemon.on("harness_models", move |_| {
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: models.clone(),
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    let provider = |id: &str, name: &str| attn_protocol::ChatProvider {
        id: id.into(),
        name: name.into(),
        kind: id.into(),
        status: "ready".into(),
        logo: Some(format!("mark-{id}")),
        ..attn_protocol::ChatProvider::default()
    };
    daemon.on("chat_providers", move |_| {
        message(attn_protocol::ChatProvidersResultMessage {
            host: String::new(),
            agent: "sigma".into(),
            providers: Some(vec![
                provider("openai", "OpenAI"),
                provider("claude", "Claude"),
            ]),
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
            json!({"status": "idle", "approvals": [], "model": {"provider": "openai", "model": "gpt-5.5"}}),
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
        chip, "OpenAI › GPT-5.5",
        "the chip names the provider and the catalog's name for the model"
    );
    assert_eq!(
        strip_and_chip(&world).0,
        "GPT-5.5",
        "the strip names the model as the chip does, without the provider"
    );
    press_chord(&mut world, "mod+shift+m");
    assert_eq!(names(&world, "sources"), ["OpenAI", "Claude"]);
    assert!(
        world.runtime_is_at_rest(),
        "the open picker draws nothing while it sits"
    );
    let mut marks: Vec<String> = (world.daemon.sent_of("harness_logo").iter())
        .filter_map(|asked| asked["hash"].as_str().map(str::to_owned))
        .collect();
    marks.sort();
    assert_eq!(
        marks,
        ["mark-claude", "mark-openai"],
        "the listing asks for each provider's mark at once"
    );
    assert_eq!(
        active(&world),
        "GPT-5.5",
        "the picker opens on the model the chat runs"
    );
    assert_eq!(
        names(&world, "models"),
        ["GPT-5.5"],
        "a chat's model is always one"
    );
    press(&mut world, Key::Right);
    assert_eq!(
        active(&world),
        "Default · medium",
        "the Default effort names the effort the model runs at"
    );
    press(&mut world, Key::Left);
    press(&mut world, Key::Left);
    assert_eq!(active(&world), "OpenAI");
    press(&mut world, Key::Down);
    assert_eq!(active(&world), "Claude");
    press(&mut world, Key::Right);
    assert_eq!(active(&world), "Opus");
    press_chord(&mut world, "mod+up");
    assert_eq!(
        names(&world, "models"),
        ["GPT-5.5"],
        "Command-Up moves to the provider above"
    );

    world.gesture(|app| app.type_text("opus"));
    world.settle();
    assert_eq!(
        names(&world, "found"),
        ["Opus"],
        "the search finds every provider's models and offers no typed id for a chat"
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
        strip_and_chip(&world),
        ("GPT-5.5 · high".into(), "OpenAI › GPT-5.5 · high".into()),
        "the strip and the chip name the effort the chat runs at"
    );

    press_chord(&mut world, "mod+shift+m");
    world.gesture(|app| app.type_text("opus"));
    press(&mut world, Key::Enter);
    assert!(!picker_open(&world));
    let picked: Vec<Value> = (world.daemon.sent_of("chat_model").iter())
        .map(|sent| sent["model"].clone())
        .collect();
    assert_eq!(picked, [json!(""), json!("claude/opus")]);
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(COMPOSER)
    );
}

#[test]
fn the_picker_of_a_chat_on_an_outpost_lists_the_outpost_s_models_and_never_asks_the_home() {
    let mut harness = built_in_harnesses()[0].clone();
    harness.id = "sigma".into();
    harness.name = "Sigma".into();
    harness.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![harness]);
    let models = vec![attn_protocol::HarnessModel {
        provider: "openai".into(),
        family: Some("gpt-5.5".into()),
        ..super::settings::harness_catalogs::model(
            "sigma",
            "openai/gpt-5.5",
            "Studio GPT-5.5",
            None,
            &[],
        )
    }];
    daemon.on("agent_catalog", move |_| {
        message(attn_protocol::AgentCatalogResultMessage {
            success: true,
            host: "studio".into(),
            catalog: Some(attn_protocol::AgentCatalogResult {
                machine: "studio".into(),
                models: Some(models.clone()),
                ..attn_protocol::AgentCatalogResult::default()
            }),
            ..attn_protocol::AgentCatalogResultMessage::new()
        })
    });
    daemon.on("chat_model", |_| talked());
    let mut world = start_as(
        daemon,
        Session {
            host: Some("studio".into()),
            ..sigma(None)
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

    assert!(
        sent(&world, "agent_catalog").iter().all(|asked| *asked
            == json!({"cmd": "agent_catalog", "host": "studio", "models_for": "sigma"}))
            && !sent(&world, "agent_catalog").is_empty(),
        "the chat's models are asked of its outpost: {:?}",
        sent(&world, "agent_catalog")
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
        json!([{"_tag": "change", "ops": [["s", ["state", "model"], {"provider": "openai", "model": "gpt-5.5"}]]}]),
    );
    let (strip, chip) = strip_and_chip(&world);
    assert_eq!(
        strip, "Studio GPT-5.5",
        "the strip names the model by the outpost's catalog"
    );
    assert!(
        chip.ends_with(&format!("› {strip}")),
        "the chip names the same model: {chip}"
    );
}

fn long_prompt(lines: usize) -> String {
    (1..=lines)
        .map(|i| format!("Line {i}: checking the full timeline details across this long prompt."))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn desktop_switch_preserves_open_work_selection_detail_preset_and_user_fold() {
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

    world.gesture(|app| app.click(Target::key(row("w1"))));
    world.settle();
    assert_eq!(shown(&world), ["u1", "w1", "w1/c1", "a1"]);

    press_chord(&mut world, "mod+alt+v");
    press_chord(&mut world, "mod+alt+v");
    assert!(says(&world, "Quiet"), "{}", world.screen());

    press(&mut world, Key::Down);
    press(&mut world, Key::Down);
    assert_eq!(selected(&world).as_deref(), Some(row("a1").as_str()));

    let switch = |world: &mut World, desktop_id: &str, revision: i64| {
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: Profile {
                id: "work".into(),
                name: "Work".into(),
                current_desktop_id: desktop_id.into(),
                ..Profile::default()
            },
            desktops: vec![
                desktop(pane("c"), revision),
                Desktop {
                    id: "work/desktop_2".into(),
                    profile_id: "work".into(),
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
    assert!(says(&world, "Quiet"), "detail preset stays Quiet");
    assert_eq!(shown(&world), ["u1", "w1", "w1/c1", "a1"]);
    assert_eq!(selected(&world).as_deref(), Some(row("a1").as_str()));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn clicking_the_collapse_rail_collapses_unfolded_work_and_repeats_dedup_with_count() {
    let daemon = Daemon::scripted();
    let read_call = |id: &str, entry: i64| {
        json!({"_tag": "call", "id": id, "entry": entry, "kind": "read", "name": "read",
               "status": "done", "subject": "src/lib.rs", "ms": 200})
    };
    daemon.answer_in_turn(
        "chat_rows",
        [Answer::Rows(json!({"rows": [
            read_call("r1", 2),
            read_call("r2", 3),
            read_call("r3", 4),
            call("e1", 5),
        ]}))],
    );
    let mut world = opened(daemon);

    world.gesture(|app| app.click(Target::key(row("w1"))));
    world.settle();
    assert_eq!(shown(&world), ["u1", "w1", "w1/r1", "w1/e1", "a1"]);
    assert!(says(&world, "×3"), "{}", world.screen());
    assert!(says(&world, "600ms"), "{}", world.screen());

    world.gesture(|app| app.click(Target::key("tile.c.chat.rail.w1/r1")));
    world.settle();
    assert_eq!(shown(&world), ["u1", "w1", "a1"]);
    assert_eq!(selected(&world).as_deref(), Some(row("w1").as_str()));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn detail_presets_filter_timeline_via_menu_chord_and_palette_while_always_keeping_errors() {
    let daemon = Daemon::scripted();
    daemon.answer_in_turn(
        "chat_rows",
        [Answer::Rows(json!({"rows": [call("c1", 3)]}))],
    );
    daemon.on("get_command_usage", |r| {
        message(attn_protocol::GetCommandUsageResultMessage {
            request_id: r["request_id"].as_str().unwrap().into(),
            profile_id: r["profile_id"].as_str().unwrap().into(),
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
    let mut world = start(daemon);
    let all_rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Run the suite"},
        {"_tag": "reasoning", "id": "t1", "entry": 2, "text": "Checking tests", "ms": 1200},
        {"_tag": "work", "id": "w1", "from": 3, "to": 3, "ms": 2000, "calls": {"edit": 1}, "files": 1},
        {"_tag": "call", "id": "ok1", "entry": 4, "kind": "read", "name": "read", "status": "done", "subject": "README.md"},
        {"_tag": "call", "id": "fail1", "entry": 5, "kind": "execute", "name": "bash", "status": "failed", "subject": "cargo test"},
        {"_tag": "notice", "id": "n1", "entry": 6, "text": "Compacted context"},
        {"_tag": "assistant", "id": "a1", "entry": 7, "text": "Tests failed."},
        {"_tag": "end", "id": "e1", "entry": 8, "outcome": "error", "message": "rate limit reached"},
    ]);
    emit(&mut world, 1, true, timeline(all_rows, idle()));

    assert_eq!(
        shown(&world),
        ["u1", "t1", "w1", "ok1", "fail1", "n1", "a1", "e1"]
    );
    assert!(!world.screen().get(Target::key(row("w1"))).is("expanded"));
    assert!(!world.screen().get(Target::key(row("t1"))).is("expanded"));

    press_chord(&mut world, "mod+alt+v");
    assert!(says(&world, "Detailed"), "{}", world.screen());
    assert!(world.screen().get(Target::key(row("w1"))).is("expanded"));
    assert!(world.screen().get(Target::key(row("t1"))).is("expanded"));
    assert_eq!(
        shown(&world),
        ["u1", "t1", "w1", "w1/c1", "ok1", "fail1", "n1", "a1", "e1"]
    );

    press_chord(&mut world, "mod+alt+v");
    assert!(says(&world, "Quiet"), "{}", world.screen());
    assert_eq!(shown(&world), ["u1", "w1", "fail1", "a1", "e1"]);

    world.gesture(|app| app.key(super::palette::chord(attn_app::Action::UiCommandPalette)));
    world.settle();
    world.gesture(|app| app.type_text("Chat detail: Text only"));
    world.settle();
    press(&mut world, Key::Enter);
    assert!(says(&world, "Text only"), "{}", world.screen());
    assert_eq!(shown(&world), ["u1", "fail1", "a1", "e1"]);
    assert!(says(&world, "rate limit reached"));

    world.gesture(|app| app.click(Target::key("tile.c.chat.detail")));
    world.settle();
    world.gesture(|app| app.click(Target::key("tile.c.chat.detail.popover.compact")));
    world.settle();
    assert!(says(&world, "Compact"), "{}", world.screen());
    assert_eq!(
        shown(&world),
        ["u1", "t1", "w1", "ok1", "fail1", "n1", "a1", "e1"]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn thought_row_streams_live_then_collapses_and_status_lane_appears_only_while_working() {
    let mut world = start(Daemon::scripted());
    let streaming_rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Diagnose the crash"},
        {"_tag": "reasoning", "id": "t1", "entry": 2, "text": "Inspecting stack trace frames", "streaming": true},
    ]);
    emit(
        &mut world,
        1,
        true,
        timeline(
            streaming_rows,
            json!({"status": "working", "approvals": []}),
        ),
    );

    assert!(says(&world, "Thinking…"), "{}", world.screen());
    assert!(says(&world, "Inspecting stack trace frames"));
    let lane = world
        .screen()
        .bounds(Target::key("tile.c.chat.status_lane"))
        .expect("working turn draws fixed-height status lane");
    assert!((lane[3] - 24.0).abs() <= 1.0, "{lane:?}");

    let finished_rows = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Diagnose the crash"},
        {"_tag": "reasoning", "id": "t1", "entry": 2, "text": "Inspecting stack trace frames", "ms": 1400},
        {"_tag": "assistant", "id": "a1", "entry": 3, "text": "Found it."},
    ]);
    emit(&mut world, 2, true, timeline(finished_rows, idle()));

    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.status_lane"))
            .is_none(),
        "status lane hides when idle"
    );
    assert!(says(&world, "Thought · 1s"), "{}", world.screen());
    assert!(!world.screen().get(Target::key(row("t1"))).is("expanded"));
    assert!(!says(&world, "Inspecting stack trace frames"));

    world.gesture(|app| app.click(Target::key(row("t1"))));
    world.settle();
    assert!(world.screen().get(Target::key(row("t1"))).is("expanded"));
    assert!(says(&world, "Inspecting stack trace frames"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn long_user_message_folds_only_at_two_x_height_inbound_is_a_pill_and_consecutive_users_join() {
    let mut world = start(Daemon::scripted());
    let medium = long_prompt(6);
    let tall = long_prompt(32);
    let mixed = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "First message"},
        {"_tag": "user", "id": "u2", "entry": 2, "text": "Follow-up right after"},
        {"_tag": "assistant", "id": "a1", "entry": 3, "text": "Got both."},
        {"_tag": "user", "id": "u3", "entry": 4, "text": medium},
        {"_tag": "user", "id": "u4", "entry": 5, "text": tall},
        {"_tag": "inbound", "id": "in1", "entry": 6, "name": "Chief", "text": "Ship when green\nno blockers"},
    ]);
    emit(&mut world, 1, true, timeline(mixed, idle()));

    let u1 = world.screen().bounds(Target::key(row("u1"))).unwrap();
    let u2 = world.screen().bounds(Target::key(row("u2"))).unwrap();
    assert!(
        u2[3] - u1[3] >= 12.0,
        "consecutive user row u1 ({}) carries a tighter bottom gap than turn-ending user row u2 ({})",
        u1[3],
        u2[3]
    );

    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.fold.u3"))
            .is_none(),
        "medium prompt below 2x fold threshold stays unfolded"
    );
    let folded_bounds = world.screen().bounds(Target::key(row("u4"))).unwrap();
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.fold.u4"))
            .is_some(),
        "tall prompt >= 2x fold height folds"
    );
    assert!(says(&world, "Show more"));

    world.gesture(|app| app.click(Target::key("tile.c.chat.fold.u4")));
    world.settle();
    assert!(says(&world, "Show less"));
    let expanded_bounds = world.screen().bounds(Target::key(row("u4"))).unwrap();
    assert!(
        expanded_bounds[3] > folded_bounds[3] + 100.0,
        "expanding grows bubble from {} to {}",
        folded_bounds[3],
        expanded_bounds[3]
    );

    world.gesture(|app| app.click(Target::key("tile.c.chat.fold.u4")));
    world.settle();
    assert!(says(&world, "Show more"));

    assert!(says(&world, "Chief"));
    assert!(says(&world, "Ship when green no blockers"));
    let pill = world.screen().bounds(Target::key(row("in1"))).unwrap();
    assert!(pill[3] <= 48.0, "inbound pill stays compact: {:?}", pill);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn adaptive_minimap_shows_when_wide_hides_when_narrow_and_brackets_jump_turns_at_every_width() {
    let mut world = start(Daemon::scripted());
    let turns = json!([
        {"_tag": "user", "id": "u1", "entry": 1, "text": "Alpha prompt question"},
        {"_tag": "assistant", "id": "a1", "entry": 2, "text": "Alpha detailed answer"},
        {"_tag": "user", "id": "u2", "entry": 3, "text": "Beta prompt question"},
        {"_tag": "assistant", "id": "a2", "entry": 4, "text": "Beta detailed answer"},
        {"_tag": "user", "id": "u3", "entry": 5, "text": "Gamma prompt question"},
        {"_tag": "assistant", "id": "a3", "entry": 6, "text": "Gamma detailed answer"},
    ]);
    emit(&mut world, 1, true, timeline(turns, idle()));

    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.minimap"))
            .is_some(),
        "wide chat shows left-gutter minimap"
    );
    let tick0 = world
        .screen()
        .bounds(Target::key("tile.c.chat.minimap.tick.0"))
        .unwrap();
    world.gesture(|app| app.move_to((tick0[0] + tick0[2] / 2.0, tick0[1] + tick0[3] / 2.0)));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.minimap.preview"))
            .is_some(),
        "hovering a minimap tick reveals preview card"
    );
    assert!(says(&world, "Alpha prompt question"));
    assert!(says(&world, "Alpha detailed answer"));

    world.gesture(|app| app.click(Target::key("tile.c.chat.minimap.tick.0")));
    world.settle();
    assert_eq!(selected(&world).as_deref(), Some(row("u1").as_str()));

    world.resize((900.0, 700.0));
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.minimap"))
            .is_none(),
        "narrow chat hides minimap cleanly"
    );

    press(&mut world, Key::Text("]".into()));
    assert_eq!(selected(&world).as_deref(), Some(row("u2").as_str()));
    press(&mut world, Key::Text("]".into()));
    assert_eq!(selected(&world).as_deref(), Some(row("u3").as_str()));
    press(&mut world, Key::Text("[".into()));
    assert_eq!(selected(&world).as_deref(), Some(row("u2").as_str()));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn typing_guard_holds_arriving_approval_for_1500ms_and_visible_approval_declines_and_redirects() {
    let daemon = Daemon::scripted();
    daemon.on("chat_approve", |_| accepted());
    daemon.on("chat_send", |_| talked());
    let mut world = opened(daemon);

    world.gesture(|app| app.type_text("checking"));
    world.settle();

    change(
        &mut world,
        2,
        json!([
            ["s", ["state", "status"], "waiting"],
            ["s", ["state", "approvals"], [{"approval": "ap1", "name": "bash", "subject": "rm -rf build"}]]
        ]),
    );
    assert!(!says(&world, "Allow bash on rm -rf build?"));
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));

    world.advance(Duration::from_millis(1000));
    assert!(!says(&world, "Allow bash on rm -rf build?"));

    world.advance(Duration::from_millis(500));
    assert!(
        says(&world, "Allow bash on rm -rf build?"),
        "approval surfaces after 1500ms typing idle:\n{}",
        world.screen()
    );
    assert!(
        world.screen().find(Target::key(COMPOSER)).is_some(),
        "approval docks above live composer without replacing it"
    );

    world.gesture(|app| app.type_text(" instead"));
    world.settle();
    press(&mut world, Key::Enter);

    assert_eq!(
        sent(&world, "chat_approve"),
        [json!({"cmd": "chat_approve", "session_id": SESSION, "approval": "ap1", "allow": false})]
    );
    assert_eq!(
        sent(&world, "chat_send"),
        [json!({"cmd": "chat_send", "session_id": SESSION, "text": "checking instead"})]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn smart_stash_saves_pops_opens_menu_and_shares_across_chat_tiles() {
    let daemon = Daemon::scripted();
    let other_session = "sess-chat-2";
    let other_courier = "wire-client/sess-chat-2";
    let two_panes = Desktop {
        id: DESKTOP.into(),
        profile_id: "work".into(),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: split(vec![pane("c"), pane("d")]).to_string(),
        active_pane_id: "c".into(),
        panes: vec![
            DesktopPane {
                desktop_id: DESKTOP.into(),
                pane_id: "c".into(),
                session_id: SESSION.into(),
                kind: "chat".into(),
                ..DesktopPane::default()
            },
            DesktopPane {
                desktop_id: DESKTOP.into(),
                pane_id: "d".into(),
                session_id: other_session.into(),
                kind: "chat".into(),
                ..DesktopPane::default()
            },
        ],
        revision: 1,
        ..Desktop::default()
    };
    let daemon = daemon.state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        sessions: Some(vec![
            sigma(None),
            Session {
                id: other_session.into(),
                label: "Chat 2".into(),
                ..sigma(None)
            },
        ]),
        desktops: Some(vec![two_panes]),
        ..InitialStateMessage::new()
    });
    let mut world = World::start_sized(daemon, (1800.0, 900.0));
    world.open_desktop();
    emit(&mut world, 1, true, timeline(rows(), idle()));
    world
        .daemon
        .deliver(other_courier, 1, true, &timeline(rows(), idle()));
    world.settle();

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
    assert!(world.runtime_is_at_rest());
}

#[test]
fn queue_tray_shows_live_inbox_alongside_strip_model_and_jobs_list() {
    let mut world = opened(Daemon::scripted());

    assert_eq!(
        world
            .screen()
            .get(Target::key("tile.c.chat.model"))
            .name
            .as_deref(),
        Some("script-code-mode"),
        "state strip keeps the model label matching the chip"
    );

    change(
        &mut world,
        2,
        json!([
            ["s", ["state", "status"], "working"],
            ["s", ["state", "inbox"], [{"text": "also check clippy"}, {"text": "then summarize"}]],
            ["s", ["state", "jobs"], [job("1", "sigma", "command", "cargo test")]]
        ]),
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.queue_tray"))
            .is_some(),
        "queued tray appears above composer"
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("tile.c.chat.inbox"))
            .name
            .as_deref(),
        Some("2 messages queued"),
        "state strip keeps the queued count for array inbox"
    );
    assert!(says(&world, "also check clippy"));
    assert!(says(&world, "then summarize"));
    assert!(world.screen().find(Target::key(JOBS)).is_some());
    assert!(says(&world, "1 job in the background"));
    assert!(says(&world, "cargo test"));

    change(
        &mut world,
        3,
        json!([
            ["s", ["state", "inbox"], 2],
            ["s", ["state", "jobs"], []],
            ["s", ["state", "status"], "idle"]
        ]),
    );
    assert!(says(&world, "2 messages queued"));
    assert!(world.screen().find(Target::key(JOBS)).is_none());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn prompt_history_cycles_at_edges_and_shift_up_searches_with_live_preview() {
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

    world.gesture(|app| app.type_text("work in progress"));
    world.settle();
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
    assert_eq!(composed(&world), "work in progress");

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
            .is_some(),
        "shift+up opens searchable history popover"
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
    assert_eq!(composed(&world), "work in progress");
    assert_eq!(focused(&world).as_deref(), Some(COMPOSER));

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
fn working_footer_keeps_queue_beside_stop_guards_post_stop_click_paste_focuses_and_effort_chord_jumps()
 {
    let mut harness = built_in_harnesses()[0].clone();
    harness.id = "sigma".into();
    harness.name = "Sigma".into();
    harness.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![harness]);
    let models = vec![attn_protocol::HarnessModel {
        provider: "openai".into(),
        family: Some("gpt-5.5".into()),
        ..super::settings::harness_catalogs::model(
            "sigma",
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
            json!({"status": "working", "approvals": [], "model": {"provider": "openai", "model": "gpt-5.5", "effort": "low"}}),
        ),
    );

    let queue_btn = world.screen().get(Target::key("tile.c.chat.send"));
    let stop_btn = world.screen().get(Target::key("tile.c.chat.stop"));
    let queue_rect = world
        .screen()
        .bounds(Target::key("tile.c.chat.send"))
        .unwrap();
    let stop_rect = world
        .screen()
        .bounds(Target::key("tile.c.chat.stop"))
        .unwrap();
    assert_eq!(queue_btn.name.as_deref(), Some("Queue"));
    assert_eq!(stop_btn.name.as_deref(), Some("Stop"));
    assert!(
        stop_rect[0] > queue_rect[0],
        "Stop stays pinned right of Queue: stop={stop_rect:?} queue={queue_rect:?}"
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
        ..sigma(None)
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

#[test]
fn new_turn_top_anchors_through_reasoning_and_short_answer_then_releases_on_tool_call() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = start(daemon);
    let mut history = many_turns(10);
    emit(
        &mut world,
        1,
        true,
        timeline(Value::Array(history.clone()), idle()),
    );

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.type_text("Explain why this fails"));
    world.settle();
    press(&mut world, Key::Enter);

    let next_idx = history.len();
    let u_new =
        json!({"_tag": "user", "id": "u_new", "entry": 100, "text": "Explain why this fails"});
    history.push(u_new.clone());
    change(
        &mut world,
        2,
        json!([
            ["s", ["rows", next_idx], u_new],
            ["s", ["state", "status"], "working"]
        ]),
    );

    let view_rect = world.screen().bounds(Target::key(VIEW)).unwrap();
    let u_rect = world.screen().bounds(Target::key(row("u_new"))).unwrap();
    let spacer_rect = world
        .screen()
        .bounds(Target::key("tile.c.chat.anchor_spacer"))
        .expect("sending echoes a user row with an active trailing anchor spacer");
    assert!(spacer_rect[3] > 200.0, "spacer={spacer_rect:?}");
    let top_gap = u_rect[1] - view_rect[1];
    assert!(
        (top_gap - 24.0).abs() <= 4.0,
        "new user row anchors at ~24pt from top, got {top_gap} (u={u_rect:?}, view={view_rect:?})"
    );

    let thought_idx = history.len();
    let thought = json!({"_tag": "reasoning", "id": "t_new", "entry": 101, "text": "Checking cause", "streaming": true});
    history.push(thought.clone());
    change(
        &mut world,
        3,
        json!([["s", ["rows", thought_idx], thought]]),
    );
    assert!(
        world
            .screen()
            .bounds(Target::key("tile.c.chat.anchor_spacer"))
            .is_some(),
        "reasoning row keeps anchor active"
    );
    let u_after_thought = world.screen().bounds(Target::key(row("u_new"))).unwrap();
    assert!(
        (u_after_thought[1] - view_rect[1] - 24.0).abs() <= 4.0,
        "reasoning row keeps user row anchored near top: {u_after_thought:?}"
    );

    let ans_idx = history.len();
    let short_answer = json!({"_tag": "assistant", "id": "a_short", "entry": 102, "text": "It fails because the flag defaults to false."});
    history.push(short_answer.clone());
    change(
        &mut world,
        4,
        json!([
            ["s", ["rows", thought_idx, "streaming"], false],
            ["s", ["rows", ans_idx], short_answer],
            ["s", ["state", "status"], "idle"]
        ]),
    );
    assert!(
        world
            .screen()
            .bounds(Target::key("tile.c.chat.anchor_spacer"))
            .is_some(),
        "short finished prose answer keeps anchor active so it never snaps down"
    );
    let u_after_answer = world.screen().bounds(Target::key(row("u_new"))).unwrap();
    assert!(
        (u_after_answer[1] - view_rect[1] - 24.0).abs() <= 4.0,
        "short finished answer keeps user row near top: {u_after_answer:?}"
    );
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_is_at_rest());
    assert!(world.runtime_rests_for(Duration::from_secs(3)));

    world.gesture(|app| app.type_text("Now fix it"));
    world.settle();
    press(&mut world, Key::Enter);

    let u2_idx = history.len();
    let u2 = json!({"_tag": "user", "id": "u_tool", "entry": 103, "text": "Now fix it"});
    history.push(u2.clone());
    change(
        &mut world,
        5,
        json!([
            ["s", ["rows", u2_idx], u2],
            ["s", ["state", "status"], "working"]
        ]),
    );
    assert!(
        world
            .screen()
            .bounds(Target::key("tile.c.chat.anchor_spacer"))
            .is_some(),
        "next send re-anchors the new user row"
    );

    let call_idx = history.len();
    let tool_call = json!({"_tag": "call", "id": "c_run", "entry": 104, "kind": "execute", "name": "bash", "status": "running", "subject": "cargo test"});
    history.push(tool_call.clone());
    change(&mut world, 6, json!([["s", ["rows", call_idx], tool_call]]));
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.anchor_spacer"))
            .is_none(),
        "tool call releases the anchor and drops the spacer"
    );

    let work_user_idx = history.len();
    world.gesture(|app| app.type_text("Run cleanup"));
    world.settle();
    press(&mut world, Key::Enter);
    let u3 = json!({"_tag": "user", "id": "u_work", "entry": 105, "text": "Run cleanup"});
    history.push(u3.clone());
    change(&mut world, 7, json!([["s", ["rows", work_user_idx], u3]]));
    assert!(
        world
            .screen()
            .bounds(Target::key("tile.c.chat.anchor_spacer"))
            .is_some()
    );
    let work_idx = history.len();
    let work_item = json!({"_tag": "work", "id": "w_new", "from": 106, "to": 106, "ms": 500, "calls": {"edit": 1}, "files": 1});
    history.push(work_item.clone());
    change(
        &mut world,
        8,
        json!([
            ["s", ["rows", work_idx], work_item],
            ["s", ["state", "status"], "idle"]
        ]),
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.anchor_spacer"))
            .is_none(),
        "work row releases the anchor and returns to tail-follow"
    );
    world.advance(Duration::from_secs(1));
    let work_rect = world.screen().bounds(Target::key(row("w_new"))).unwrap();
    assert!(
        work_rect[1] + work_rect[3] <= view_rect[1] + view_rect[3] + 2.0,
        "tail-follow keeps the newly added work row in view at the bottom: work={work_rect:?} view={view_rect:?}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn new_turn_top_anchor_releases_on_overflow_manual_scroll_and_skips_short_panes() {
    let daemon = Daemon::scripted();
    daemon.on("chat_send", |_| talked());
    let mut world = start(daemon);
    let mut history = many_turns(10);
    emit(
        &mut world,
        1,
        true,
        timeline(Value::Array(history.clone()), idle()),
    );

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.type_text("Scroll test"));
    world.settle();
    press(&mut world, Key::Enter);
    let idx = history.len();
    let u_scroll = json!({"_tag": "user", "id": "u_scroll", "entry": 100, "text": "Scroll test"});
    history.push(u_scroll.clone());
    change(&mut world, 2, json!([["s", ["rows", idx], u_scroll]]));
    assert!(
        world
            .screen()
            .bounds(Target::key("tile.c.chat.anchor_spacer"))
            .is_some()
    );

    let view_rect = world.screen().bounds(Target::key(VIEW)).unwrap();
    world.gesture(|app| {
        app.runtime.wheel(
            view_rect[0] + view_rect[2] / 2.0,
            view_rect[1] + view_rect[3] / 2.0,
            60.0,
        );
    });
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.anchor_spacer"))
            .is_none(),
        "manual wheel scroll releases the anchor"
    );

    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.type_text("Overflow test"));
    world.settle();
    press(&mut world, Key::Enter);
    let idx = history.len();
    let u_over = json!({"_tag": "user", "id": "u_over", "entry": 101, "text": "Overflow test"});
    history.push(u_over.clone());
    change(
        &mut world,
        3,
        json!([
            ["s", ["rows", idx], u_over],
            ["s", ["state", "status"], "working"]
        ]),
    );
    assert!(
        world
            .screen()
            .bounds(Target::key("tile.c.chat.anchor_spacer"))
            .is_some()
    );
    let ans_idx = history.len();
    let long_ans =
        json!({"_tag": "assistant", "id": "a_over", "entry": 102, "text": long_prompt(55)});
    history.push(long_ans.clone());
    change(
        &mut world,
        4,
        json!([
            ["s", ["rows", ans_idx], long_ans],
            ["s", ["state", "status"], "idle"]
        ]),
    );
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.anchor_spacer"))
            .is_none(),
        "overflowing turn releases the anchor"
    );

    world.resize((1200.0, 320.0));
    world.settle();
    world.gesture(|app| app.click(Target::key(COMPOSER)));
    world.settle();
    world.gesture(|app| app.type_text("Short pane test"));
    world.settle();
    press(&mut world, Key::Enter);
    let idx = history.len();
    let u_short = json!({"_tag": "user", "id": "u_short", "entry": 103, "text": "Short pane test"});
    history.push(u_short.clone());
    change(&mut world, 5, json!([["s", ["rows", idx], u_short]]));
    assert!(
        world
            .screen()
            .find(Target::key("tile.c.chat.anchor_spacer"))
            .is_none(),
        "very short panes (< 240pt viewport) skip top-anchoring"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}
