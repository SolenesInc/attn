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
fn escape_stops_the_run_giving_back_the_words_that_waited_and_the_continue_chord_runs_it_again() {
    let daemon = Daemon::scripted();
    daemon.on("chat_stop", |_| talked());
    daemon.on("chat_continue", |_| talked());
    let mut world = opened(daemon);
    change(
        &mut world,
        2,
        json!([["s", ["state", "status"], "working"]]),
    );
    assert!(!says(&world, "Continue"));
    world.gesture(|app| app.type_text("and the cart"));
    world.settle();

    press(&mut world, Key::Escape);
    assert_eq!(
        sent(&world, "chat_stop"),
        [json!({"cmd": "chat_stop", "session_id": SESSION})]
    );
    let stopped = interrupted(
        &stop_request(&world),
        &[("ada", "only the payment step"), ("attn", "📬 mail")],
    );
    let ended = json!({"_tag": "end", "id": "e6", "entry": 6, "outcome": "interrupted"});
    change(
        &mut world,
        3,
        json!([
            ["s", ["rows", 3], stopped],
            ["s", ["rows", 4], ended],
            ["s", ["state", "status"], "idle"]
        ]),
    );
    assert_eq!(composed(&world), "only the payment step\n\nand the cart");
    assert!(says(&world, "Stopped before it answered"));
    assert!(says(&world, "Continue"));
    press_chord(&mut world, "mod+enter");
    assert_eq!(
        sent(&world, "chat_continue"),
        [json!({"cmd": "chat_continue", "session_id": SESSION})]
    );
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
    let request = stop_request(&world);

    world.daemon.disconnect();
    world.settle();
    world.advance(Duration::from_millis(1000));
    world.settle();
    let mut after = rows().as_array().cloned().unwrap_or_default();
    after.push(interrupted(&request, &[("ada", "only the payment step")]));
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
        says(&world, "Allow bash on cargo test?"),
        "{}",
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
fn the_model_chord_opens_the_picker_and_a_model_typed_into_it_switches_the_chat() {
    let mut sigma = built_in_harnesses()[0].clone();
    sigma.id = "sigma".into();
    sigma.name = "Sigma".into();
    let daemon = Daemon::scripted().harnesses(vec![sigma]);
    daemon.on("harness_models", |_| {
        message(attn_protocol::HarnessModelsResultMessage::new())
    });
    daemon.on("chat_model", |_| talked());
    let mut world = opened(daemon);

    press_chord(&mut world, "mod+shift+m");
    world.gesture(|app| app.type_text("openai/gpt-5.5"));
    press(&mut world, Key::Enter);

    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "model": "openai/gpt-5.5"})]
    );
}

#[test]
fn the_picker_shows_the_model_the_chat_asks_and_a_model_picked_from_it_switches_the_chat() {
    let mut sigma = built_in_harnesses()[0].clone();
    sigma.id = "sigma".into();
    sigma.name = "Sigma".into();
    sigma.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![sigma]);
    let listed =
        |provider: &str, id: &str, name: &str, efforts: &[&str]| attn_protocol::HarnessModel {
            provider: provider.into(),
            family: Some(id.into()),
            ..super::settings::harness_catalogs::model(
                "sigma",
                &format!("{provider}/{id}"),
                name,
                None,
                efforts,
            )
        };
    let models = vec![
        listed("script", "script-code-mode", "Code mode", &[]),
        listed("openai", "gpt-5.5", "GPT-5.5", &["low", "high"]),
    ];
    daemon.on("harness_models", move |_| {
        message(attn_protocol::HarnessModelsResultMessage {
            success: true,
            models: models.clone(),
            ..attn_protocol::HarnessModelsResultMessage::new()
        })
    });
    daemon.on("chat_model", |_| talked());
    let mut world = opened(daemon);

    press_chord(&mut world, "mod+shift+m");
    assert!(
        super::settings::harness_catalogs::options(&world, "models")
            .iter()
            .any(|(name, selected, _)| name.starts_with("Code mode") && *selected),
        "the picker shows the model the chat asks: {:?}",
        super::settings::harness_catalogs::options(&world, "models")
    );
    super::settings::harness_catalogs::pick_model(&mut world, "GPT-5.5");

    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "model": "openai/gpt-5.5"})]
    );
}

#[test]
fn the_picker_of_a_chat_on_a_model_its_catalog_does_not_list_shows_that_model_and_not_the_harness_default()
 {
    let mut sigma = built_in_harnesses()[0].clone();
    sigma.id = "sigma".into();
    sigma.name = "Sigma".into();
    sigma.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![sigma]);
    let models = vec![attn_protocol::HarnessModel {
        provider: "claude".into(),
        family: Some("opus".into()),
        ..super::settings::harness_catalogs::model(
            "sigma",
            "claude/opus",
            "Opus",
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
    let mut world = start(daemon);
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows(),
            json!({"status": "idle", "approvals": [], "model": {"provider": "claude", "model": "default", "effort": "high"}}),
        ),
    );

    press_chord(&mut world, "mod+shift+m");
    let options = super::settings::harness_catalogs::options(&world, "models");
    assert!(
        options
            .iter()
            .any(|(name, selected, _)| name.starts_with("default") && *selected)
            && !options
                .iter()
                .any(|(name, _, _)| name.starts_with("Sigma default")),
        "the picker shows the model the chat runs on as its pick, and offers no harness default: {options:?}"
    );
}

#[test]
fn an_effort_picked_alone_keeps_the_model_the_chat_runs_on() {
    let mut sigma = built_in_harnesses()[0].clone();
    sigma.id = "sigma".into();
    sigma.name = "Sigma".into();
    sigma.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![sigma]);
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
    daemon.on("chat_model", |_| talked());
    let mut world = start(daemon);
    emit(
        &mut world,
        1,
        true,
        timeline(
            rows(),
            json!({"status": "idle", "approvals": [], "model": {"provider": "openai", "model": "gpt-5.5", "effort": "low"}}),
        ),
    );

    press_chord(&mut world, "mod+shift+m");
    super::settings::harness_catalogs::pick_effort(&mut world, "high");

    assert_eq!(
        sent(&world, "chat_model"),
        [json!({"cmd": "chat_model", "session_id": SESSION, "model": "", "effort": "high"})]
    );
}

#[test]
fn a_chat_on_a_model_its_catalog_does_not_list_names_its_own_provider() {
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
}

#[test]
fn the_chat_s_model_picker_walks_providers_searches_them_all_and_gives_the_keyboard_back() {
    use super::settings::harness_catalogs::{model, options, picker_open};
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
    world.gesture(|app| app.type_text("opus"));
    press(&mut world, Key::Enter);
    assert!(!picker_open(&world));
    let picked: Vec<Value> = (world.daemon.sent_of("chat_model").iter())
        .map(|sent| sent["model"].clone())
        .collect();
    assert_eq!(picked, [json!("claude/opus")]);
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
}

#[test]
fn the_model_chord_after_an_answered_call_opens_the_picker_with_the_keyboard_in_its_filter() {
    let mut sigma = built_in_harnesses()[0].clone();
    sigma.id = "sigma".into();
    sigma.name = "Sigma".into();
    sigma.options.discovery = true;
    let daemon = Daemon::scripted().harnesses(vec![sigma]);
    daemon.on("harness_models", |_| {
        message(attn_protocol::HarnessModelsResultMessage::new())
    });
    daemon.on("chat_approve", |_| accepted());
    let mut world = opened(daemon);
    world.gesture(|app| app.type_text("half a thought"));
    world.settle();
    change(
        &mut world,
        2,
        json!([
            ["s", ["state", "status"], "waiting"],
            ["s", ["state", "approvals"], [{"approval": "ap1", "name": "bash", "subject": "cargo test"}]]
        ]),
    );
    press(&mut world, Key::Escape);
    press(&mut world, Key::Enter);
    change(
        &mut world,
        3,
        json!([
            ["s", ["state", "status"], "idle"],
            ["s", ["state", "approvals"], []]
        ]),
    );

    press_chord(&mut world, "mod+shift+m");
    assert_eq!(
        focused(&world).as_deref(),
        Some("settings.route-picker.filter")
    );
}
