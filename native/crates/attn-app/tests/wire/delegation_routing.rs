use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    CommandUsage, Desktop, DesktopPane, GetCommandUsageResultMessage, InitialStateMessage,
    MachineReading, MachinesReadResultMessage, OutpostInfo, OutpostsUpdatedMessage, Profile,
    RecordCommandUsageResultMessage, RoutingResultMessage, Session, SessionDelegatesTo,
    SessionStateChangedMessage, SettingsUpdatedMessage,
};
use attn_testkit::tree::{below, pane, row, tile};
use attn_testkit::{Daemon, Target, World, key_event, message};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};

use crate::wire::drawn_words;

const DESKTOP: &str = "work/desktop_1";
const FILTER: &str = "machines.filter";

fn outpost(id: &str, name: &str, groups: &[&str]) -> OutpostInfo {
    OutpostInfo {
        id: id.into(),
        name: name.into(),
        destination: format!("{name}:22"),
        state: "connected".into(),
        reach: "reachable".into(),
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
        id: format!("s-{id}"),
        label: label.into(),
        agent: "claude".into(),
        directory: format!("/work/{id}"),
        profile_id: "work".into(),
        ..Session::default()
    }
}

fn delegate(id: &str, label: &str, dispatcher: &str) -> Session {
    Session {
        dispatcher_session_id: Some(format!("s-{dispatcher}")),
        ..agent(id, label)
    }
}

fn routed(session: Session, routing: &str, set_on: &str) -> Session {
    Session {
        delegates_to: Some(SessionDelegatesTo {
            routing: routing.into(),
            set_on: format!("s-{set_on}"),
        }),
        ..session
    }
}

fn agent_pane(id: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: DESKTOP.into(),
        pane_id: id.into(),
        runtime_id: format!("r-{id}"),
        session_id: format!("s-{id}"),
        kind: "agent".into(),
        ..DesktopPane::default()
    }
}

fn desktop(tree: Value, active: &str) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: "work".into(),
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

/// A home whose settings turn routing on, or leave out the keys `off` names.
fn settings(routing: &str, off: &[&str]) -> BTreeMap<String, String> {
    [
        ("delegation_routing_enabled", "true"),
        ("repository_resolver_enabled", "true"),
        ("delegation.routing", routing),
    ]
    .into_iter()
    .filter(|(key, _)| !off.contains(key))
    .map(|(key, value)| (key.to_owned(), value.to_owned()))
    .collect()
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
        settings: settings(routing, &[]),
        outposts: machines(),
        sessions: vec![
            agent("a", "release-train"),
            delegate("b", "fix-wire-reconnect", "a"),
        ],
        tree: agents_only(),
        active: "a",
    }
}

/// `home` with a Machines tile beside its agents, which machine health shows.
fn with_tile(home: Home) -> Home {
    let mut settings = home.settings;
    settings.insert("machines_enabled".into(), "true".into());
    Home {
        settings,
        tree: with_machines_tile(),
        ..home
    }
}

fn reading(id: &str, name: &str, reach: &str) -> MachineReading {
    MachineReading {
        id: id.into(),
        name: name.into(),
        health: "ok".into(),
        reach: reach.into(),
        ..MachineReading::default()
    }
}

fn start(home: Home) -> World {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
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
                profile_id: r["profile_id"].as_str().unwrap().into(),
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

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn named(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key)).and_then(|n| n.name)
}

fn changes(world: &mut World, session: Session) {
    world.daemon.emit(SessionStateChangedMessage {
        session,
        ..SessionStateChangedMessage::new()
    });
    world.settle();
}

fn rest(world: &mut World) {
    world.advance(Duration::from_secs(2));
    assert!(world.runtime_rests_for(Duration::from_secs(30)));
}

fn strip(world: &World) -> Vec<(String, bool)> {
    world
        .screen()
        .children(Target::key("machines.route"))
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
    assert_eq!(
        strip(&world),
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
fn the_route_chord_takes_the_strip_on_the_global_choice_an_arrow_chooses_the_next_and_escape_leaves()
 {
    let mut world = start(with_tile(home("oma")));
    world.gesture(|app| app.click(Target::key(FILTER)));
    world.gesture(|app| app.key(chord(Action::MachinesRoute)));
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("machines.route.oma")
    );
    assert!(routings_set(&world).is_empty(), "taking the strip chooses");
    press(&mut world, Key::Right);
    assert_eq!(routings_set(&world), ["ai-sandbox"]);

    press(&mut world, Key::Escape);
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some(FILTER),
        "escape gives the keyboard back to the filter"
    );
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
        "the strip took the key from a field"
    );
    assert!(routings_set(&world).is_empty());
}

#[test]
fn under_the_strip_a_line_names_each_agent_that_routes_its_delegations_elsewhere() {
    let mut world = start(with_tile(Home {
        sessions: vec![
            routed(agent("a", "release-train"), "linux", "a"),
            routed(delegate("b", "fix-wire-reconnect", "a"), "linux", "a"),
            routed(agent("c", "docs-pass"), "auto", "c"),
        ],
        ..home("auto")
    }));
    assert_eq!(
        drawn_words(&world, "machines.route.elsewhere").as_deref(),
        Some("1 agent routes its delegations elsewhere: release-train → linux"),
        "an inherited routing or one that matches the global is not elsewhere"
    );

    changes(
        &mut world,
        routed(agent("c", "docs-pass"), "sandbox-id", "c"),
    );
    assert_eq!(
        drawn_words(&world, "machines.route.elsewhere").as_deref(),
        Some(
            "2 agents route their delegations elsewhere: docs-pass → ai-sandbox, release-train → linux"
        )
    );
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
            (s("here"), s("the caller's machine"), false),
            (s("auto"), s("every machine"), false),
            (s("home"), s("machine · the home"), false),
            (s("oma"), s("machine"), false),
            (s("ai-sandbox"), s("machine"), false),
            (s("gpu"), s("group · oma"), false),
            (s("linux"), s("group · oma, ai-sandbox"), true),
            (s("Clear"), s("follow the global: auto"), false),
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

fn routing_piece(world: &World, leaf: &str) -> Option<(String, String)> {
    let key = format!("tile.{leaf}.routing");
    let name = named(world, &key)?;
    Some((drawn_words(world, &key).unwrap_or_default(), name))
}

#[test]
fn a_header_says_where_its_agent_delegates_unless_here_from_the_global_its_own_or_its_chain() {
    let mut world = start(home("auto"));
    assert_eq!(
        routing_piece(&world, "a"),
        Some((
            "delegates → auto".to_owned(),
            "Delegates to auto, the global choice".to_owned()
        ))
    );

    changes(
        &mut world,
        routed(agent("a", "release-train"), "sandbox-id", "a"),
    );
    changes(
        &mut world,
        routed(delegate("b", "fix-wire-reconnect", "a"), "sandbox-id", "a"),
    );
    assert_eq!(
        routing_piece(&world, "a")
            .map(|(_, label)| label)
            .as_deref(),
        Some("Delegates to ai-sandbox, set on this agent"),
        "a machine shows by its name"
    );
    assert_eq!(
        routing_piece(&world, "b")
            .map(|(_, label)| label)
            .as_deref(),
        Some("Delegates to ai-sandbox, inherited from release-train")
    );

    rest(&mut world);

    let mut alone = start(Home {
        sessions: vec![
            routed(agent("a", "release-train"), "sandbox-id", "a"),
            delegate("b", "fix-wire-reconnect", "a"),
        ],
        tree: pane("a"),
        ..home("auto")
    });
    alone.resize((440.0, 900.0));
    assert_eq!(
        routing_piece(&alone, "a").map(|(said, _)| said).as_deref(),
        Some("→ ai-sandbox"),
        "a narrow header keeps the routing short"
    );
}

#[test]
fn a_header_says_nothing_of_routing_for_here_one_machine_or_the_feature_off() {
    let world = start(home("here"));
    assert_eq!(routing_piece(&world, "a"), None, "here is the default");

    let world = start(Home {
        outposts: Vec::new(),
        ..home("auto")
    });
    assert_eq!(routing_piece(&world, "a"), None, "a home of one machine");

    for off in ["delegation_routing_enabled", "repository_resolver_enabled"] {
        let world = start(Home {
            settings: settings("auto", &[off]),
            ..home("auto")
        });
        assert_eq!(routing_piece(&world, "a"), None, "{off} off");
    }
}

fn chain_routing(world: &World) -> Option<String> {
    let key = world
        .screen()
        .all(Target::role("dialog").name("Delegation chain"))
        .into_iter()
        .find_map(|n| n.key)?;
    named(world, &format!("{key}.picked.routing"))
}

#[test]
fn the_chain_says_where_the_picked_agent_delegates_and_where_that_was_set() {
    let mut world = start(home("auto"));
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    assert_eq!(
        chain_routing(&world).as_deref(),
        Some("Delegates to auto, the global choice")
    );
    press(&mut world, Key::Escape);

    changes(
        &mut world,
        routed(agent("a", "release-train"), "linux", "a"),
    );
    changes(
        &mut world,
        routed(delegate("b", "fix-wire-reconnect", "a"), "linux", "a"),
    );
    world.gesture(|app| app.click(Target::key("tile.a.role")));
    assert_eq!(
        chain_routing(&world).as_deref(),
        Some("Delegates to linux, set on this agent")
    );
    press(&mut world, Key::Down);
    assert_eq!(
        chain_routing(&world).as_deref(),
        Some("Delegates to linux, inherited from release-train")
    );
    rest(&mut world);
}

#[test]
fn with_one_machine_or_the_feature_off_routing_shows_nowhere() {
    for home in [
        Home {
            outposts: Vec::new(),
            ..home("auto")
        },
        Home {
            settings: settings("auto", &["delegation_routing_enabled"]),
            ..home("auto")
        },
    ] {
        let mut world = start(with_tile(home));
        assert!(!shows(&world, "machines.route"), "the strip shows");
        world.gesture(|app| app.key(chord(Action::MachinesRoute)));
        assert!(
            !world
                .screen()
                .focused()
                .and_then(|n| n.key)
                .is_some_and(|k| k.starts_with("machines.route")),
        );
        world.gesture(|app| app.key(chord(Action::UiCommandPalette)));
        world.gesture(|app| app.type_text("route"));
        assert!(
            !world
                .screen()
                .all(Target::role("list-box-option"))
                .into_iter()
                .any(|n| n.name.is_some_and(|name| name.contains("delegations"))),
            "the palette offers routing"
        );
        press(&mut world, Key::Escape);
        world.gesture(|app| app.click(Target::key("tile.a.role")));
        assert_eq!(chain_routing(&world), None);
    }
}

#[test]
fn groups_arrive_with_the_outposts_and_join_the_choices() {
    let mut world = start(with_tile(Home {
        outposts: vec![outpost("oma-id", "oma", &[])],
        ..home("auto")
    }));
    assert!(!shows(&world, "machines.route.gpu"));
    world.daemon.emit(OutpostsUpdatedMessage {
        outposts: vec![outpost("oma-id", "oma", &["gpu"])],
        home_name: Some("home".into()),
        home_groups: Some(vec!["fast".into()]),
        ..OutpostsUpdatedMessage::new()
    });
    world.settle();
    assert!(shows(&world, "machines.route.gpu"));
    assert_eq!(
        world
            .screen()
            .get(Target::key("machines.route.fast"))
            .name
            .as_deref(),
        Some("fast")
    );
}
