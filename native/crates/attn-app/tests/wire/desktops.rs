use crate::wire::mac;
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    Desktop, DesktopPane, InitialStateMessage, LaunchStep, Profile,
    ProfileArrangementChangedMessage, ProfileID, Session, SessionLaunch, SessionRegisteredMessage,
    SessionStateChangedMessage, SettingsUpdatedMessage, SpawnResultMessage,
};
use attn_testkit::tree::{below, pane, row, tile};
use attn_testkit::{Daemon, Request, Target, World, key_event};
use serde_json::{Value, json};

/// Wide enough for two tiles at the narrowest width, and too narrow for three.
pub(super) const TWO_FIT: (f32, f32) = (1600.0, 900.0);

fn agent(desktop: &str, id: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: desktop.into(),
        pane_id: id.into(),
        runtime_id: attn_protocol::TerminalID::new(format!("r-{id}")),
        session_id: attn_protocol::SessionID::new(format!("s-{id}")),
        title: format!("Agent {id}"),
        kind: attn_protocol::LayoutPaneKind::Agent,
    }
}

fn session(id: &str) -> Session {
    Session {
        id: attn_protocol::SessionID::new(format!("s-{id}")),
        label: format!("Agent {id}"),
        directory: format!("/work/{id}").into(),
        profile_id: ProfileID::new("work"),
        state: attn_protocol::SessionState::Idle,
        ..Session::default()
    }
}

/// A desktop on `slot` whose tree is `tree`, with an agent pane for each pane leaf.
fn desktop(slot: u32, active: &str, tree: Option<Value>) -> Desktop {
    let id = format!("work/desktop_{slot}");
    let panes = tree
        .as_ref()
        .map(|t| pane_ids(t).iter().map(|p| agent(&id, p)).collect())
        .unwrap_or_default();
    Desktop {
        id: id.clone(),
        profile_id: ProfileID::new("work"),
        name: format!("Desktop {slot}"),
        shortcut_slot: Some(slot as i64),
        order_key: format!("{slot}"),
        tree_json: tree.map(|t| t.to_string()).unwrap_or_default(),
        active_pane_id: active.into(),
        panes,
        revision: 1,
        ..Desktop::default()
    }
}

fn pane_ids(tree: &Value) -> Vec<String> {
    match tree["type"].as_str() {
        Some("pane") => vec![tree["pane_id"].as_str().unwrap().to_owned()],
        Some("split") => tree["children"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(pane_ids)
            .collect(),
        _ => vec![],
    }
}

fn profile(current: &str) -> Profile {
    Profile {
        id: ProfileID::new("work"),
        name: "Work".into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

fn daemon(desktops: Vec<Desktop>) -> Daemon {
    Daemon::scripted().state(initial(desktops))
}

pub(super) fn initial(desktops: Vec<Desktop>) -> InitialStateMessage {
    let sessions = desktops
        .iter()
        .flat_map(|d| d.panes.iter())
        .map(|p| session(&p.pane_id))
        .collect();
    InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile(&desktops[0].id)]),
        desktops: Some(desktops),
        sessions: Some(sessions),
        ..InitialStateMessage::new()
    }
}

fn start(desktops: Vec<Desktop>) -> World {
    let mut world = World::start_sized(daemon(desktops), TWO_FIT);
    world.open_desktop();
    world
}

/// The daemon tells the app the profile's desktops and its current desktop.
fn arrange(world: &mut World, current: &str, desktops: Vec<Desktop>) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(current),
        desktops,
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

fn press(world: &mut World, action: Action) {
    let ev = match Keymap::from_setting(None, attn_testkit::platform()).binding(&action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{} has no single chord: {other:?}", action.id()),
    };
    world.gesture(|app| app.key(ev));
}

fn shows(world: &World, title: &str) -> bool {
    world
        .screen()
        .find(Target::role("group").name(title))
        .is_some()
}

fn width(world: &World, leaf: &str) -> f32 {
    world
        .runtime()
        .presented(&format!("tile.{leaf}"))
        .unwrap_or_else(|| panic!("{leaf} is drawn"))
        .0[2]
}

/// Each command `cmd` the app sent, without its request id.
/// What the app sent for `cmd` after `start` opened the current desktop from home.
pub(super) fn sent(world: &World, cmd: &str) -> Vec<Value> {
    let opening = usize::from(cmd == "desktop_set_current");
    world
        .daemon
        .sent_of(cmd)
        .into_iter()
        .skip(opening)
        .map(|mut r: Request| {
            r.as_object_mut().unwrap().remove("request_id");
            r.as_object_mut().unwrap().remove("cmd");
            r
        })
        .collect()
}

/// The answer to a command the daemon did.
fn done(r: &Request) -> Value {
    serde_json::json!({
        "event": "profile_action_result",
        "request_id": r["request_id"],
        "action": r["cmd"],
        "success": true,
    })
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap()
}

fn keyboard(world: &mut World) -> Value {
    world
        .automate("state", serde_json::json!({"of": "window"}))
        .unwrap()["keyboard"]["pane"]
        .clone()
}

fn notice(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name)
}

#[test]
fn the_screen_shows_the_columns_that_fit_around_the_active_tile_with_stacks_in_their_column() {
    let tree = row([below(pane("a"), pane("b")), pane("c"), pane("d")]);
    let mut world = start(vec![desktop(1, "a", Some(tree.clone()))]);

    assert!(shows(&world, "Agent a") && shows(&world, "Agent b") && shows(&world, "Agent c"));
    assert!(
        !shows(&world, "Agent d"),
        "the fourth column waits off screen"
    );
    let a = world.runtime().presented("tile.a").unwrap().0;
    let b = world.runtime().presented("tile.b").unwrap().0;
    assert_eq!(a[0], b[0], "b stacks below a in its column");
    assert!(b[1] > a[1]);

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "d", Some(tree))],
    );
    assert!(
        shows(&world, "Agent d"),
        "the screen slides to the active tile"
    );
    assert!(!shows(&world, "Agent a"));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_digit_goes_to_its_desktop_creates_a_missing_one_and_goes_back_from_the_current_one() {
    let mut world = start(vec![
        desktop(1, "a", Some(pane("a"))),
        desktop(2, "b", Some(pane("b"))),
    ]);

    press(&mut world, Action::DesktopSelect2);
    assert_eq!(
        sent(&world, "desktop_set_current"),
        [json(
            r#"{"profile_id":"work","desktop_id":"work/desktop_2"}"#
        )]
    );
    arrange(
        &mut world,
        "work/desktop_2",
        vec![
            desktop(1, "a", Some(pane("a"))),
            desktop(2, "b", Some(pane("b"))),
        ],
    );
    assert!(shows(&world, "Agent b"));

    press(&mut world, Action::DesktopSelect2);
    assert_eq!(
        sent(&world, "desktop_set_current")[1]["desktop_id"],
        "work/desktop_1",
        "the current desktop's digit goes back"
    );

    world
        .daemon
        .answer_in_turn("desktop_create", [attn_testkit::Answer::Hold]);
    press(&mut world, Action::DesktopSelect4);
    press(&mut world, Action::DesktopSelect4);
    assert_eq!(
        sent(&world, "desktop_create"),
        [json(r#"{"profile_id":"work","shortcut_slot":4}"#)],
        "a second press while the desktop is being made asks for nothing more"
    );
    let create = world.daemon.sent_of("desktop_create")[0].clone();
    world.daemon.reply_to(&create, done(&create));
    world.settle();
    assert_eq!(
        sent(&world, "desktop_set_current").len(),
        2,
        "the daemon makes the new desktop current"
    );
    assert_eq!(notice(&world), None);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn arrows_show_the_neighbouring_tile_and_leave_the_desktop_past_the_row_end() {
    let tree = row([pane("a"), below(pane("b"), pane("c")), pane("d")]);
    let mut world = start(vec![
        desktop(1, "c", Some(tree.clone())),
        desktop(2, "x", Some(pane("x"))),
    ]);

    press(&mut world, Action::TerminalFocusUp);
    press(&mut world, Action::TerminalFocusLeft);
    press(&mut world, Action::TerminalFocusRight);
    let shown: Vec<_> = sent(&world, "desktop_show_leaf")
        .iter()
        .map(|r| r["leaf_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(shown, ["b", "a", "d"]);

    arrange(
        &mut world,
        "work/desktop_1",
        vec![
            desktop(1, "d", Some(tree)),
            desktop(2, "x", Some(pane("x"))),
        ],
    );
    press(&mut world, Action::TerminalFocusRight);
    assert_eq!(
        sent(&world, "desktop_set_current"),
        [json(
            r#"{"profile_id":"work","desktop_id":"work/desktop_2"}"#
        )]
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_row_keys_walk_off_an_empty_desktop_while_its_launcher_holds_the_keyboard() {
    let desktops = || {
        vec![
            desktop(1, "b", Some(row([pane("a"), pane("b")]))),
            desktop(2, "", None),
            desktop(3, "", None),
        ]
    };
    let mut world = start(desktops());
    press(&mut world, Action::TerminalFocusRight);
    arrange(&mut world, "work/desktop_2", desktops());
    let launcher = world.screen().find(Target::key("launcher.path.field"));
    assert!(launcher.is_some_and(|n| n.is("focused")));

    let mut walked = Vec::new();
    for action in [
        Action::TerminalFocusRight,
        Action::TerminalFocusLeft,
        Action::TerminalFocusUp,
        Action::TerminalFocusDown,
    ] {
        press(&mut world, action);
        walked.extend(
            sent(&world, "desktop_set_current")
                .iter()
                .skip(1 + walked.len())
                .map(|r| r["desktop_id"].as_str().unwrap().to_owned()),
        );
        arrange(&mut world, "work/desktop_2", desktops());
    }
    assert_eq!(
        walked,
        [
            "work/desktop_3",
            "work/desktop_1",
            "work/desktop_1",
            "work/desktop_3"
        ]
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_arrow_gives_the_keyboard_to_the_tile_it_shows_before_the_daemon_answers() {
    let tree = row([pane("a"), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    world.gesture(|app| app.click(Target::role("group").name("Agent a")));

    press(&mut world, Action::TerminalFocusRight);
    world.gesture(|app| app.type_text("x"));
    let typed: Vec<_> = world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|r| r["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(typed, ["r-b"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn what_is_typed_while_a_desktop_switch_waits_for_the_daemon_reaches_the_desktop_it_goes_to() {
    let desktops = || {
        vec![
            desktop(1, "a", Some(pane("a"))),
            desktop(2, "b", Some(pane("b"))),
        ]
    };
    let mut world = start(desktops());
    world.gesture(|app| app.click(Target::role("group").name("Agent a")));

    press(&mut world, Action::DesktopSelect2);
    world.gesture(|app| app.type_text("x"));
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            state: attn_protocol::SessionState::Working,
            ..session("a")
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    world.gesture(|app| app.type_text("y"));
    arrange(&mut world, "work/desktop_2", desktops());

    assert_eq!(typed_into(&world, "r-a"), "");
    assert_eq!(typed_into(&world, "r-b"), "xy");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn what_was_typed_for_a_desktop_another_window_switched_away_from_never_reaches_it() {
    let desktops = || {
        vec![
            desktop(1, "a", Some(pane("a"))),
            desktop(2, "b", Some(pane("b"))),
            desktop(3, "c", Some(pane("c"))),
        ]
    };
    let mut world = start(desktops());
    world.gesture(|app| app.click(Target::role("group").name("Agent a")));

    press(&mut world, Action::DesktopSelect2);
    world.gesture(|app| app.type_text("x"));
    arrange(&mut world, "work/desktop_3", desktops());
    assert_eq!(
        notice(&world).as_deref(),
        Some("Input typed while switching could not be delivered: the desktop changed")
    );
    world.gesture(|app| app.type_text("y"));
    arrange(&mut world, "work/desktop_2", desktops());

    assert_eq!(typed_into(&world, "r-c"), "y");
    assert_eq!(typed_into(&world, "r-b"), "");
    assert_eq!(typed_into(&world, "r-a"), "");
}

#[test]
fn a_desktop_switch_the_daemon_refuses_gives_the_keyboard_back_to_the_desktop_shown() {
    let mut world = start(vec![
        desktop(1, "a", Some(pane("a"))),
        desktop(2, "b", Some(pane("b"))),
    ]);
    world.gesture(|app| app.click(Target::role("group").name("Agent a")));

    press(&mut world, Action::DesktopSelect2);
    world.gesture(|app| app.type_text("q"));
    let switch = world.daemon.sent_of("desktop_set_current").pop().unwrap();
    world.daemon.reply_to(
        &switch,
        json!({
            "event": "profile_action_result",
            "request_id": switch["request_id"],
            "action": "desktop_set_current",
            "success": false,
            "error": "the desktop is gone",
        }),
    );
    world.settle();
    world.gesture(|app| app.type_text("z"));

    assert_eq!(typed_into(&world, "r-b"), "");
    assert_eq!(typed_into(&world, "r-a"), "z");
    assert_eq!(
        notice(&world).as_deref(),
        Some("Input typed while switching could not be delivered: the desktop is gone")
    );
}

#[test]
fn what_was_typed_for_a_desktop_left_before_it_showed_is_dropped_with_a_notice() {
    let desktops = || {
        vec![
            desktop(1, "a", Some(pane("a"))),
            desktop(2, "b", Some(pane("b"))),
            desktop(3, "c", Some(pane("c"))),
        ]
    };
    let mut world = start(desktops());
    world.gesture(|app| app.click(Target::role("group").name("Agent a")));

    press(&mut world, Action::DesktopSelect2);
    world.gesture(|app| app.type_text("x"));
    press(&mut world, Action::DesktopSelect3);
    arrange(&mut world, "work/desktop_3", desktops());
    world.gesture(|app| app.type_text("z"));

    assert_eq!(typed_into(&world, "r-b"), "");
    assert_eq!(typed_into(&world, "r-c"), "z");
    assert_eq!(
        notice(&world).as_deref(),
        Some(
            "Input typed while switching could not be delivered: the keyboard moved on before its desktop showed"
        )
    );
}

#[test]
fn opening_an_agent_popped_out_on_another_desktop_keeps_the_main_keyboard_on_the_agent_it_shows() {
    let desktops = || {
        vec![
            desktop(1, "a", Some(pane("a"))),
            desktop(2, "c", Some(row([pane("c"), popped(pane("b"), OUT)]))),
        ]
    };
    let mut world = start(desktops());
    world.gesture(|app| app.click(Target::role("group").name("Agent a")));

    world.gesture(|app| app.click(Target::key("sidebar.session.s-b")));
    let mut shown = desktops();
    shown[1].active_pane_id = "b".into();
    arrange(&mut world, "work/desktop_1", shown);
    world.gesture(|app| app.type_text("q"));
    let returned = vec![
        desktop(1, "a", Some(pane("a"))),
        desktop(2, "b", Some(row([pane("c"), pane("b")]))),
    ];
    arrange(&mut world, "work/desktop_2", returned);

    assert_eq!(typed_into(&world, "r-a"), "q");
    assert_eq!(typed_into(&world, "r-b"), "");
}

/// The tiles that ring because they arrived on screen.
pub(crate) fn ringing(world: &World) -> Vec<String> {
    world
        .runtime()
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| {
            let key = e.key?;
            let (leaf, _) = key.strip_prefix("tile.")?.split_once(".arrival.")?;
            Some(leaf.to_owned())
        })
        .collect()
}

#[test]
fn send_moves_the_active_tile_to_a_desktop_and_follows_it_only_when_asked() {
    let tree = row([pane("a"), pane("b")]);
    let mut world = start(vec![desktop(1, "b", Some(tree))]);
    world.daemon.on("desktop_move_leaf", done);

    press(&mut world, Action::DesktopSendStay3);
    press(&mut world, Action::DesktopSend3);
    press(&mut world, Action::DesktopSend1);
    let moved =
        json(r#"{"source_desktop_id":"work/desktop_1","target_shortcut_slot":3,"leaf_id":"b"}"#);
    assert_eq!(sent(&world, "desktop_move_leaf"), [moved.clone(), moved]);
    assert_eq!(
        sent(&world, "desktop_set_current"),
        [json(
            r#"{"profile_id":"work","desktop_id":"work/desktop_3"}"#
        )],
        "only send follows, and the current desktop's own digit sends nothing"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn split_opens_a_shell_beside_or_below_the_active_terminal_in_its_folder() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);

    press(&mut world, Action::TerminalSplitVertical);
    press(&mut world, Action::TerminalSplitHorizontal);
    let spawned = sent(&world, "spawn_session");
    assert_eq!(spawned.len(), 2);
    for (spawn, direction) in spawned.iter().zip(["vertical", "horizontal"]) {
        assert_eq!(spawn["agent"], "shell");
        assert_eq!(spawn["cwd"], "/work/a");
        assert_eq!(spawn["spawned_from"], "s-a");
        assert_eq!(
            spawn["placement"],
            json(&format!(
                r#"{{"desktop_id":"work/desktop_1","anchor_pane_id":"a","direction":"{direction}"}}"#
            ))
        );
    }
    let desktop_traffic: Vec<_> = world
        .daemon
        .sent()
        .iter()
        .filter_map(|r| r["cmd"].as_str().map(str::to_owned))
        .filter(|cmd| cmd.starts_with("desktop_"))
        .collect();
    assert_eq!(
        desktop_traffic,
        ["desktop_set_current"],
        "the split is placed by its spawn alone"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_split_the_daemon_refuses_by_command_shows_its_reason_once() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    world.daemon.on("spawn_session", |_| {
        json(
            r#"{"event":"command_error","cmd":"spawn_session","success":false,"error":"the daemon is recovering"}"#,
        )
    });

    press(&mut world, Action::TerminalSplitVertical);
    world.settle();
    assert_eq!(notice(&world).as_deref(), Some("the daemon is recovering"));

    world.advance(Duration::from_secs(6));
    world.daemon.disconnect();
    world.settle();
    assert_eq!(
        notice(&world),
        None,
        "the refused split waits for nothing more"
    );
}

#[test]
fn a_split_whose_launch_fails_on_its_tile_says_why_there_alone() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    press(&mut world, Action::TerminalSplitVertical);
    let request = world.daemon.sent_of("spawn_session")[0].clone();
    let id = attn_protocol::SessionID::new(request["id"].as_str().unwrap());
    let mut placed = desktop(1, "n", Some(row([pane("a"), pane("n")])));
    placed.panes[1].session_id = id.clone();
    arrange(&mut world, "work/desktop_1", vec![placed]);
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            id: id.clone(),
            agent: "shell".into(),
            state: attn_protocol::SessionState::Launching,
            launch: Some(SessionLaunch {
                steps: vec![LaunchStep {
                    kind: attn_protocol::LaunchStepKind::Terminal,
                    label: "Start shell".into(),
                    state: attn_protocol::LaunchStepState::Failed,
                    error: Some("no such directory: /work/a".into()),
                    ..LaunchStep::default()
                }],
                ..SessionLaunch::default()
            }),
            ..session("n")
        },
        ..SessionStateChangedMessage::new()
    });
    world.daemon.reply_to(
        &request,
        SpawnResultMessage {
            id: id.clone(),
            success: false,
            error: Some("no such directory: /work/a".into()),
            ..SpawnResultMessage::new()
        },
    );
    world.settle();

    assert!(
        world
            .runtime()
            .elements()
            .iter()
            .any(|e| e.key.as_deref() == Some(&format!("launch.{id}.failed"))),
        "the tile shows the failure"
    );
    assert_eq!(notice(&world), None);
}

/// The shell session `id` while `launch` has yet to start its terminal, or once it has.
fn shell_session(id: &str, launch: Option<SessionLaunch>) -> Session {
    Session {
        id: attn_protocol::SessionID::new(id),
        agent: "shell".into(),
        state: if launch.is_some() {
            attn_protocol::SessionState::Launching
        } else {
            attn_protocol::SessionState::Idle
        },
        launch,
        ..session("n")
    }
}

fn starting_shell(state: &str) -> SessionLaunch {
    SessionLaunch {
        steps: vec![LaunchStep {
            kind: attn_protocol::LaunchStepKind::Terminal,
            label: "Start shell".into(),
            state: attn_protocol::LaunchStepState::from_wire(state),
            error: (state == "failed").then(|| "no such directory: /work/a".into()),
            ..LaunchStep::default()
        }],
        ..SessionLaunch::default()
    }
}

/// Splits the tile a, and places the split's shell as the daemon announces it: its session first,
/// still starting, then the pane n beside a, which takes the keyboard. The id of the session.
fn split_while_its_shell_starts(world: &mut World) -> String {
    press(world, Action::TerminalSplitVertical);
    let id = sent(world, "spawn_session")[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    world.daemon.emit(SessionRegisteredMessage {
        session: shell_session(&id, Some(starting_shell("running"))),
        ..SessionRegisteredMessage::new()
    });
    let mut placed = desktop(1, "n", Some(row([pane("a"), pane("n")])));
    placed.panes[1].session_id = attn_protocol::SessionID::new(id.clone());
    arrange(world, "work/desktop_1", vec![placed]);
    id
}

fn launch_becomes(world: &mut World, id: &str, launch: Option<SessionLaunch>) {
    world.daemon.emit(SessionStateChangedMessage {
        session: shell_session(id, launch),
        ..SessionStateChangedMessage::new()
    });
    world.settle();
}

fn typed_into(world: &World, runtime: &str) -> String {
    world
        .daemon
        .sent_of("pty_input")
        .iter()
        .filter(|r| r["id"] == runtime)
        .map(|r| r["data"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn keys_typed_into_a_split_while_its_shell_starts_reach_the_shell_once_it_runs() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    let id = split_while_its_shell_starts(&mut world);

    world.gesture(|app| app.type_text("ls"));
    assert!(
        world.daemon.sent_of("pty_input").is_empty(),
        "nothing reaches a terminal that has not started"
    );

    launch_becomes(&mut world, &id, None);
    assert_eq!(typed_into(&world, "r-n"), "ls");
    assert_eq!(typed_into(&world, "r-a"), "");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

/// The desktops once the split's pane n holds session `id`, with a second desktop to switch to.
fn split_beside_a_second(id: &str) -> Vec<Desktop> {
    let mut first = desktop(1, "n", Some(row([pane("a"), pane("n")])));
    first.panes[1].session_id = attn_protocol::SessionID::new(id);
    vec![first, desktop(2, "b", Some(pane("b")))]
}

fn switch_desktop(world: &mut World, slot: u32, id: &str) {
    press(
        world,
        if slot == 1 {
            Action::DesktopSelect1
        } else {
            Action::DesktopSelect2
        },
    );
    arrange(
        world,
        &format!("work/desktop_{slot}"),
        split_beside_a_second(id),
    );
}

fn requests_for(world: &World, cmd: &str, runtime: &str) -> usize {
    world
        .daemon
        .sent_of(cmd)
        .iter()
        .filter(|r| r["id"] == runtime)
        .count()
}

#[test]
fn keys_typed_into_a_tile_whose_shell_starts_while_its_desktop_is_hidden_reach_it_once_it_shows() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    let id = split_while_its_shell_starts(&mut world);
    world.gesture(|app| app.type_text("ls"));

    switch_desktop(&mut world, 2, &id);
    launch_becomes(&mut world, &id, None);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
    assert_eq!(
        (
            requests_for(&world, "attach_session", "r-n"),
            requests_for(&world, "pty_resize", "r-n"),
            typed_into(&world, "r-n"),
        ),
        (0, 0, String::new()),
        "a hidden desktop's terminal neither attaches, claims a size nor takes keys"
    );

    switch_desktop(&mut world, 1, &id);
    world.gesture(|app| app.type_text("pwd"));
    assert_eq!(typed_into(&world, "r-n"), "lspwd");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn keys_typed_into_a_tile_whose_shell_fails_to_start_while_its_desktop_is_hidden_are_dropped() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    let id = split_while_its_shell_starts(&mut world);
    world.gesture(|app| app.type_text("ls"));

    switch_desktop(&mut world, 2, &id);
    launch_becomes(&mut world, &id, Some(starting_shell("failed")));
    launch_becomes(&mut world, &id, Some(starting_shell("running")));
    launch_becomes(&mut world, &id, None);
    switch_desktop(&mut world, 1, &id);
    world.gesture(|app| app.type_text("pwd"));

    assert_eq!(typed_into(&world, "r-n"), "pwd");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn keys_typed_into_a_starting_tile_reach_its_shell_once_in_the_window_it_pops_out_to() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    let id = split_while_its_shell_starts(&mut world);
    world.gesture(|app| app.type_text("ls"));
    let placed = |window: Option<Value>| {
        let mut n = pane("n");
        if let Some(window) = window {
            n["window"] = window;
        }
        let mut d = desktop(1, "n", Some(row([pane("a"), n])));
        d.panes[1].session_id = attn_protocol::SessionID::new(id.clone());
        vec![d]
    };

    let frame = json!({"x": 600.0, "y": 20.0, "width": 500.0, "height": 400.0});
    arrange(&mut world, "work/desktop_1", placed(Some(frame)));
    launch_becomes(&mut world, &id, None);
    let out = world.tile_windows().remove(0).key;
    world.tile_gesture(&out, |app| app.type_text("pwd"));
    arrange(&mut world, "work/desktop_1", placed(None));
    world.gesture(|app| app.type_text("cd"));

    assert_eq!(typed_into(&world, "r-n"), "lspwdcd");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn zoom_widens_the_active_tile_and_focus_shows_it_alone_each_until_pressed_again() {
    let tree = row([pane("a"), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    let even = width(&world, "a");
    assert!((even - width(&world, "b")).abs() < 1.0);

    press(&mut world, Action::TerminalToggleZoom);
    assert!(width(&world, "a") > 2.0 * width(&world, "b"));
    press(&mut world, Action::TerminalToggleZoom);
    assert!((width(&world, "a") - even).abs() < 1.0);

    press(&mut world, Action::TerminalToggleMaximize);
    assert!(shows(&world, "Agent a") && !shows(&world, "Agent b"));
    press(&mut world, Action::TerminalToggleMaximize);
    assert!(shows(&world, "Agent b"));
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_is_at_rest(),
        "the resized terminals told the daemon and rest"
    );
}

/// How strongly the veil over `leaf`'s body dims it.
fn veil(world: &World, leaf: &str) -> f32 {
    let (_, opacity) = world
        .runtime()
        .presented(&format!("tile.{leaf}.veil"))
        .unwrap_or_else(|| panic!("{leaf} has a veil"));
    (opacity * 100.0).round() / 100.0
}

fn marked_by(world: &World, mark: &str) -> Vec<String> {
    let mut leaves: Vec<String> = world
        .runtime()
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| {
            let key = e.key?;
            let leaf = key.strip_prefix("tile.")?.strip_suffix(mark)?;
            Some(leaf.to_owned())
        })
        .collect();
    leaves.sort();
    leaves
}

#[test]
fn escape_leaves_focus_before_the_terminal_hears_it() {
    let tree = row([pane("a"), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    press(&mut world, Action::TerminalToggleMaximize);

    world.gesture(|app| app.press("escape"));
    assert!(shows(&world, "Agent b"));
    assert!(world.daemon.sent_of("pty_input").is_empty());

    world.gesture(|app| app.press("escape"));
    assert_eq!(
        world.daemon.sent_of("pty_input").len(),
        1,
        "out of focus, Escape types"
    );
}

#[test]
fn a_focused_tile_stays_alone_when_the_daemon_moves_on_and_gives_way_to_a_pick_of_another() {
    let tree = row([pane("a"), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree.clone()))]);
    press(&mut world, Action::TerminalToggleMaximize);
    assert!(!shows(&world, "Agent b"));

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "b", Some(tree.clone()))],
    );
    assert!(shows(&world, "Agent a") && !shows(&world, "Agent b"));

    press(&mut world, Action::UiActionMenu);
    world.gesture(|app| app.click(Target::key("palette.row.agent:s-a")));
    assert!(
        !shows(&world, "Agent b"),
        "picking the focused tile keeps it alone"
    );

    press(&mut world, Action::UiActionMenu);
    world.gesture(|app| app.click(Target::key("palette.row.agent:s-b")));
    assert!(shows(&world, "Agent a") && shows(&world, "Agent b"));
}

#[test]
fn showing_an_agent_alone_from_the_open_agent_list_closes_it_and_gives_the_agent_the_keyboard() {
    let tree = row([pane("a"), pane("b")]);
    let desktops = vec![desktop(1, "a", Some(tree))];
    let mut world = World::start_sized(
        Daemon::scripted().state(super::queue::queue(InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![profile(&desktops[0].id)]),
            sessions: Some(vec![session("a"), session("b")]),
            desktops: Some(desktops),
            ..InitialStateMessage::new()
        })),
        TWO_FIT,
    );
    world.gesture(|app| {
        app.update(|state, tx| {
            let open = Action::OpenAgent {
                session: attn_protocol::SessionID::new("s-a"),
            };
            attn_app::dispatch(state, open, tx);
        })
    });
    press(&mut world, Action::SidebarAgentList);
    world.gesture(|app| app.type_text("b"));
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Down,
            mods: rune::Mods::default(),
        })
    });
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("sidebar.queue"),
        "the agent list holds the keyboard"
    );

    press(&mut world, Action::TerminalToggleMaximize);
    assert!(!sidebar_shows(&world));
    world.gesture(|app| app.type_text("x"));
    let typed: Vec<_> = world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|r| r["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(typed, ["r-a"], "typing reaches the agent shown alone");

    press(&mut world, Action::SidebarAgentList);
    assert!(
        world
            .screen()
            .find(Target::key("palette.row.agent:s-b"))
            .is_some(),
        "with the sidebar hidden, the agent-list key opens the Agents palette"
    );
    world.gesture(|app| app.press("escape"));
    assert!(world.screen().find(Target::key("palette.field")).is_none());

    world.gesture(|app| app.press("escape"));
    assert!(sidebar_shows(&world));
    assert!(
        world
            .screen()
            .find(Target::key("queue.filter.field"))
            .is_none(),
        "the agent list came back closed"
    );
    press(&mut world, Action::SidebarAgentList);
    assert_eq!(
        world
            .screen()
            .find(Target::key("queue.filter.field"))
            .and_then(|n| n.value),
        Some(String::new()),
        "with its filter empty"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

fn sidebar_shows(world: &World) -> bool {
    world.screen().find(Target::key("sidebar")).is_some()
}

#[test]
fn close_in_focus_closes_the_tile_shown_alone_when_the_daemon_moved_on() {
    let tree = row([pane("a"), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree.clone()))]);
    press(&mut world, Action::TerminalToggleMaximize);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "b", Some(tree))],
    );
    assert!(shows(&world, "Agent a") && !shows(&world, "Agent b"));

    press(&mut world, Action::TerminalClose);
    let closed: Vec<_> = sent(&world, "desktop_close_tile")
        .into_iter()
        .map(|r| r["tile_id"].clone())
        .collect();
    assert_eq!(closed, ["a"], "the hidden tile b is left running");
    assert!(world.runtime_is_at_rest());
}

fn key_label(action: Action) -> String {
    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    keymap.label(keymap.binding(&action).expect("the action has a key"))
}

#[test]
fn history_walks_back_and_forward_through_the_tiles_this_window_showed() {
    let first = || desktop(1, "a", Some(row([pane("a"), pane("b")])));
    let second = || desktop(2, "c", Some(pane("c")));
    let mut world = start(vec![first(), second()]);
    let mut b_active = first();
    b_active.active_pane_id = "b".into();
    arrange(
        &mut world,
        "work/desktop_1",
        vec![b_active.clone(), second()],
    );
    arrange(
        &mut world,
        "work/desktop_2",
        vec![b_active.clone(), second()],
    );

    press(&mut world, Action::SessionHistoryBack);
    arrange(&mut world, "work/desktop_1", vec![b_active, second()]);
    press(&mut world, Action::SessionHistoryBack);
    press(&mut world, Action::SessionHistoryForward);
    let shown: Vec<_> = sent(&world, "desktop_show_leaf")
        .iter()
        .map(|r| {
            format!(
                "{}:{}",
                r["desktop_id"].as_str().unwrap(),
                r["leaf_id"].as_str().unwrap()
            )
        })
        .collect();
    assert_eq!(
        shown,
        ["work/desktop_1:b", "work/desktop_1:a", "work/desktop_1:b"]
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn history_keeps_its_place_when_a_tile_it_passed_closes() {
    let with =
        |ids: &[&str], active: &str| desktop(1, active, Some(row(ids.iter().map(|id| pane(id)))));
    let mut world = start(vec![with(&["a", "b", "c"], "a")]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![with(&["a", "b", "c"], "b")],
    );
    arrange(
        &mut world,
        "work/desktop_1",
        vec![with(&["a", "b", "c"], "c")],
    );
    press(&mut world, Action::SessionHistoryBack);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![with(&["a", "b", "c"], "b")],
    );
    arrange(&mut world, "work/desktop_1", vec![with(&["b", "c"], "b")]);

    press(&mut world, Action::SessionHistoryForward);
    let shown: Vec<_> = sent(&world, "desktop_show_leaf")
        .iter()
        .map(|r| r["leaf_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        shown,
        ["b", "c"],
        "forward from b still reaches c after a closed"
    );
}

fn off_screen(world: &World, leaf: &str) -> Option<attn_testkit::Node> {
    world
        .screen()
        .find(Target::key(format!("shelf.entry.{leaf}")))
        .filter(|n| {
            let said = n.value.as_deref().unwrap_or_default();
            !said.starts_with("current") && !said.starts_with("on screen")
        })
}

fn click(world: &mut World, key: &str) {
    let key = key.to_owned();
    world.gesture(|app| app.click(Target::key(key)));
}

fn four_in_a_row(active: &str) -> Desktop {
    desktop(
        1,
        active,
        Some(row([pane("a"), pane("b"), pane("c"), pane("d")])),
    )
}

fn document(id: &str, owner: &str) -> Value {
    let mut doc = tile(id, "markdown");
    doc["tile_session_id"] = format!("s-{owner}").into();
    doc["tile_params"] = format!("{{\"path\":\"/work/{id}.md\"}}").into();
    doc
}

#[test]
fn a_document_arriving_beside_its_agent_on_screen_shows_and_the_screen_goes_back_when_it_closes() {
    let mut world = start(vec![four_in_a_row("a")]);
    arrange(&mut world, "work/desktop_1", vec![four_in_a_row("b")]);
    assert_eq!(shown(&world), ["a", "b"]);

    let arrived = row([
        pane("a"),
        pane("b"),
        document("doc", "b"),
        pane("c"),
        pane("d"),
    ]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "b", Some(arrived))],
    );
    assert_eq!(shown(&world), ["b"], "the screen slides to show it");
    assert!(shows(&world, "doc.md"));
    assert_eq!(
        off_screen(&world, "a").unwrap().value.as_deref(),
        Some("arrived")
    );

    arrange(&mut world, "work/desktop_1", vec![four_in_a_row("b")]);
    assert_eq!(
        shown(&world),
        ["a", "b"],
        "the screen goes back once it closes"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

fn with_narrowest(mut desktop: Desktop, cols: Option<i64>) -> Desktop {
    desktop.narrowest_cols = cols;
    desktop
}

fn second_row() -> Desktop {
    desktop(
        2,
        "e",
        Some(row([pane("e"), pane("f"), pane("g"), pane("h")])),
    )
}

fn tiles_shown(world: &World) -> usize {
    ["a", "b", "c", "d", "e", "f", "g", "h"]
        .into_iter()
        .filter(|id| shows(world, &format!("Agent {id}")))
        .count()
}

#[test]
fn fewer_tiles_and_the_palette_change_a_desktops_own_width_and_one_without_follows_the_home() {
    let desktops = vec![with_narrowest(four_in_a_row("a"), Some(66)), second_row()];
    let mut world = World::start_sized(
        super::palette::daemon(initial(desktops.clone()), vec![]),
        TWO_FIT,
    );
    world.open_desktop();
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some([("narrowest_tile_cols".to_owned(), "76".to_owned())].into()),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(tiles_shown(&world), 2, "desktop 1 keeps its own 66 cols");
    assert_eq!(
        palette_rows(&mut world, "Use the default tile width"),
        ["Use the default tile width"]
    );
    escape(&mut world);

    press(&mut world, Action::ShelfFewerTiles);
    assert_eq!(
        sent(&world, "desktop_set_narrowest_cols"),
        [json(r#"{"desktop_id":"work/desktop_1","cols":76}"#)]
    );
    assert!(
        sent(&world, "set_setting").is_empty(),
        "fewer tiles leaves the home's width as it is"
    );

    arrange(&mut world, "work/desktop_2", desktops.clone());
    assert_eq!(
        tiles_shown(&world),
        1,
        "desktop 2 follows the home's 76 cols"
    );
    assert!(
        palette_rows(&mut world, "Use the default tile width").is_empty(),
        "a desktop without its own width has none to clear"
    );
    escape(&mut world);

    arrange(&mut world, "work/desktop_1", desktops);
    palette_rows(&mut world, "Use the default tile width");
    enter(&mut world);
    assert_eq!(
        sent(&world, "desktop_set_narrowest_cols"),
        [
            json(r#"{"desktop_id":"work/desktop_1","cols":76}"#),
            json(r#"{"desktop_id":"work/desktop_1","cols":0}"#)
        ]
    );
    arrange(
        &mut world,
        "work/desktop_1",
        vec![four_in_a_row("a"), second_row()],
    );
    assert_eq!(tiles_shown(&world), 1, "desktop 1 follows the home again");
    world.advance(Duration::from_secs(10));
    assert!(world.runtime_is_at_rest());
}

/// Wide enough for three tiles at the narrowest width, and too narrow for four.
const THREE_FIT: (f32, f32) = (2100.0, 900.0);

fn shown(world: &World) -> Vec<String> {
    ["a", "b", "c", "d", "e"]
        .into_iter()
        .filter(|id| shows(world, &format!("Agent {id}")))
        .map(str::to_owned)
        .collect()
}

/// A point in `leaf`'s tile at fractions `fx`, `fy` of its width and height.
fn in_tile(world: &World, leaf: &str, fx: f32, fy: f32) -> (f32, f32) {
    let [x, y, w, h] = world
        .runtime()
        .presented(&format!("tile.{leaf}"))
        .unwrap_or_else(|| panic!("{leaf} is drawn"))
        .0;
    (x + w * fx, y + h * fy)
}

fn drag(world: &mut World, from: &str, to: (f32, f32)) {
    let from = from.to_owned();
    world.gesture(|app| app.drag(Target::key(from), to));
}

#[test]
fn a_header_dragged_onto_a_tiles_edge_docks_the_tile_there_taking_the_band_it_showed() {
    let mut world = start(vec![four_in_a_row("a")]);

    let to = in_tile(&world, "b", 0.75, 0.5);
    world.gesture(|app| app.drag_over(Target::key("tile.a.header"), to));
    assert_eq!(
        world
            .screen()
            .get(Target::key("drag.ghost"))
            .name
            .as_deref(),
        Some("Agent a")
    );
    assert_eq!(
        world
            .screen()
            .get(Target::key("drag.target"))
            .name
            .as_deref(),
        Some("b right")
    );
    world.gesture(|app| app.release(to));

    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [json(
            r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_1","leaf_id":"a",
                "anchor_id":"b","edge":"right","leaf_share":0.25}"#
        )]
    );
    assert!(world.screen().find(Target::key("drag.ghost")).is_none());
    assert!(world.runtime_is_at_rest());
}

#[test]
fn escape_cancels_a_drag_and_a_press_that_does_not_travel_is_a_click() {
    let mut world = start(vec![four_in_a_row("a")]);

    let to = in_tile(&world, "b", 0.75, 0.5);
    world.gesture(|app| {
        app.drag_over(Target::key("tile.a.header"), to);
        app.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        app.release(to);
    });
    assert!(sent(&world, "desktop_move_leaf").is_empty());
    assert!(world.screen().find(Target::key("drag.ghost")).is_none());

    click(&mut world, "tile.b.header");
    assert_eq!(
        sent(&world, "desktop_show_leaf"),
        [json(r#"{"desktop_id":"work/desktop_1","leaf_id":"b"}"#)]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_click_on_a_tiles_header_activates_it_when_the_tile_before_it_starts_a_countdown_in_the_same_frame()
 {
    let mut world = start(vec![four_in_a_row("a")]);

    let header = world
        .runtime()
        .find("tile.b.header")
        .expect("b's header is laid out");
    world.gesture_while_daemon_sends(
        SessionStateChangedMessage {
            session: Session {
                state: attn_protocol::SessionState::WaitingInput,
                turn_owed: Some(true),
                turn_opened_at: Some(super::queue::ago(0)),
                auto_settle_fires_at: Some(super::queue::ago(-1)),
                ..session("a")
            },
            ..SessionStateChangedMessage::new()
        },
        |app| app.click_at(header),
    );

    assert!(
        world
            .screen()
            .find(Target::key("tile.a.settling"))
            .is_some(),
        "a's header shows its countdown"
    );
    assert_eq!(
        sent(&world, "desktop_show_leaf"),
        [json(r#"{"desktop_id":"work/desktop_1","leaf_id":"b"}"#)]
    );
}

#[test]
fn an_entry_dropped_in_a_tiles_middle_takes_its_place_and_the_tile_takes_the_entries_place() {
    let mut world = start(vec![four_in_a_row("a")]);
    world.daemon.on("desktop_move_leaf", |r| {
        attn_testkit::message(attn_protocol::ProfileActionResultMessage {
            action: r["cmd"].as_str().unwrap().into(),
            request_id: r["request_id"].as_str().unwrap().into(),
            success: true,
            ..attn_protocol::ProfileActionResultMessage::new()
        })
    });

    let to = in_tile(&world, "b", 0.5, 0.5);
    drag(&mut world, "shelf.entry.d", to);
    assert_eq!(
        keyboard(&mut world),
        "d",
        "the entry's tile takes the keyboard with the slot"
    );
    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [
            json(
                r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_1","leaf_id":"d",
                    "anchor_id":"b","edge":"left","whole_column":true}"#
            ),
            json(
                r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_1","leaf_id":"b",
                    "anchor_id":"c","edge":"right","whole_column":true,"activate":false}"#
            ),
        ]
    );

    let first = row(["a", "d", "b", "c"].map(pane));
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "d", Some(first))],
    );
    assert_eq!(
        shown(&world),
        ["a", "d"],
        "b waits off screen while it moves"
    );
    let landed = row(["a", "d", "c", "b"].map(pane));
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "d", Some(landed))],
    );
    assert_eq!(shown(&world), ["a", "d"]);
    assert!(
        off_screen(&world, "b").is_some(),
        "b is back on the shelf where d was"
    );
    assert_eq!(keyboard(&mut world), "d");
    world.gesture(|app| app.type_text("x"));
    let typed: Vec<_> = world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|r| r["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(typed, ["r-d"], "what is typed goes to the entry's tile");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_drag_ends_when_the_tile_it_drags_leaves_the_desktop() {
    let mut world = start(vec![four_in_a_row("a")]);

    let to = in_tile(&world, "b", 0.75, 0.5);
    world.gesture(|app| app.drag_over(Target::key("tile.a.header"), to));
    assert!(world.screen().find(Target::key("drag.ghost")).is_some());
    let without_a = row(["b", "c", "d"].map(pane));
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "b", Some(without_a))],
    );

    assert!(world.screen().find(Target::key("drag.ghost")).is_none());
    world.gesture(|app| app.release(to));
    assert!(sent(&world, "desktop_move_leaf").is_empty());
}

pub(super) fn two_desktops() -> Vec<Desktop> {
    vec![
        four_in_a_row("a"),
        desktop(2, "x", Some(row([pane("x"), pane("y")]))),
    ]
}

/// The middle of desktop `slot`'s row in the sidebar.
fn in_sidebar(world: &World, slot: u32) -> (f32, f32) {
    let [x, y, w, h] = world
        .runtime()
        .presented(&format!("sidebar.desktop.work/desktop_{slot}"))
        .unwrap_or_else(|| panic!("desktop {slot} is in the sidebar"))
        .0;
    (x + w / 2.0, y + h / 2.0)
}

#[test]
fn a_tile_dropped_on_another_desktop_in_the_sidebar_moves_to_its_left_with_delegates_on_option() {
    let mut world = start(two_desktops());

    let own = in_sidebar(&world, 1);
    drag(&mut world, "tile.a.header", own);
    assert!(
        sent(&world, "desktop_move_leaf").is_empty(),
        "the desktop a tile comes from takes no drop"
    );

    let other = in_sidebar(&world, 2);
    drag(&mut world, "tile.a.header", other);
    world.gesture(|app| {
        app.hold(rune::Mods {
            alt: true,
            ..rune::Mods::default()
        });
        app.drag(Target::key("tile.b.header"), other);
    });
    world.gesture(|app| app.hold(rune::Mods::default()));
    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [
            json(
                r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_2","leaf_id":"a",
                    "edge":"left","leaf_share":0.32}"#
            ),
            json(
                r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_2","leaf_id":"b",
                    "edge":"left","leaf_share":0.32,"with_delegates":true}"#
            ),
        ],
        "Option at the drop takes the agent's delegates along"
    );
    assert_eq!(
        sent(&world, "desktop_set_current")[0],
        json(r#"{"profile_id":"work","desktop_id":"work/desktop_2"}"#)
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_tile_dropped_on_new_desktop_moves_to_a_desktop_made_for_it_and_the_window_shows_it() {
    let mut world = start(two_desktops());
    world.daemon.on("desktop_move_leaf", |_| {
        let mut made = desktop(3, "a", Some(pane("a")));
        made.panes = vec![agent("work/desktop_3", "a")];
        serde_json::json!({
            "event": "profile_action_result",
            "action": "desktop_move_leaf",
            "success": true,
            "desktops": [desktop(1, "b", Some(row([pane("b"), pane("c"), pane("d")]))), made],
            "pane_id": "a",
        })
    });
    let new_desktop = Target::key("sidebar.new_desktop");
    assert!(world.screen().find(new_desktop.clone()).is_none());

    let near = in_tile(&world, "b", 0.5, 0.5);
    world.gesture(|app| app.drag_over(Target::key("tile.a.header"), near));
    let [x, y, w, h] = world
        .runtime()
        .presented("sidebar.new_desktop")
        .expect("a drag shows the sidebar's drop for a new desktop")
        .0;
    let to = (x + w / 2.0, y + h / 2.0);
    world.gesture(|app| {
        app.move_to(to);
        app.release(to);
    });
    world.settle();

    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [json(
            r#"{"source_desktop_id":"work/desktop_1","leaf_id":"a","edge":"left","leaf_share":0.32}"#
        )]
    );
    assert_eq!(
        sent(&world, "desktop_set_current"),
        [json(
            r#"{"profile_id":"work","desktop_id":"work/desktop_3"}"#
        )]
    );
    assert!(world.screen().find(new_desktop).is_none());
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

/// The middle of the element `key` names.
fn middle(world: &World, key: &str) -> (f32, f32) {
    let [x, y, w, h] = world
        .runtime()
        .presented(key)
        .unwrap_or_else(|| panic!("{key} is drawn"))
        .0;
    (x + w / 2.0, y + h / 2.0)
}

#[test]
fn in_queue_flow_desktop_chips_take_a_dragged_tile_in_the_sidebar_and_in_the_title_bar() {
    let desktops = two_desktops();
    let sessions = desktops
        .iter()
        .flat_map(|d| d.panes.iter())
        .map(|p| session(&p.pane_id))
        .collect();
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile("work/desktop_1")]),
        desktops: Some(desktops),
        sessions: Some(sessions),
        settings: Some(
            [("queue_mode_enabled".to_owned(), "true".to_owned())]
                .into_iter()
                .collect(),
        ),
        ..InitialStateMessage::new()
    });
    let mut world = World::start_sized(daemon, TWO_FIT);
    world.advance(super::markdown_ids::OPEN_A_WHILE);
    world.gesture(|app| app.click(Target::key("queue.desktop.1")));
    world.settle();
    assert!(shows(&world, "Agent a"));
    let opened = world.daemon.sent_of("desktop_set_current").len();

    let chip = middle(&world, "queue.desktop.2");
    drag(&mut world, "tile.a.header", chip);
    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [json(
            r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_2","leaf_id":"a",
                "edge":"left","leaf_share":0.32}"#
        )]
    );

    world.gesture(|app| app.click(Target::role("button").name("Collapse sidebar")));
    let chip = middle(&world, "queue-bar.desktop.2");
    world.gesture(|app| app.drag_over(Target::key("tile.b.header"), chip));
    world.advance(Duration::from_millis(400));
    let switched = world.daemon.sent_of("desktop_set_current");
    assert_eq!(
        switched.len(),
        opened + 2,
        "the drop and then the rest on the chip each switch to desktop 2"
    );
    assert_eq!(switched[opened + 1]["desktop_id"], "work/desktop_2");
    world.gesture(|app| app.release(chip));
    assert_eq!(sent(&world, "desktop_move_leaf")[1]["leaf_id"], "b");
    assert!(
        world
            .screen()
            .find(Target::key("sidebar.new_desktop"))
            .is_none(),
        "only the desktop sidebar has a drop for a new desktop"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_swapped_out_tile_comes_back_when_the_row_changes_without_the_swap() {
    let mut world = start(vec![four_in_a_row("a")]);

    let to = in_tile(&world, "b", 0.5, 0.5);
    drag(&mut world, "shelf.entry.c", to);
    assert_eq!(
        sent(&world, "desktop_move_leaf").len(),
        1,
        "beside its neighbour the chip needs one move"
    );
    assert!(
        !shows(&world, "Agent b"),
        "b holds off screen while c takes its place"
    );

    let refused = row(["a", "b", "c", "d", "e"].map(pane));
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(refused))],
    );
    assert!(
        shows(&world, "Agent b"),
        "b is no longer held once the row changed without c moving"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

fn divider_at(world: &World, split: &str) -> (f32, f32) {
    let [x, y, w, h] = world
        .runtime()
        .presented(&format!("divider.{split}"))
        .unwrap_or_else(|| panic!("the divider of {split} is drawn"))
        .0;
    (x + w / 2.0, y + h / 2.0)
}

#[test]
fn dragging_a_stacks_divider_sets_its_ratio_once_let_go_and_a_double_click_evens_the_stack_again() {
    let tree = row([below(pane("a"), pane("c")), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    let height = |world: &World, leaf: &str| {
        world
            .runtime()
            .presented(&format!("tile.{leaf}"))
            .unwrap()
            .0[3]
    };
    assert_eq!(height(&world, "a"), height(&world, "c"));

    let (x, y) = divider_at(&world, "horizontal:a");
    world.gesture(|app| app.drag_from((x, y), (x, y + 100.0)));
    assert!(
        sent(&world, "desktop_set_split_ratio").is_empty(),
        "nothing goes out while it moves"
    );
    assert!(height(&world, "a") > height(&world, "c"));
    world.gesture(|app| app.release((x, y + 100.0)));

    let ratios = sent(&world, "desktop_set_split_ratio");
    assert_eq!(ratios.len(), 1);
    assert_eq!(ratios[0]["split_id"], "horizontal:a");
    let ratio = ratios[0]["ratio"].as_f64().unwrap();
    assert!(ratio > 0.55 && ratio < 0.65, "{ratio}");
    assert!(
        height(&world, "a") > height(&world, "c"),
        "the stack keeps the dragged ratio until the daemon has it"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());

    let at = divider_at(&world, "horizontal:a");
    world.gesture(|app| app.click_at(at));
    world.advance(Duration::from_secs(1));
    assert_eq!(
        sent(&world, "desktop_set_split_ratio").len(),
        1,
        "a single click changes nothing"
    );

    world.gesture(|app| {
        app.click_at(at);
        app.click_at(at);
    });
    let ratios = sent(&world, "desktop_set_split_ratio");
    assert_eq!(ratios.len(), 2, "{ratios:?}");
    assert_eq!(
        (&ratios[1]["split_id"], &ratios[1]["ratio"]),
        (&json!("horizontal:a"), &json!(0.0)),
        "a double click shares the stack evenly again"
    );
}

fn arranging(world: &World) -> bool {
    world.screen().find(Target::key("arrange.hints")).is_some()
}

/// The tiles Arrange mode outlines as the one it arranges.
fn outlined(world: &World) -> Vec<String> {
    marked_by(world, ".arranging")
}

#[test]
fn arrange_mode_comes_on_by_chord_or_palette_keeps_keys_from_the_terminal_and_goes_off_every_way_out()
 {
    let tree = row([below(pane("a"), pane("b")), pane("c")]);
    let desktops = vec![
        desktop(1, "a", Some(tree.clone())),
        desktop(2, "d", Some(pane("d"))),
    ];
    let mut world = start(desktops.clone());
    world.daemon.on("get_command_usage", |r| {
        super::palette::history(r, Vec::new())
    });
    assert!(!arranging(&world));

    press(&mut world, Action::ArrangeToggle);
    assert!(arranging(&world), "the chord turns it on");
    assert_eq!(outlined(&world), ["a"]);
    assert_eq!(veil(&world, "b"), 0.5);
    assert_eq!(veil(&world, "c"), 0.5);
    assert!(
        world.runtime_is_at_rest(),
        "nothing repaints while it is on"
    );
    world.gesture(|app| app.type_text("x"));
    for key in ["space", "backspace", "down"] {
        world.gesture(|app| app.press(key));
    }
    assert!(arranging(&world));
    assert!(
        world.daemon.sent_of("pty_input").is_empty(),
        "no key reaches the terminal while it is on"
    );

    world.gesture(|app| app.press("escape"));
    assert!(!arranging(&world), "Esc turns it off");
    assert!(outlined(&world).is_empty());
    world.gesture(|app| app.type_text("x"));
    assert_eq!(
        world.daemon.sent_of("pty_input").len(),
        1,
        "out of the mode, keys type again"
    );

    super::palette::run_command(&mut world, "arrange tiles");
    assert!(arranging(&world), "the palette row turns it on");
    world.gesture(|app| app.press("enter"));
    assert!(!arranging(&world), "Return turns it off");

    press(&mut world, Action::ArrangeToggle);
    press(&mut world, Action::ArrangeToggle);
    assert!(!arranging(&world), "the chord again turns it off");

    press(&mut world, Action::ArrangeToggle);
    click(&mut world, "terminal.r-c");
    assert!(!arranging(&world), "a click on a terminal turns it off");

    press(&mut world, Action::ArrangeToggle);
    world.leave_window();
    assert!(!arranging(&world), "leaving the window turns it off");

    press(&mut world, Action::ArrangeToggle);
    assert!(arranging(&world));
    press(&mut world, Action::DesktopSelect2);
    arrange(&mut world, "work/desktop_2", desktops);
    assert!(!arranging(&world), "another desktop turns it off");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_column_drag_that_shelves_the_first_column_follows_the_pointer_back_and_saves_on_release() {
    let three = || desktop(1, "c", Some(row(["a", "b", "c"].map(pane))));
    let mut world = World::start_sized(daemon(vec![three()]), THREE_FIT);
    world.open_desktop();
    assert_eq!(shown(&world), ["a", "b", "c"]);
    let (x, y) = divider_at(&world, "row:b");

    world.gesture(|app| app.drag_from((x, y), (x - 250.0, y)));
    assert_eq!(shown(&world), ["b", "c"], "a leaves for the shelf");
    world.gesture(|app| {
        app.move_to((x, y));
        app.release((x, y));
    });
    assert_eq!(shown(&world), ["a", "b", "c"], "dragged back, a returns");
    assert!(sent(&world, "desktop_set_wanted_cols").is_empty());

    world.gesture(|app| {
        app.drag_from((x, y), (x - 250.0, y));
        app.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        app.release((x - 250.0, y));
    });
    assert_eq!(shown(&world), ["a", "b", "c"], "Escape puts a back");
    assert!(sent(&world, "desktop_set_wanted_cols").is_empty());

    world.gesture(|app| {
        app.drag_from((x, y), (x - 250.0, y));
        app.release((x - 250.0, y));
    });
    let saved = sent(&world, "desktop_set_wanted_cols");
    let leaves: Vec<&str> = saved
        .iter()
        .map(|w| w["leaf_id"].as_str().unwrap())
        .collect();
    assert_eq!(leaves, ["b", "c"]);
    assert_eq!(shown(&world), ["b", "c"]);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

/// A daemon that shows each terminal's id as its screen, and confirms each input `confirm`
/// answers for with that answer: success, or the error it carries.
fn peeking(confirm: impl Fn(&str) -> Result<(), String> + Send + 'static) -> World {
    let daemon = daemon(vec![four_in_a_row("a")]);
    daemon.on("terminal_read_text", |request| {
        attn_testkit::message(attn_protocol::TerminalReadTextResultMessage {
            success: true,
            text: Some(format!(
                "screen of {}\n\n",
                request["terminal_id"].as_str().unwrap()
            )),
            ..attn_protocol::TerminalReadTextResultMessage::new()
        })
    });
    daemon.on("pty_input", move |request| {
        let probe = request["probe_id"].as_str()?;
        let answer = confirm(request["data"].as_str().unwrap());
        Some(attn_testkit::message(
            attn_protocol::PtyInputProbeResultMessage {
                id: attn_protocol::TerminalID::new(request["id"].as_str().unwrap()),
                probe_id: probe.into(),
                success: answer.is_ok(),
                error: answer.err(),
                ..attn_protocol::PtyInputProbeResultMessage::new()
            },
        ))
    });
    let mut world = World::start_sized(daemon, TWO_FIT);
    world.open_desktop();
    world
}

fn peek(world: &World) -> Option<attn_testkit::Node> {
    world.screen().find(Target::key("shelf.peek"))
}

fn peek_screen(world: &World) -> String {
    world.screen().children(Target::key("shelf.peek.screen"))[0]
        .name
        .clone()
        .unwrap_or_default()
}

fn rest_on(world: &mut World, key: &str) {
    let at = middle(world, key);
    world.gesture(|app| app.move_to(at));
}

fn enter(world: &mut World) {
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: rune::Mods::default(),
        })
    });
}

fn escape(world: &mut World) {
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        })
    });
}

fn reply(world: &mut World, words: &str) {
    let words = words.to_owned();
    world.gesture(|app| {
        app.click(Target::key("shelf.peek.c.field"));
        app.type_text(&words);
    });
}

/// What the app typed into the terminal `runtime` for the person, in order.
fn typed(world: &World, runtime: &str) -> Vec<String> {
    world
        .daemon
        .sent_of("pty_input")
        .into_iter()
        .filter(|input| input["id"] == runtime && input["source"] == "user")
        .map(|input| input["data"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn resting_on_an_entry_peeks_at_its_terminal_and_a_reply_reaches_it_followed_by_return() {
    let mut world = peeking(|_| Ok(()));

    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(150));
    assert!(peek(&world).is_none(), "the peek waits a moment");
    world.advance(Duration::from_millis(50));
    assert_eq!(peek(&world).unwrap().name.as_deref(), Some("Agent c"));
    assert_eq!(peek_screen(&world), "screen of r-c");
    assert_eq!(shown(&world), ["a", "b"], "the layout stays");

    reply(&mut world, "yes");
    rest_on(&mut world, "shelf.entry.d");
    world.advance(Duration::from_millis(200));
    assert_eq!(
        peek(&world).unwrap().name.as_deref(),
        Some("Agent c"),
        "a peek being replied in stays while the pointer crosses another entry"
    );
    world.gesture(|app| app.type_text(" please"));
    enter(&mut world);

    assert_eq!(typed(&world, "r-c"), ["yes please", "\r"]);
    assert!(typed(&world, "r-d").is_empty());
    assert!(
        typed(&world, "r-a").is_empty(),
        "nothing reaches the tile holding the keyboard"
    );
    assert!(peek(&world).is_none(), "a sent reply closes the peek");
    assert_eq!(shown(&world), ["a", "b"]);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_reply_the_terminal_did_not_take_stays_with_its_tile_to_copy_or_discard() {
    let mut world = peeking(|data| match data {
        "\r" => Ok(()),
        _ => Err("the terminal is gone".to_owned()),
    });

    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(200));
    reply(&mut world, "yes");
    enter(&mut world);
    assert_eq!(typed(&world, "r-c"), ["yes"], "Return waits for the text");

    rest_on(&mut world, "shelf.entry.d");
    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(200));
    assert_eq!(
        world
            .screen()
            .get(Target::key("shelf.peek.notice"))
            .name
            .as_deref(),
        Some(
            "This reply may not have arrived: the terminal is gone. Check the screen; ↵ sends it again."
        )
    );

    click(&mut world, "shelf.peek.open");
    arrange(&mut world, "work/desktop_1", vec![four_in_a_row("c")]);
    assert!(shows(&world, "Agent c"));
    assert!(
        world
            .screen()
            .find(Target::key("tile.unsent.r-c"))
            .is_some(),
        "the tile keeps the unsent reply"
    );
    click(&mut world, "tile.unsent.r-c.discard");
    assert!(
        world
            .screen()
            .find(Target::key("tile.unsent.r-c"))
            .is_none()
    );
    world.advance(Duration::from_secs(7));
    assert!(world.runtime_is_at_rest());
}

fn confirm(world: &World, input: &attn_testkit::Request) {
    world.daemon.reply_to(
        input,
        attn_protocol::PtyInputProbeResultMessage {
            id: attn_protocol::TerminalID::new(input["id"].as_str().unwrap()),
            probe_id: input["probe_id"].as_str().unwrap().into(),
            success: true,
            ..attn_protocol::PtyInputProbeResultMessage::new()
        },
    );
}

#[test]
fn a_peek_opened_while_its_reply_is_on_its_way_empties_once_it_arrives_and_sends_nothing_again() {
    let daemon = daemon(vec![four_in_a_row("a")]);
    daemon.answer_in_turn(
        "pty_input",
        [attn_testkit::Answer::Hold, attn_testkit::Answer::Hold],
    );
    let mut world = World::start_sized(daemon, TWO_FIT);
    world.open_desktop();

    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(200));
    reply(&mut world, "yes");
    enter(&mut world);
    rest_on(&mut world, "shelf.entry.d");
    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(200));
    assert_eq!(
        world
            .screen()
            .get(Target::key("shelf.peek.notice"))
            .name
            .as_deref(),
        Some("Sending…")
    );

    let text = world.daemon.sent_of("pty_input")[0].clone();
    confirm(&world, &text);
    world.settle();
    let enter_key = world.daemon.sent_of("pty_input")[1].clone();
    confirm(&world, &enter_key);
    world.settle();

    assert_eq!(
        world
            .screen()
            .get(Target::key("shelf.peek.c.field"))
            .value
            .as_deref()
            .unwrap_or(""),
        "",
        "the field empties once the reply arrived"
    );
    world.gesture(|app| app.click(Target::key("shelf.peek.c.field")));
    enter(&mut world);
    assert_eq!(
        typed(&world, "r-c"),
        ["yes", "\r"],
        "Return in the empty field sends nothing"
    );
    assert!(peek(&world).is_none(), "it opens the tile instead");
    assert_eq!(sent(&world, "desktop_show_leaf").len(), 1);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

fn popped(mut leaf: Value, frame: (f64, f64, f64, f64)) -> Value {
    let (x, y, width, height) = frame;
    leaf["window"] = serde_json::json!({"x": x, "y": y, "width": width, "height": height});
    leaf
}

#[test]
fn the_pop_out_key_pops_the_active_tile_out_where_it_shows_and_brings_it_back() {
    let tree = row([pane("a"), document("m", "a")]);
    let mut world = start(vec![desktop(1, "m", Some(tree))]);
    let [x, y, w, h] = world.runtime().presented("tile.m").unwrap().0;

    press(&mut world, Action::TilePopOut);
    assert_eq!(
        sent(&world, "desktop_pop_out_leaf"),
        [serde_json::json!({
            "desktop_id": "work/desktop_1",
            "leaf_id": "m",
            "frame": {"x": x, "y": y, "width": w, "height": h},
        })]
    );

    let out = row([
        pane("a"),
        popped(document("m", "a"), (10.0, 20.0, 500.0, 400.0)),
    ]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "m", Some(out))],
    );
    assert!(shows(&world, "Agent a"));
    assert!(
        !shows(&world, "m.md"),
        "a popped tile leaves the desktop's columns"
    );

    press(&mut world, Action::TilePopOut);
    assert_eq!(
        sent(&world, "desktop_bring_back_leaf"),
        [serde_json::json!({"desktop_id": "work/desktop_1", "leaf_id": "m"})]
    );
    assert_eq!(sent(&world, "desktop_pop_out_leaf").len(), 1);
    assert!(world.runtime_is_at_rest());
}

const OUT: (f64, f64, f64, f64) = (10.0, 20.0, 500.0, 400.0);

fn frame((x, y, width, height): (f64, f64, f64, f64)) -> attn_app::desktop::layout::Frame {
    attn_app::desktop::layout::Frame {
        x,
        y,
        width,
        height,
    }
}

/// Agent a beside document m, with m popped out at `out` or in its column without.
fn with_document(out: Option<(f64, f64, f64, f64)>) -> Desktop {
    let m = match out {
        Some(at) => popped(document("m", "a"), at),
        None => document("m", "a"),
    };
    desktop(1, "a", Some(row([pane("a"), m])))
}

fn only_window(world: &World) -> attn_testkit::TileWindowView {
    let windows = world.tile_windows();
    assert_eq!(windows.len(), 1, "{windows:?}");
    windows[0].clone()
}

#[test]
fn closing_a_tile_window_brings_its_tile_back_and_the_next_pop_out_shows_it_again() {
    let mut world = start(vec![with_document(Some(OUT))]);
    let key = only_window(&world).key;
    assert_eq!(world.keyboard_window(), Some(key.as_str()));
    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    let Some(Binding::Chord(pop_out)) = keymap.binding(&Action::TilePopOut) else {
        panic!("{} has no single chord", Action::TilePopOut.id());
    };

    world.close_tile_window(&key);
    assert_eq!(world.keyboard_window(), None);
    assert_eq!(
        sent(&world, "desktop_bring_back_leaf"),
        [serde_json::json!({"desktop_id": "work/desktop_1", "leaf_id": "m"})]
    );
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            label: "renamed before the tile came back".into(),
            ..session("a")
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    assert!(
        !only_window(&world).shown,
        "the closed window does not come back before the tile does"
    );

    for _ in 0..20 {
        arrange(&mut world, "work/desktop_1", vec![with_document(None)]);
        arrange(&mut world, "work/desktop_1", vec![with_document(Some(OUT))]);
        let window = only_window(&world);
        assert_eq!(window.key, key, "the closed window shows the tile again");
        assert!(window.shown);
        assert_eq!(window.showing, Some(("work/desktop_1".into(), "m".into())));
        assert_eq!(
            world.keyboard_window(),
            Some(key.as_str()),
            "the window comes back in front with the keyboard, as a new one opens"
        );
        world.close_tile_window(&key);
    }

    arrange(&mut world, "work/desktop_1", vec![with_document(None)]);
    arrange(&mut world, "work/desktop_1", vec![with_document(Some(OUT))]);
    let before = sent(&world, "desktop_bring_back_leaf").len();
    world.keystrokes(|app| app.key(key_event(&pop_out)));
    assert_eq!(
        sent(&world, "desktop_bring_back_leaf")[before..],
        [serde_json::json!({"desktop_id": "work/desktop_1", "leaf_id": "m"})],
        "the next key reaches the reused window"
    );
}

#[test]
fn a_tile_window_the_person_moved_tells_the_daemon_where_it_is_now() {
    let mut world = start(vec![with_document(Some(OUT))]);
    let key = only_window(&world).key;

    world.move_tile_window(&key, frame(OUT));
    assert!(
        sent(&world, "desktop_pop_out_leaf").is_empty(),
        "it did not move"
    );

    world.move_tile_window(&key, frame((300.0, 200.0, 640.0, 480.0)));
    assert_eq!(
        sent(&world, "desktop_pop_out_leaf"),
        [serde_json::json!({
            "desktop_id": "work/desktop_1",
            "leaf_id": "m",
            "frame": {"x": 300.0, "y": 200.0, "width": 640.0, "height": 480.0},
        })]
    );

    let moved = (300.0, 200.0, 640.0, 480.0);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![with_document(Some(moved))],
    );
    assert_eq!(only_window(&world).frame, frame(moved));
    assert_eq!(
        world.keyboard_window(),
        None,
        "where the daemon keeps the window does not take the keyboard from the window the person works in"
    );
}

#[test]
fn row_shortcuts_in_a_tile_window_leave_the_desktop_and_a_split_opens_beside_its_tile() {
    let out = row([popped(pane("a"), OUT), pane("b")]);
    let mut world = start(vec![
        desktop(1, "b", Some(out)),
        desktop(2, "c", Some(pane("c"))),
    ]);
    press(&mut world, Action::DesktopSelect2);
    let key = only_window(&world).key;
    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    let chord = |action: &Action| match keymap.binding(action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{} has no single chord: {other:?}", action.id()),
    };
    let before = world.daemon.sent().len();

    for action in [
        Action::TerminalFocusLeft,
        Action::TerminalFocusRight,
        Action::TerminalToggleZoom,
        Action::TerminalToggleMaximize,
        Action::ShelfCarryLeft,
        Action::ShelfSendToShelf,
        Action::ShelfFewerTiles,
    ] {
        world.tile_gesture(&key, |w| w.key(chord(&action)));
    }
    assert_eq!(
        world.daemon.sent().len(),
        before,
        "{:?}",
        world.daemon.sent()
    );
    assert!(
        shows(&world, "Agent b"),
        "the main window still shows its tile"
    );

    world.tile_gesture(&key, |w| w.key(chord(&Action::UiShowShortcuts)));
    assert!(
        world
            .screen()
            .find(Target::role("dialog").name("Keyboard Shortcuts"))
            .is_some(),
        "other keys run in the main window"
    );
    world.gesture(|app| app.key(chord(&Action::UiShowShortcuts)));

    world.tile_gesture(&key, |w| w.key(chord(&Action::TerminalSplitVertical)));
    let spawned = &sent(&world, "spawn_session")[0];
    assert_eq!(spawned["spawned_from"], "s-a");
    assert_eq!(spawned["placement"]["desktop_id"], "work/desktop_1");
    assert_eq!(spawned["placement"]["anchor_pane_id"], "a");
}

#[test]
fn quitting_leaves_popped_tiles_out_for_the_next_launch() {
    let mut world = start(vec![with_document(Some(OUT))]);

    world.quit_tile_windows();

    assert!(sent(&world, "desktop_bring_back_leaf").is_empty());
}

#[test]
fn a_tile_window_leaves_the_main_windows_terminals_alone() {
    let attached = |out: bool| {
        let mut world = start(vec![with_document(out.then_some(OUT))]);
        world.advance(Duration::from_secs(1));
        (
            world.daemon.sent_of("attach_session").len(),
            world.daemon.sent_of("pty_resize").len(),
            world.daemon.sent_of("terminal_focus").len(),
        )
    };
    assert_eq!(attached(true), attached(false));
}

/// The daemon's output `data` for terminal `runtime`, numbered `seq`.
fn output(world: &World, runtime: &str, seq: u32, data: &[u8]) {
    let mut frame = vec![0x01, runtime.len() as u8];
    frame.extend_from_slice(runtime.as_bytes());
    frame.extend_from_slice(&seq.to_be_bytes());
    frame.extend_from_slice(data);
    world.daemon.emit_frame(frame);
}

/// The attaches and detaches the app sent for terminal `runtime`, in order.
fn attachments(world: &World, runtime: &str) -> Vec<String> {
    world
        .daemon
        .sent()
        .iter()
        .filter(|r| r["id"] == runtime)
        .filter_map(|r| r["cmd"].as_str())
        .filter(|c| ["attach_session", "detach_session"].contains(c))
        .map(str::to_owned)
        .collect()
}

/// Each `cmd` the app sent for terminal `runtime`.
fn sent_for(world: &World, cmd: &str, runtime: &str) -> Vec<Value> {
    world
        .daemon
        .sent_of(cmd)
        .into_iter()
        .filter(|r| r["id"] == runtime)
        .collect()
}

/// The find key: ⌘F on macOS, Ctrl+Shift+F elsewhere, where Ctrl+F is the shell's.
fn find_key() -> &'static str {
    if mac() { "mod+f" } else { "mod+shift+f" }
}

#[test]
fn an_agent_pops_out_into_a_window_with_its_live_terminal_and_comes_back_attached() {
    let side_by_side = |out: Option<(f64, f64, f64, f64)>| {
        let a = match out {
            Some(at) => popped(pane("a"), at),
            None => pane("a"),
        };
        desktop(1, "a", Some(row([a, pane("b")])))
    };
    let mut world = start(vec![side_by_side(None)]);
    assert_eq!(attachments(&world, "r-a"), ["attach_session"]);

    world.gesture(|app| app.click(Target::key("tile.a.popout")));
    assert_eq!(
        sent(&world, "desktop_pop_out_leaf")[0]["leaf_id"],
        "a",
        "an agent's header pops its tile out"
    );
    arrange(&mut world, "work/desktop_1", vec![side_by_side(Some(OUT))]);
    let key = only_window(&world).key;
    assert_eq!(
        attachments(&world, "r-a").last().map(String::as_str),
        Some("attach_session"),
        "the window attaches the terminal, and the main window letting go does not end that attach: {:?}",
        attachments(&world, "r-a")
    );
    assert!(!shows(&world, "Agent a"));
    assert_eq!(
        world
            .tile_screen(&key)
            .get(Target::key("tile.a.popout"))
            .name,
        Some(format!(
            "Bring back tile ({})",
            key_label(Action::TilePopOut)
        ))
    );

    output(&world, "r-a", 1, b"hello from a");
    world.settle();
    assert_eq!(world.tile_terminal_text(&key, "r-a")[0], "hello from a");

    world.tile_gesture(&key, |w| w.type_text("ls"));
    let typed: Vec<_> = sent_for(&world, "pty_input", "r-a")
        .iter()
        .map(|r| r["data"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(typed, ["l", "s"]);
    assert!(sent_for(&world, "pty_input", "r-b").is_empty());

    let before = sent_for(&world, "pty_resize", "r-a").len();
    world.resize_tile_window(&key, (900.0, 700.0));
    world.advance(Duration::from_secs(1));
    let resized = sent_for(&world, "pty_resize", "r-a");
    assert!(resized.len() > before, "the PTY follows the window's size");
    let last = resized.last().unwrap();
    let first = &resized[before - 1];
    assert!(
        last["cols"].as_i64() > first["cols"].as_i64()
            && last["rows"].as_i64() > first["rows"].as_i64(),
        "{first} then {last}"
    );

    world.tile_gesture(&key, |w| w.press(find_key()));
    let field = Target::key("terminal.r-a.find.field");
    assert!(world.tile_screen(&key).find(field.clone()).is_some());
    assert!(world.screen().find(field).is_none());
    world.tile_gesture(&key, |w| {
        w.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        })
    });

    world.tile_gesture(&key, |w| {
        w.key(
            match Keymap::from_setting(None, attn_testkit::platform()).binding(&Action::TilePopOut)
            {
                Some(Binding::Chord(chord)) => key_event(&chord),
                other => panic!("no single chord: {other:?}"),
            },
        )
    });
    assert_eq!(
        sent(&world, "desktop_bring_back_leaf"),
        [serde_json::json!({"desktop_id": "work/desktop_1", "leaf_id": "a"})]
    );
    arrange(&mut world, "work/desktop_1", vec![side_by_side(None)]);
    assert!(!only_window(&world).shown);
    assert!(shows(&world, "Agent a"));
    assert_eq!(
        attachments(&world, "r-a").last().map(String::as_str),
        Some("attach_session"),
        "the main window attaches the terminal again, and the window letting go does not end that attach: {:?}",
        attachments(&world, "r-a")
    );
    world.gesture(|w| w.type_text("z"));
    assert_eq!(
        sent_for(&world, "pty_input", "r-a").last().unwrap()["data"],
        "z",
        "typing reaches the terminal back in the main window"
    );
    output(&world, "r-a", 2, b"\r\nback home");
    world.settle();
    assert_eq!(world.terminal_text("r-a")[1], "back home");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn two_agents_out_each_draw_and_split_in_their_own_window_while_main_shows_another_desktop() {
    let elsewhere = (600.0, 20.0, 500.0, 400.0);
    let desktops = || {
        vec![
            desktop(
                1,
                "a",
                Some(row([popped(pane("a"), OUT), popped(pane("c"), elsewhere)])),
            ),
            desktop(2, "b", Some(pane("b"))),
        ]
    };
    let mut world = start(desktops());
    arrange(&mut world, "work/desktop_2", desktops());
    let windows = world.tile_windows();
    let window_of = |leaf: &str| {
        windows
            .iter()
            .find(|w| w.showing == Some(("work/desktop_1".into(), leaf.into())))
            .unwrap_or_else(|| panic!("a window shows {leaf}: {windows:?}"))
            .key
            .clone()
    };
    let (a, c) = (window_of("a"), window_of("c"));

    output(&world, "r-a", 1, b"in a");
    output(&world, "r-c", 1, b"in c");
    world.settle();
    assert_eq!(world.tile_terminal_text(&a, "r-a")[0], "in a");
    assert_eq!(world.tile_terminal_text(&c, "r-c")[0], "in c");
    assert!(
        shows(&world, "Agent b"),
        "the main window shows the other desktop"
    );

    let split = match Keymap::from_setting(None, attn_testkit::platform())
        .binding(&Action::TerminalSplitVertical)
    {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("no single chord: {other:?}"),
    };
    world.tile_gesture(&c, |w| w.key(split.clone()));
    world.tile_gesture(&a, |w| w.key(split));
    let anchors: Vec<_> = sent(&world, "spawn_session")
        .iter()
        .map(|s| {
            (
                s["spawned_from"].as_str().unwrap().to_owned(),
                s["placement"]["desktop_id"].as_str().unwrap().to_owned(),
                s["placement"]["anchor_pane_id"]
                    .as_str()
                    .unwrap()
                    .to_owned(),
            )
        })
        .collect();
    assert_eq!(
        anchors,
        [
            ("s-c".into(), "work/desktop_1".into(), "c".into()),
            ("s-a".into(), "work/desktop_1".into(), "a".into()),
        ]
    );
}

#[test]
fn an_agent_popped_again_into_another_reused_window_streams_to_that_window_alone() {
    let tiles = |out_a: bool, out_c: bool| {
        let leaf = |id: &str, out: bool| match out {
            true => popped(pane(id), OUT),
            false => pane(id),
        };
        desktop(
            1,
            "b",
            Some(row([leaf("a", out_a), pane("b"), leaf("c", out_c)])),
        )
    };
    let mut world = start(vec![tiles(true, true)]);
    arrange(&mut world, "work/desktop_1", vec![tiles(false, false)]);
    let before = attachments(&world, "r-c").len();

    arrange(&mut world, "work/desktop_1", vec![tiles(false, true)]);

    let windows = world.tile_windows();
    let showing: Vec<_> = windows.iter().filter(|w| w.showing.is_some()).collect();
    assert_eq!(
        showing.len(),
        1,
        "a window that gave its tile back shows none: {windows:?}"
    );
    assert!(showing[0].shown);
    let key = showing[0].key.clone();
    let attaches = attachments(&world, "r-c")[before..]
        .iter()
        .filter(|c| *c == "attach_session")
        .count();
    assert_eq!(attaches, 1, "one window attaches the terminal");
    output(&world, "r-c", 1, b"only here");
    world.settle();
    assert_eq!(world.tile_terminal_text(&key, "r-c")[0], "only here");
}

#[test]
fn an_agent_out_at_launch_attaches_in_its_window_and_takes_the_keyboard_there() {
    let mut world = start(vec![desktop(
        1,
        "b",
        Some(row([popped(pane("a"), OUT), pane("b")])),
    )]);
    let key = only_window(&world).key;

    assert_eq!(attachments(&world, "r-a"), ["attach_session"]);
    let focused: Vec<_> = world
        .daemon
        .sent_of("terminal_focus")
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_owned())
        .collect();
    assert!(focused.contains(&"r-a".to_owned()), "{focused:?}");

    world.reconnect();
    assert_eq!(
        world.daemon.sent_of("set_terminal_theme").len(),
        2,
        "the main window alone tells the daemon its terminal colors, once a handshake"
    );

    output(&world, "r-a", 1, b"still here");
    world.settle();
    assert_eq!(world.tile_terminal_text(&key, "r-a")[0], "still here");
    world.tile_gesture(&key, |w| w.type_text("y"));
    assert_eq!(sent_for(&world, "pty_input", "r-a")[0]["data"], "y");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn a_popped_out_tile_shows_notices_and_resets_ephemeral_state_when_reused_for_another_tile() {
    let mut world = start(vec![with_document(Some(OUT))]);
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some(std::collections::BTreeMap::from([(
            "artifacts_enabled".to_owned(),
            "false".to_owned(),
        )])),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.daemon.emit(attn_protocol::DesktopTileContentMessage {
        desktop_id: "work/desktop_1".into(),
        tile_id: "m".into(),
        tile_kind: "markdown".into(),
        path: "/tmp/plan.md".into(),
        content: "See [layouts](attn://artifact/art-1234).".into(),
        ..attn_protocol::DesktopTileContentMessage::new()
    });
    world.settle();
    let key = only_window(&world).key;

    world.tile_gesture(&key, |w| w.click(Target::key("attn://artifact/art-1234")));
    assert!(
        world
            .tile_screen(&key)
            .find(Target::key("notice.text"))
            .and_then(|n| n.name)
            .is_some_and(|text| text.contains("Artifacts are off")),
        "pop-out tile window must render its own notices"
    );

    arrange(&mut world, "work/desktop_1", vec![with_document(None)]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(
            1,
            "a",
            Some(row([popped(pane("a"), OUT), document("m", "a")])),
        )],
    );

    let reused = only_window(&world).key;
    assert_eq!(reused, key, "pooled window should be reused for tile a");
    assert!(
        world
            .tile_screen(&reused)
            .find(Target::key("notice.text"))
            .is_none(),
        "reused pooled tile window must not carry stale notices from the prior tile"
    );
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

fn palette_rows(world: &mut World, query: &str) -> Vec<String> {
    press(world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text(query));
    world
        .screen()
        .all(Target::role("list-box-option"))
        .into_iter()
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with("palette.row."))
        })
        .filter_map(|n| n.name)
        .collect()
}

#[test]
fn jump_to_dispatcher_gives_the_keyboard_to_the_agent_that_dispatched_the_one_on_screen() {
    let tiles = desktop(1, "delegate", Some(row([pane("root"), pane("delegate")])));
    let state = InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile(&tiles.id)]),
        desktops: Some(vec![tiles]),
        sessions: Some(vec![
            Session {
                dispatcher_session_id: Some(attn_protocol::SessionID::new("s-ended")),
                ..session("root")
            },
            Session {
                dispatcher_session_id: Some(attn_protocol::SessionID::new("s-root")),
                ..session("delegate")
            },
        ]),
        ..InitialStateMessage::new()
    };
    let mut world = World::start_sized(Daemon::scripted().state(state), TWO_FIT);
    world.open_desktop();
    assert_eq!(keyboard(&mut world), "delegate");

    press(&mut world, Action::SessionOrchestrator);
    assert_eq!(keyboard(&mut world), "root");

    press(&mut world, Action::SessionOrchestrator);
    assert_eq!(
        keyboard(&mut world),
        "root",
        "the root's dispatcher has ended"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

fn terminal_effect_slot(world: &World, runtime: &str) -> ([f32; 4], [f32; 4], [f32; 4]) {
    let bounds @ [x, y, w, h] = world
        .screen()
        .bounds(Target::key(format!("terminal.{runtime}")))
        .unwrap_or_else(|| panic!("{runtime} is laid out"));
    let scale = world.runtime().env.scale;
    let near = |a: f32, b: f32| (a - b * scale).abs() <= scale;
    let slot = world
        .runtime()
        .instances
        .iter()
        .find(|i| {
            i.params[1] == rune::render::KIND_EFFECT
                && near(i.rect[0], x)
                && near(i.rect[1], y)
                && near(i.rect[2], w)
                && near(i.rect[3], h)
        })
        .unwrap_or_else(|| panic!("{runtime}'s grid has an effect slot"));
    (bounds, slot.rect, slot.clip)
}

/// Asserts that each of `runtimes` last asked for the grid that fills its slot at the window's
/// scale, in whole drawn cells, and that the window is at rest.
fn assert_fits(world: &World, runtimes: &[&str], label: &str) {
    let metrics = attn_term::Metrics::of(attn_term::FONT_SIZE);
    let scale = world.runtime().env.scale;
    let (cw, ch) = metrics.device_cell(scale);
    for &runtime in runtimes {
        let ([_, _, w, h], slot_rect, _) = terminal_effect_slot(world, runtime);
        let resize = world
            .daemon
            .sent_of("pty_resize")
            .into_iter()
            .rev()
            .find(|r| r["id"] == runtime)
            .unwrap_or_else(|| panic!("{runtime} sent pty_resize ({label})"));
        let cols = resize["cols"].as_i64().unwrap();
        let rows = resize["rows"].as_i64().unwrap();
        let xpixel = resize["xpixel"].as_i64().unwrap();
        let ypixel = resize["ypixel"].as_i64().unwrap();
        assert!(
            (cols as f32) * cw <= slot_rect[2] && (rows as f32) * ch <= slot_rect[3],
            "{label} (scale={scale}) {runtime}: {cols}x{rows} at {cw}x{ch}px = {}x{}px overflows slot {}x{}px",
            (cols as f32) * cw,
            (rows as f32) * ch,
            slot_rect[2],
            slot_rect[3]
        );
        assert!(
            ((cols + 1) as f32) * cw > (w * scale).floor()
                && ((rows + 1) as f32) * ch > (h * scale).floor(),
            "{label} (scale={scale}) {runtime}: {cols}x{rows} leaves an unused cell in {}x{}px",
            (w * scale).floor(),
            (h * scale).floor()
        );
        assert_eq!(
            (xpixel, ypixel),
            (cols * cw as i64, rows * ch as i64),
            "{label} {runtime}: pixel size matches drawn cells"
        );
    }
    assert!(world.runtime_is_at_rest(), "{label}: window stays at rest");
}

#[test]
fn a_display_scale_move_leaves_a_shelved_terminal_sized_until_its_tile_returns() {
    let mut state = initial(vec![desktop(1, "a", Some(row([pane("a"), pane("b")])))]);
    state.settings = Some([("uiScale".into(), "1.3".into())].into());
    let wide = (2200.0, 900.0);
    let mut world = World::start_sized(Daemon::scripted().state(state), wide);
    world.open_desktop();
    world.advance(Duration::from_secs(1));
    let narrow = (1200.0, 900.0);
    world.gesture(|app| app.runtime.set_viewport(narrow, 2.0));
    world.advance(Duration::from_secs(1));
    assert_eq!(shown(&world), ["a"]);
    let before = world.daemon.sent_of("pty_resize").len();

    world.gesture(|app| app.runtime.set_viewport(narrow, 1.0));
    world.advance(Duration::from_secs(1));
    assert_eq!(shown(&world), ["a"]);
    let sent = &world.daemon.sent_of("pty_resize")[before..];
    assert!(sent.iter().any(|r| r["id"] == "r-a"), "a refits: {sent:?}");
    assert!(
        sent.iter().all(|r| r["id"] != "r-b"),
        "b stays at its size on the shelf: {sent:?}"
    );
    assert_fits(&world, &["r-a"], "moved to 1x with b on the shelf");

    world.gesture(|app| app.runtime.set_viewport(wide, 1.0));
    world.advance(Duration::from_secs(1));
    assert_eq!(shown(&world), ["a", "b"]);
    assert_fits(&world, &["r-a", "r-b"], "b back from the shelf at 1x");
}

#[test]
fn a_popped_tile_hides_while_the_home_is_unreachable_and_returns_when_it_answers() {
    let away = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut world = start(vec![with_document(Some(OUT))]);
    assert!(only_window(&world).shown);
    let answering = away.clone();
    let desktops = vec![with_document(Some(OUT))];
    world.daemon.on("client_hello", move |_| {
        if answering.load(std::sync::atomic::Ordering::SeqCst) {
            serde_json::json!({"event": "home_unreachable", "home": "oma", "state": "dialing"})
        } else {
            attn_testkit::message(InitialStateMessage {
                protocol_version: Some(attn_protocol::PROTOCOL_VERSION.into()),
                ..initial(desktops.clone())
            })
        }
    });

    away.store(true, std::sync::atomic::Ordering::SeqCst);
    world.daemon.disconnect();
    world.settle();
    world.advance(Duration::from_secs(1));
    assert!(
        world
            .screen()
            .find(Target::key("connection.home-unreachable"))
            .is_some(),
        "{}",
        world.screen()
    );
    assert!(
        !only_window(&world).shown,
        "no tile window types into a home that is away"
    );

    away.store(false, std::sync::atomic::Ordering::SeqCst);
    world.daemon.disconnect();
    world.settle();
    world.advance(Duration::from_secs(1));
    let back = only_window(&world);
    assert!(back.shown, "{back:?}");
    assert_eq!(back.frame, frame(OUT));
}

fn moves_in_stack(world: &World) -> Vec<(String, bool)> {
    sent(world, "desktop_move_in_stack")
        .into_iter()
        .map(|m| (m["leaf_id"].as_str().unwrap().to_owned(), m["down"] == true))
        .collect()
}

#[test]
fn the_arrow_keys_in_arrange_mode_move_the_tile_within_its_stack_and_it_keeps_the_keyboard() {
    let tree = below(pane("a"), below(pane("b"), pane("c")));
    let mut world = start(vec![desktop(1, "b", Some(tree))]);
    press(&mut world, Action::ArrangeToggle);

    world.gesture(|app| app.press("down"));
    world.gesture(|app| app.press("up"));

    assert_eq!(
        moves_in_stack(&world),
        [("b".to_owned(), true), ("b".to_owned(), false)]
    );
    assert!(arranging(&world), "the mode stays on");
    assert!(sent(&world, "desktop_show_leaf").is_empty());
    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.type_text("x"));
    assert_eq!(typed(&world, "r-b"), ["x"]);
}

fn vim_keys(world: &mut World, on: bool) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some([("vim_mode_enabled".to_owned(), on.to_string())].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

#[test]
fn with_vim_keys_on_h_j_k_l_in_arrange_mode_act_as_the_arrows_and_with_them_off_they_do_nothing() {
    for vim in [true, false] {
        let tree = row([below(pane("a"), below(pane("b"), pane("d"))), pane("c")]);
        let mut world = start(vec![desktop(1, "b", Some(tree))]);
        vim_keys(&mut world, vim);
        press(&mut world, Action::ArrangeToggle);

        for letter in ["j", "k", "l"] {
            world.gesture(|app| app.type_text(letter));
        }

        let (moved, restacked) = if vim {
            (
                vec![("b".to_owned(), true), ("b".to_owned(), false)],
                vec![restack("b", "a", "right")],
            )
        } else {
            (vec![], vec![])
        };
        assert_eq!(moves_in_stack(&world), moved, "vim {vim}");
        assert_eq!(restacks(&world), restacked, "vim {vim}");
        assert!(arranging(&world), "vim {vim}: the mode stays on");
    }
}

fn tile_rect(world: &World, leaf: &str) -> [f32; 4] {
    world
        .screen()
        .bounds(Target::key(format!("tile.{leaf}")))
        .unwrap()
}

#[test]
fn shift_and_up_or_down_in_arrange_mode_resize_the_active_tile_by_an_eighth_of_its_column() {
    let tree = row([below(pane("a"), below(pane("b"), pane("c"))), pane("d")]);
    let mut world = start(vec![desktop(1, "b", Some(tree))]);
    let [_, top, _, _] = tile_rect(&world, "a");
    let [_, c_y, _, c_h] = tile_rect(&world, "c");
    let step = (c_y + c_h - top) / 8.0;
    let (b_h, c_h) = (tile_rect(&world, "b")[3], tile_rect(&world, "c")[3]);
    press(&mut world, Action::ArrangeToggle);

    world.gesture(|app| app.press("shift+down"));

    assert_eq!(tile_rect(&world, "b")[3], b_h + step);
    assert_eq!(tile_rect(&world, "c")[3], c_h - step);
    let ratios = sent(&world, "desktop_set_split_ratio");
    assert_eq!(ratios.len(), 1);
    assert_eq!(ratios[0]["split_id"], "horizontal:b");

    world.gesture(|app| app.press("shift+up"));

    assert_eq!(tile_rect(&world, "b")[3], b_h);
    assert_eq!(sent(&world, "desktop_set_split_ratio")[1]["ratio"], 0.5);
    assert!(arranging(&world));
}

#[test]
fn shift_and_right_or_left_widen_and_narrow_the_active_column_by_ten_terminal_columns() {
    for active in ["a", "b"] {
        let mut world = start(vec![desktop(1, active, Some(row([pane("a"), pane("b")])))]);
        let before = tile_rect(&world, active)[2];
        press(&mut world, Action::ArrangeToggle);

        world.gesture(|app| app.press("shift+right"));

        let wider = tile_rect(&world, active)[2];
        let widths = sent(&world, "desktop_set_wanted_cols");
        let cols = |leaf: &str| {
            widths
                .iter()
                .find(|w| w["leaf_id"] == leaf)
                .map(|w| w["cols"].as_i64().unwrap())
        };
        let other = if active == "a" { "b" } else { "a" };
        let taken = cols(active).unwrap() - cols(other).unwrap();
        assert!(
            (19..=20).contains(&taken),
            "{active} takes ten columns from {other}, to a whole column: {taken}"
        );
        assert!(wider > before, "{active} widens: {before} to {wider}");

        world.gesture(|app| app.press("shift+left"));

        let column = (wider - before) / 10.0;
        let back = tile_rect(&world, active)[2];
        assert!(
            (back - before).abs() < column,
            "{active} narrows back to a whole column: {before} to {back}"
        );
    }
}

fn restacks(world: &World) -> Vec<(String, String, String)> {
    sent(world, "desktop_move_leaf")
        .into_iter()
        .map(|m| {
            let field = |k: &str| m[k].as_str().unwrap_or_default().to_owned();
            (field("leaf_id"), field("anchor_id"), field("edge"))
        })
        .collect()
}

fn restack(leaf: &str, anchor: &str, edge: &str) -> (String, String, String) {
    (leaf.to_owned(), anchor.to_owned(), edge.to_owned())
}

#[test]
fn left_and_right_in_arrange_mode_take_a_stacked_tile_out_and_stack_a_lone_one_at_the_bottom() {
    for (tree, active, key, want) in [
        (
            row([below(pane("a"), pane("b")), pane("c")]),
            "b",
            "right",
            restack("b", "a", "right"),
        ),
        (
            row([pane("c"), below(pane("a"), pane("b"))]),
            "b",
            "left",
            restack("b", "a", "left"),
        ),
        (
            row([pane("a"), pane("b"), below(pane("c"), pane("e"))]),
            "b",
            "right",
            restack("b", "e", "bottom"),
        ),
        (
            row([below(pane("a"), pane("e")), pane("b"), pane("c")]),
            "b",
            "left",
            restack("b", "e", "bottom"),
        ),
    ] {
        let mut world = start(vec![desktop(1, active, Some(tree))]);
        press(&mut world, Action::ArrangeToggle);

        world.gesture(|app| app.press(key));

        assert_eq!(
            restacks(&world),
            std::slice::from_ref(&want),
            "{key} gives {want:?}"
        );
        assert!(arranging(&world));
    }
}

#[test]
fn moves_and_resizes_in_a_stack_pass_over_a_tile_popped_out_of_it() {
    let out = (10.0, 20.0, 500.0, 400.0);
    let tree = row([below(pane("a"), popped(pane("p"), out)), pane("c")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    press(&mut world, Action::ArrangeToggle);

    world.gesture(|app| app.press("down"));
    assert!(
        sent(&world, "desktop_move_in_stack").is_empty(),
        "a tile alone on screen in its column has nowhere to move"
    );

    let tree = row([
        below(pane("a"), below(popped(pane("p"), out), pane("b"))),
        pane("c"),
    ]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "b", Some(tree))],
    );
    world.gesture(|app| app.press("shift+down"));
    let ratios = sent(&world, "desktop_set_split_ratio");
    assert_eq!(
        ratios.len(),
        1,
        "the bottom tile on screen grows from its upper edge"
    );
    assert_eq!(ratios[0]["split_id"], "horizontal:a");
}

/// Agents a, b and c stacked beside d, the stack an accordion.
fn accordion(active: &str) -> Desktop {
    let mut tree = row([below(pane("a"), below(pane("b"), pane("c"))), pane("d")]);
    tree["children"][0]["children"][0]["accordion"] = true.into();
    desktop(1, active, Some(tree))
}

fn accordions(world: &World) -> Vec<(String, bool)> {
    sent(world, "desktop_set_accordion")
        .into_iter()
        .map(|m| {
            (
                m["leaf_id"].as_str().unwrap().to_owned(),
                m["on"].as_bool().unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_in_arrange_mode_or_the_palette_turns_the_accordion_on_and_off_and_a_lone_tile_has_no_stack() {
    let mut world = start(vec![desktop(
        1,
        "b",
        Some(row([
            below(pane("a"), below(pane("b"), pane("c"))),
            pane("d"),
        ])),
    )]);
    world.daemon.on("get_command_usage", |r| {
        super::palette::history(r, Vec::new())
    });
    press(&mut world, Action::ArrangeToggle);
    world.gesture(|app| app.press("a"));
    assert!(arranging(&world));

    arrange(&mut world, "work/desktop_1", vec![accordion("b")]);
    super::palette::run_command(&mut world, "accordion stack");
    assert_eq!(
        accordions(&world),
        [("b".into(), true), ("b".into(), false)]
    );

    arrange(&mut world, "work/desktop_1", vec![accordion("d")]);
    super::palette::run_command(&mut world, "accordion stack");
    assert_eq!(accordions(&world).len(), 2);
    assert_eq!(
        notice(&world).as_deref(),
        Some("This tile is not in a stack.")
    );
}

/// A folded tile's place: its header's 30pt line in the 8pt gap around an island tile.
const FOLDED: f32 = 38.0;

#[test]
fn dragging_over_an_accordion_stack_hit_tests_against_folded_placement_and_hints_skip_folded_tiles()
{
    let mut world = start(vec![accordion("a")]);
    world.daemon.emit_frame(super::terminal::output_frame_to(
        "r-a",
        1,
        b"check https://folded.example/only-in-a\r\n",
    ));
    world.settle();
    arrange(&mut world, "work/desktop_1", vec![accordion("b")]);
    world.advance(Duration::from_secs(1));
    world.daemon.emit_frame(super::terminal::output_frame_to(
        "r-b",
        1,
        b"check https://open.example/in-b\r\n",
    ));
    world.settle();

    let [a, b, _c] = ["a", "b", "c"].map(|l| tile_rect(&world, l));
    assert_eq!(a[3], FOLDED);
    assert!(b[3] > FOLDED * 3.0);

    let target_in_folded_b = (b[0] + b[2] * 0.5, a[1] + FOLDED + 12.0);
    world.gesture(|app| app.drag_over(Target::key("tile.d.header"), target_in_folded_b));
    assert_eq!(
        world
            .screen()
            .get(Target::key("drag.target"))
            .name
            .as_deref(),
        Some("b top"),
        "point below folded header a hits open tile b, not un-folded bounds of a"
    );
    world.gesture(|app| app.key(rune::Key::Escape.into()));

    super::terminal_labels::hold(&mut world);
    assert!(
        world
            .screen()
            .find(Target::key("terminal.r-b.hints"))
            .is_some(),
        "open tile b receives Hints"
    );
    assert!(
        world
            .screen()
            .find(Target::key("terminal.r-a.hints"))
            .is_none(),
        "folded accordion tile a must not leak into Hints"
    );
    super::terminal_labels::lets_go(&mut world);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn focused_view_exits_arrange_guards_layout_actions_and_gates_palette_commands() {
    let mut world = start(vec![accordion("b")]);
    world.daemon.on("get_command_usage", |r| {
        super::palette::history(r, Vec::new())
    });

    let palette_titles = |world: &mut World, query: &str| -> Vec<String> {
        press(world, Action::UiCommandPalette);
        if !query.is_empty() {
            world.gesture(|app| app.type_text(query));
        }
        let titles = super::palette::titles(world);
        world.gesture(|app| app.key(rune::Key::Escape.into()));
        titles
    };

    assert!(
        palette_titles(&mut world, "accordion")
            .iter()
            .any(|t| t == "Unfold accordion stack"),
        "accordion stack offers dynamic Unfold title"
    );

    press(&mut world, Action::ArrangeToggle);
    assert!(arranging(&world));

    press(&mut world, Action::TerminalToggleMaximize);
    assert!(
        !arranging(&world),
        "entering View::Focused exits Arrange mode"
    );

    press(&mut world, Action::ArrangeToggle);
    assert!(
        !arranging(&world),
        "ArrangeToggle is refused while View::Focused is active"
    );

    let moves_before = sent(&world, "desktop_move_in_stack").len();
    let resizes_before = sent(&world, "desktop_set_split_ratio").len();
    let widths_before = sent(&world, "desktop_set_column_widths").len();
    let narrowest_before = sent(&world, "desktop_set_narrowest_cols").len();
    let accordions_before = accordions(&world).len();
    for action in [
        Action::MoveInStack { down: true },
        Action::ResizeTile {
            step: attn_app::Resize::Wider,
        },
        Action::ResizeTile {
            step: attn_app::Resize::Taller,
        },
        Action::AccordionStack {},
        Action::ShelfEqualizeStack,
        Action::ShelfFewerTiles,
        Action::ShelfMoreTiles,
    ] {
        world.gesture(|app| {
            app.runtime.update(|state, tx| {
                attn_app::dispatch(state, action.clone(), tx);
            });
        });
    }
    assert_eq!(sent(&world, "desktop_move_in_stack").len(), moves_before);
    assert_eq!(
        sent(&world, "desktop_set_split_ratio").len(),
        resizes_before
    );
    assert_eq!(
        sent(&world, "desktop_set_column_widths").len(),
        widths_before
    );
    assert_eq!(
        sent(&world, "desktop_set_narrowest_cols").len(),
        narrowest_before
    );
    assert_eq!(accordions(&world).len(), accordions_before);

    let focused_palette = palette_titles(&mut world, "arrange");
    assert!(
        !focused_palette.iter().any(|t| t == "Arrange tiles"),
        "desktop layout commands are hidden in palette while View::Focused: {focused_palette:?}"
    );

    world.gesture(|app| app.key(rune::Key::Escape.into()));
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(
            1,
            "b",
            Some(row([
                below(pane("a"), below(pane("b"), pane("c"))),
                pane("d"),
            ])),
        )],
    );
    assert!(
        palette_titles(&mut world, "accordion")
            .iter()
            .any(|t| t == "Fold accordion stack"),
        "non-accordion stack offers dynamic Fold title"
    );

    press(&mut world, Action::SessionGoToDashboard);
    let home_palette = palette_titles(&mut world, "arrange");
    assert!(
        !home_palette.iter().any(|t| t == "Arrange tiles"),
        "desktop layout commands are hidden in palette on View::Home: {home_palette:?}"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_split_from_a_tile_shown_alone_shows_the_new_shell_holding_the_keyboard() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    press(&mut world, Action::TerminalToggleMaximize);
    press(&mut world, Action::TerminalSplitVertical);
    let spawned = sent(&world, "spawn_session")[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut placed = desktop(1, "b", Some(row([pane("a"), pane("b")])));
    placed.panes[1].session_id = attn_protocol::SessionID::new(spawned);
    arrange(&mut world, "work/desktop_1", vec![placed]);

    assert!(shows(&world, "Agent a") && shows(&world, "Agent b"));
    let keyboard = world
        .automate("state", serde_json::json!({"of": "window"}))
        .unwrap()["keyboard"]["pane"]
        .clone();
    assert_eq!(keyboard, "b");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn sending_to_the_shelf_unstacks_holds_or_moves_the_tile_and_shows_the_next() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    press(&mut world, Action::ShelfSendToShelf);
    assert_eq!(
        notice(&world).as_deref(),
        Some("This is the only tile on screen.")
    );

    let stacked = row([below(pane("a"), pane("b")), pane("c")]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(stacked))],
    );
    press(&mut world, Action::ShelfSendToShelf);
    assert_eq!(
        sent(&world, "desktop_show_leaf"),
        [json(r#"{"desktop_id":"work/desktop_1","leaf_id":"b"}"#)]
    );
    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [json(
            r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_1","leaf_id":"a",
                "anchor_id":"c","edge":"right","activate":false}"#
        )]
    );

    arrange(&mut world, "work/desktop_1", vec![four_in_a_row("a")]);
    press(&mut world, Action::ShelfSendToShelf);
    assert_eq!(sent(&world, "desktop_show_leaf")[1]["leaf_id"], "b");
    assert_eq!(
        sent(&world, "desktop_move_leaf")[1],
        json(
            r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_1","leaf_id":"a",
                "anchor_id":"d","edge":"right","whole_column":true,"activate":false}"#
        )
    );

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(row([pane("a"), pane("b")])))],
    );
    press(&mut world, Action::ShelfSendToShelf);
    assert_eq!(sent(&world, "desktop_show_leaf")[2]["leaf_id"], "b");
    assert_eq!(
        sent(&world, "desktop_move_leaf").len(),
        2,
        "a held tile stays where it is in the row"
    );
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "b", Some(row([pane("a"), pane("b")])))],
    );
    assert!(!shows(&world, "Agent a"), "the window holds a off screen");
    assert!(off_screen(&world, "a").is_some());
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(row([pane("a"), pane("b")])))],
    );
    assert!(
        shows(&world, "Agent a") && shows(&world, "Agent b"),
        "a held tile comes back when it is active"
    );
    world.advance(Duration::from_secs(10));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn pop_out_window_stays_at_rest_without_main_pollers_and_recycles_cleanly() {
    let mut world = start(vec![desktop(
        1,
        "b",
        Some(row([popped(pane("a"), OUT), pane("b")])),
    )]);
    let key = only_window(&world).key;
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());

    let main_commits = world.runtime().stats.commits;
    let tile_commits = world.tile_runtime(&key).stats.commits;
    world.advance(Duration::from_secs(10));
    assert_eq!(world.runtime().stats.commits, main_commits);
    assert_eq!(world.tile_runtime(&key).stats.commits, tile_commits);
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
    assert!(
        world
            .tile_screen(&key)
            .find(Target::role("dialog"))
            .is_none()
    );

    let find =
        match Keymap::from_setting(None, attn_testkit::platform()).binding(&Action::TerminalFind) {
            Some(Binding::Chord(chord)) => key_event(&chord),
            other => panic!("TerminalFind has no single chord: {other:?}"),
        };
    world.tile_gesture(&key, |app| app.key(find));
    assert_eq!(
        world
            .tile_screen(&key)
            .focused()
            .and_then(|n| n.key)
            .as_deref(),
        Some("terminal.r-a.find.field")
    );

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "b", Some(row([pane("a"), pane("b")])))],
    );
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(
            1,
            "a",
            Some(row([pane("a"), popped(pane("b"), OUT)])),
        )],
    );
    let reused = only_window(&world).key;
    assert_eq!(reused, key);
    assert_eq!(
        world
            .tile_screen(&reused)
            .focused()
            .and_then(|n| n.key)
            .as_deref(),
        Some("terminal.r-b")
    );
    assert!(
        world
            .tile_screen(&reused)
            .find(Target::key("terminal.r-a.find.field"))
            .is_none()
    );
    world.tile_gesture(&reused, |app| app.type_text("ok"));
    assert_eq!(typed_into(&world, "r-b"), "ok");
    world.advance(Duration::from_secs(6));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}
