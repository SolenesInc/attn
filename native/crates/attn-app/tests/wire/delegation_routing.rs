use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    CommandUsage, Desktop, DesktopPane, GetCommandUsageResultMessage, InitialStateMessage,
    MachineReading, MachinesReadResultMessage, OutpostInfo, Profile, ProfileID,
    RecordCommandUsageResultMessage, RoutingResultMessage, Session, SessionDelegatesTo,
    SettingsUpdatedMessage,
};
use attn_testkit::tree::{below, pane, row, tile};
use attn_testkit::{Daemon, Target, World, key_event, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

const DESKTOP: &str = "work/desktop_1";
const FILTER: &str = "machines.filter";

fn outpost(id: &str, name: &str, groups: &[&str]) -> OutpostInfo {
    OutpostInfo {
        id: id.into(),
        name: name.into(),
        destination: format!("{name}:22"),
        state: attn_protocol::OutpostState::Connected,
        reach: attn_protocol::OutpostReach::Reachable,
        state_since: "2026-12-01T10:00:00Z".into(),
        groups: (!groups.is_empty()).then(|| groups.iter().map(|g| (*g).to_owned()).collect()),
        ..OutpostInfo::default()
    }
}

fn machines() -> Vec<OutpostInfo> {
    vec![
        outpost("oma-id", "oma", &["linux", "gpu"]),
        outpost("sandbox-id", "ai-sandbox", &["Linux"]),
    ]
}

fn agent(id: &str, label: &str) -> Session {
    Session {
        id: attn_protocol::SessionID::new(format!("s-{id}")),
        label: label.into(),
        agent: "claude".into(),
        directory: format!("/work/{id}").into(),
        profile_id: ProfileID::new("work"),
        ..Session::default()
    }
}

fn delegate(id: &str, label: &str, dispatcher: &str) -> Session {
    Session {
        dispatcher_session_id: Some(attn_protocol::SessionID::new(format!("s-{dispatcher}"))),
        ..agent(id, label)
    }
}

fn routed(session: Session, routing: &str, set_on: &str) -> Session {
    Session {
        delegates_to: Some(SessionDelegatesTo {
            routing: routing.into(),
            set_on: attn_protocol::SessionID::new(format!("s-{set_on}")),
        }),
        ..session
    }
}

fn agent_pane(id: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: DESKTOP.into(),
        pane_id: id.into(),
        runtime_id: attn_protocol::TerminalID::new(format!("r-{id}")),
        session_id: attn_protocol::SessionID::new(format!("s-{id}")),
        kind: attn_protocol::LayoutPaneKind::Agent,
        ..DesktopPane::default()
    }
}

fn desktop(tree: Value, active: &str) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new("work"),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: active.into(),
        panes: vec![agent_pane("a"), agent_pane("b")],
        revision: 1,
        ..Desktop::default()
    }
}

fn agents_only() -> Value {
    row(vec![pane("a"), pane("b")])
}

fn with_machines_tile() -> Value {
    row(vec![below(pane("a"), pane("b")), tile("m", "machines")])
}

fn settings(routing: &str) -> BTreeMap<String, String> {
    [("delegation.routing".to_owned(), routing.to_owned())].into()
}

struct Home {
    settings: BTreeMap<String, String>,
    outposts: Vec<OutpostInfo>,
    sessions: Vec<Session>,
    tree: Value,
    active: &'static str,
}

fn home(routing: &str) -> Home {
    Home {
        settings: settings(routing),
        outposts: machines(),
        sessions: vec![
            agent("a", "release-train"),
            delegate("b", "fix-wire-reconnect", "a"),
        ],
        tree: agents_only(),
        active: "a",
    }
}

/// `home` with a Machines tile beside its agents.
fn with_tile(home: Home) -> Home {
    Home {
        tree: with_machines_tile(),
        ..home
    }
}

fn reading(id: &str, name: &str, reach: &str) -> MachineReading {
    MachineReading {
        id: id.into(),
        name: name.into(),
        health: attn_protocol::MachineHealth::Ok,
        reach: attn_protocol::MachineReach::from_wire(reach),
        ..MachineReading::default()
    }
}

fn start(home: Home) -> World {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        }]),
        settings: Some(home.settings),
        sessions: Some(home.sessions),
        desktops: Some(vec![desktop(home.tree, home.active)]),
        outposts: Some(home.outposts),
        home_name: Some("home".into()),
        ..InitialStateMessage::new()
    });
    daemon
        .on("get_command_usage", |r| {
            message(GetCommandUsageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                profile_id: ProfileID::new(r["profile_id"].as_str().unwrap()),
                success: true,
                entries: Vec::<CommandUsage>::new(),
                ..GetCommandUsageResultMessage::new()
            })
        })
        .on("record_command_usage", |r| {
            message(RecordCommandUsageResultMessage {
                request_id: r["request_id"].as_str().unwrap().into(),
                success: true,
                ..RecordCommandUsageResultMessage::new()
            })
        })
        .on("machines_read", |_| {
            message(MachinesReadResultMessage {
                success: true,
                machines: vec![
                    reading("home-id", "home", "here"),
                    reading("oma-id", "oma", "reachable"),
                    reading("sandbox-id", "ai-sandbox", "reachable"),
                ],
                ..MachinesReadResultMessage::new()
            })
        })
        .on("machine_processes", |_| {
            json!({ "event": "machine_processes_result", "success": false, "error": "not here" })
        })
        .on("set_setting", |_| {
            message(SettingsUpdatedMessage {
                success: Some(true),
                ..SettingsUpdatedMessage::new()
            })
        })
        .on("set_session_routing", |_| {
            message(RoutingResultMessage {
                success: true,
                ..RoutingResultMessage::new()
            })
        });
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    world
}

fn chord(action: Action) -> KeyEvent {
    match Keymap::from_setting(None, attn_testkit::platform()).binding(&action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{} has no single chord: {other:?}", action.id()),
    }
}

fn press(world: &mut World, key: Key) {
    world.gesture(|app| {
        app.key(KeyEvent {
            key,
            mods: Mods::default(),
        })
    });
}

fn named(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn rest(world: &mut World) {
    world.advance(Duration::from_secs(2));
    let commits = world.runtime().stats.commits;
    world.advance(Duration::from_secs(30));
    assert!(!world.runtime().animating);
    assert_eq!(world.runtime().stats.commits, commits);
}

fn menu(world: &World) -> Vec<(String, bool)> {
    world
        .screen()
        .all(Target::role("menu-item-radio"))
        .into_iter()
        .map(|n| (n.name.clone().unwrap_or_default(), n.is("checked")))
        .collect()
}

fn routings_set(world: &World) -> Vec<String> {
    world
        .daemon
        .sent_of("set_setting")
        .iter()
        .filter(|r| r["key"] == "delegation.routing")
        .map(|r| r["value"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn the_machines_tile_offers_here_auto_each_machine_and_each_group_and_a_choice_routes_new_delegations()
 {
    let mut world = start(with_tile(home("auto")));
    world.gesture(|app| app.click(Target::key("machines.route")));
    assert_eq!(
        menu(&world),
        [
            ("here".to_owned(), false),
            ("auto".to_owned(), true),
            ("home".to_owned(), false),
            ("oma".to_owned(), false),
            ("ai-sandbox".to_owned(), false),
            ("gpu".to_owned(), false),
            ("linux".to_owned(), false),
        ],
        "one group per name whatever its case, the global choice checked"
    );

    world.gesture(|app| app.click(Target::key("machines.route.linux")));
    assert_eq!(routings_set(&world), ["linux"]);
}

#[test]
fn a_machines_card_sends_new_agents_there_and_stopping_keeps_them_with_their_agent() {
    for (routing, button, saved) in [
        ("here", "Send new agents here", "oma"),
        ("oma", "Stop sending new agents here", "here"),
    ] {
        let mut world = start(with_tile(home(routing)));
        world.gesture(|app| app.click(Target::key("machines.card.oma-id")));
        assert_eq!(
            named(&world, "machines.vitals.route").as_deref(),
            Some(button)
        );
        world.gesture(|app| app.click(Target::key("machines.vitals.route")));
        assert_eq!(routings_set(&world), [saved]);
    }
}

#[test]
fn a_home_with_one_machine_offers_no_routing() {
    let mut world = start(with_tile(Home {
        outposts: Vec::new(),
        ..home("here")
    }));
    assert_eq!(named(&world, "machines.route"), None);
    world.gesture(|app| app.click(Target::key(FILTER)));
    world.gesture(|app| app.key(chord(Action::MachinesRoute)));
    assert!(menu(&world).is_empty(), "the chord opened a menu");
}

#[test]
fn the_route_chord_opens_the_menu_whose_keys_choose_and_escape_gives_the_keyboard_back_to_the_filter()
 {
    let mut world = start(with_tile(home("oma")));
    world.gesture(|app| app.click(Target::key(FILTER)));
    world.gesture(|app| app.key(chord(Action::MachinesRoute)));
    assert!(!menu(&world).is_empty(), "the chord opened no menu");
    assert!(routings_set(&world).is_empty(), "opening the menu chooses");
    press(&mut world, Key::Escape);
    assert!(menu(&world).is_empty());
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(FILTER),
        "escape gives the keyboard back to the filter"
    );

    world.gesture(|app| app.key(chord(Action::MachinesRoute)));
    press(&mut world, Key::Down);
    press(&mut world, Key::Enter);
    assert_eq!(routings_set(&world).len(), 1);
    assert!(menu(&world).is_empty(), "choosing leaves the menu open");
}

#[test]
fn the_route_chord_leaves_its_key_to_a_field_or_a_terminal_beside_the_tile() {
    let mut world = start(with_tile(home("oma")));
    world.gesture(|app| app.click(Target::key("terminal.r-a")));
    world.gesture(|app| app.key(chord(Action::MachinesRoute)));
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("terminal.r-a")
    );
    assert!(
        !world.daemon.sent_of("pty_input").is_empty(),
        "the terminal did not hear the key"
    );

    world.gesture(|app| app.click(Target::key("tile.a.rename")));
    world.gesture(|app| app.key(chord(Action::MachinesRoute)));
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("session.rename.field"),
        "the menu took the key from a field"
    );
    assert!(routings_set(&world).is_empty());
}

fn open_route(world: &mut World) {
    world.gesture(|app| app.key(chord(Action::UiCommandPalette)));
    world.gesture(|app| app.type_text("route"));
    press(world, Key::Enter);
}

fn rows(world: &World) -> Vec<(String, String, bool)> {
    world
        .screen()
        .all(Target::role("list-box-option"))
        .into_iter()
        .filter_map(|n| {
            let key = n.key.clone()?;
            key.strip_prefix("palette.row.")?;
            let detail = named(world, &format!("{key}.detail")).unwrap_or_default();
            let marked = world
                .runtime()
                .presented(&format!("{key}.chosen"))
                .is_some();
            Some((n.name.clone().unwrap_or_default(), detail, marked))
        })
        .collect()
}

fn routed_sessions(world: &World) -> Vec<Value> {
    world.daemon.sent_of("set_session_routing")
}

#[test]
fn the_palette_routes_the_agent_on_screen_to_a_choice_or_clears_its_own_routing() {
    let mut world = start(Home {
        sessions: vec![
            routed(agent("a", "release-train"), "linux", "a"),
            delegate("b", "fix-wire-reconnect", "a"),
        ],
        ..home("auto")
    });
    open_route(&mut world);
    assert_eq!(
        named(&world, "palette.dialog").as_deref(),
        Some("Route release-train's delegations")
    );
    assert_eq!(
        named(&world, "palette.count").as_deref(),
        Some("now: linux")
    );
    let s = |s: &str| s.to_owned();
    assert_eq!(
        rows(&world),
        [
            (s("here"), s("same machine as the agent"), false),
            (s("auto"), s("least busy machine"), false),
            (s("home"), s("machine · the home"), false),
            (s("oma"), s("machine"), false),
            (s("ai-sandbox"), s("machine"), false),
            (s("gpu"), s("group · oma"), false),
            (s("linux"), s("group · oma, ai-sandbox"), true),
            (s("Clear"), s("follow the global choice: auto"), false),
        ]
    );
    world.gesture(|app| app.type_text("oma"));
    press(&mut world, Key::Enter);
    assert_eq!(named(&world, "palette.dialog"), None);
    let sent = routed_sessions(&world);
    assert_eq!(sent.len(), 1, "{sent:?}");
    assert_eq!(sent[0]["session_id"], "s-a");
    assert_eq!(sent[0]["routing"], "oma");

    open_route(&mut world);
    world.gesture(|app| app.type_text("clear"));
    press(&mut world, Key::Enter);
    let cleared = routed_sessions(&world).pop().unwrap();
    assert_eq!(cleared["session_id"], "s-a");
    assert!(
        cleared.get("routing").is_none(),
        "Clear sends no routing: {cleared}"
    );

    open_route(&mut world);
    press(&mut world, Key::Escape);
    assert_eq!(named(&world, "palette.dialog").as_deref(), Some("Commands"));
    rest(&mut world);
}

#[test]
fn a_delegate_s_routing_says_where_it_comes_from_and_clear_follows_the_chain_above() {
    let mut world = start(Home {
        sessions: vec![
            routed(agent("a", "release-train"), "linux", "a"),
            routed(delegate("b", "fix-wire-reconnect", "a"), "gpu", "b"),
        ],
        active: "b",
        ..home("auto")
    });
    open_route(&mut world);
    assert_eq!(
        named(&world, "palette.dialog").as_deref(),
        Some("Route fix-wire-reconnect's delegations")
    );
    let clear = rows(&world).pop().unwrap();
    assert_eq!(clear.1, "follow release-train: linux");
    rest(&mut world);
}

#[test]
fn a_header_says_where_an_agent_delegates_only_when_that_is_another_machine() {
    let on = |host: &str, session: Session| Session {
        host: Some(host.into()),
        ..session
    };
    let world = start(Home {
        sessions: vec![
            on(
                "sandbox-id",
                routed(agent("a", "release-train"), "ai-sandbox", "a"),
            ),
            on("sandbox-id", routed(agent("b", "fix-wire"), "oma", "b")),
        ],
        ..home("here")
    });
    assert_eq!(named(&world, "tile.a.routing"), None);
    assert_eq!(
        named(&world, "tile.b.routing").as_deref(),
        Some("Delegates to oma, set on this agent")
    );

    let world = start(Home {
        sessions: vec![
            routed(agent("a", "release-train"), "home", "a"),
            routed(agent("b", "fix-wire"), "gpu", "b"),
        ],
        ..home("here")
    });
    assert_eq!(named(&world, "tile.a.routing"), None);
    assert_eq!(
        named(&world, "tile.b.routing").as_deref(),
        Some("Delegates to gpu, set on this agent")
    );
}
