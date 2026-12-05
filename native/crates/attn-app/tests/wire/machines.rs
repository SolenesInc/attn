use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    Desktop, DesktopPane, InitialStateMessage, MachineAgents, MachineCapacity, MachineDisk,
    MachinePressure, MachineReading, MachineVitals, MachinesReadResultMessage, Profile, Session,
};
use attn_testkit::tree::{pane, row, tile};
use attn_testkit::{Daemon, Target, World, key_event, message};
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
        health: health.into(),
        reach: reach.into(),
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

fn typical() -> Vec<MachineReading> {
    vec![home_busy(), oma_strained(), sandbox_ok()]
}

fn desktop(tree: Value) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: "work".into(),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: "a".into(),
        panes: vec![DesktopPane {
            desktop_id: DESKTOP.into(),
            pane_id: "a".into(),
            runtime_id: "r-a".into(),
            session_id: "s-a".into(),
            kind: "agent".into(),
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

fn start(readings: Vec<MachineReading>, tree: Value, enabled: bool) -> (World, Readings) {
    start_on(readings, vec![desktop(tree)], DESKTOP, enabled)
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
            runtime_id: "r-b".into(),
            session_id: "s-b".into(),
            kind: "agent".into(),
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
    enabled: bool,
) -> (World, Readings) {
    let mut settings = BTreeMap::new();
    settings.insert("machines_enabled".to_owned(), enabled.to_string());
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: current.into(),
            ..Profile::default()
        }]),
        settings: Some(settings),
        sessions: Some(
            ["a", "b"]
                .map(|id| Session {
                    id: format!("s-{id}"),
                    label: format!("Agent {id}"),
                    directory: format!("/work/{id}"),
                    profile_id: "work".into(),
                    ..Session::default()
                })
                .to_vec(),
        ),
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
    for cmd in ["desktop_dock_tile", "desktop_show_leaf"] {
        daemon.on(
            cmd,
            |_| json!({ "event": "profile_action_result", "success": true }),
        );
    }
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world.open_desktop();
    (world, served)
}

fn asked(world: &World) -> usize {
    world.daemon.sent_of("machines_read").len()
}

fn words(world: &World, key: &str) -> String {
    drawn_words(world, key).unwrap_or_else(|| panic!("{key} is not drawn"))
}

fn chip(world: &World) -> Option<String> {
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
fn the_tile_draws_a_card_for_each_machine_and_the_chosen_machines_vitals() {
    let (mut world, _) = start(typical(), with_tile(), true);

    let home = words(&world, "machines.card.home-id");
    for said in [
        "home",
        "busy",
        "6.2/8 cores · 9.8 GB free · 4 agents",
        "6.2 of 8 cores busy",
        "here",
    ] {
        assert!(
            home.contains(said),
            "the home's card says {home:?}, not {said:?}"
        );
    }
    let oma = words(&world, "machines.card.oma");
    for said in [
        "oma",
        "strained",
        "18.2/24 cores · 1.1 GB free · 9 agents",
        "1.1 GB memory available",
        "reachable",
    ] {
        assert!(oma.contains(said), "oma's card says {oma:?}, not {said:?}");
    }
    let vitals = words(&world, "machines.vitals");
    for said in [
        "1.1 GB memory available",
        "18.2 of 24 cores",
        "1.1 GB available of 32",
        "9 live, 7 working",
    ] {
        assert!(
            vitals.contains(said),
            "the worst machine's vitals say {vitals:?}, not {said:?}"
        );
    }

    choose(&mut world, "home-id");
    let vitals = words(&world, "machines.vitals");
    for said in [
        "6.2 of 8 cores busy",
        "9.8 GB available of 32",
        "212 GB free of 994",
        "4 live, 1 working",
        "here",
        "linux · x86_64",
    ] {
        assert!(
            vitals.contains(said),
            "the home's vitals say {vitals:?}, not {said:?}"
        );
    }
    assert_eq!(chip(&world).as_deref(), Some("Machines: oma strained +1"));
}

#[test]
fn an_unreachable_machine_keeps_its_card_with_why_and_its_agents_and_the_chip_names_it() {
    let (world, _) = start(
        vec![home_busy(), oma_strained(), sandbox_unreachable()],
        with_tile(),
        true,
    );

    let card = words(&world, "machines.card.sandbox");
    for said in [
        "ai-sandbox",
        "unreachable",
        "the bridge is down",
        "2 agents",
    ] {
        assert!(
            card.contains(said),
            "the unreachable card says {card:?}, not {said:?}"
        );
    }
    assert!(
        !card.contains("cores"),
        "an unreachable card shows vitals: {card:?}"
    );
    assert_eq!(
        chip(&world).as_deref(),
        Some("Machines: ai-sandbox unreachable +2")
    );

    let vitals = words(&world, "machines.vitals");
    for said in [
        "the bridge is down",
        "2 live, 0 working",
        "no vitals until it answers",
    ] {
        assert!(
            vitals.contains(said),
            "the unreachable vitals say {vitals:?}, not {said:?}"
        );
    }
}

#[test]
fn a_home_with_one_machine_shows_its_vitals_line_and_no_cards() {
    let (world, _) = start(
        vec![reading("home-id", "home", "ok", "here", 2.4, 8)],
        with_tile(),
        true,
    );

    assert!(
        drawn_words(&world, "machines.cards").is_none(),
        "one machine drew cards"
    );
    let vitals = words(&world, "machines.vitals");
    for said in ["home", "ok", "2.4 of 8 cores", "9.8 GB available of 32"] {
        assert!(
            vitals.contains(said),
            "the lone vitals say {vitals:?}, not {said:?}"
        );
    }
    assert_eq!(
        chip(&world),
        None,
        "the chip shows while every machine is ok"
    );
}

#[test]
fn the_chip_names_the_worst_machine_without_a_tile_and_opens_one() {
    let (mut world, _) = start(typical(), without_tile(), true);
    assert_eq!(chip(&world).as_deref(), Some("Machines: oma strained +1"));

    world.gesture(|app| app.click(Target::key("titlebar.machines")));
    let dock = world
        .daemon
        .sent_of("desktop_dock_tile")
        .pop()
        .expect("the chip docked no tile");
    assert_eq!(dock["tile_kind"], "machines");
    assert_eq!(dock["edge"], "right");
    assert_eq!(dock["desktop_id"], DESKTOP);
}

#[test]
fn the_chord_docks_a_machines_tile_or_goes_to_the_one_the_desktop_has() {
    let (mut world, _) = start(typical(), without_tile(), true);
    open_machines(&mut world);
    let dock = world
        .daemon
        .sent_of("desktop_dock_tile")
        .pop()
        .expect("the chord docked no tile");
    assert_eq!(dock["tile_kind"], "machines");

    let (mut world, _) = start(typical(), with_tile(), true);
    open_machines(&mut world);
    assert!(
        world.daemon.sent_of("desktop_dock_tile").is_empty(),
        "a second tile docked"
    );
    let shown = world
        .daemon
        .sent_of("desktop_show_leaf")
        .pop()
        .expect("the tile was not shown");
    assert_eq!(shown["leaf_id"], "m");
}

#[test]
fn with_machine_health_off_nothing_asks_and_neither_the_chip_nor_the_chord_opens_machines() {
    let (mut world, _) = start(typical(), without_tile(), false);
    world.advance(Duration::from_secs(30));
    assert_eq!(asked(&world), 0);
    assert_eq!(chip(&world), None);
    open_machines(&mut world);
    assert!(world.daemon.sent_of("desktop_dock_tile").is_empty());
    assert!(
        world.runtime_is_at_rest(),
        "machine health off still wakes the window"
    );
}

#[test]
fn the_window_asks_every_ten_seconds_for_the_chip_and_every_two_while_the_tile_shows() {
    let (mut world, _) = start(typical(), without_tile(), true);
    assert_eq!(asked(&world), 1, "the chip did not ask on start");
    for _ in 0..9 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(asked(&world), 1, "the chip asked again before 10 s");
    world.advance(Duration::from_secs(1));
    assert_eq!(asked(&world), 2, "the chip did not ask again at 10 s");

    let (mut world, _) = start(typical(), with_tile(), true);
    let first = asked(&world);
    for _ in 0..10 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(asked(&world) - first, 5, "the tile did not ask every 2 s");
}

#[test]
fn a_covered_window_stops_asking_and_asks_again_when_it_shows() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.cover(true);
    let before = asked(&world);
    for _ in 0..20 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(asked(&world), before, "a covered window went on asking");
    world.cover(false);
    world.settle();
    assert_eq!(
        asked(&world),
        before + 1,
        "the window did not ask once it showed"
    );
}

#[test]
fn answers_that_repeat_the_last_run_no_view() {
    let (mut world, _) = start(typical(), with_tile(), true);
    for _ in 0..70 {
        world.advance(Duration::from_secs(1));
    }
    let (asks, commits) = (asked(&world), world.runtime().stats.commits);
    for _ in 0..20 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(asked(&world) - asks, 10, "the tile did not ask every 2 s");
    assert_eq!(
        world.runtime().stats.commits,
        commits,
        "the window ran its view for answers that changed nothing"
    );
}

#[test]
fn with_only_the_chip_on_screen_vitals_that_move_run_no_view_until_a_health_word_changes() {
    let (mut world, served) = start(typical(), without_tile(), true);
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
    assert_eq!(chip(&world).as_deref(), Some("Machines: home busy"));
}

#[test]
fn a_tile_popped_out_of_another_desktop_asks_at_the_tiles_rate_and_shows_the_cards() {
    let (mut world, _) = start_on(
        typical(),
        vec![desktop(with_tile_popped_out()), other_desktop()],
        OTHER,
        true,
    );
    let window = world.tile_windows().remove(0).key;
    let before = asked(&world);
    for _ in 0..20 {
        world.advance(Duration::from_secs(1));
    }
    assert!(
        asked(&world) - before >= 10,
        "the popped-out tile asked {} times in 20 s",
        asked(&world) - before
    );
    let screen = world.tile_screen(&window);
    let oma = screen.get(Target::key("machines.card.oma"));
    assert_eq!(oma.name.as_deref(), Some("oma, strained"));
}

#[test]
fn answers_that_repeat_the_last_draw_nothing_in_a_popped_out_tile_or_the_main_window() {
    let (mut world, _) = start(typical(), with_tile_popped_out(), true);
    let window = world.tile_windows().remove(0).key;
    for _ in 0..70 {
        world.advance(Duration::from_secs(1));
    }
    let main = world.runtime().stats.commits;
    let tile = world.tile_runtime(&window).stats.commits;
    let asks = asked(&world);
    for _ in 0..20 {
        world.advance(Duration::from_secs(1));
    }
    assert!(
        asked(&world) - asks >= 10,
        "the popped-out tile stopped asking"
    );
    assert_eq!(
        world.runtime().stats.commits,
        main,
        "the main window ran its view for the tile window's answers"
    );
    assert_eq!(
        world.tile_runtime(&window).stats.commits,
        tile,
        "the tile window ran its view for answers that changed nothing"
    );
}

#[test]
fn a_changed_reading_redraws_its_card_and_the_chip() {
    let (mut world, served) = start(typical(), with_tile(), true);
    served.lock().unwrap()[1] = MachineReading {
        health: "ok".into(),
        reason: None,
        ..reading("oma", "oma", "ok", "reachable", 3.0, 24)
    };
    let before = asked(&world);
    world.advance(Duration::from_secs(2));
    assert_eq!(asked(&world), before + 1);
    let oma = words(&world, "machines.card.oma");
    assert!(
        oma.contains("3.0/24 cores") && oma.contains("ok"),
        "{oma:?}"
    );
    assert_eq!(chip(&world).as_deref(), Some("Machines: home busy"));
}
