use crate::wire::mac;
use std::time::Duration;

use attn_app::whats_new::{BANNER_PREF, RELEASE, SEEN_PREF};
use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    Desktop, DesktopPane, InitialStateMessage, LaunchStep, Profile,
    ProfileArrangementChangedMessage, Session, SessionLaunch, SessionRegisteredMessage,
    SessionStateChangedMessage, SpawnResultMessage,
};
use attn_testkit::tree::{below, pane, row, tile};
use attn_testkit::{Daemon, Request, Target, World, key_event};
use rune::prefs::Prefs;
use serde_json::{Value, json};

/// Wide enough for two tiles at the narrowest width, and too narrow for three.
const TWO_FIT: (f32, f32) = (1600.0, 900.0);

fn agent(desktop: &str, id: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: desktop.into(),
        pane_id: id.into(),
        runtime_id: format!("r-{id}"),
        session_id: format!("s-{id}"),
        title: format!("Agent {id}"),
        kind: "agent".into(),
    }
}

fn session(id: &str) -> Session {
    Session {
        id: format!("s-{id}"),
        label: format!("Agent {id}"),
        directory: format!("/work/{id}"),
        profile_id: "work".into(),
        state: "idle".into(),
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
        profile_id: "work".into(),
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
        id: "work".into(),
        name: "Work".into(),
        current_desktop_id: current.into(),
        ..Profile::default()
    }
}

fn daemon(desktops: Vec<Desktop>) -> Daemon {
    Daemon::scripted().state(initial(desktops))
}

fn initial(desktops: Vec<Desktop>) -> InitialStateMessage {
    let sessions = desktops
        .iter()
        .flat_map(|d| d.panes.iter())
        .map(|p| session(&p.pane_id))
        .collect();
    InitialStateMessage {
        selected_profile_id: Some("work".into()),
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
fn sent(world: &World, cmd: &str) -> Vec<Value> {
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
fn up_and_down_step_through_desktops_in_their_order_round_the_end() {
    let mut second = desktop(2, "b", Some(pane("b")));
    second.order_key = "0".into();
    let world_desktops = vec![desktop(1, "a", Some(pane("a"))), second];
    let mut world = start(world_desktops);

    press(&mut world, Action::SessionNext);
    press(&mut world, Action::SessionPrev);
    let to: Vec<_> = sent(&world, "desktop_set_current")
        .iter()
        .map(|r| r["desktop_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(to, ["work/desktop_2", "work/desktop_2"]);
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
fn down_from_a_tile_beside_another_goes_by_the_zoomed_layout_while_the_tile_is_zoomed() {
    let mut below_ratio = below(row([pane("x"), pane("y")]), row([pane("p"), pane("q")]));
    below_ratio["children"][1]["ratio"] = 0.2.into();
    let mut world = start(vec![desktop(1, "x", Some(below_ratio))]);

    press(&mut world, Action::TerminalFocusDown);
    press(&mut world, Action::TerminalToggleZoom);
    press(&mut world, Action::TerminalFocusDown);
    let shown: Vec<_> = sent(&world, "desktop_show_leaf")
        .iter()
        .map(|r| r["leaf_id"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(shown, ["p", "q"]);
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
            state: "working".into(),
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

#[test]
fn a_palette_jump_and_a_sidebar_press_give_the_shown_agent_the_keyboard() {
    let tree = row([pane("a"), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    world.gesture(|app| app.click(Target::role("group").name("Agent a")));

    press(&mut world, Action::UiActionMenu);
    world.gesture(|app| app.click(Target::key("palette.row.agent:s-b")));
    world.gesture(|app| app.type_text("x"));
    world.gesture(|app| app.click(Target::key("sidebar.session.s-a")));
    world.gesture(|app| app.type_text("y"));

    let typed: Vec<_> = world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|r| r["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(typed, ["r-b", "r-a"]);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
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

fn with_active(mut desktop: Desktop, leaf: &str) -> Desktop {
    desktop.active_pane_id = leaf.into();
    desktop
}

#[test]
fn an_agent_the_person_picks_rings_when_it_lands_and_another_clients_show_does_not() {
    let first = || desktop(1, "a", Some(row([pane("a"), pane("b")])));
    let second = || desktop(2, "c", Some(pane("c")));
    let mut world = start(vec![first(), second()]);

    world.gesture(|app| app.click(Target::key("sidebar.session.s-b")));
    assert_eq!(
        ringing(&world),
        Vec::<String>::new(),
        "not before the daemon shows it"
    );
    let landed = world.record(60.0, 1.0, |daemon, _| {
        daemon.emit(ProfileArrangementChangedMessage {
            profile: profile("work/desktop_1"),
            desktops: vec![with_active(first(), "b"), second()],
            ..ProfileArrangementChangedMessage::new()
        })
    });
    let ring = super::shelf_layout::opacities(&landed, |path| path.contains("/tile.b.arrival."));
    assert_eq!(ring.first(), Some(&1.0), "{ring:?}");
    assert!(ring.windows(2).all(|p| p[1] <= p[0]), "it fades: {ring:?}");
    assert!(ring.len() <= 34, "and is gone after 0.55 s: {ring:?}");
    assert_eq!(ringing(&world), Vec::<String>::new());

    world.gesture(|app| app.click(Target::key("sidebar.session.s-b")));
    assert_eq!(
        ringing(&world),
        ["b"],
        "a pick of the tile on screen rings it again"
    );

    world.gesture(|app| app.click(Target::key("sidebar.session.s-c")));
    arrange(
        &mut world,
        "work/desktop_2",
        vec![with_active(first(), "b"), second()],
    );
    assert_eq!(
        ringing(&world),
        ["c"],
        "only the tile the last pick landed on rings"
    );

    arrange(&mut world, "work/desktop_1", vec![first(), second()]);
    assert_eq!(
        ringing(&world),
        Vec::<String>::new(),
        "another client's show does not"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn history_and_the_jump_to_waiting_ring_the_tile_they_land_on() {
    let first = || desktop(1, "a", Some(row([pane("a"), pane("b")])));
    let mut world = start(vec![first()]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![with_active(first(), "b")],
    );

    press(&mut world, Action::SessionHistoryBack);
    arrange(&mut world, "work/desktop_1", vec![first()]);
    assert_eq!(ringing(&world), ["a"]);
    world.advance(Duration::from_secs(1));

    press(&mut world, Action::SessionHistoryForward);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![with_active(first(), "b")],
    );
    assert_eq!(ringing(&world), ["b"]);
    world.advance(Duration::from_secs(1));

    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            state: "waiting_input".into(),
            turn_owed: Some(true),
            turn_opened_at: Some(super::queue::ago(5)),
            ..session("a")
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    press(&mut world, Action::SessionJumpToWaiting);
    arrange(&mut world, "work/desktop_1", vec![first()]);
    assert_eq!(ringing(&world), ["a"]);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn tiles_that_join_the_shown_desktop_ring_while_the_keyboard_stays_where_it_was() {
    let one = desktop(1, "a", Some(row([pane("a")])));
    let mut world = World::start_sized(daemon(vec![one]), THREE_FIT);
    world.open_desktop();
    world.gesture(|app| app.click(Target::role("group").name("Agent a")));
    world.advance(Duration::from_secs(1));

    for (n, joined) in ["b", "c"].into_iter().enumerate() {
        let leaves = ["a", "b", "c"][..n + 2].iter().map(|l| pane(l));
        world.daemon.emit(attn_protocol::SessionRegisteredMessage {
            session: session(joined),
            ..attn_protocol::SessionRegisteredMessage::new()
        });
        arrange(
            &mut world,
            "work/desktop_1",
            vec![desktop(1, "a", Some(row(leaves)))],
        );
        assert_eq!(ringing(&world), [joined]);
        world.gesture(|app| app.type_text("x"));
        world.advance(Duration::from_secs(1));
        assert_eq!(ringing(&world), Vec::<String>::new());
    }
    let typed: Vec<_> = world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|r| r["id"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(typed, ["r-a", "r-a"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_tile_column_takes_its_most_recently_used_tile_when_arrows_reach_it() {
    let tree = row([below(pane("a"), pane("b")), pane("c")]);
    let mut world = start(vec![desktop(1, "b", Some(tree.clone()))]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "c", Some(tree))],
    );

    press(&mut world, Action::TerminalFocusLeft);
    assert_eq!(sent(&world, "desktop_show_leaf")[0]["leaf_id"], "b");
    assert!(world.runtime_is_at_rest());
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
    assert!(sent(&world, "desktop_show_session").is_empty());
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
fn a_split_is_placed_by_its_spawn_and_its_shell_takes_the_keyboard_once_it_shows() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    press(&mut world, Action::TerminalSplitVertical);
    let spawned = sent(&world, "spawn_session")[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let desktop_traffic: Vec<_> = world
        .daemon
        .sent()
        .iter()
        .filter_map(|r| r["cmd"].as_str().map(str::to_owned))
        .filter(|cmd| cmd.starts_with("desktop_"))
        .collect();
    assert_eq!(desktop_traffic, ["desktop_set_current"]);

    let mut placed = desktop(1, "n", Some(row([pane("a"), pane("n")])));
    placed.panes[1].session_id = spawned;
    arrange(&mut world, "work/desktop_1", vec![placed]);
    world.gesture(|app| app.type_text("x"));

    let typed: Vec<_> = world
        .daemon
        .sent_of("pty_input")
        .iter()
        .map(|r| r["id"].clone())
        .collect();
    assert_eq!(typed, ["r-n"]);
}

#[test]
fn a_split_whose_launch_fails_on_its_tile_says_why_there_alone() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    press(&mut world, Action::TerminalSplitVertical);
    let request = world.daemon.sent_of("spawn_session")[0].clone();
    let id = request["id"].as_str().unwrap().to_owned();
    let mut placed = desktop(1, "n", Some(row([pane("a"), pane("n")])));
    placed.panes[1].session_id = id.clone();
    arrange(&mut world, "work/desktop_1", vec![placed]);
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            id: id.clone(),
            agent: "shell".into(),
            state: "launching".into(),
            launch: Some(SessionLaunch {
                steps: vec![LaunchStep {
                    kind: "terminal".into(),
                    label: "Start shell".into(),
                    state: "failed".into(),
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
        id: id.into(),
        agent: "shell".into(),
        state: if launch.is_some() {
            "launching"
        } else {
            "idle"
        }
        .into(),
        launch,
        ..session("n")
    }
}

fn starting_shell(state: &str) -> SessionLaunch {
    SessionLaunch {
        steps: vec![LaunchStep {
            kind: "terminal".into(),
            label: "Start shell".into(),
            state: state.into(),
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
    placed.panes[1].session_id = id.clone();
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

#[test]
fn keys_typed_into_a_split_whose_shell_fails_to_start_are_dropped() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    let id = split_while_its_shell_starts(&mut world);
    world.gesture(|app| app.type_text("ls"));

    launch_becomes(&mut world, &id, Some(starting_shell("failed")));
    launch_becomes(&mut world, &id, Some(starting_shell("running")));
    launch_becomes(&mut world, &id, None);
    world.gesture(|app| app.type_text("pwd"));

    assert_eq!(
        typed_into(&world, "r-n"),
        "pwd",
        "the keys typed before the failure are gone, and the started shell takes new ones"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

/// The desktops once the split's pane n holds session `id`, with a second desktop to switch to.
fn split_beside_a_second(id: &str) -> Vec<Desktop> {
    let mut first = desktop(1, "n", Some(row([pane("a"), pane("n")])));
    first.panes[1].session_id = id.to_owned();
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
fn keys_typed_into_a_starting_tile_reach_its_shell_once_after_a_desktop_switch_there_and_back() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    let id = split_while_its_shell_starts(&mut world);
    world.gesture(|app| app.type_text("ls"));

    switch_desktop(&mut world, 2, &id);
    switch_desktop(&mut world, 1, &id);
    launch_becomes(&mut world, &id, None);
    world.gesture(|app| app.type_text("pwd"));

    assert_eq!(typed_into(&world, "r-n"), "lspwd");
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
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
        d.panes[1].session_id = id.clone();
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
fn a_shell_opened_below_stacks_a_fourth_tile_in_a_column_of_three() {
    let tree = row([below(pane("a"), below(pane("b"), pane("c")))]);
    let mut world = start(vec![desktop(1, "c", Some(tree))]);

    press(&mut world, Action::TerminalSplitHorizontal);
    let placement = &sent(&world, "spawn_session")[0]["placement"];
    assert_eq!(placement["direction"], "horizontal");
    assert_eq!(notice(&world), None);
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

/// The tiles that show the spotlight's corner marks.
pub(super) fn spotlit(world: &World) -> Vec<String> {
    marked_by(world, ".spotlight.top")
}

/// The tiles that show the rail down their left edge.
fn railed(world: &World) -> Vec<String> {
    marked_by(world, ".rail")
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

/// The description the palette gives each Tile focus command, by style.
fn tile_focus_descriptions(world: &mut World) -> Vec<(String, String)> {
    press(world, Action::UiCommandPalette);
    world.gesture(|app| app.type_text("tile focus"));
    let rows = ["dim", "rail", "spotlight"]
        .map(|style| {
            let row = world.screen().get(Target::key(format!(
                "palette.row.command:tile-focus-{style}"
            )));
            (style.to_owned(), row.description.unwrap_or_default())
        })
        .to_vec();
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        })
    });
    rows
}

#[test]
fn the_tile_focus_style_chosen_in_the_palette_marks_the_active_tile_and_outlives_a_relaunch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    let mut prefs = Prefs::at(&path);
    for key in [SEEN_PREF, BANNER_PREF] {
        prefs.set(key, &RELEASE.to_owned()).unwrap();
    }
    let launch = || {
        let tiles = desktop(1, "a", Some(row([pane("a"), pane("b")])));
        let daemon = super::palette::daemon(initial(vec![tiles]), vec![]);
        let mut world = World::start_sized_with_prefs(daemon, TWO_FIT, Prefs::at(&path));
        world.open_desktop();
        world.advance(Duration::from_secs(1));
        world
    };
    let current = |style: &str| {
        ["dim", "rail", "spotlight"]
            .map(|s| {
                let description = if s == style {
                    "Current tile focus style".to_owned()
                } else {
                    format!("Use {s} to mark the selected tile")
                };
                (s.to_owned(), description)
            })
            .to_vec()
    };
    let none = Vec::<String>::new();

    let mut world = launch();
    assert_eq!(
        (spotlit(&world), railed(&world)),
        (vec!["a".to_owned()], none.clone())
    );
    assert_eq!(tile_focus_descriptions(&mut world), current("spotlight"));

    super::palette::run_command(&mut world, "tile focus: rail");
    world.advance(Duration::from_secs(1));
    assert_eq!(
        (spotlit(&world), railed(&world)),
        (none.clone(), vec!["a".to_owned()])
    );
    assert_eq!(
        veil(&world, "b"),
        0.42,
        "every style veils the inactive agents"
    );

    super::palette::run_command(&mut world, "tile focus: dim");
    world.advance(Duration::from_secs(1));
    assert_eq!(
        (spotlit(&world), railed(&world)),
        (none.clone(), none.clone())
    );
    assert_eq!(veil(&world, "b"), 0.42);
    assert!(world.runtime_is_at_rest());
    drop(world);

    let mut relaunched = launch();
    assert_eq!(
        (spotlit(&relaunched), railed(&relaunched)),
        (none.clone(), none.clone())
    );
    assert_eq!(tile_focus_descriptions(&mut relaunched), current("dim"));
    super::palette::run_command(&mut relaunched, "tile focus: spotlight");
    relaunched.advance(Duration::from_secs(1));
    assert_eq!(
        (spotlit(&relaunched), railed(&relaunched)),
        (vec!["a".to_owned()], none)
    );
    assert!(relaunched.runtime_is_at_rest());
}

#[test]
fn the_active_agent_is_spotlit_while_the_others_are_veiled_and_only_focus_draws_a_border() {
    let first = || desktop(1, "a", Some(row([pane("a"), pane("b")])));
    let mut world = start(vec![first()]);
    world.advance(Duration::from_secs(1));
    assert_eq!((veil(&world, "a"), veil(&world, "b")), (0.0, 0.42));
    assert_eq!(spotlit(&world), ["a"]);

    arrange(
        &mut world,
        "work/desktop_1",
        vec![with_active(first(), "b")],
    );
    world.advance(Duration::from_secs(1));
    assert_eq!((veil(&world, "a"), veil(&world, "b")), (0.42, 0.0));
    assert_eq!(spotlit(&world), ["b"]);

    press(&mut world, Action::TerminalToggleZoom);
    world.advance(Duration::from_secs(1));
    assert_eq!(
        veil(&world, "a"),
        0.28,
        "zoom veils the others more lightly"
    );
    assert_eq!(spotlit(&world), ["b"]);
    press(&mut world, Action::TerminalToggleZoom);

    let ringed = |world: &World| {
        let pose = world
            .runtime()
            .presented_pose("tile.b")
            .expect("b is drawn");
        pose.shadows().iter().any(|s| s.spread == 1.0 && !s.inset)
    };
    assert!(!ringed(&world), "a tile in the row has no border");
    press(&mut world, Action::TerminalToggleMaximize);
    world.advance(Duration::from_secs(1));
    assert!(ringed(&world), "the tile shown alone in focus has one");
    assert_eq!(
        spotlit(&world),
        Vec::<String>::new(),
        "alone, nothing needs telling apart"
    );
    press(&mut world, Action::TerminalToggleMaximize);
    world.advance(Duration::from_secs(1));
    assert_eq!(spotlit(&world), ["b"]);
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_tile_that_is_not_an_agent_fades_while_another_is_active_and_less_under_zoom() {
    let tree = row([pane("a"), tile("m", "markdown")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    let faded = |world: &mut World| {
        world.advance(Duration::from_secs(1));
        let (_, opacity) = world.runtime().presented("tile.m").expect("m is drawn");
        (opacity * 100.0).round() / 100.0
    };
    assert_eq!(faded(&mut world), 0.58);
    press(&mut world, Action::TerminalToggleZoom);
    assert_eq!(faded(&mut world), 0.72);
    press(&mut world, Action::TerminalToggleZoom);
    assert_eq!(faded(&mut world), 0.58);
    assert!(world.runtime_is_at_rest());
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
            selected_profile_id: Some("work".into()),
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
                session: "s-a".into(),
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
fn an_agent_shown_alone_hides_the_sidebar_and_a_document_shown_alone_keeps_it() {
    let tree = row([pane("a"), tile("m", "markdown")]);
    let mut world = start(vec![desktop(1, "a", Some(tree.clone()))]);
    let row_width = width(&world, "a") + width(&world, "m");

    press(&mut world, Action::TerminalToggleMaximize);
    assert!(!sidebar_shows(&world));
    assert!(
        width(&world, "a") > row_width,
        "the agent takes the sidebar's room"
    );
    press(&mut world, Action::TerminalToggleMaximize);
    assert!(sidebar_shows(&world));

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "m", Some(tree))],
    );
    press(&mut world, Action::TerminalToggleMaximize);
    assert!(!shows(&world, "Agent a") && sidebar_shows(&world));
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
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
    placed.panes[1].session_id = spawned;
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
fn a_tile_goes_by_its_sessions_name_as_renamed_and_a_document_by_its_file() {
    let tree = row([pane("a"), document("plan", "a")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    assert!(shows(&world, "Agent a") && shows(&world, "plan.md"));

    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            label: "nightly docs sweep".into(),
            ..session("a")
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();

    assert!(shows(&world, "nightly docs sweep"));
    assert!(!shows(&world, "Agent a"));
    assert!(world.runtime_is_at_rest());
}

fn key_label(action: Action) -> String {
    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    keymap.label(keymap.binding(&action).expect("the action has a key"))
}

fn header_label(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

#[test]
fn an_agents_header_shows_its_state_beside_its_name_and_its_pencil_renames_the_session() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            state: "waiting_input".into(),
            agent: "claude".into(),
            ..session("a")
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    let state = world.screen().get(Target::key("tile.a.state"));
    assert_eq!(state.value.as_deref(), Some("waiting_input"));

    assert_eq!(
        header_label(&world, "tile.a.rename").as_deref(),
        Some("Rename session Agent a")
    );
    world.gesture(|app| app.click(Target::key("tile.a.rename")));
    let field = world.screen().get(Target::key("session.rename.field"));
    assert_eq!(field.value.as_deref(), Some("Agent a"));
    world.gesture(|app| app.type_text("ledger sweep"));
    world.gesture(|app| app.press("enter"));
    let renamed: Vec<_> = sent(&world, "rename_session");
    assert_eq!(
        renamed,
        [json(r#"{"session_id":"s-a","label":"ledger sweep"}"#)]
    );
}

#[test]
fn the_header_focuses_its_agent_until_return_to_row_and_leaving_the_desktop_ends_focus() {
    let tree = row([pane("a"), pane("b")]);
    let both = || {
        vec![
            desktop(1, "a", Some(row([pane("a"), pane("b")]))),
            desktop(2, "c", Some(pane("c"))),
        ]
    };
    let mut world = start(vec![
        desktop(1, "a", Some(tree)),
        desktop(2, "c", Some(pane("c"))),
    ]);
    assert_eq!(
        header_label(&world, "tile.b.focus").as_deref(),
        Some(
            format!(
                "Focus agent Agent b ({})",
                key_label(Action::TerminalToggleMaximize)
            )
            .as_str()
        )
    );

    world.gesture(|app| app.click(Target::key("tile.b.focus")));
    assert!(shows(&world, "Agent b") && !shows(&world, "Agent a"));
    assert_eq!(
        sent(&world, "desktop_show_leaf")[0]["leaf_id"],
        "b",
        "the focused agent becomes the active tile"
    );
    let keyboard = world
        .automate("state", serde_json::json!({"of": "window"}))
        .unwrap()["keyboard"]["pane"]
        .clone();
    assert_eq!(keyboard, "b", "the focused agent takes the keyboard");
    assert!(header_label(&world, "tile.b.focus").is_none());
    world.gesture(|app| app.click(Target::key("tile.b.return")));
    assert!(shows(&world, "Agent a") && shows(&world, "Agent b"));
    assert!(header_label(&world, "tile.b.return").is_none());

    world.gesture(|app| app.click(Target::key("tile.a.focus")));
    arrange(&mut world, "work/desktop_2", both());
    arrange(&mut world, "work/desktop_1", both());
    assert!(shows(&world, "Agent a") && shows(&world, "Agent b"));
    assert!(header_label(&world, "tile.a.focus").is_some());
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_document_tiles_header_focuses_it_and_every_tiles_header_closes_it() {
    let mut world = start(vec![desktop(
        1,
        "a",
        Some(row([pane("a"), tile("m", "markdown")])),
    )]);
    assert_eq!(
        header_label(&world, "tile.m.focus").as_deref(),
        Some("Focus document")
    );
    assert_eq!(
        header_label(&world, "tile.m.close").as_deref(),
        Some("Close tile")
    );
    assert!(
        header_label(&world, "tile.a.close").is_none(),
        "an agent's header has no close button"
    );

    world.gesture(|app| app.click(Target::key("tile.m.focus")));
    assert!(shows(&world, "markdown") && !shows(&world, "Agent a"));
    assert_eq!(sent(&world, "desktop_show_leaf")[0]["leaf_id"], "m");
    assert!(header_label(&world, "tile.m.focus").is_none());
    world.gesture(|app| app.click(Target::key("tile.m.return")));
    assert!(shows(&world, "markdown") && shows(&world, "Agent a"));

    world.gesture(|app| app.click(Target::key("tile.m.close")));
    assert_eq!(
        sent(&world, "desktop_remove_leaf"),
        [json(r#"{"desktop_id":"work/desktop_1","leaf_id":"m"}"#)]
    );

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(
            1,
            "w",
            Some(row([pane("a"), tile("w", "browser")])),
        )],
    );
    assert!(
        header_label(&world, "tile.w.focus").is_none(),
        "only a document's header has a focus button"
    );
    world.gesture(|app| app.click(Target::key("tile.w.close")));
    assert_eq!(
        sent(&world, "desktop_remove_leaf")[1],
        json(r#"{"desktop_id":"work/desktop_1","leaf_id":"w"}"#)
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_agents_header_shows_its_short_session_id_and_copies_the_whole_id() {
    let session = "3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f";
    let mut work = desktop(1, "a", Some(pane("a")));
    work.panes[0].session_id = session.into();
    let mut world = start(vec![work]);
    let id = world.screen().get(Target::key("tile.a.id"));
    assert_eq!(id.name.as_deref(), Some("Copy session id ag-7yd2rk"));

    world.gesture(|app| app.click(Target::key("tile.a.id")));
    assert_eq!(
        world.clipboard.text().map(|t| t.to_string()).as_deref(),
        Some(session)
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn close_removes_a_document_tile_and_ends_a_terminal_tile() {
    let tree = row([pane("a"), tile("m", "markdown")]);
    let mut world = start(vec![desktop(1, "m", Some(tree.clone()))]);
    assert!(shows(&world, "markdown"));

    press(&mut world, Action::SessionClose);
    assert_eq!(
        sent(&world, "desktop_remove_leaf"),
        [json(r#"{"desktop_id":"work/desktop_1","leaf_id":"m"}"#)]
    );
    assert!(sent(&world, "desktop_close_tile").is_empty());

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(pane("a")))],
    );
    press(&mut world, Action::SessionClose);
    assert_eq!(
        sent(&world, "desktop_close_tile"),
        [json(r#"{"desktop_id":"work/desktop_1","tile_id":"a"}"#)]
    );
    assert!(world.runtime_is_at_rest());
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

#[test]
fn clicking_a_tile_makes_it_the_active_tile_and_gives_it_the_keyboard() {
    let tree = row([pane("a"), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);

    world.gesture(|app| app.click(Target::role("group").name("Agent b")));
    assert_eq!(
        sent(&world, "desktop_show_leaf"),
        [json(r#"{"desktop_id":"work/desktop_1","leaf_id":"b"}"#)]
    );
    let keyboard = world
        .automate("state", serde_json::json!({"of": "window"}))
        .unwrap()["keyboard"]["pane"]
        .clone();
    assert_eq!(keyboard, "b");
    assert!(world.runtime_is_at_rest());
}

#[test]
fn palette_rows_go_to_a_desktop_open_a_tile_and_move_an_agent_with_its_delegates() {
    let mut world = start(vec![
        desktop(1, "a", Some(row([pane("a"), tile("m", "markdown")]))),
        desktop(2, "b", Some(pane("b"))),
    ]);

    world.gesture(|app| {
        app.update(|state, tx| {
            let actions = [
                Action::GoToDesktop {
                    desktop: "work/desktop_2".into(),
                },
                Action::OpenTile {
                    desktop: "work/desktop_1".into(),
                    tile: "m".into(),
                },
                Action::MoveWithDelegates {
                    desktop: "work/desktop_2".into(),
                },
            ];
            for action in actions {
                attn_app::dispatch(state, action, tx);
            }
        })
    });

    assert_eq!(
        sent(&world, "desktop_set_current"),
        [json(
            r#"{"profile_id":"work","desktop_id":"work/desktop_2"}"#
        )]
    );
    assert_eq!(
        sent(&world, "desktop_show_leaf"),
        [json(r#"{"desktop_id":"work/desktop_1","leaf_id":"m"}"#)]
    );
    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [json(
            r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_2","leaf_id":"a","with_delegates":true}"#
        )]
    );
    assert!(world.runtime_is_at_rest());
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

#[test]
fn the_shelf_names_every_column_in_row_order_and_says_which_are_on_screen() {
    let tree = row([pane("a"), pane("b"), below(pane("c"), pane("e")), pane("d")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);

    let entries: Vec<(String, String)> = world
        .screen()
        .all(Target::role("button"))
        .into_iter()
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with("shelf.entry."))
        })
        .map(|n| (n.name.unwrap_or_default(), n.value.unwrap_or_default()))
        .collect();
    let entry = |name: &str, said: &str| (name.to_owned(), said.to_owned());
    assert_eq!(
        entries,
        [
            entry("Agent a", "current"),
            entry("Agent b", "on screen"),
            entry("Agent c + Agent e", ""),
            entry("Agent d", ""),
        ]
    );

    let two = row([pane("a"), pane("b")]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(two))],
    );
    assert!(
        world.screen().find(Target::key("shelf.entry.b")).is_some(),
        "the shelf stays when every column shows"
    );

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(pane("a")))],
    );
    assert!(
        world.screen().find(Target::key("shelf")).is_none(),
        "no shelf for one tile"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_entry_says_when_its_agent_needs_you() {
    let desktops = vec![four_in_a_row("a")];
    let mut sessions: Vec<Session> = ["a", "b", "c", "d"].map(session).to_vec();
    sessions[3].state = "waiting_input".into();
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![profile("work/desktop_1")]),
        desktops: Some(desktops),
        sessions: Some(sessions),
        ..InitialStateMessage::new()
    });
    let mut world = World::start_sized(daemon, TWO_FIT);
    world.open_desktop();

    assert_eq!(
        off_screen(&world, "d").unwrap().value.as_deref(),
        Some("needs you")
    );
    assert_eq!(off_screen(&world, "c").unwrap().value.as_deref(), Some(""));
}

fn document(id: &str, owner: &str) -> Value {
    let mut doc = tile(id, "markdown");
    doc["tile_session_id"] = format!("s-{owner}").into();
    doc["tile_params"] = format!("{{\"path\":\"/work/{id}.md\"}}").into();
    doc
}

#[test]
fn a_document_arriving_beside_an_agent_off_screen_waits_unseen_for_the_next_jump_on_an_entry_that_flashes()
 {
    let mut world = start(vec![four_in_a_row("a")]);

    let arrived = row([
        pane("a"),
        pane("b"),
        pane("c"),
        pane("d"),
        document("doc", "d"),
    ]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(arrived))],
    );

    assert_eq!(shown(&world), ["a", "b"], "the screen stays where it was");
    assert_eq!(
        off_screen(&world, "doc").unwrap().value.as_deref(),
        Some("needs you, arrived")
    );
    world.advance(Duration::from_secs(1));
    assert_eq!(
        off_screen(&world, "doc").unwrap().value.as_deref(),
        Some("needs you"),
        "the flash is over and the document is still unseen"
    );

    press(&mut world, Action::SessionGoToDashboard);
    assert!(!shows(&world, "Agent a"));
    press(&mut world, Action::SessionJumpToWaiting);
    assert_eq!(
        sent(&world, "desktop_show_leaf"),
        [json(r#"{"desktop_id":"work/desktop_1","leaf_id":"doc"}"#)],
        "the next waiting thing is the unseen document"
    );
    assert!(
        shows(&world, "Agent a"),
        "the jump leaves Home for its desktop"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_document_arriving_before_its_desktop_first_shows_waits_unseen() {
    let mut world = World::start_sized(daemon(vec![four_in_a_row("a")]), TWO_FIT);

    let arrived = row([
        pane("a"),
        pane("b"),
        pane("c"),
        pane("d"),
        document("doc", "d"),
    ]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(arrived))],
    );
    world.open_desktop();

    assert_eq!(
        off_screen(&world, "doc").unwrap().value.as_deref(),
        Some("needs you, arrived")
    );
    world.advance(Duration::from_secs(1));
    assert_eq!(
        off_screen(&world, "doc").unwrap().value.as_deref(),
        Some("needs you")
    );
    assert!(world.runtime_is_at_rest());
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

#[test]
fn a_click_on_an_entry_shows_its_columns_last_used_tile_where_it_is() {
    let tree = || row([pane("a"), pane("b"), pane("d"), below(pane("c"), pane("e"))]);
    let shows_leaf = |leaf: &str| {
        json(&format!(
            r#"{{"desktop_id":"work/desktop_1","leaf_id":"{leaf}"}}"#
        ))
    };
    let mut world = start(vec![desktop(1, "e", Some(tree()))]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(tree()))],
    );
    assert!(shows(&world, "Agent a") && off_screen(&world, "c").is_some());

    click(&mut world, "shelf.entry.c");
    assert_eq!(sent(&world, "desktop_show_leaf"), [shows_leaf("e")]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "e", Some(tree()))],
    );
    assert!(shows(&world, "Agent e") && shows(&world, "Agent d"));

    click(&mut world, "shelf.entry.d");
    assert_eq!(
        sent(&world, "desktop_show_leaf"),
        [shows_leaf("e"), shows_leaf("d")]
    );
    assert!(sent(&world, "desktop_move_leaf").is_empty());
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_screen_keeps_where_it_starts_while_the_active_tile_stays_on_it() {
    let mut world = start(vec![four_in_a_row("a")]);

    arrange(&mut world, "work/desktop_1", vec![four_in_a_row("c")]);
    assert!(shows(&world, "Agent b") && shows(&world, "Agent c"));
    arrange(&mut world, "work/desktop_1", vec![four_in_a_row("b")]);
    assert!(
        shows(&world, "Agent b") && shows(&world, "Agent c"),
        "the screen does not slide back to a"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn carrying_moves_the_active_column_one_place_and_says_when_it_is_at_the_end() {
    let mut world = start(vec![four_in_a_row("a")]);

    press(&mut world, Action::ShelfCarryRight);
    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [json(
            r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_1","leaf_id":"a",
                "anchor_id":"b","edge":"right","whole_column":true}"#
        )]
    );

    press(&mut world, Action::ShelfCarryLeft);
    assert_eq!(
        notice(&world).as_deref(),
        Some("This tile is already at the start of the row.")
    );
    assert_eq!(sent(&world, "desktop_move_leaf").len(), 1);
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
fn the_shelf_hides_in_focus_mode_and_on_home() {
    let mut world = start(vec![four_in_a_row("a")]);
    assert!(world.screen().find(Target::key("shelf")).is_some());

    press(&mut world, Action::TerminalToggleMaximize);
    assert!(world.screen().find(Target::key("shelf")).is_none());
    press(&mut world, Action::TerminalToggleMaximize);
    press(&mut world, Action::TerminalToggleZoom);
    assert!(
        world.screen().find(Target::key("shelf")).is_some(),
        "zoom keeps the shelf"
    );
}

fn width_label(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("shelf.width.label"))
        .and_then(|n| n.name)
}

#[test]
fn fewer_and_more_tiles_step_the_narrowest_width_and_say_where_they_stop() {
    let mut world = start(vec![four_in_a_row("a")]);

    press(&mut world, Action::ShelfFewerTiles);
    assert_eq!(
        sent(&world, "desktop_set_narrowest_cols"),
        [json(r#"{"desktop_id":"work/desktop_1","cols":76}"#)],
        "76 columns is the first step that shows fewer than two tiles"
    );
    assert_eq!(width_label(&world).as_deref(), Some("2 tiles"));
    world.advance(Duration::from_millis(1500));
    assert_eq!(width_label(&world), None);

    press(&mut world, Action::ShelfMoreTiles);
    assert_eq!(
        notice(&world).as_deref(),
        Some(
            "3 tiles at the narrowest width (57 cols, 513px) need 1539px. Tiles have 1360px here. Closing the sidebar would make room."
        )
    );
    assert_eq!(sent(&world, "desktop_set_narrowest_cols").len(), 1);
    world.advance(Duration::from_secs(10));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn more_tiles_forgets_a_dragged_width_when_only_it_keeps_a_tile_off_screen() {
    let mut wide = pane("b");
    wide["wanted_cols"] = 120.into();
    let tree = row([pane("a"), wide, pane("c")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    assert!(
        !shows(&world, "Agent b"),
        "b's dragged width does not fit beside a"
    );

    press(&mut world, Action::ShelfMoreTiles);
    assert_eq!(
        sent(&world, "desktop_set_wanted_cols"),
        [json(
            r#"{"desktop_id":"work/desktop_1","leaf_id":"b","cols":0,"area_cols":0}"#
        )]
    );
    assert!(
        sent(&world, "desktop_set_narrowest_cols").is_empty(),
        "the width it steps to is the one it has"
    );
    assert!(shows(&world, "Agent a") && shows(&world, "Agent b"));
    let label = world.screen().get(Target::key("shelf.width.label"));
    assert_eq!(label.name.as_deref(), Some("2 tiles"));
    assert!(
        world
            .screen()
            .to_string()
            .contains("Cleared the dragged width")
    );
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
fn fewer_tiles_widens_the_current_desktop_alone() {
    let mut world = start(vec![four_in_a_row("a"), second_row()]);
    assert_eq!(tiles_shown(&world), 2);

    press(&mut world, Action::ShelfFewerTiles);
    assert_eq!(
        sent(&world, "desktop_set_narrowest_cols"),
        [json(r#"{"desktop_id":"work/desktop_1","cols":76}"#)]
    );
    assert!(
        sent(&world, "set_setting").is_empty(),
        "the home's width stays as it is"
    );
    let stepped = vec![with_narrowest(four_in_a_row("a"), Some(76)), second_row()];
    arrange(&mut world, "work/desktop_1", stepped.clone());
    assert_eq!(tiles_shown(&world), 1);

    arrange(&mut world, "work/desktop_2", stepped);
    assert_eq!(tiles_shown(&world), 2, "desktop 2 keeps the home's width");
    world.advance(Duration::from_secs(10));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_desktop_without_its_own_width_follows_the_home_and_the_palette_clears_one_that_has_it() {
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
        [json(r#"{"desktop_id":"work/desktop_1","cols":0}"#)]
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

#[test]
fn the_screen_returns_to_where_it_started_after_a_width_change() {
    let mut world = start(vec![four_in_a_row("a")]);
    arrange(&mut world, "work/desktop_1", vec![four_in_a_row("b")]);
    assert_eq!(shown(&world), ["a", "b"]);

    let narrowest = |world: &mut World, cols: &str| {
        world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
            settings: Some([("narrowest_tile_cols".to_owned(), cols.to_owned())].into()),
            ..attn_protocol::SettingsUpdatedMessage::new()
        });
        world.settle();
    };
    narrowest(&mut world, "76");
    assert_eq!(shown(&world), ["b"]);
    narrowest(&mut world, "66");
    assert_eq!(shown(&world), ["a", "b"]);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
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
                state: "waiting_input".into(),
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
fn an_entry_dragged_onto_a_short_tiles_top_edge_stacks_its_whole_column_there() {
    let tree = row([pane("a"), pane("b"), below(pane("c"), pane("e"))]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);

    let to = in_tile(&world, "b", 0.5, 0.1);
    drag(&mut world, "shelf.entry.c", to);

    let moves = sent(&world, "desktop_move_leaf");
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0]["anchor_id"], "b");
    assert_eq!(moves[0]["edge"], "top");
    assert_eq!(moves[0]["whole_column"], true);
    assert_eq!(
        keyboard(&mut world),
        "c",
        "the brought tile takes the keyboard"
    );
    assert_eq!(notice(&world), None);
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
fn a_header_dropped_on_an_entry_moves_the_tile_beside_that_column() {
    let mut world = start(vec![four_in_a_row("a")]);

    let [x, y, w, _] = world.runtime().presented("shelf.entry.d").unwrap().0;
    drag(&mut world, "tile.b.header", (x + w * 0.75, y + 4.0));
    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [json(
            r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_1","leaf_id":"b",
                "anchor_id":"d","edge":"right"}"#
        )]
    );
    assert_eq!(
        sent(&world, "desktop_show_leaf"),
        [json(r#"{"desktop_id":"work/desktop_1","leaf_id":"b"}"#)],
        "the dropped tile becomes the active one"
    );
}

#[test]
fn an_entry_dropped_on_another_reorders_the_shelf_without_changing_the_screen() {
    let mut world = start(vec![four_in_a_row("a")]);

    let [x, y, w, _] = world.runtime().presented("shelf.entry.d").unwrap().0;
    drag(&mut world, "shelf.entry.c", (x + w * 0.75, y + 4.0));
    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [json(
            r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_1","leaf_id":"c",
                "anchor_id":"d","edge":"right","whole_column":true,"activate":false}"#
        )]
    );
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

#[test]
fn an_agent_alone_on_its_desktop_does_not_drag() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);

    let to = in_tile(&world, "a", 0.9, 0.5);
    world.gesture(|app| app.drag_over(Target::key("tile.a.header"), to));
    assert!(world.screen().find(Target::key("drag.ghost")).is_none());
    world.gesture(|app| app.release(to));
    assert!(sent(&world, "desktop_move_leaf").is_empty());
}

fn two_desktops() -> Vec<Desktop> {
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
fn a_drag_resting_on_a_sidebar_desktop_switches_to_it_and_lands_on_its_tiles() {
    let mut world = start(two_desktops());

    let over = in_sidebar(&world, 2);
    world.gesture(|app| app.drag_over(Target::key("tile.a.header"), over));
    world.advance(Duration::from_millis(200));
    assert!(sent(&world, "desktop_set_current").is_empty());
    world.advance(Duration::from_millis(200));
    assert_eq!(
        sent(&world, "desktop_set_current"),
        [json(
            r#"{"profile_id":"work","desktop_id":"work/desktop_2"}"#
        )]
    );

    arrange(&mut world, "work/desktop_2", two_desktops());
    assert!(shows(&world, "Agent x"));
    assert!(
        world.screen().find(Target::key("drag.ghost")).is_some(),
        "the drag carries on over the desktop it switched to"
    );
    let over = in_sidebar(&world, 2);
    world.gesture(|app| app.move_to((over.0 + 5.0, over.1)));
    world.advance(Duration::from_secs(1));
    assert_eq!(
        sent(&world, "desktop_set_current").len(),
        1,
        "resting on the desktop the window shows switches nothing"
    );
    let to = in_tile(&world, "y", 0.9, 0.5);
    world.gesture(|app| {
        app.move_to(to);
        app.release(to);
    });

    let moved = sent(&world, "desktop_move_leaf");
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0]["source_desktop_id"], "work/desktop_1");
    assert_eq!(moved[0]["target_desktop_id"], "work/desktop_2");
    assert_eq!(moved[0]["leaf_id"], "a");
    assert_eq!(moved[0]["anchor_id"], "y");
    assert_eq!(moved[0]["edge"], "right");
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
        selected_profile_id: Some("work".into()),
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
fn dragging_a_column_divider_widens_one_column_at_its_neighbours_cost_and_saves_both_widths() {
    let mut world = start(vec![four_in_a_row("a")]);
    assert_eq!(width(&world, "a"), width(&world, "b"));

    let (x, y) = divider_at(&world, "row:a");
    world.gesture(|app| {
        app.drag_from((x, y), (x + 50.0, y));
        app.release((x + 50.0, y));
    });

    assert_eq!(
        sent(&world, "desktop_set_wanted_cols"),
        [
            json(r#"{"desktop_id":"work/desktop_1","leaf_id":"a","cols":81,"area_cols":151}"#),
            json(r#"{"desktop_id":"work/desktop_1","leaf_id":"b","cols":70,"area_cols":151}"#),
        ]
    );
    assert!(width(&world, "a") > width(&world, "b") + 90.0);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn escape_puts_a_column_divider_back_and_saves_nothing() {
    let mut world = start(vec![four_in_a_row("a")]);
    let before = width(&world, "a");

    let (x, y) = divider_at(&world, "row:a");
    world.gesture(|app| app.drag_from((x, y), (x + 50.0, y)));
    assert!(
        width(&world, "a") > before,
        "the columns follow the divider"
    );
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Escape,
            mods: rune::Mods::default(),
        });
        app.release((x + 50.0, y));
    });

    assert!(sent(&world, "desktop_set_wanted_cols").is_empty());
    assert_eq!(width(&world, "a"), before);
}

#[test]
fn a_double_click_on_a_column_divider_forgets_the_dragged_widths_beside_it() {
    let mut wide = pane("a");
    wide["wanted_cols"] = 70.into();
    let mut world = start(vec![desktop(
        1,
        "a",
        Some(row([wide, pane("b"), pane("c")])),
    )]);

    let at = divider_at(&world, "row:a");
    world.gesture(|app| {
        app.click_at(at);
        app.click_at(at);
    });

    assert_eq!(
        sent(&world, "desktop_set_wanted_cols"),
        [json(
            r#"{"desktop_id":"work/desktop_1","leaf_id":"a","cols":0,"area_cols":0}"#
        )]
    );
    assert_eq!(width(&world, "a"), width(&world, "b"));
}

#[test]
fn dragging_a_stacks_divider_sets_its_split_ratio_once_let_go() {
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
}

#[test]
fn a_stacks_divider_dragged_to_the_bottom_stops_where_the_lower_tile_keeps_its_header() {
    let tree = row([below(pane("a"), pane("c")), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    let presented = |world: &World, key: &str| world.runtime().presented(key).unwrap().0;

    let (x, y) = divider_at(&world, "horizontal:a");
    let bottom = presented(&world, "tile.c")[1] + presented(&world, "tile.c")[3];
    world.gesture(|app| {
        app.drag_from((x, y), (x, bottom - 1.0));
        app.release((x, bottom - 1.0));
    });

    let [_, tile_y, _, tile_h] = presented(&world, "tile.c");
    let [_, header_y, _, header_h] = presented(&world, "tile.c.header");
    assert!(
        tile_h < 100.0,
        "the divider goes past where a 320pt floor stopped it: {tile_h}"
    );
    assert!(
        header_y >= tile_y && header_y + header_h <= tile_y + tile_h + 0.5,
        "the header stays whole in the tile: tile {tile_y}+{tile_h}, header {header_y}+{header_h}"
    );
}

#[test]
fn a_stacks_divider_dragged_to_the_bottom_leaves_every_tile_below_it_its_whole_header() {
    let tree = row([below(pane("a"), below(pane("c"), pane("e"))), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    let presented = |world: &World, key: &str| world.runtime().presented(key).unwrap().0;

    let (x, y) = divider_at(&world, "horizontal:a");
    let bottom = presented(&world, "tile.e")[1] + presented(&world, "tile.e")[3];
    world.gesture(|app| {
        app.drag_from((x, y), (x, bottom - 1.0));
        app.release((x, bottom - 1.0));
    });

    for leaf in ["c", "e"] {
        let [_, tile_y, _, tile_h] = presented(&world, &format!("tile.{leaf}"));
        let [_, header_y, _, header_h] = presented(&world, &format!("tile.{leaf}.header"));
        assert!(
            header_y >= tile_y && header_y + header_h <= tile_y + tile_h + 0.5,
            "{leaf}'s header stays whole: tile {tile_y}+{tile_h}, header {header_y}+{header_h}"
        );
    }
}

#[test]
fn equalizing_shares_the_active_stack_evenly_again_and_says_when_the_tile_is_not_in_one() {
    let tree = row([below(pane("a"), below(pane("b"), pane("c"))), pane("d")]);
    let mut world = start(vec![desktop(1, "b", Some(tree.clone()))]);

    press(&mut world, Action::ShelfEqualizeStack);
    let cleared: Vec<(Value, Value)> = sent(&world, "desktop_set_split_ratio")
        .iter()
        .map(|r| (r["split_id"].clone(), r["ratio"].clone()))
        .collect();
    assert_eq!(
        cleared,
        [
            (json!("horizontal:a"), json!(0.0)),
            (json!("horizontal:b"), json!(0.0))
        ]
    );
    assert_eq!(notice(&world), None);

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "d", Some(tree))],
    );
    press(&mut world, Action::ShelfEqualizeStack);
    assert_eq!(sent(&world, "desktop_set_split_ratio").len(), 2);
    assert_eq!(
        notice(&world).as_deref(),
        Some("This tile is not in a stack.")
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
fn arrange_mode_comes_on_by_chord_or_palette_and_goes_off_every_way_out() {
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

    world.gesture(|app| app.press("escape"));
    assert!(!arranging(&world), "Esc turns it off");
    assert!(outlined(&world).is_empty());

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
fn keys_in_arrange_mode_never_reach_the_terminal() {
    let mut world = start(vec![desktop(1, "a", Some(row([pane("a"), pane("b")])))]);
    press(&mut world, Action::ArrangeToggle);

    world.gesture(|app| app.type_text("x"));
    for key in ["down", "shift+left", "space", "backspace"] {
        world.gesture(|app| app.press(key));
    }
    assert!(arranging(&world));
    assert!(world.daemon.sent_of("pty_input").is_empty());

    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.type_text("x"));
    assert_eq!(
        world.daemon.sent_of("pty_input").len(),
        1,
        "out of the mode, keys type again"
    );
}

#[test]
fn the_walk_keys_and_a_header_click_choose_another_tile_in_arrange_mode() {
    let tree = row([below(pane("a"), pane("b")), pane("c")]);
    let mut world = start(vec![desktop(1, "a", Some(tree.clone()))]);
    press(&mut world, Action::ArrangeToggle);

    press(&mut world, Action::TerminalFocusRight);
    assert_eq!(
        sent(&world, "desktop_show_leaf"),
        [json(r#"{"desktop_id":"work/desktop_1","leaf_id":"c"}"#)]
    );
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "c", Some(tree.clone()))],
    );
    assert!(arranging(&world), "walking keeps the mode on");
    assert_eq!(outlined(&world), ["c"]);

    click(&mut world, "tile.b.header");
    assert_eq!(
        sent(&world, "desktop_show_leaf").last(),
        Some(&json(r#"{"desktop_id":"work/desktop_1","leaf_id":"b"}"#))
    );
    assert!(arranging(&world), "a header click keeps the mode on");
}

#[test]
fn zero_in_arrange_mode_equalizes_the_active_tiles_stack() {
    let tree = row([below(pane("a"), below(pane("b"), pane("c"))), pane("d")]);
    let mut world = start(vec![desktop(1, "b", Some(tree))]);
    press(&mut world, Action::ArrangeToggle);

    world.gesture(|app| app.type_text("0"));
    let cleared: Vec<Value> = sent(&world, "desktop_set_split_ratio")
        .iter()
        .map(|r| r["split_id"].clone())
        .collect();
    assert_eq!(cleared, [json!("horizontal:a"), json!("horizontal:b")]);
    assert!(arranging(&world));
}

#[test]
fn a_double_click_on_a_stacks_divider_shares_the_stack_evenly_again_and_a_single_click_changes_nothing()
 {
    let tree = row([below(pane("a"), pane("c")), pane("b")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    let at = divider_at(&world, "horizontal:a");

    world.gesture(|app| app.click_at(at));
    world.advance(Duration::from_secs(1));
    assert!(sent(&world, "desktop_set_split_ratio").is_empty());

    world.gesture(|app| {
        app.click_at(at);
        app.click_at(at);
    });
    assert_eq!(
        sent(&world, "desktop_set_split_ratio")
            .iter()
            .map(|r| (r["split_id"].clone(), r["ratio"].clone()))
            .collect::<Vec<_>>(),
        [(json!("horizontal:a"), json!(0.0))]
    );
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
                id: request["id"].as_str().unwrap().into(),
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
    enter(&mut world);

    assert_eq!(typed(&world, "r-c"), ["yes", "\r"]);
    assert!(peek(&world).is_none(), "a sent reply closes the peek");
    assert_eq!(shown(&world), ["a", "b"]);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_width_control_shows_over_the_tiles_so_an_entry_stays_where_the_pointer_goes() {
    let mut world = peeking(|_| Ok(()));
    let resting = world.runtime().presented("shelf.entry.c").unwrap().0;

    let hover = world
        .automate(
            "hover",
            json!({"target": {"key": "shelf.frame"}, "at": [0.25, 0.5]}),
        )
        .unwrap();
    assert_eq!(
        hover["matched"], true,
        "the frame's edge draws over the entry under the pointer: {hover}"
    );
    assert!(world.screen().find(Target::key("shelf.width")).is_some());
    assert_eq!(
        world.runtime().presented("shelf.entry.c").unwrap().0,
        resting,
        "the control moves no entry"
    );

    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(200));
    assert_eq!(peek(&world).unwrap().name.as_deref(), Some("Agent c"));
    assert!(world.screen().find(Target::key("shelf.width")).is_none());
}

#[test]
fn the_width_control_stays_while_the_pointer_crosses_from_the_frame_onto_it() {
    let mut world = peeking(|_| Ok(()));
    let [x, y, w, h] = world.runtime().presented("shelf.frame").unwrap().0;

    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
    world.gesture(|app| app.move_to((x + w / 2.0, y + h + 2.0)));
    assert!(world.screen().find(Target::key("shelf.width")).is_some());

    click(&mut world, "shelf.width.fewer");
    assert!(
        world
            .screen()
            .find(Target::key("shelf.width.label"))
            .is_some(),
        "the press reaches the control"
    );
}

#[test]
fn news_from_the_daemon_while_the_pointer_rests_on_an_entry_does_not_stop_its_peek() {
    let mut world = peeking(|_| Ok(()));

    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(100));
    world.daemon.emit(SessionStateChangedMessage {
        session: Session {
            state: "working".into(),
            ..session("a")
        },
        ..SessionStateChangedMessage::new()
    });
    world.settle();
    world.advance(Duration::from_millis(100));
    assert_eq!(peek(&world).unwrap().name.as_deref(), Some("Agent c"));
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

#[test]
fn the_peek_closes_when_the_pointer_leaves_and_escape_forgets_a_draft() {
    let mut world = peeking(|_| Ok(()));

    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(200));
    rest_on(&mut world, "tile.b");
    world.advance(Duration::from_millis(200));
    assert!(peek(&world).is_none(), "leaving the entry closes the peek");

    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(200));
    reply(&mut world, "draft");
    rest_on(&mut world, "tile.b");
    world.advance(Duration::from_millis(200));
    assert!(peek(&world).is_some(), "a peek being replied in stays");

    escape(&mut world);
    assert!(peek(&world).is_none());
    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(200));
    assert_eq!(
        world
            .screen()
            .get(Target::key("shelf.peek.c.field"))
            .value
            .as_deref()
            .unwrap_or(""),
        "",
        "Escape forgot the draft"
    );
    escape(&mut world);
    assert!(typed(&world, "r-c").is_empty());
    world.gesture(|app| app.type_text("x"));
    assert_eq!(
        typed(&world, "r-a"),
        ["x"],
        "the keys go back to the active agent"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn resting_on_a_stacks_dot_peeks_at_that_tile() {
    let tree = row([pane("a"), pane("b"), below(pane("c"), pane("e")), pane("d")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);

    rest_on(&mut world, "shelf.entry.c.below.1");
    world.advance(Duration::from_millis(200));
    assert_eq!(peek(&world).unwrap().name.as_deref(), Some("Agent e"));

    rest_on(&mut world, "shelf.entry.a");
    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(60));
    assert_eq!(
        peek(&world).unwrap().name.as_deref(),
        Some("Agent c"),
        "a peek already open switches sooner"
    );
    escape(&mut world);
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

fn confirm(world: &World, input: &attn_testkit::Request) {
    world.daemon.reply_to(
        input,
        attn_protocol::PtyInputProbeResultMessage {
            id: input["id"].as_str().unwrap().into(),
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

#[test]
fn a_peek_being_replied_in_stays_while_the_pointer_crosses_another_entry() {
    let mut world = peeking(|_| Ok(()));

    rest_on(&mut world, "shelf.entry.c");
    world.advance(Duration::from_millis(200));
    reply(&mut world, "for c");
    rest_on(&mut world, "shelf.entry.d");
    world.advance(Duration::from_millis(200));
    assert_eq!(peek(&world).unwrap().name.as_deref(), Some("Agent c"));

    world.gesture(|app| app.type_text(" too"));
    enter(&mut world);
    assert_eq!(typed(&world, "r-c"), ["for c too", "\r"]);
    assert!(typed(&world, "r-d").is_empty());
    assert!(
        typed(&world, "r-a").is_empty(),
        "nothing reaches the tile holding the keyboard"
    );
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());
}

fn key(world: &mut World, key: rune::Key, shift: bool) {
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key,
            mods: rune::Mods {
                shift,
                ..rune::Mods::default()
            },
        })
    });
}

#[test]
fn a_desktop_the_daemon_could_not_make_says_why() {
    let daemon = daemon(two_desktops());
    daemon.on("desktop_create", |_| {
        attn_testkit::message(attn_protocol::ProfileActionResultMessage {
            success: false,
            error: Some("too many desktops".into()),
            ..attn_protocol::ProfileActionResultMessage::new()
        })
    });
    let mut world = World::start_sized(daemon, TWO_FIT);
    world.open_desktop();

    press(&mut world, Action::DesktopOverview);
    click(&mut world, "overview.new");

    assert_eq!(
        world
            .screen()
            .get(Target::key("notice.text"))
            .name
            .as_deref(),
        Some("Could not create a desktop: too many desktops")
    );
    assert!(world.screen().find(Target::key("overview")).is_none());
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

#[test]
fn the_palette_pops_the_active_tile_out_and_brings_it_back() {
    let tree = row([pane("a"), document("m", "a")]);
    let mut world = start(vec![desktop(1, "m", Some(tree))]);
    world.daemon.on("get_command_usage", |r| {
        super::palette::history(r, Vec::new())
    });

    super::palette::run_command(&mut world, "pop out tile");
    let leaves: Vec<_> = sent(&world, "desktop_pop_out_leaf")
        .into_iter()
        .map(|r| r["leaf_id"].clone())
        .collect();
    assert_eq!(leaves, ["m"]);

    let out = row([pane("a"), popped(document("m", "a"), OUT)]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "m", Some(out))],
    );
    super::palette::run_command(&mut world, "bring back tile");
    assert_eq!(
        sent(&world, "desktop_bring_back_leaf"),
        [serde_json::json!({"desktop_id": "work/desktop_1", "leaf_id": "m"})]
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_tiles_header_button_pops_it_out() {
    let tree = row([pane("a"), document("m", "a")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);

    let button = world
        .screen()
        .get(Target::key("tile.m.popout"))
        .name
        .clone();
    assert_eq!(
        button,
        Some(format!("Pop out tile ({})", key_label(Action::TilePopOut)))
    );
    world.gesture(|app| app.click(Target::key("tile.m.popout")));
    let leaves: Vec<_> = sent(&world, "desktop_pop_out_leaf")
        .into_iter()
        .map(|r| r["leaf_id"].clone())
        .collect();
    assert_eq!(leaves, ["m"]);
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
fn a_popped_tile_shows_alone_in_its_own_window_where_the_daemon_keeps_it() {
    let world = start(vec![with_document(Some(OUT))]);

    let window = only_window(&world);
    assert!(window.shown);
    assert_eq!(window.frame, frame(OUT));
    assert_eq!(window.showing, Some(("work/desktop_1".into(), "m".into())));
    let screen = world.tile_screen(&window.key);
    assert!(screen.find(Target::role("group").name("m.md")).is_some());
    assert_eq!(
        screen.get(Target::key("tile.m.popout")).name,
        Some(format!(
            "Bring back tile ({})",
            key_label(Action::TilePopOut)
        ))
    );
    assert!(!shows(&world, "m.md"));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn a_tile_brought_back_hides_its_window_and_the_next_pop_out_reuses_it() {
    let mut world = start(vec![with_document(Some(OUT))]);
    let key = only_window(&world).key;

    arrange(&mut world, "work/desktop_1", vec![with_document(None)]);
    assert!(!only_window(&world).shown);
    assert!(shows(&world, "m.md"));

    let moved = (40.0, 50.0, 600.0, 300.0);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![with_document(Some(moved))],
    );
    let window = only_window(&world);
    assert_eq!(window.key, key);
    assert!(window.shown);
    assert_eq!(window.frame, frame(moved));
    world.advance(Duration::from_secs(1));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn a_reused_window_shows_the_tile_it_was_given() {
    let tiles = |out_m: bool, out_n: bool| {
        let leaf = |id: &str, out: bool| match out {
            true => popped(document(id, "a"), OUT),
            false => document(id, "a"),
        };
        desktop(
            1,
            "a",
            Some(row([pane("a"), leaf("m", out_m), leaf("n", out_n)])),
        )
    };
    let mut world = start(vec![tiles(true, false)]);
    arrange(&mut world, "work/desktop_1", vec![tiles(false, false)]);
    arrange(&mut world, "work/desktop_1", vec![tiles(false, true)]);

    let window = only_window(&world);
    assert_eq!(window.showing, Some(("work/desktop_1".into(), "n".into())));
    let screen = world.tile_screen(&window.key);
    assert!(screen.find(Target::role("group").name("n.md")).is_some());
    assert!(screen.find(Target::role("group").name("m.md")).is_none());
}

#[test]
fn the_pop_out_key_and_close_pressed_in_a_tile_window_bring_its_tile_back() {
    let mut world = start(vec![with_document(Some(OUT))]);
    let key = only_window(&world).key;
    let keymap = Keymap::from_setting(None, attn_testkit::platform());
    let chord = |action: &Action| match keymap.binding(action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{} has no single chord: {other:?}", action.id()),
    };

    world.tile_gesture(&key, |w| w.key(chord(&Action::TilePopOut)));
    world.tile_gesture(&key, |w| w.key(chord(&Action::SessionClose)));

    let back = serde_json::json!({"desktop_id": "work/desktop_1", "leaf_id": "m"});
    assert_eq!(
        sent(&world, "desktop_bring_back_leaf"),
        [back.clone(), back]
    );
    assert!(sent(&world, "desktop_pop_out_leaf").is_empty());
    assert!(sent(&world, "desktop_remove_leaf").is_empty());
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
fn a_popped_out_agent_fills_its_window_to_the_edges() {
    let world = start(vec![desktop(
        1,
        "b",
        Some(row([popped(pane("a"), OUT), pane("b")])),
    )]);
    let key = only_window(&world).key;
    let [x, y, width, height] = world
        .tile_screen(&key)
        .bounds(Target::key("terminal.r-a"))
        .expect("the window draws terminal a");
    assert!(y > 0.0, "the header sits above the terminal");
    assert_eq!(
        (x, x + width, y + height),
        (0.0, OUT.2 as f32, OUT.3 as f32),
        "the terminal touches the window's left, right and bottom edges"
    );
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
fn a_desktop_holding_only_a_document_shows_the_document_and_not_the_launcher() {
    let mut world = start(vec![desktop(1, "a", Some(pane("a")))]);

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "note", Some(tile("note", "markdown")))],
    );

    assert!(world.screen().find(Target::key("launcher")).is_none());
    assert!(world.screen().find(Target::key("tile.note")).is_some());
    let header = |world: &World| {
        world
            .screen()
            .get(Target::key("sidebar.desktop.work/desktop_1"))
            .value
            .clone()
            .unwrap_or_default()
    };
    assert!(
        !header(&world).contains("Empty desktop"),
        "{}",
        header(&world)
    );

    arrange(&mut world, "work/desktop_1", vec![desktop(1, "", None)]);
    assert!(
        world.screen().find(Target::key("launcher")).is_some(),
        "a desktop with no tiles of any kind shows the launcher"
    );
    assert!(
        header(&world).contains("Empty desktop"),
        "{}",
        header(&world)
    );
}

#[test]
fn a_key_pressed_in_a_tile_window_whose_action_does_not_run_says_nothing_in_the_main_window() {
    let mut world = start(vec![with_document(Some(OUT))]);
    let key = only_window(&world).key;
    let keymap = Keymap::from_setting(None, attn_testkit::platform());

    for action in Action::ALL {
        let Some(Binding::Chord(chord)) = keymap.binding(action) else {
            continue;
        };
        world.tile_gesture(&key, |app| app.key(key_event(&chord)));
        let said = notice(&world);
        assert!(
            !said
                .as_deref()
                .is_some_and(|n| n.starts_with("Not in the native app yet")),
            "{}: {said:?}",
            action.id()
        );
        world.advance(Duration::from_secs(6));
        world.tile_gesture(&key, |app| {
            app.key(rune::KeyEvent {
                key: rune::Key::Escape,
                mods: rune::Mods::default(),
            })
        });
    }
}

/// The root agent on desktop 1 with its delegate beside it, or on desktop 2 when
/// `delegate_away`; desktop 2 is named Target.
fn delegating(delegate_away: bool, queue: bool) -> World {
    let mut source = desktop(1, "root", Some(row([pane("root"), pane("delegate")])));
    let mut target = desktop(2, "x", None);
    if delegate_away {
        source = desktop(1, "root", Some(pane("root")));
        target = desktop(2, "delegate", Some(pane("delegate")));
    }
    target.name = "Target".into();
    let sessions = vec![
        session("root"),
        Session {
            dispatcher_session_id: Some("s-root".into()),
            ..session("delegate")
        },
    ];
    let state = InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![profile(&source.id)]),
        desktops: Some(vec![source, target]),
        sessions: Some(sessions),
        settings: Some(
            [("queue_mode_enabled".to_owned(), queue.to_string())]
                .into_iter()
                .collect(),
        ),
        ..InitialStateMessage::new()
    };
    let mut world = World::start_sized(super::palette::daemon(state, vec![]), TWO_FIT);
    if queue {
        world.gesture(|app| app.click(Target::key("queue.desktop.1")));
        world.settle();
    } else {
        world.open_desktop();
    }
    world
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
fn the_palette_moves_the_agent_on_screen_with_its_delegates_in_either_flow() {
    for queue in [false, true] {
        let mut world = delegating(false, queue);
        assert_eq!(
            palette_rows(&mut world, "Move with delegates"),
            ["Move with delegates to Target"],
            "queue flow {queue}"
        );
        world.gesture(|app| {
            app.key(rune::KeyEvent {
                key: rune::Key::Enter,
                mods: rune::Mods::default(),
            })
        });
        assert_eq!(
            sent(&world, "desktop_move_leaf"),
            [json(
                r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_2",
                    "leaf_id":"root","with_delegates":true}"#
            )],
            "queue flow {queue}"
        );
    }
}

#[test]
fn the_palette_offers_no_move_with_delegates_when_the_only_delegate_is_on_another_desktop() {
    let mut world = delegating(true, false);
    assert!(palette_rows(&mut world, "Move with delegates").is_empty());
    assert!(sent(&world, "desktop_move_leaf").is_empty());
}

/// Desktop 1 holds the root agent, its delegate and a lone agent; this window shows `alone`
/// by itself while another window on the desktop selects `elsewhere`.
fn alone_here_selected_elsewhere(alone: &str, elsewhere: &str) -> World {
    let source = |active: &str| {
        let tree = row([pane("root"), pane("delegate"), pane("lone")]);
        let mut target = desktop(2, "x", None);
        target.name = "Target".into();
        vec![with_active(desktop(1, "root", Some(tree)), active), target]
    };
    let [first, second] = <[Desktop; 2]>::try_from(source(alone)).unwrap();
    let state = InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![profile(&first.id)]),
        desktops: Some(vec![first, second]),
        sessions: Some(vec![
            session("root"),
            Session {
                dispatcher_session_id: Some("s-root".into()),
                ..session("delegate")
            },
            session("lone"),
        ]),
        ..InitialStateMessage::new()
    };
    let mut world = World::start_sized(super::palette::daemon(state, vec![]), TWO_FIT);
    world.open_desktop();
    press(&mut world, Action::TerminalToggleMaximize);
    arrange(&mut world, "work/desktop_1", source(elsewhere));
    world
}

#[test]
fn the_palette_moves_with_delegates_the_tile_shown_alone_while_another_window_selects_another() {
    let mut world = alone_here_selected_elsewhere("root", "lone");
    assert!(shows(&world, "Agent root") && !shows(&world, "Agent lone"));
    assert_eq!(
        palette_rows(&mut world, "Move with delegates"),
        ["Move with delegates to Target"]
    );
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: rune::Mods::default(),
        })
    });
    assert_eq!(
        sent(&world, "desktop_move_leaf"),
        [json(
            r#"{"source_desktop_id":"work/desktop_1","target_desktop_id":"work/desktop_2",
                "leaf_id":"root","with_delegates":true}"#
        )]
    );

    let mut world = alone_here_selected_elsewhere("lone", "root");
    assert!(shows(&world, "Agent lone") && !shows(&world, "Agent root"));
    assert!(palette_rows(&mut world, "Move with delegates").is_empty());
}

#[test]
fn the_opener_opens_on_the_folder_of_the_tile_shown_alone_while_another_window_selects_another() {
    let mut world = alone_here_selected_elsewhere("root", "lone");
    press(&mut world, Action::FileOpen);
    let index = sent(&world, "fs_index");
    assert_eq!(index.len(), 1);
    assert_eq!(index[0]["root"], "/work/root");
}

#[test]
fn the_palette_reloads_the_agent_shown_alone_while_another_window_selects_another() {
    let mut world = alone_here_selected_elsewhere("root", "lone");
    assert_eq!(
        palette_rows(&mut world, "Reload this agent"),
        ["Reload this agent"]
    );
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key: rune::Key::Enter,
            mods: rune::Mods::default(),
        })
    });
    let reloaded = sent(&world, "reload_session");
    assert_eq!(reloaded.len(), 1);
    assert_eq!(reloaded[0]["id"], "s-root");
}

#[test]
fn the_overview_sends_the_tile_shown_alone_while_another_window_selects_another() {
    let mut world = alone_here_selected_elsewhere("root", "lone");
    press(&mut world, Action::DesktopOverview);
    key(&mut world, rune::Key::Down, false);
    key(&mut world, rune::Key::Enter, true);
    let moved = sent(&world, "desktop_move_leaf");
    assert_eq!(moved.len(), 1);
    assert_eq!(moved[0]["leaf_id"], "root");
    assert_eq!(moved[0]["target_desktop_id"], "work/desktop_2");
}

#[test]
fn jump_to_dispatcher_gives_the_keyboard_to_the_agent_that_dispatched_the_one_on_screen() {
    let tiles = desktop(1, "delegate", Some(row([pane("root"), pane("delegate")])));
    let state = InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![profile(&tiles.id)]),
        desktops: Some(vec![tiles]),
        sessions: Some(vec![
            Session {
                dispatcher_session_id: Some("s-ended".into()),
                ..session("root")
            },
            Session {
                dispatcher_session_id: Some("s-root".into()),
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

#[test]
fn a_column_a_divider_drag_sends_to_the_shelf_leaves_without_sliding_with_the_row() {
    let three = || desktop(1, "c", Some(row(["a", "b", "c"].map(pane))));
    let mut world = World::start_sized(daemon(vec![three()]), THREE_FIT);
    world.open_desktop();
    let (x, y) = divider_at(&world, "row:b");
    let rec = world.record(60.0, 1.0, |_, app| app.drag_from((x, y), (x - 250.0, y)));
    assert_eq!(shown(&world), ["b", "c"], "a leaves for the shelf");
    let from = rec.inputs[0].0;
    let leaving: Vec<f32> = rec
        .tracks
        .iter()
        .find(|t| t.path.ends_with("/tile.a"))
        .map(|t| {
            t.frames
                .iter()
                .filter(|(k, _)| *k >= from)
                .map(|(_, s)| s.rect[0])
                .collect()
        })
        .unwrap_or_default();
    assert!(
        leaving
            .iter()
            .all(|&x| x >= leaving.first().copied().unwrap_or(0.0)),
        "a leaves where it was, as a divider drag never animates: {leaving:?}"
    );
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

/// What the renderer confines terminal `runtime`'s grid to: its effect slot's clip, in points.
fn terminal_drawn_within(world: &World, runtime: &str) -> [f32; 4] {
    let (_, _, clip) = terminal_effect_slot(world, runtime);
    let scale = world.runtime().env.scale;
    clip.map(|v| v / scale)
}

fn corner(world: &World, key: &str) -> (f32, f32) {
    let [x, y, w, h] = world
        .screen()
        .bounds(Target::key(key))
        .unwrap_or_else(|| panic!("{key} is laid out"));
    (x + w, y + h)
}

#[test]
fn a_spotlit_terminal_whose_grid_outgrows_its_tile_draws_nothing_over_its_neighbour() {
    let off_cells = (1603.5, 900.0);
    for tree in [row([pane("a"), pane("b")]), below(pane("a"), pane("b"))] {
        let daemon = daemon(vec![desktop(1, "a", Some(tree.clone()))]);
        let held_by_a_larger_client = |r: &Value| serde_json::json!({"event": "pty_resized", "id": r["id"], "cols": 200, "rows": 80});
        daemon
            .on("pty_resize", held_by_a_larger_client)
            .on("attach_session", |r| {
                serde_json::json!({"event": "attach_result", "id": r["id"], "success": true,
                    "running": true, "cols": 200, "rows": 80})
            });
        let mut world = World::start_sized(daemon, off_cells);
        world.open_desktop();
        world.advance(Duration::from_secs(1));
        assert_eq!(spotlit(&world), vec!["a".to_owned()]);

        let tile = world.screen().bounds(Target::key("tile.a")).unwrap();
        let scale = world.runtime().env.scale;
        let pixel_out = |v: f32, up: bool| {
            if up {
                (v * scale).ceil() / scale
            } else {
                (v * scale).floor() / scale
            }
        };
        let [x0, y0, x1, y1] = terminal_drawn_within(&world, "r-a");
        assert!(
            x0 >= pixel_out(tile[0], false)
                && y0 >= pixel_out(tile[1], false)
                && x1 <= pixel_out(tile[0] + tile[2], true)
                && y1 <= pixel_out(tile[1] + tile[3], true),
            "in {tree}, a's grid may draw over [{x0}, {y0}, {x1}, {y1}], past its tile {tile:?}"
        );
        let tile_corner = (tile[0] + tile[2], tile[1] + tile[3]);
        assert_eq!(corner(&world, "tile.a.spotlight.bottom"), tile_corner);
        assert_eq!(corner(&world, "tile.a.spotlight.right"), tile_corner);
        assert_eq!(corner(&world, "terminal.r-a"), tile_corner, "in {tree}");
    }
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
fn split_terminals_at_fractional_scales_fit_their_drawn_cells_inside_their_slots() {
    let wide = (2200.0, 900.0);
    for ui_scale in ["1.2", "0.8", "1.1", "1.3", "1.4"] {
        let mut state = initial(vec![desktop(1, "a", Some(row([pane("a"), pane("b")])))]);
        state.settings = Some([("uiScale".into(), ui_scale.into())].into());
        let mut world = World::start_sized(Daemon::scripted().state(state), wide);
        world.open_desktop();
        world.advance(Duration::from_secs(1));
        assert_fits(
            &world,
            &["r-a", "r-b"],
            &format!("uiScale={ui_scale} at 2x"),
        );
    }

    for ui_scale in ["1.2", "1.3"] {
        let mut state = initial(vec![desktop(1, "a", Some(row([pane("a"), pane("b")])))]);
        state.settings = Some([("uiScale".into(), ui_scale.into())].into());
        let mut world = World::start_sized(Daemon::scripted().state(state), wide);
        world.open_desktop();
        world.advance(Duration::from_secs(1));
        world.gesture(|app| app.runtime.set_viewport(wide, 1.0));
        world.advance(Duration::from_secs(1));
        assert_fits(
            &world,
            &["r-a", "r-b"],
            &format!("uiScale={ui_scale} moved to 1x"),
        );
    }

    // Moving to a 1x display at uiScale=1.3 widens each cell in view points (23/2.6 -> 12/1.3),
    // so a window that just fits two columns on 2x shelves the second column on 1x.
    let threshold = (1860.0, 900.0);
    let mut state = initial(vec![desktop(1, "a", Some(row([pane("a"), pane("b")])))]);
    state.settings = Some([("uiScale".into(), "1.3".into())].into());
    let mut world = World::start_sized(Daemon::scripted().state(state), threshold);
    world.open_desktop();
    world.advance(Duration::from_secs(1));
    assert_eq!(shown(&world), ["a", "b"]);
    world.gesture(|app| app.runtime.set_viewport(threshold, 1.0));
    world.advance(Duration::from_secs(1));
    assert_eq!(shown(&world), ["a"]);
    assert!(world.runtime_is_at_rest());

    // Rendering Frame N of a combined scale+size change while Action::Layout is still queued
    // must not send a spurious pty_resize from the stale pre-layout slot size.
    let mut state = initial(vec![desktop(1, "a", Some(row([pane("a"), pane("b")])))]);
    state.settings = Some([("uiScale".into(), "1.2".into())].into());
    let mut world = World::start_sized(Daemon::scripted().state(state), wide);
    world.open_desktop();
    world.advance(Duration::from_secs(1));
    let before = world.daemon.sent_of("pty_resize").len();
    let now = world.runtime().clock;
    world.gesture(|app| {
        app.runtime.set_viewport((1900.0, 900.0), 1.0);
        app.runtime.frame(now);
        assert!(app.runtime.has_pending_input());
        attn_app::screen::Screens::default().draw_without_gpu(app.runtime);
    });
    world.advance(Duration::from_secs(1));
    let sent_during_move = &world.daemon.sent_of("pty_resize")[before..];
    assert_eq!(
        sent_during_move.len(),
        2,
        "one pty_resize per tile after Action::Layout, no bogus pre-layout resize: {sent_during_move:?}"
    );
    assert_fits(&world, &["r-a", "r-b"], "combined scale+size move");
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

#[test]
fn the_palette_moves_the_active_tile_up_and_down_its_stack() {
    let tree = below(pane("a"), below(pane("b"), pane("c")));
    let mut world = start(vec![desktop(1, "b", Some(tree))]);
    world.daemon.on("get_command_usage", |r| {
        super::palette::history(r, Vec::new())
    });

    super::palette::run_command(&mut world, "move tile down in stack");
    super::palette::run_command(&mut world, "move tile up in stack");

    assert_eq!(
        moves_in_stack(&world),
        [("b".to_owned(), true), ("b".to_owned(), false)]
    );
}

#[test]
fn a_move_past_the_stacks_end_or_out_of_a_lone_tile_nudges_the_tile_and_sends_nothing() {
    let stack = || below(pane("a"), below(pane("b"), pane("c")));
    for (tree, active, key, dy) in [
        (stack(), "a", "up", -6.0),
        (stack(), "c", "down", 6.0),
        (row([stack(), pane("d")]), "d", "up", -6.0),
        (row([stack(), pane("d")]), "d", "down", 6.0),
    ] {
        let mut world = start(vec![desktop(1, active, Some(tree))]);
        let tile = Target::key(format!("tile.{active}"));
        let y = |w: &World| w.screen().bounds(tile.clone()).unwrap()[1];
        let rest = y(&world);
        press(&mut world, Action::ArrangeToggle);

        world.gesture(|app| app.press(key));

        assert_eq!(y(&world) - rest, dy, "{active} nudges {key}");
        world.advance(std::time::Duration::from_millis(400));
        assert_eq!(y(&world), rest, "{active} comes back");
        assert!(world.runtime_is_at_rest());
        assert!(moves_in_stack(&world).is_empty());
        assert!(arranging(&world));
    }
}

#[test]
fn with_reduced_motion_a_move_with_nowhere_to_go_leaves_the_tile_still() {
    let tree = below(pane("a"), pane("b"));
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    world.reduce_motion();
    let y = |w: &World| w.screen().bounds(Target::key("tile.a")).unwrap()[1];
    let rest = y(&world);
    press(&mut world, Action::ArrangeToggle);

    world.gesture(|app| app.press("up"));

    assert_eq!(y(&world), rest);
    assert!(moves_in_stack(&world).is_empty());
}

#[test]
fn scratch_resize_probe() {
    let b = |w: &World, l: &str| w.screen().bounds(Target::key(format!("tile.{l}"))).unwrap();
    let tree = row([below(pane("a"), below(pane("b"), pane("c"))), pane("d")]);
    let mut world = start(vec![desktop(1, "b", Some(tree))]);
    press(&mut world, Action::ArrangeToggle);
    eprintln!(
        "P0 a={:?} b={:?} c={:?} d={:?}",
        b(&world, "a"),
        b(&world, "b"),
        b(&world, "c"),
        b(&world, "d")
    );
    world.gesture(|app| app.press("shift+down"));
    eprintln!(
        "P1 a={:?} b={:?} c={:?} sent={:?}",
        b(&world, "a"),
        b(&world, "b"),
        b(&world, "c"),
        sent(&world, "desktop_set_split_ratio")
    );
    world.gesture(|app| app.press("shift+right"));
    world.advance(std::time::Duration::from_millis(600));
    eprintln!(
        "P2 b={:?} d={:?} sent={:?}",
        b(&world, "b"),
        b(&world, "d"),
        sent(&world, "desktop_set_wanted_cols")
    );
    for i in 0..12 {
        world.gesture(|app| app.press("shift+down"));
        eprintln!("S{i} b={:?} c={:?}", b(&world, "b"), b(&world, "c"));
    }
    eprintln!("N {}", sent(&world, "desktop_set_split_ratio").len());
}

#[test]
fn scratch_resize_probe2() {
    let b = |w: &World, l: &str| w.screen().bounds(Target::key(format!("tile.{l}"))).unwrap();
    let tree = below(pane("a"), below(pane("b"), pane("c")));
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    press(&mut world, Action::ArrangeToggle);
    for i in 0..8 {
        world.gesture(|app| app.press("shift+down"));
        world.advance(std::time::Duration::from_millis(600));
        eprintln!(
            "S{i} a={:?} b={:?} c={:?}",
            b(&world, "a"),
            b(&world, "b"),
            b(&world, "c")
        );
    }
    eprintln!("N {:?}", sent(&world, "desktop_set_split_ratio"));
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
fn the_bottom_tile_of_a_stack_grows_from_its_upper_edge() {
    let tree = below(pane("a"), below(pane("b"), pane("c")));
    let mut world = start(vec![desktop(1, "c", Some(tree))]);
    let [_, c_y, _, c_h] = tile_rect(&world, "c");
    let b_h = tile_rect(&world, "b")[3];
    press(&mut world, Action::ArrangeToggle);

    world.gesture(|app| app.press("shift+down"));

    let [_, y, _, h] = tile_rect(&world, "c");
    assert!(h > c_h, "c grows: {c_h} to {h}");
    assert_eq!(y + h, c_y + c_h, "its lower edge stays");
    assert_eq!(tile_rect(&world, "b")[3], b_h - (h - c_h));
    assert_eq!(
        sent(&world, "desktop_set_split_ratio")[0]["split_id"],
        "horizontal:b"
    );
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

#[test]
fn a_resize_with_no_room_nudges_the_tile_toward_that_edge_and_sends_nothing() {
    for (tree, key, offset) in [
        (row([pane("a"), pane("b")]), "shift+down", [0.0, 6.0]),
        (row([pane("a"), pane("b")]), "shift+up", [0.0, -6.0]),
        (below(pane("a"), pane("b")), "shift+right", [6.0, 0.0]),
        (below(pane("a"), pane("b")), "shift+left", [-6.0, 0.0]),
    ] {
        let mut world = start(vec![desktop(1, "a", Some(tree))]);
        let [x, y, _, _] = tile_rect(&world, "a");
        press(&mut world, Action::ArrangeToggle);

        world.gesture(|app| app.press(key));

        let [nx, ny, _, _] = tile_rect(&world, "a");
        assert_eq!([nx - x, ny - y], offset, "{key}");
        assert!(sent(&world, "desktop_set_split_ratio").is_empty(), "{key}");
        assert!(sent(&world, "desktop_set_wanted_cols").is_empty(), "{key}");
        world.advance(Duration::from_millis(400));
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn taller_steps_stop_where_every_tile_below_keeps_its_header_and_then_nudge() {
    let tree = below(pane("a"), below(pane("b"), pane("c")));
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    press(&mut world, Action::ArrangeToggle);
    let header_fits = |world: &World, leaf: &str| {
        let [_, tile_y, _, tile_h] = tile_rect(world, leaf);
        let [_, header_y, _, header_h] = world
            .screen()
            .bounds(Target::key(format!("tile.{leaf}.header")))
            .unwrap();
        header_y >= tile_y && header_y + header_h <= tile_y + tile_h + 0.5
    };

    for _ in 0..8 {
        world.gesture(|app| app.press("shift+down"));
        world.advance(Duration::from_millis(400));
    }

    assert_eq!(sent(&world, "desktop_set_split_ratio").len(), 4);
    assert!(header_fits(&world, "b") && header_fits(&world, "c"));
    let y = tile_rect(&world, "a")[1];
    world.gesture(|app| app.press("shift+down"));
    assert_eq!(tile_rect(&world, "a")[1], y + 6.0, "it nudges");
    assert_eq!(sent(&world, "desktop_set_split_ratio").len(), 4);
}

#[test]
fn equalizing_undoes_height_steps() {
    let tree = row([below(pane("a"), below(pane("b"), pane("c"))), pane("d")]);
    let mut world = start(vec![desktop(1, "b", Some(tree))]);
    let even = tile_rect(&world, "b")[3];
    press(&mut world, Action::ArrangeToggle);
    world.gesture(|app| app.press("shift+down"));
    world.gesture(|app| app.press("shift+down"));
    assert!(tile_rect(&world, "b")[3] > even);

    world.gesture(|app| app.press("0"));

    assert_eq!(tile_rect(&world, "b")[3], even);
    let cleared: Vec<Value> = sent(&world, "desktop_set_split_ratio")
        .into_iter()
        .filter(|r| r["ratio"] == 0.0)
        .map(|r| r["split_id"].clone())
        .collect();
    assert_eq!(cleared, ["horizontal:a", "horizontal:b"]);
}

#[test]
fn the_palette_resizes_the_active_tile_one_step() {
    let tree = row([below(pane("a"), pane("b")), pane("c")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    world.daemon.on("get_command_usage", |r| {
        super::palette::history(r, Vec::new())
    });
    let [_, _, w, h] = tile_rect(&world, "a");

    super::palette::run_command(&mut world, "make tile taller");
    super::palette::run_command(&mut world, "make tile wider");

    let [_, _, nw, nh] = tile_rect(&world, "a");
    assert!(nh > h && nw > w, "{w}x{h} to {nw}x{nh}");

    super::palette::run_command(&mut world, "make tile shorter");
    super::palette::run_command(&mut world, "make tile narrower");

    let [_, _, back_w, back_h] = tile_rect(&world, "a");
    assert_eq!(back_h, h);
    assert!(
        (back_w - w).abs() < (nw - w) / 10.0,
        "back to a whole column: {w} to {back_w}"
    );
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
fn repeated_presses_walk_the_tile_across_the_row_and_it_nudges_at_the_end() {
    let mut world = start(vec![desktop(
        1,
        "b",
        Some(row([pane("a"), pane("b"), pane("c")])),
    )]);
    press(&mut world, Action::ArrangeToggle);

    world.gesture(|app| app.press("right"));
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(
            1,
            "b",
            Some(row([pane("a"), below(pane("c"), pane("b"))])),
        )],
    );
    world.gesture(|app| app.press("right"));
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(
            1,
            "b",
            Some(row([pane("a"), pane("c"), pane("b")])),
        )],
    );
    let [x, ..] = tile_rect(&world, "b");
    world.gesture(|app| app.press("right"));

    assert_eq!(
        restacks(&world),
        [restack("b", "c", "bottom"), restack("b", "c", "right")]
    );
    assert_eq!(
        tile_rect(&world, "b")[0],
        x + 6.0,
        "at the row's end it nudges"
    );
    world.advance(Duration::from_millis(400));
    assert!(world.runtime_is_at_rest());
    assert!(arranging(&world));
}

#[test]
fn a_tile_stacked_into_a_column_off_screen_brings_it_into_view() {
    let tree = row([pane("a"), below(pane("b"), pane("e")), pane("c"), pane("d")]);
    let mut world = start(vec![desktop(1, "b", Some(tree))]);
    world.daemon.on("get_command_usage", |r| {
        super::palette::history(r, Vec::new())
    });
    assert!(
        !shown(&world).contains(&"c".to_owned()),
        "c starts off screen"
    );

    super::palette::run_command(&mut world, "stack into the right column");
    assert_eq!(restacks(&world), [restack("b", "c", "bottom")]);
    let joined = row([pane("a"), pane("e"), below(pane("c"), pane("b")), pane("d")]);
    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "b", Some(joined))],
    );
    world.advance(Duration::from_secs(1));

    let shown = shown(&world);
    assert!(
        shown.contains(&"b".to_owned()) && shown.contains(&"c".to_owned()),
        "the column b joined is on screen: {shown:?}"
    );
}

#[test]
fn the_palette_stacks_into_either_column_and_unstacks_or_says_the_tile_is_not_in_a_stack() {
    let tree = row([pane("a"), below(pane("b"), pane("e")), pane("c")]);
    let mut world = start(vec![desktop(1, "b", Some(tree))]);
    world.daemon.on("get_command_usage", |r| {
        super::palette::history(r, Vec::new())
    });

    super::palette::run_command(&mut world, "stack into the left column");
    super::palette::run_command(&mut world, "stack into the right column");
    super::palette::run_command(&mut world, "unstack tile");

    assert_eq!(
        restacks(&world),
        [
            restack("b", "a", "bottom"),
            restack("b", "c", "bottom"),
            restack("b", "e", "right"),
        ]
    );

    arrange(
        &mut world,
        "work/desktop_1",
        vec![desktop(1, "a", Some(row([pane("a"), pane("b")])))],
    );
    super::palette::run_command(&mut world, "unstack tile");
    assert_eq!(restacks(&world).len(), 3);
    assert_eq!(
        notice(&world).as_deref(),
        Some("This tile is not in a stack.")
    );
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

#[test]
fn a_resize_in_a_squeezed_stack_never_moves_a_divider_the_other_way() {
    let mut lower = below(pane("b"), pane("c"));
    lower["ratio"] = 0.95.into();
    let tree = row([below(pane("a"), lower), pane("d")]);
    let mut world = start(vec![desktop(1, "a", Some(tree))]);
    let [.., height] = tile_rect(&world, "a");
    press(&mut world, Action::ArrangeToggle);

    world.gesture(|app| app.press("shift+down"));
    world.advance(Duration::from_secs(1));

    assert!(sent(&world, "desktop_set_split_ratio").is_empty());
    assert_eq!(
        tile_rect(&world, "a")[3],
        height,
        "taller never makes the tile shorter"
    );
}

/// Agents a, b and c stacked beside d, the stack an accordion.
fn accordion(active: &str) -> Desktop {
    let mut tree = row([below(pane("a"), below(pane("b"), pane("c"))), pane("d")]);
    tree["children"][0]["children"][0]["accordion"] = true.into();
    desktop(1, active, Some(tree))
}

fn heights(world: &World) -> Vec<f32> {
    ["a", "b", "c"].map(|l| tile_rect(world, l)[3]).to_vec()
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

#[test]
fn an_accordion_stack_folds_every_tile_but_the_one_in_use_to_one_line_with_no_dividers() {
    let world = start(vec![accordion("b")]);
    let [a, b, c] = ["a", "b", "c"].map(|l| tile_rect(&world, l));
    let column = c[1] + c[3] - a[1];

    assert_eq!((a[3], c[3]), (FOLDED, FOLDED), "a and c fold to one line");
    assert_eq!(b[3], column - 2.0 * FOLDED, "b takes the rest of the stack");
    assert_eq!(
        (b[1], c[1]),
        (a[1] + FOLDED, b[1] + b[3]),
        "each keeps its place"
    );
    for split in ["horizontal:a", "horizontal:b"] {
        assert!(
            world
                .runtime()
                .presented(&format!("divider.{split}"))
                .is_none(),
            "{split} shows no divider"
        );
    }
    assert!(world.runtime().presented("divider.row:a").is_some());
    assert!(
        shows(&world, "Agent a") && shows(&world, "Agent c"),
        "folded tiles keep their titles"
    );
}

/// A folded tile's place: its header's 30pt line in the 8pt gap around an island tile.
const FOLDED: f32 = 38.0;

#[test]
fn the_walk_keys_and_a_click_on_a_folded_header_open_the_tile_they_reach() {
    let mut world = start(vec![accordion("b")]);

    press(&mut world, Action::TerminalFocusUp);
    click(&mut world, "tile.c.header");
    assert_eq!(
        sent(&world, "desktop_show_leaf")
            .iter()
            .map(|r| r["leaf_id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["a", "c"]
    );

    arrange(&mut world, "work/desktop_1", vec![accordion("a")]);
    world.advance(Duration::from_secs(1));
    assert!(heights(&world)[0] > FOLDED && heights(&world)[1..] == [FOLDED, FOLDED]);

    arrange(&mut world, "work/desktop_1", vec![accordion("c")]);
    world.advance(Duration::from_secs(1));
    assert!(heights(&world)[..2] == [FOLDED, FOLDED] && heights(&world)[2] > FOLDED);

    arrange(&mut world, "work/desktop_1", vec![accordion("d")]);
    world.advance(Duration::from_secs(1));
    assert!(
        heights(&world)[..2] == [FOLDED, FOLDED] && heights(&world)[2] > FOLDED,
        "the stack keeps the tile used last open while another column is in use"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_waiting_agent_stays_folded_until_the_jump_key_opens_it() {
    let mut state = initial(vec![accordion("b")]);
    for session in state.sessions.iter_mut().flatten() {
        if session.id == "s-c" {
            session.state = "waiting_input".into();
            session.turn_opened_at = Some(super::queue::ago(5));
        }
    }
    let mut world = World::start_sized(Daemon::scripted().state(state), TWO_FIT);
    world.open_desktop();
    assert_eq!(
        heights(&world)[2],
        FOLDED,
        "waiting leaves the agent folded"
    );

    press(&mut world, Action::SessionJumpToWaiting);
    let jumped = world.daemon.sent_of("desktop_show_session");
    assert_eq!(jumped.len(), 1);
    assert_eq!(jumped[0]["session_id"], "s-c");
    arrange(&mut world, "work/desktop_1", vec![accordion("c")]);
    world.advance(Duration::from_secs(1));
    assert!(heights(&world)[..2] == [FOLDED, FOLDED] && heights(&world)[2] > FOLDED);
}

#[test]
fn equalizing_an_accordion_stack_turns_the_accordion_off() {
    let mut world = start(vec![accordion("b")]);
    press(&mut world, Action::ArrangeToggle);

    world.gesture(|app| app.press("0"));

    assert_eq!(accordions(&world), [("b".into(), false)]);
    assert_eq!(sent(&world, "desktop_set_split_ratio").len(), 2);
}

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
