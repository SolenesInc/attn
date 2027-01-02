use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    Desktop, DesktopPane, InitialStateMessage, MachineAgents, MachineCapacity, MachineDisk,
    MachinePressure, MachineReading, MachineVitals, MachinesReadResultMessage, Profile,
    ProfileArrangementChangedMessage, ProfileID, Session, SessionDelegationRole,
};
use attn_testkit::tree::{below, pane, row, tile};
use attn_testkit::{Answer, Daemon, Target, World, key_event, message};
use serde_json::{Value, json};

use crate::wire::drawn_words;

const DESKTOP: &str = "work/desktop_1";
const GB: i64 = 1_000_000_000;

/// What the scripted home answers `machines_read` with, which a test changes between answers.
type Readings = Arc<Mutex<Vec<MachineReading>>>;

fn reading(
    id: &str,
    name: &str,
    health: &str,
    reach: &str,
    busy: f64,
    cores: i64,
) -> MachineReading {
    MachineReading {
        id: id.into(),
        name: name.into(),
        health: attn_protocol::MachineHealth::from_wire(health),
        reach: attn_protocol::MachineReach::from_wire(reach),
        agents: MachineAgents {
            live: 4,
            working: 1,
        },
        vitals: Some(MachineVitals {
            capacity: MachineCapacity {
                cores,
                memory: 32 * GB,
                os: "linux".into(),
                arch: "x86_64".into(),
            },
            cpu_busy_cores: busy,
            cpu_window_ms: 2000,
            load1: busy,
            memory_available: 9_800_000_000,
            pressure: MachinePressure::default(),
            disks: vec![MachineDisk {
                path: "/home/me/projects".into(),
                free: 212 * GB,
                total: 994 * GB,
            }],
        }),
        ..MachineReading::default()
    }
}

fn because(reading: MachineReading, reason: &str) -> MachineReading {
    MachineReading {
        reason: Some(reason.into()),
        ..reading
    }
}

fn home_busy() -> MachineReading {
    because(
        reading("home-id", "home", "busy", "here", 6.2, 8),
        "6.2 of 8 cores busy",
    )
}

fn oma_strained() -> MachineReading {
    MachineReading {
        agents: MachineAgents {
            live: 9,
            working: 7,
        },
        ..because(
            MachineReading {
                vitals: reading("oma", "oma", "strained", "reachable", 18.2, 24)
                    .vitals
                    .map(|v| MachineVitals {
                        memory_available: 1_100_000_000,
                        ..v
                    }),
                ..reading("oma", "oma", "strained", "reachable", 18.2, 24)
            },
            "1.1 GB memory available",
        )
    }
}

fn sandbox_unreachable() -> MachineReading {
    MachineReading {
        agents: MachineAgents {
            live: 2,
            working: 0,
        },
        vitals: None,
        ..because(
            reading(
                "sandbox",
                "ai-sandbox",
                "unreachable",
                "unreachable",
                0.0,
                16,
            ),
            "the bridge is down",
        )
    }
}

fn sandbox_ok() -> MachineReading {
    reading("sandbox", "ai-sandbox", "ok", "reachable", 2.1, 16)
}

fn sandbox_ok_named(name: &str) -> MachineReading {
    reading(name, name, "ok", "reachable", 2.1, 16)
}

const CARD: &str = "titlebar.machines.card";

fn typical() -> Vec<MachineReading> {
    vec![home_busy(), oma_strained(), sandbox_ok()]
}

fn desktop(tree: Value) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: ProfileID::new("work"),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: "a".into(),
        panes: vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "a".into(),
            runtime_id: attn_protocol::TerminalID::new("r-a"),
            session_id: attn_protocol::SessionID::new("s-a"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }],
        revision: 1,
        ..Desktop::default()
    }
}

fn with_tile() -> Value {
    row(vec![pane("a"), tile("m", "machines")])
}

fn without_tile() -> Value {
    row(vec![pane("a")])
}

fn start(readings: Vec<MachineReading>, tree: Value) -> (World, Readings) {
    start_on(readings, vec![desktop(tree)], DESKTOP)
}

const OTHER: &str = "work/desktop_2";

fn other_desktop() -> Desktop {
    Desktop {
        id: OTHER.into(),
        name: "Desktop 2".into(),
        shortcut_slot: Some(2),
        order_key: "2".into(),
        tree_json: pane("b").to_string(),
        active_pane_id: "b".into(),
        panes: vec![DesktopPane {
            desktop_id: OTHER.into(),
            pane_id: "b".into(),
            runtime_id: attn_protocol::TerminalID::new("r-b"),
            session_id: attn_protocol::SessionID::new("s-b"),
            kind: attn_protocol::LayoutPaneKind::Agent,
            ..DesktopPane::default()
        }],
        ..desktop(pane("a"))
    }
}

fn with_tile_popped_out() -> Value {
    let mut machines = tile("m", "machines");
    machines["window"] = json!({"x": 600.0, "y": 20.0, "width": 700.0, "height": 500.0});
    row(vec![pane("a"), machines])
}

fn start_on(
    readings: Vec<MachineReading>,
    desktops: Vec<Desktop>,
    current: &str,
) -> (World, Readings) {
    let (mut world, served) = start_at_home(readings, desktops, current);
    world.open_desktop();
    (world, served)
}

fn start_at_home(
    readings: Vec<MachineReading>,
    desktops: Vec<Desktop>,
    current: &str,
) -> (World, Readings) {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![Profile {
            id: ProfileID::new("work"),
            name: "Work".into(),
            current_desktop_id: current.into(),
            ..Profile::default()
        }]),
        sessions: Some(vec![
            Session {
                id: attn_protocol::SessionID::new("s-a"),
                label: "Agent a".into(),
                directory: "/work/a".into(),
                profile_id: ProfileID::new("work"),
                ..Session::default()
            },
            Session {
                id: attn_protocol::SessionID::new("s-b"),
                label: "Agent b".into(),
                agent: "claude".into(),
                state: attn_protocol::SessionState::Working,
                directory: "/work/b".into(),
                profile_id: ProfileID::new("work"),
                dispatcher_session_id: Some(attn_protocol::SessionID::new("s-a")),
                delegation_role: Some(SessionDelegationRole {
                    name: "Builder".into(),
                    ..SessionDelegationRole::default()
                }),
                ..Session::default()
            },
            Session {
                id: attn_protocol::SessionID::new("s-c"),
                label: "Agent c".into(),
                directory: "/work/c".into(),
                profile_id: ProfileID::new("work"),
                ..Session::default()
            },
            Session {
                id: attn_protocol::SessionID::new("s-d"),
                label: "Agent d".into(),
                directory: "/work/c".into(),
                profile_id: ProfileID::new("work"),
                dispatcher_session_id: Some(attn_protocol::SessionID::new("s-c")),
                ..Session::default()
            },
        ]),
        desktops: Some(desktops),
        ..InitialStateMessage::new()
    });
    let served: Readings = Arc::new(Mutex::new(readings));
    let answers = served.clone();
    daemon.on("machines_read", move |_| {
        message(MachinesReadResultMessage {
            success: true,
            machines: answers.lock().unwrap().clone(),
            ..MachinesReadResultMessage::new()
        })
    });
    daemon.on("machine_processes", |_| {
        listing("rustc --crate-name attn_app")
    });
    daemon.on("machine_load", |ask| recorded(ask, HOUR, 1.0));
    daemon.on(
        "machine_signal",
        |_| json!({ "event": "machine_signal_result", "success": true }),
    );
    for cmd in ["desktop_dock_tile", "desktop_show_leaf"] {
        daemon.on(
            cmd,
            |_| json!({ "event": "profile_action_result", "success": true }),
        );
    }
    (World::start_sized(daemon, (1600.0, 900.0)), served)
}

/// The machine's clock at its last reading, and how many readings an hour holds.
const RECORDED_AT: i64 = 1_800_000_000_000;
const HOUR: i64 = 360;

/// What a machine recorded of itself, a reading every 10 s: agent b used `cores` all along, with
/// the home's agent a beside it for the last ten readings.
fn recorded(ask: &attn_testkit::Request, readings: i64, cores: f64) -> Value {
    let since = ask["since_ms"].as_i64();
    let at: Vec<i64> = (0..readings)
        .rev()
        .map(|n| RECORDED_AT - n * 10_000)
        .filter(|&at| since.is_none_or(|since| at > since))
        .collect();
    let each = |of: &dyn Fn(i64) -> f64| at.iter().map(|&at| of(at)).collect::<Vec<f64>>();
    let late = |at: i64| if at > RECORDED_AT - 100_000 { 2.0 } else { 0.0 };
    let agent = |id: &str, name: &str, cores: Vec<f64>| {
        json!({
            "owner": { "kind": "session", "id": id, "name": name },
            "memory_mb": cores.iter().map(|c| (c * 1000.0) as i64).collect::<Vec<_>>(),
            "cpu_cores": cores,
        })
    };
    json!({
        "event": "machine_load_result",
        "success": true,
        "load": {
            "now_ms": RECORDED_AT,
            "at_ms": at,
            "cpu_cores": each(&|_| 6.0),
            "memory_mb": vec![20_000; at.len()],
            "owners": [
                agent("s-b", "Agent b", each(&|_| cores)),
                agent("s-a", "Agent a", each(&late)),
            ],
        },
    })
}

fn asked(world: &World) -> usize {
    world.daemon.sent_of("machines_read").len()
}

fn words(world: &World, key: &str) -> String {
    drawn_words(world, key).unwrap_or_else(|| panic!("{key} is not drawn"))
}

fn button(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("titlebar.machines"))
        .and_then(|n| n.name)
}

fn open_machines(world: &mut World) {
    let Some(Binding::Chord(chord)) = Keymap::default().binding(&Action::MachinesOpen) else {
        panic!("Open Machines has no chord");
    };
    world.gesture(|app| app.key(key_event(&chord)));
}

fn choose(world: &mut World, id: &str) {
    world.gesture(|app| app.click(Target::key(format!("machines.card.{id}"))));
}

#[test]
fn the_tile_heads_each_machines_river_redraws_it_as_its_reading_changes_and_a_press_shows_the_machines_vitals()
 {
    let (mut world, served) = start(
        vec![home_busy(), oma_strained(), sandbox_unreachable()],
        with_tile(),
    );

    for (id, says) in [
        ("home-id", vec!["home", "busy", "of 8", "9.8 GB free"]),
        ("oma", vec!["oma", "strained", "of 24", "1.1 GB free"]),
        (
            "sandbox",
            vec!["ai-sandbox", "unreachable", "the bridge is down"],
        ),
    ] {
        let heading = words(&world, &format!("machines.card.{id}"));
        for said in says {
            assert!(
                heading.contains(said),
                "{id} says {heading:?}, not {said:?}"
            );
        }
    }
    let lost = words(&world, "machines.river.sandbox");
    assert!(
        lost.contains("2 agents there"),
        "the unreachable machine's river says {lost:?}"
    );
    assert_eq!(
        button(&world).as_deref(),
        Some("Machines: ai-sandbox unreachable, oma strained, home busy")
    );
    assert!(
        world
            .screen()
            .find(Target::key("machines.vitals"))
            .is_none()
    );

    for (id, says) in [
        ("sandbox", vec!["the bridge is down", "Agents 2"]),
        ("oma", vec!["1.1 GB memory available", "7 of 9 working"]),
        (
            "home-id",
            vec![
                "6.2 of 8 cores busy",
                "22 of 32 GB",
                "212 GB free of 994 GB",
                "1 of 4 working",
                "linux · x86_64",
            ],
        ),
    ] {
        choose(&mut world, id);
        let vitals = words(&world, "machines.vitals");
        for said in says {
            assert!(
                vitals.contains(said),
                "{id}'s vitals say {vitals:?}, not {said:?}"
            );
        }
    }

    served.lock().unwrap()[1] = reading("oma", "oma", "ok", "reachable", 3.0, 24);
    let before = asked(&world);
    world.advance(Duration::from_secs(2));
    assert_eq!(asked(&world), before + 1);
    let oma = words(&world, "machines.card.oma");
    assert!(!oma.contains("strained"), "{oma:?}");
    assert_eq!(
        button(&world).as_deref(),
        Some("Machines: ai-sandbox unreachable, home busy")
    );
}

/// The key of a group's row, and of a process's, on `host`.
fn group_row(host: &str, owner: &str) -> String {
    format!("machines.group.{host}.{owner}")
}

fn process_row(host: &str, pid: i64) -> String {
    format!("machines.process.{host}.{pid}")
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

#[test]
fn a_press_on_a_machine_narrows_the_list_to_it_until_escape_and_one_that_turns_unreachable_drops_its_rows()
 {
    let (mut world, served) = start(typical(), with_tile());
    world.advance(Duration::from_secs(2));
    let (home, oma) = (
        group_row("home-id", "session-s-b"),
        group_row("oma", "session-s-b"),
    );
    assert!(shows(&world, &home) && shows(&world, &oma));

    world.gesture(|app| app.click(Target::key(process_row("home-id", 41188))));
    choose(&mut world, "oma");
    assert!(!shows(&world, &home) && shows(&world, &oma));
    chord(&mut world, &Action::MachinesKill);
    assert!(
        world.daemon.sent_of("machine_signal").is_empty(),
        "the kill chord reached a process the list no longer shows"
    );
    press(&mut world, rune::Key::Escape);
    assert!(shows(&world, &home) && shows(&world, &oma));

    let gone = MachineReading {
        id: "oma".into(),
        name: "oma".into(),
        ..sandbox_unreachable()
    };
    served.lock().unwrap()[1] = gone;
    world.advance(Duration::from_secs(4));
    assert!(shows(&world, &home) && !shows(&world, &oma));
}

fn tab_to(world: &mut World, key: &str) {
    world.gesture(|app| app.runtime.set_full_keyboard_access(true));
    for _ in 0..80 {
        if world.screen().focused().and_then(|n| n.key).as_deref() == Some(key) {
            return;
        }
        world.gesture(|app| app.key(super::queue::plain(rune::Key::Tab)));
    }
    panic!("Tab never reached {key}");
}

#[test]
fn focusing_the_machines_button_shows_the_machines_not_ok_worst_first_and_pressing_it_opens_the_tile()
 {
    let (mut world, _) = start_at_home(
        vec![
            home_busy(),
            sandbox_unreachable(),
            sandbox_ok_named("studio"),
            oma_strained(),
        ],
        vec![super::queue::home_desktop(), desktop(without_tile())],
        "work/home",
    );
    assert!(
        world.screen().find(Target::key(CARD)).is_none(),
        "the card shows before the button holds the keyboard"
    );

    tab_to(&mut world, "titlebar.machines");
    let card = words(&world, CARD);
    let at = |said: &str| {
        card.find(said)
            .unwrap_or_else(|| panic!("the card says {card:?}, not {said:?}"))
    };
    assert!(
        at("ai-sandbox unreachable") < at("oma strained") && at("oma strained") < at("home busy"),
        "the card lists the machines that are not ok worst first: {card:?}"
    );
    assert!(
        !card.contains("studio"),
        "the card lists an ok machine: {card:?}"
    );

    world.gesture(|app| app.key(super::queue::plain(rune::Key::Text(" ".into()))));
    let dock = world
        .daemon
        .sent_of("desktop_dock_tile")
        .pop()
        .expect("the button docked no tile");
    assert_eq!(dock["tile_kind"], "machines");
    assert_eq!(dock["edge"], "right");
    assert_eq!(dock["desktop_id"], "work/home");
}

#[test]
fn the_chord_opens_machines_in_a_home_that_stored_no_setting() {
    let (mut world, _) = start(typical(), without_tile());
    open_machines(&mut world);
    let docks = world.daemon.sent_of("desktop_dock_tile");
    assert_eq!(docks.len(), 1);
    assert_eq!(docks[0]["tile_kind"], "machines");
}

#[test]
fn the_window_asks_every_ten_seconds_for_the_button_and_every_two_while_the_tile_shows() {
    let (mut world, _) = start(typical(), without_tile());
    assert_eq!(asked(&world), 1, "the button did not ask on start");
    for _ in 0..9 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(asked(&world), 1, "the button asked again before 10 s");
    world.advance(Duration::from_secs(1));
    assert_eq!(asked(&world), 2, "the button did not ask again at 10 s");

    let (mut world, _) = start(typical(), with_tile());
    let first = asked(&world);
    for _ in 0..10 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(asked(&world) - first, 5, "the tile did not ask every 2 s");
}

#[test]
fn a_window_shown_again_within_the_interval_asks_at_once() {
    let (mut world, _) = start(typical(), without_tile());
    world.cover(true);
    world.advance(Duration::from_secs(1));
    world.cover(false);
    world.settle();
    assert_eq!(asked(&world), 2);
}

fn load_asks(world: &World, host: &str) -> Vec<Option<i64>> {
    (world.daemon.sent_of("machine_load").iter())
        .filter(|ask| ask["host"] == host)
        .map(|ask| ask["since_ms"].as_i64())
        .collect()
}

#[test]
fn a_covered_window_stops_asking_and_once_it_shows_asks_only_for_what_the_machines_recorded_since()
{
    let (mut world, _) = start(typical(), with_tile());
    world.advance(Duration::from_secs(2));
    assert_eq!(
        load_asks(&world, "oma"),
        [None],
        "the tile asks once for the whole hour"
    );

    world.cover(true);
    let before = asked(&world);
    for _ in 0..7 {
        world.advance(Duration::from_secs(10));
    }
    assert_eq!(asked(&world), before, "a covered window went on asking");
    assert_eq!(load_asks(&world, "oma").len(), 1);

    world.cover(false);
    world.settle();
    assert_eq!(
        asked(&world),
        before + 1,
        "the window did not ask once it showed"
    );
    assert_eq!(load_asks(&world, "oma"), [None, Some(RECORDED_AT)]);
}

#[test]
fn with_only_the_button_on_screen_vitals_that_move_run_no_view_until_a_health_word_changes() {
    let (mut world, served) = start(typical(), without_tile());
    world.advance(Duration::from_secs(10));
    let commits = world.runtime().stats.commits;
    served.lock().unwrap()[0] = reading("home", "home", "busy", "here", 7.1, 8);
    let before = asked(&world);
    world.advance(Duration::from_secs(10));
    assert_eq!(asked(&world), before + 1);
    assert_eq!(
        world.runtime().stats.commits,
        commits,
        "the window ran its view for busy cores only the tile shows"
    );
    served.lock().unwrap()[1] = reading("oma", "oma", "ok", "reachable", 3.0, 24);
    world.advance(Duration::from_secs(10));
    assert!(world.runtime().stats.commits > commits);
    assert_eq!(button(&world).as_deref(), Some("Machines: home busy"));
}

#[test]
fn a_tile_popped_out_of_another_desktop_asks_at_its_rate_until_covered_and_never_draws_the_main_window()
 {
    let (mut world, _) = start_on(
        typical(),
        vec![desktop(with_tile_popped_out()), other_desktop()],
        OTHER,
    );
    let window = world.tile_windows().remove(0).key;
    for _ in 0..70 {
        world.advance(Duration::from_secs(1));
    }
    let main = world.runtime().stats.commits;
    let asks = asked(&world);
    for _ in 0..20 {
        world.advance(Duration::from_secs(1));
    }
    assert!(
        asked(&world) - asks >= 10,
        "the popped-out tile asked {} times in 20 s",
        asked(&world) - asks
    );
    assert_eq!(
        world.runtime().stats.commits,
        main,
        "the main window ran its view for the tile window's answers"
    );
    let oma = world
        .tile_screen(&window)
        .get(Target::key("machines.card.oma"));
    assert_eq!(oma.name.as_deref(), Some("oma, strained"));

    world.cover_tile_window(&window, true);
    let since = asked(&world);
    for _ in 0..10 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(asked(&world) - since, 1, "only the main window should ask");

    let since = asked(&world);
    world.cover_tile_window(&window, false);
    assert_eq!(
        asked(&world) - since,
        1,
        "the tile should ask when it shows"
    );
}

/// When the build's rustc started, which names it with its pid for a signal.
const BUILD_STARTED: &str = "2026-12-05T14:02:00.123456789Z";

/// What the scripted machine lists: a build under agent b, and a process of another user whose
/// CPU and memory the machine cannot read.
fn listing(command: &str) -> Value {
    json!({
        "event": "machine_processes_result",
        "success": true,
        "processes": {
            "groups": [
                {
                    "owner": { "kind": "session", "id": "s-b", "name": "Agent b" },
                    "cpu_cores": 3.1,
                    "memory": 6_200_000_000_i64,
                    "count": 14,
                    "processes": [{
                        "pid": 41188,
                        "started_at": BUILD_STARTED,
                        "name": "rustc",
                        "command": command,
                        "user": "me",
                        "cpu_cores": 1.0,
                        "memory": 2_100_000_000_i64
                    }]
                },
                {
                    "cpu_cores": 0.0,
                    "memory": 0,
                    "count": 1,
                    "processes": [{
                        "pid": 1204,
                        "started_at": "2026-12-05T08:00:00Z",
                        "name": "WindowServer",
                        "command": "WindowServer",
                        "user": "_windowserver"
                    }]
                }
            ],
            "total": 15,
            "cpu_window_ms": 2000
        }
    })
}

fn asks_for_processes(world: &World) -> Vec<attn_testkit::Request> {
    world.daemon.sent_of("machine_processes")
}

fn chord(world: &mut World, action: &Action) {
    let Some(Binding::Chord(chord)) = Keymap::default().binding(action) else {
        panic!("{} has no chord", action.id());
    };
    world.gesture(|app| app.key(key_event(&chord)));
}

fn filter(world: &mut World) {
    world.gesture(|app| app.click(Target::key("machines.filter")));
}

fn press(world: &mut World, key: rune::Key) {
    world.gesture(|app| {
        app.key(rune::KeyEvent {
            key,
            mods: rune::Mods::default(),
        });
    });
}

#[test]
fn each_keystroke_in_the_filter_asks_every_machine_with_the_whole_filter() {
    let (mut world, _) = start(typical(), with_tile());
    filter(&mut world);
    let before = asks_for_processes(&world).len();
    for ch in ["r", "u", "s"] {
        world.gesture(|app| app.type_text(ch));
    }

    let asks = asks_for_processes(&world);
    for host in ["home-id", "oma", "sandbox"] {
        let filters: Vec<Value> = (asks[before..].iter())
            .filter(|ask| ask["host"] == host)
            .map(|ask| ask["filter"].clone())
            .collect();
        assert_eq!(filters, ["r", "ru", "rus"], "each keystroke asks {host}");
    }
    assert!(asks[before..].iter().all(|ask| ask["sort"] == "cpu"));
    let table = words(&world, "machines.processes");
    for said in [
        "Agent b",
        "6.2 GB",
        "+ 13 more",
        "rustc --crate-name attn_app",
        "2.1 GB",
        "Not started by attn",
        "oma",
    ] {
        assert!(
            table.contains(said),
            "the table says {table:?}, not {said:?}"
        );
    }
    let unreadable = words(&world, &process_row("oma", 1204));
    assert!(
        unreadable.contains('—'),
        "a process the machine cannot read says {unreadable:?}"
    );

    chord(&mut world, &Action::MachinesSort);
    let sorted = asks_for_processes(&world)
        .pop()
        .expect("sorting asked nothing");
    assert_eq!(sorted["sort"], "memory");
    assert_eq!(sorted["filter"], "rus", "sorting dropped the filter");
    assert!(
        checked(&world, "machines.sort.memory"),
        "the switch shows memory"
    );

    world.gesture(|app| app.click(Target::key("machines.sort.cpu")));
    let sorted = asks_for_processes(&world)
        .pop()
        .expect("the switch asked nothing");
    assert_eq!(sorted["sort"], "cpu");
    assert_eq!(sorted["filter"], "rus", "the switch dropped the filter");
}

fn limited(raised: bool) -> Value {
    let mut answer = listing("rustc --crate-name attn_app");
    let owner = &mut answer["processes"]["groups"][0]["owner"];
    owner["memory_limit"] = json!(if raised {
        57_600_000_000_i64
    } else {
        48_000_000_000
    });
    owner["memory_limit_own"] = json!(raised);
    answer
}

#[test]
fn the_tile_shows_what_an_agent_uses_of_its_memory_limit() {
    let (mut world, _) = start(typical(), with_tile());
    world.daemon.on("machine_processes", |_| limited(false));
    world.advance(Duration::from_secs(2));
    let agent = group_row("oma", "session-s-b");
    world.gesture(|app| app.click(Target::key(agent.clone())));
    let limit = format!("{agent}.details.limit");
    assert_eq!(words(&world, &limit), "6.2 GB of 48 GB limit");

    world.daemon.on("machine_processes", |_| limited(true));
    world.advance(Duration::from_secs(4));
    assert_eq!(words(&world, &limit), "6.2 GB of 58 GB limit");
}

fn open_limit(world: &mut World, raised: bool) {
    let listed = move |_: &_| {
        let mut answer = limited(raised);
        answer["processes"]["memory_limits"] = json!({ "agent": 48_000_000_000_i64, "shared": 57_600_000_000_i64, "memory": 64_000_000_000_i64 });
        answer
    };
    world.daemon.on("machine_processes", listed);
    world.advance(Duration::from_secs(2));
    let agent = group_row("oma", "session-s-b");
    let details = format!("{agent}.details.set-limit");
    if world.screen().find(Target::key(&*details)).is_none() {
        world.gesture(|app| app.click(Target::key(agent)));
    }
    world.gesture(|app| app.click(Target::key(details)));
    world.settle();
}

#[test]
fn the_tile_gives_an_agent_a_memory_limit_of_its_own_and_takes_it_back() {
    const SET: &str = "set_session_memory_limit";
    const TOO_MUCH: &str =
        "90 GB is more than the 57.6 GB that all agents on that machine may use together";
    let field = || Target::role("text-input").name("Limit");
    let (mut world, _) = start(typical(), with_tile());
    world.daemon.on(SET, |asked| {
        let too_much = asked["limit"] == "90 GB";
        json!({
            "event": "session_memory_limit_result",
            "request_id": asked["request_id"],
            "success": !too_much,
            "error": too_much.then_some(TOO_MUCH),
        })
    });
    let limits = |world: &World| -> Vec<Value> {
        let sent = world.daemon.sent_of(SET);
        sent.iter()
            .map(|asked| json!([asked["session_id"], asked["limit"]]))
            .collect()
    };
    let asks = |world: &World| world.screen().find(Target::role("dialog")).is_some();

    open_limit(&mut world, false);
    assert_eq!(world.screen().get(field()).value.as_deref(), Some(""));
    let shown = world.screen().to_string();
    assert!(shown.contains("48 GB, the normal limit"), "{shown}");
    world.gesture(|app| app.type_text("60GB"));
    world.gesture(|app| app.press("escape"));
    world.settle();
    assert!(!asks(&world));
    assert!(limits(&world).is_empty(), "a cancel changes nothing");

    open_limit(&mut world, false);
    world.gesture(|app| {
        app.type_text("90gb");
        app.press("enter");
    });
    world.settle();
    let alert = world.screen().get(Target::role("alert"));
    assert_eq!(alert.name.as_deref(), Some(TOO_MUCH));
    assert_eq!(world.screen().get(field()).value.as_deref(), Some("90gb"));
    world.gesture(|app| {
        app.press("mod+a");
        app.type_text("56.55 GB");
        app.press("enter");
    });
    world.settle();
    assert!(!asks(&world));
    assert_eq!(
        limits(&world),
        [json!(["s-b", "90 GB"]), json!(["s-b", "56550 MB"])]
    );

    open_limit(&mut world, true);
    assert_eq!(
        world.screen().get(field()).value.as_deref(),
        Some("57.6 GB")
    );
    world.gesture(|app| app.press("enter"));
    world.settle();
    assert!(!asks(&world));
    assert_eq!(
        limits(&world).len(),
        2,
        "what it has already is not set again"
    );
    open_limit(&mut world, true);
    world.gesture(|app| {
        app.press("backspace");
        app.press("enter");
    });
    world.settle();
    assert_eq!(limits(&world)[2], json!(["s-b", null]));
}

/// The machine's answer once what attn did not start is the busiest, and the largest.
fn turned(mut answer: Value) -> Value {
    let rest = &mut answer["processes"]["groups"][1];
    rest["cpu_cores"] = json!(5.0);
    rest["memory"] = json!(9_000_000_000_i64);
    answer
}

/// Whether the processes list Agent b's group before the one attn did not start.
fn agent_b_first(world: &World) -> bool {
    let rows = words(world, "machines.processes");
    let at = |said: &str| {
        rows.find(said)
            .unwrap_or_else(|| panic!("{said:?} is not in {rows:?}"))
    };
    at("Agent b") < at("Not started by attn")
}

fn point_at(world: &mut World, key: &str) {
    let [x, y, w, h] = world.screen().bounds(Target::key(key)).expect("it shows");
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
}

#[test]
fn the_rows_move_at_most_every_ten_seconds_and_never_under_the_pointer_or_a_picked_row() {
    let one = vec![reading("oma", "oma", "ok", "reachable", 3.0, 24)];
    let (mut world, _) = start(one, with_tile());
    let wait = |world: &mut World, times: usize| {
        for _ in 0..times {
            world.advance(Duration::from_secs(2));
        }
    };
    wait(&mut world, 1);
    world.daemon.on("machine_processes", |_| {
        turned(listing("rustc --crate-name attn_app"))
    });
    wait(&mut world, 2);
    assert!(agent_b_first(&world), "the rows moved within ten seconds");
    point_at(&mut world, PROCESS);
    wait(&mut world, 6);
    assert!(agent_b_first(&world), "the rows moved under the pointer");

    world.gesture(|app| app.click(Target::key(PROCESS)));
    point_at(&mut world, "machines.filter");
    wait(&mut world, 6);
    assert!(agent_b_first(&world), "the rows moved under the picked one");

    world.gesture(|app| app.click(Target::key("machines.sort.memory")));
    assert!(!agent_b_first(&world), "the new sort kept the old order");

    world.daemon.on("machine_processes", |_| {
        listing("rustc --crate-name attn_app")
    });
    wait(&mut world, 6);
    assert!(
        !agent_b_first(&world),
        "the rows moved under the picked one after the sort"
    );

    press(&mut world, rune::Key::Escape);
    wait(&mut world, 6);
    assert!(
        agent_b_first(&world),
        "the rows kept their order once none was picked"
    );
}

fn checked(world: &World, key: &str) -> bool {
    world
        .screen()
        .get(Target::key(key))
        .states
        .iter()
        .any(|s| s == "checked")
}

const PROCESS: &str = "machines.process.oma.41188";

#[test]
fn an_answer_older_than_the_latest_ask_is_dropped() {
    let (mut world, _) = start(typical(), with_tile());
    world
        .daemon
        .answer_in_turn("machine_processes", (0..16).map(|_| Answer::Hold));
    filter(&mut world);
    world.gesture(|app| app.type_text("c"));
    let older = asks_for_processes(&world)
        .into_iter()
        .rfind(|ask| ask["host"] == "oma")
        .expect("oma was asked for c");
    assert_eq!(older["filter"], json!("c"));

    world.cover(true);
    world.cover(false);
    world.advance(Duration::from_secs(2));
    let newer = asks_for_processes(&world)
        .into_iter()
        .rfind(|ask| ask["host"] == "oma")
        .expect("oma was asked again after returning from cover");
    assert_ne!(older["request_id"], newer["request_id"]);

    world
        .daemon
        .reply_to(&newer, listing("cargo build --release"));
    world.settle();
    world.daemon.reply_to(&older, listing("cat stale-answer"));
    world.settle();

    let table = words(&world, "machines.processes");
    assert!(table.contains("cargo build --release"), "{table:?}");
    assert!(
        !table.contains("cat stale-answer"),
        "the older answer replaced the newer: {table:?}"
    );
}

#[test]
fn rapid_filter_edits_keep_one_request_in_flight_ignore_superseded_replies_and_converge() {
    let (mut world, _) = start(typical(), with_tile());
    world
        .daemon
        .answer_in_turn("machine_processes", (0..32).map(|_| Answer::Hold));
    filter(&mut world);
    let before = asks_for_processes(&world).len();

    world.gesture(|app| app.type_text("cargo"));

    let asks = asks_for_processes(&world);
    for host in ["home-id", "oma", "sandbox"] {
        let sent: Vec<Value> = asks[before..]
            .iter()
            .filter(|ask| ask["host"] == host)
            .map(|ask| ask["filter"].clone())
            .collect();
        assert_eq!(
            sent,
            [json!("c")],
            "host {host} must keep at most one request in flight during rapid edits"
        );
    }

    let oma_first = asks[before..]
        .iter()
        .find(|ask| ask["host"] == "oma")
        .cloned()
        .expect("oma first ask");
    world
        .daemon
        .reply_to(&oma_first, listing("cat stale-answer"));
    world.settle();

    let table = words(&world, "machines.processes");
    assert!(
        !table.contains("cat stale-answer"),
        "superseded reply for 'c' must be ignored while dirty: {table:?}"
    );

    let oma_asks: Vec<attn_testkit::Request> = asks_for_processes(&world)[before..]
        .iter()
        .filter(|ask| ask["host"] == "oma")
        .cloned()
        .collect();
    assert_eq!(
        oma_asks
            .iter()
            .map(|a| a["filter"].clone())
            .collect::<Vec<_>>(),
        [json!("c"), json!("cargo")],
        "reply to 'c' issues one coalesced follow-up for the latest filter 'cargo'"
    );

    world.gesture(|app| app.type_text(" test"));
    let oma_while_busy: Vec<Value> = asks_for_processes(&world)[before..]
        .iter()
        .filter(|ask| ask["host"] == "oma")
        .map(|ask| ask["filter"].clone())
        .collect();
    assert_eq!(
        oma_while_busy,
        [json!("c"), json!("cargo")],
        "further rapid edits while 'cargo' is in flight do not overlap"
    );

    world
        .daemon
        .reply_to(&oma_asks[1], listing("cargo stale-mid"));
    world.settle();
    let table = words(&world, "machines.processes");
    assert!(
        !table.contains("cargo stale-mid"),
        "superseded mid-edit reply must be ignored: {table:?}"
    );

    let oma_latest = asks_for_processes(&world)[before..]
        .iter()
        .filter(|ask| ask["host"] == "oma")
        .cloned()
        .collect::<Vec<_>>();
    assert_eq!(
        oma_latest
            .iter()
            .map(|a| a["filter"].clone())
            .collect::<Vec<_>>(),
        [json!("c"), json!("cargo"), json!("cargo test")],
        "follow-up converges to the latest filter 'cargo test'"
    );

    world
        .daemon
        .reply_to(&oma_latest[2], listing("cargo test --locked"));
    world.settle();
    let table = words(&world, "machines.processes");
    assert!(table.contains("cargo test --locked"), "{table:?}");
    assert!(!table.contains("cat stale-answer"), "{table:?}");
    assert!(!table.contains("cargo stale-mid"), "{table:?}");
}

#[test]
fn the_kill_chord_sends_term_then_kill_to_the_same_pid_and_start_time() {
    let (mut world, _) = start(vec![oma_strained()], with_tile());
    filter(&mut world);
    press(&mut world, rune::Key::Down);
    press(&mut world, rune::Key::Down);

    chord(&mut world, &Action::MachinesKill);
    let mark = words(&world, PROCESS);
    assert!(mark.contains("TERM sent"), "the marked row says {mark:?}");
    chord(&mut world, &Action::MachinesKill);

    let signals: Vec<(Value, Value, Value, Value)> = world
        .daemon
        .sent_of("machine_signal")
        .iter()
        .map(|s| {
            (
                s["host"].clone(),
                s["pid"].clone(),
                s["started_at"].clone(),
                s["signal"].clone(),
            )
        })
        .collect();
    let named = |signal: &str| {
        (
            json!("oma"),
            json!(41188),
            json!(BUILD_STARTED),
            json!(signal),
        )
    };
    assert_eq!(signals, [named("term"), named("kill")]);
    assert!(words(&world, PROCESS).contains("KILL sent"));
}

#[test]
fn after_a_refused_signal_the_row_shows_the_machines_words_and_both_stop_controls_still_say_force_kill_as_a_press_sends_kill()
 {
    let (mut world, _) = start(vec![oma_strained()], with_tile());
    world.daemon.on("machine_signal", |_| {
        json!({
            "event": "machine_signal_result",
            "success": false,
            "error": "operation not permitted",
        })
    });
    world.advance(Duration::from_secs(2));
    world.gesture(|app| app.click(Target::key(PROCESS)));
    let stop = format!("{PROCESS}.details.stop");
    world.gesture(|app| app.click(Target::key(stop.as_str())));
    let row = words(&world, PROCESS);
    assert!(
        row.contains("operation not permitted"),
        "the row says {row:?}"
    );
    world.gesture(|app| app.click(Target::key(stop.as_str())));

    assert!(words(&world, &stop).contains("Force kill"));
    point_at(&mut world, PROCESS);
    let icon = world
        .screen()
        .get(Target::key(format!("{PROCESS}.stop")))
        .name;
    assert_eq!(icon.as_deref(), Some("Force kill rustc"));
    world.gesture(|app| app.click(Target::key(stop.as_str())));
    let signals: Vec<Value> = world
        .daemon
        .sent_of("machine_signal")
        .iter()
        .map(|s| s["signal"].clone())
        .collect();
    assert_eq!(signals, [json!("term"), json!("kill"), json!("kill")]);
}

#[test]
fn the_kill_chord_signals_nothing_once_the_keyboard_left_the_filter() {
    let (mut world, _) = start(vec![oma_strained()], with_tile());
    filter(&mut world);
    press(&mut world, rune::Key::Down);
    press(&mut world, rune::Key::Down);
    world.gesture(|app| app.click(Target::key("terminal.r-a")));
    chord(&mut world, &Action::MachinesKill);
    assert!(world.daemon.sent_of("machine_signal").is_empty());
    assert!(
        !words(&world, PROCESS).contains("TERM"),
        "the row was marked"
    );
}

#[test]
fn a_folded_machines_tile_asks_at_the_button_rate_without_drawing_its_vitals() {
    let mut agent = pane("a");
    agent["accordion"] = true.into();
    let (mut world, served) = start(typical(), below(agent, tile("m", "machines")));
    assert!(
        world
            .screen()
            .find(Target::key("machines.vitals"))
            .is_none()
    );
    let since = asked(&world);
    let commits = world.runtime().stats.commits;
    served.lock().unwrap()[0] = reading("home-id", "home", "busy", "here", 7.1, 8);

    for _ in 0..10 {
        world.advance(Duration::from_secs(1));
    }

    assert_eq!(asked(&world) - since, 1);
    assert_eq!(world.runtime().stats.commits, commits);
}

#[test]
fn an_unchanged_late_reply_wakes_polling_without_requesting_a_new_view() {
    let readings = typical();
    let (mut world, _) = start(readings.clone(), with_tile());
    for _ in 0..35 {
        world.advance(Duration::from_secs(2));
    }
    world.daemon.on("machines_read", |_| ());
    world.daemon.on("machine_processes", |_| ());
    world.advance(Duration::from_secs(2));
    let request = world.daemon.sent_of("machines_read").pop().unwrap();
    world.advance(Duration::from_secs(2));

    let since = asked(&world);
    let commits = world.runtime().stats.commits;
    world.deliver_one_frame(MachinesReadResultMessage {
        request_id: request["request_id"].as_str().unwrap().into(),
        success: true,
        machines: readings,
        ..MachinesReadResultMessage::new()
    });
    let wake = world
        .runtime()
        .wake_deadline()
        .expect("the reply should wake polling");
    assert!(wake <= world.now().as_secs_f64(), "next poll is due now");
    world.settle();
    assert_eq!(asked(&world) - since, 1);
    assert_eq!(world.runtime().stats.commits, commits);
}

#[test]
fn fullscreen_layers_pause_machines_tile_polling_and_hiding_the_window_rests() {
    let (mut world, _) = start(typical(), with_tile());
    choose(&mut world, "home-id");
    world.advance(Duration::from_secs(2));
    assert!(!asks_for_processes(&world).is_empty());

    for open in [
        Action::NotebookOpenFullscreen,
        Action::ShowAsks { ask: None },
        Action::DesktopOverview,
        Action::UiOpenSettings,
    ] {
        world.gesture(|app| {
            app.update(|state, tx| {
                attn_app::dispatch(state, open.clone(), tx);
            })
        });
        let reads_before = asked(&world);
        let procs_before = asks_for_processes(&world).len();
        for _ in 0..5 {
            world.advance(Duration::from_secs(1));
        }
        assert!(
            asked(&world) - reads_before <= 1,
            "{} kept polling machines at tile cadence ({} reads in 5s)",
            open.id(),
            asked(&world) - reads_before
        );
        assert_eq!(
            asks_for_processes(&world).len(),
            procs_before,
            "{} kept polling machine processes while obscured",
            open.id()
        );
        press(&mut world, rune::Key::Escape);
        world.settle();
    }

    world.cover(true);
    let reads_before = asked(&world);
    world.advance(Duration::from_secs(5));
    assert!(
        world.runtime_rests_for(Duration::from_secs(20)),
        "a hidden window with a machines tile must stay at rest"
    );
    assert_eq!(asked(&world), reads_before);
}

const OMA: &str = "machines.river.oma";

fn drag_river(world: &mut World, by: f32) {
    let water = Target::key(format!("{OMA}.water"));
    let [x, y, w, h] = world.screen().bounds(water).expect("the river draws");
    let from = (x + w / 2.0, y + h / 2.0);
    world.gesture(|app| app.drag_from(from, (from.0 + by, from.1)));
}

#[test]
fn the_river_names_who_uses_a_machine_and_an_arrow_or_a_drag_goes_back_to_who_did() {
    let (mut world, _) = start(vec![oma_strained()], with_tile());
    world.advance(Duration::from_secs(2));
    let names = |world: &World| words(world, OMA);
    let now = names(&world);
    for said in ["Agent b", "3.1", "Everything else"] {
        assert!(now.contains(said), "the river says {now:?}, not {said:?}");
    }
    assert!(words(&world, "machines.times").contains("now"));
    assert!(!shows(&world, "machines.now"));

    filter(&mut world);
    for _ in 0..6 {
        press(&mut world, rune::Key::Left);
    }
    let before = names(&world);
    assert!(
        before.contains("Agent b") && before.contains("1.0") && !before.contains("Agent a"),
        "a span back the river says {before:?}"
    );
    press(&mut world, rune::Key::Escape);
    assert!(!shows(&world, "machines.now"), "escape comes back to now");
    assert!(names(&world).contains("3.1"));

    drag_river(&mut world, 200.0);
    assert!(
        shows(&world, "machines.now"),
        "a drag right goes back in time"
    );
    world.gesture(|app| app.click(Target::key("machines.now")));
    assert!(!shows(&world, "machines.now"));
}

#[test]
fn a_press_on_a_name_unfolds_the_agents_group_with_all_its_processes_and_a_second_folds_it() {
    let (mut world, _) = start(typical(), with_tile());
    world.advance(Duration::from_secs(2));
    let name = format!("{OMA}.name.session-s-b");
    world.gesture(|app| app.click(Target::key(name.as_str())));
    let row = group_row("oma", "session-s-b");
    let details = words(&world, &format!("{row}.details"));
    for said in ["working", "Builder", "for Agent a", "Go to agent"] {
        assert!(
            details.contains(said),
            "the group says {details:?}, not {said:?}"
        );
    }
    let ask = asks_for_processes(&world)
        .pop()
        .expect("the press asked nothing");
    assert_eq!(
        (&ask["host"], &ask["expand"]),
        (&json!("oma"), &json!("s-b"))
    );

    world.gesture(|app| app.click(Target::key(name.as_str())));
    assert!(!shows(&world, &format!("{row}.details")));

    world.gesture(|app| app.click(Target::key(format!("{OMA}.name.rest"))));
    let ask = asks_for_processes(&world)
        .pop()
        .expect("the press asked nothing");
    assert_eq!(
        ask["expand"], "outside",
        "everything else opens its busiest group"
    );
}

#[test]
fn agents_that_delegate_share_an_ink_whose_press_narrows_the_list_to_them() {
    let (mut world, served) = start(typical(), with_tile());
    world.advance(Duration::from_secs(2));
    assert!(
        !shows(&world, "machines.work.s-c"),
        "agents that used nothing have an ink"
    );
    let rest = group_row("oma", "outside");
    assert!(shows(&world, &rest));
    world.gesture(|app| app.click(Target::key("machines.work.s-a")));
    assert!(shows(&world, &group_row("oma", "session-s-b")) && !shows(&world, &rest));
    assert!(words(&world, "machines.processes.columns").contains("of Agent a"));
    world.gesture(|app| app.click(Target::key("machines.all")));
    assert!(shows(&world, &rest));

    world.gesture(|app| app.click(Target::key("machines.work.s-a")));
    assert!(!shows(&world, &rest));
    world.daemon.on("machine_processes", |_| {
        json!({
            "event": "machine_processes_result",
            "success": true,
            "processes": {
                "groups": [{
                    "cpu_cores": 0.2,
                    "memory": 500_000_000_i64,
                    "count": 1,
                    "processes": [{
                        "pid": 1204,
                        "started_at": "2026-12-05T08:00:00Z",
                        "name": "WindowServer",
                        "command": "WindowServer",
                        "user": "_windowserver"
                    }]
                }],
                "total": 1,
                "cpu_window_ms": 2000
            }
        })
    });
    world.daemon.on("machine_load", |_| {
        json!({
            "event": "machine_load_result",
            "success": true,
            "load": {
                "now_ms": RECORDED_AT + 4_000_000,
                "at_ms": [],
                "cpu_cores": [],
                "memory_mb": [],
                "owners": [],
            },
        })
    });
    world.advance(Duration::from_secs(10));
    assert!(
        shows(&world, &rest) && !shows(&world, "machines.all"),
        "a work that lost its ink left the tile scoped without Show all"
    );

    let home_rest = group_row("home-id", "outside");
    choose(&mut world, "oma");
    assert!(!shows(&world, &home_rest));
    served.lock().unwrap().retain(|card| card.id != "oma");
    world.advance(Duration::from_secs(2));
    assert!(
        shows(&world, &home_rest) && !shows(&world, "machines.all"),
        "a removed machine left the tile scoped without Show all"
    );
}

#[test]
fn stepping_down_from_an_unfolded_group_reaches_processes_past_the_first_three() {
    let (mut world, _) = start(vec![oma_strained()], with_tile());
    world.daemon.on("machine_processes", |ask| {
        let count = if ask["expand"] == "s-b" { 5 } else { 3 };
        let procs: Vec<Value> = (0..count)
            .map(|i| {
                json!({
                    "pid": 41181 + i,
                    "started_at": BUILD_STARTED,
                    "name": format!("worker-{i}"),
                    "command": format!("worker-{i} --job {i}"),
                    "user": "me",
                    "cpu_cores": 0.5,
                    "memory": 500_000_000_i64,
                })
            })
            .collect();
        json!({
            "event": "machine_processes_result",
            "success": true,
            "processes": {
                "groups": [{
                    "owner": { "kind": "session", "id": "s-b", "name": "Agent b" },
                    "cpu_cores": 2.5,
                    "memory": 2_500_000_000_i64,
                    "count": 5,
                    "processes": procs,
                }],
                "total": 5,
                "cpu_window_ms": 2000,
            },
        })
    });
    world.advance(Duration::from_secs(2));
    assert!(!shows(&world, &process_row("oma", 41185)));

    filter(&mut world);
    press(&mut world, rune::Key::Down);
    assert!(
        shows(&world, &process_row("oma", 41185)),
        "picking the group unfolded its processes"
    );
    for _ in 0..5 {
        press(&mut world, rune::Key::Down);
    }
    let fifth = process_row("oma", 41185);
    assert!(
        shows(&world, &format!("{fifth}.details")),
        "Down arrow collapsed the group before reaching the fifth process"
    );
    chord(&mut world, &Action::MachinesKill);
    let signal = world
        .daemon
        .sent_of("machine_signal")
        .pop()
        .expect("the kill chord signalled no process");
    assert_eq!(signal["pid"], 41185);
}

#[test]
fn a_river_outside_its_recorded_time_shows_no_future_reading_and_no_negative_age() {
    let (mut world, served) = start(vec![oma_strained(), sandbox_ok()], with_tile());
    world.daemon.on("machine_load", |ask| {
        if ask["host"] == "sandbox" {
            recorded(ask, 4, 1.0)
        } else {
            recorded(ask, HOUR, 1.0)
        }
    });
    world.advance(Duration::from_secs(2));
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("short"),
            name: "Short".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            profile_id: ProfileID::new("short"),
            ..desktop(with_tile())
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    world.advance(Duration::from_secs(2));

    let water = Target::key("machines.river.sandbox.water");
    let [x, y, _w, h] = world.screen().bounds(water).expect("sandbox river draws");
    world.gesture(|app| app.move_to((x + 4.0, y + h / 2.0)));
    let heading = words(&world, "machines.card.sandbox");
    assert!(
        heading.contains("0.0"),
        "hovering over unrecorded time reported a boundary reading: {heading:?}"
    );
    let river = words(&world, "machines.river.sandbox");
    assert!(
        !river.contains("1.0") && !river.contains("3.1"),
        "hovering over unrecorded time showed boundary stream values: {river:?}"
    );

    point_at(&mut world, "machines.filter");
    world.advance(Duration::from_secs(6));
    drag_river(&mut world, 6.0);
    assert!(shows(&world, "machines.now"));
    let tail_heading = words(&world, "machines.card.oma");
    assert!(
        !tail_heading.contains("0.0 of 24"),
        "scrubbing into the tail since the last load sample dropped oma to 0.0: {tail_heading:?}"
    );
    world.gesture(|app| app.click(Target::key("machines.now")));

    filter(&mut world);
    for _ in 0..6 {
        press(&mut world, rune::Key::Left);
    }
    let past_river = words(&world, "machines.river.sandbox");
    assert!(
        past_river.contains("not recorded")
            && !past_river.contains("Asking")
            && !past_river.contains("Agent b"),
        "scrubbing before sandbox's first reading showed future data: {past_river:?}"
    );
    let past_heading = words(&world, "machines.card.sandbox");
    assert!(
        past_heading.contains("0.0"),
        "scrubbing before sandbox's first reading reported future CPU: {past_heading:?}"
    );

    served.lock().unwrap()[0] = MachineReading {
        id: "oma".into(),
        name: "oma".into(),
        ..sandbox_unreachable()
    };
    world.advance(Duration::from_secs(2));
    let dry_oma = words(&world, OMA);
    assert!(
        dry_oma.contains("Last reading") && !dry_oma.contains('-'),
        "scrubbing past an unreachable machine's last reading showed a negative age: {dry_oma:?}"
    );
}

#[test]
fn a_window_that_moves_to_another_profile_keeps_no_agent_of_the_one_it_left() {
    let (mut world, _) = start(vec![oma_strained()], with_tile());
    world.advance(Duration::from_secs(2));
    assert!(words(&world, "machines.tile").contains("Agent b"));

    world.daemon.on("machine_load", |ask| recorded(ask, 0, 0.0));
    world.daemon.on("machine_processes", |_| {
        json!({
            "event": "machine_processes_result",
            "success": true,
            "processes": { "groups": [], "total": 0, "cpu_window_ms": 2000 },
        })
    });
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("side"),
            name: "Side".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            profile_id: ProfileID::new("side"),
            ..desktop(with_tile())
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    world.advance(Duration::from_secs(12));
    let tile = words(&world, "machines.tile");
    assert!(
        tile.contains("oma") && !tile.contains("Agent"),
        "the tile says {tile:?}"
    );
}

#[test]
fn a_popped_out_machines_tile_drops_stale_profile_replies_after_switching_profile() {
    let (mut world, _) = start_on(
        vec![oma_strained()],
        vec![desktop(with_tile_popped_out()), other_desktop()],
        OTHER,
    );
    let window = world.tile_windows().remove(0).key;
    world
        .daemon
        .answer_in_turn("machine_processes", (0..16).map(|_| Answer::Hold));
    world.advance(Duration::from_secs(2));
    let stale_work = asks_for_processes(&world)
        .into_iter()
        .rfind(|ask| ask["host"] == "oma")
        .expect("pop-out tile asked oma on work profile");

    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("side"),
            name: "Side".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            profile_id: ProfileID::new("side"),
            ..desktop(with_tile_popped_out())
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();

    world
        .daemon
        .reply_to(&stale_work, listing("stale-from-work-profile"));
    world.settle();

    let shown: String = world
        .tile_screen(&window)
        .descendants(Target::key("machines.tile"))
        .into_iter()
        .filter_map(|node| node.name)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        !shown.contains("stale-from-work-profile"),
        "pop-out window must drop replies from the old ProfileGen: {shown:?}"
    );
    let fresh = asks_for_processes(&world)
        .into_iter()
        .rfind(|ask| ask["host"] == "oma")
        .unwrap();
    assert_ne!(
        fresh["request_id"], stale_work["request_id"],
        "the tile asks again after the switch"
    );
    world.daemon.reply_to(&fresh, listing("fresh-on-side"));
    world.settle();
    let shown: String = world
        .tile_screen(&window)
        .descendants(Target::key("machines.tile"))
        .into_iter()
        .filter_map(|node| node.name)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(shown.contains("fresh-on-side"), "{shown:?}");
    let before = asks_for_processes(&world).len();
    world.advance(Duration::from_secs(4));
    assert!(
        asks_for_processes(&world)[before..]
            .iter()
            .any(|ask| ask["host"] == "oma"),
        "the tile keeps polling after the switch"
    );
}

#[test]
fn a_tile_that_stands_in_the_past_draws_nothing_for_an_answer_that_changes_nothing() {
    let (mut world, _) = start(vec![oma_strained()], with_tile());
    world.advance(Duration::from_secs(12));
    drag_river(&mut world, 200.0);
    world.gesture(|app| app.click(Target::key("terminal.r-a")));
    world.advance(Duration::from_secs(12));
    let commits = world.runtime().stats.commits;
    let asked = asks_for_processes(&world).len();
    world.advance(Duration::from_secs(6));
    assert!(asks_for_processes(&world).len() > asked);
    assert_eq!(world.runtime().stats.commits, commits);
}
