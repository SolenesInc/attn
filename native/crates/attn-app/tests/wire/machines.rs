use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::{Action, Binding, Keymap};
use attn_protocol::{
    Desktop, DesktopPane, InitialStateMessage, MachineAgents, MachineCapacity, MachineDisk,
    MachinePressure, MachineReading, MachineVitals, MachinesReadResultMessage, Profile, Session,
    SessionDelegationRole,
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
    let (mut world, served) = start_at_home(readings, desktops, current, enabled);
    world.open_desktop();
    (world, served)
}

fn start_at_home(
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
        sessions: Some(vec![
            Session {
                id: "s-a".into(),
                label: "Agent a".into(),
                directory: "/work/a".into(),
                profile_id: "work".into(),
                ..Session::default()
            },
            Session {
                id: "s-b".into(),
                label: "Agent b".into(),
                agent: "claude".into(),
                state: "working".into(),
                directory: "/work/b".into(),
                profile_id: "work".into(),
                dispatcher_session_id: Some("s-a".into()),
                delegation_role: Some(SessionDelegationRole {
                    name: "Builder".into(),
                    ..SessionDelegationRole::default()
                }),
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
fn the_tile_draws_a_row_for_each_machine_and_unfolds_the_chosen_machines_vitals() {
    let (mut world, _) = start(typical(), with_tile(), true);

    let home = words(&world, "machines.card.home-id");
    for said in ["home", "busy", "6.2/8", "9.8 GB", "4"] {
        assert!(
            home.contains(said),
            "the home's card says {home:?}, not {said:?}"
        );
    }
    let oma = words(&world, "machines.card.oma");
    for said in ["oma", "strained", "18.2/24", "1.1 GB", "9"] {
        assert!(oma.contains(said), "oma's row says {oma:?}, not {said:?}");
    }
    let vitals = words(&world, "machines.vitals");
    for said in [
        "1.1 GB memory available",
        "7 of 9 agents working",
        "reachable",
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
        "212 GB disk free of 994 GB",
        "1 of 4 agents working",
        "here",
        "linux · x86_64",
    ] {
        assert!(
            vitals.contains(said),
            "the home's vitals say {vitals:?}, not {said:?}"
        );
    }
    assert_eq!(
        button(&world).as_deref(),
        Some("Machines: oma strained, home busy")
    );
}

#[test]
fn an_unreachable_machine_keeps_its_row_with_why_and_its_agents_and_the_button_names_it() {
    let (world, _) = start(
        vec![home_busy(), oma_strained(), sandbox_unreachable()],
        with_tile(),
        true,
    );

    let card = words(&world, "machines.card.sandbox");
    for said in ["ai-sandbox", "unreachable", "the bridge is down", "2"] {
        assert!(
            card.contains(said),
            "the unreachable row says {card:?}, not {said:?}"
        );
    }
    assert!(
        !card.contains("GB"),
        "an unreachable row shows vitals: {card:?}"
    );
    assert_eq!(
        button(&world).as_deref(),
        Some("Machines: ai-sandbox unreachable, oma strained, home busy")
    );

    let vitals = words(&world, "machines.vitals");
    for said in ["0 of 2 agents working", "no vitals until it answers"] {
        assert!(
            vitals.contains(said),
            "the unreachable vitals say {vitals:?}, not {said:?}"
        );
    }
}

#[test]
fn a_home_with_one_machine_shows_its_row_unfolded() {
    let (world, _) = start(
        vec![reading("home-id", "home", "ok", "here", 2.4, 8)],
        with_tile(),
        true,
    );

    let home = words(&world, "machines.card.home-id");
    for said in ["home", "2.4/8", "9.8 GB"] {
        assert!(
            home.contains(said),
            "the lone row says {home:?}, not {said:?}"
        );
    }
    assert!(
        words(&world, "machines.processes").contains("rustc --crate-name attn_app"),
        "one machine shows no process table"
    );
    assert_eq!(
        asks_for_processes(&world).pop().map(|a| a["host"].clone()),
        Some(json!("home-id"))
    );
    let vitals = words(&world, "machines.vitals");
    for said in ["1 of 4 agents working", "here", "linux · x86_64"] {
        assert!(
            vitals.contains(said),
            "the lone vitals say {vitals:?}, not {said:?}"
        );
    }
    assert_eq!(button(&world).as_deref(), Some("Machines: all ok"));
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
        vec![desktop(without_tile())],
        DESKTOP,
        true,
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
    assert_eq!(dock["desktop_id"], DESKTOP);
}

#[test]
fn hovering_the_machines_button_shows_its_card_and_leaving_hides_it() {
    let (mut world, _) = start(typical(), without_tile(), true);
    let [x, y, w, h] = world.rect("titlebar.machines");
    world.gesture(|app| app.move_to(((x + w / 2.0) as f32, (y + h / 2.0) as f32)));
    assert!(
        words(&world, CARD).contains("oma strained"),
        "hovering shows no card"
    );
    world.gesture(|app| app.move_to((10.0, 400.0)));
    assert!(
        world.screen().find(Target::key(CARD)).is_none(),
        "the card stays after the pointer left"
    );

    let (mut world, _) = start(vec![sandbox_ok()], without_tile(), true);
    let [x, y, w, h] = world.rect("titlebar.machines");
    world.gesture(|app| app.move_to(((x + w / 2.0) as f32, (y + h / 2.0) as f32)));
    assert!(words(&world, CARD).contains("ai-sandbox is ok"));
}

/// Every key under the title bar that the screen shows, as the tree names them.
fn title_bar_keys(world: &World) -> Vec<String> {
    fn walk(node: &Value, keys: &mut Vec<String>) {
        match node {
            Value::Object(fields) => {
                if let Some(Value::String(key)) = fields.get("key")
                    && key.starts_with("titlebar.")
                    && !key.starts_with(CARD)
                {
                    keys.push(key.clone());
                }
                fields.values().for_each(|v| walk(v, keys));
            }
            Value::Array(items) => items.iter().for_each(|v| walk(v, keys)),
            _ => {}
        }
    }
    let tree: Value = serde_json::from_str(&world.screen().to_string()).expect("the screen's tree");
    let mut keys = Vec::new();
    walk(&tree, &mut keys);
    keys.sort();
    keys.dedup();
    keys
}

#[test]
fn a_health_change_moves_nothing_in_the_title_bar() {
    let (mut world, served) = start(
        vec![
            reading("home-id", "home", "ok", "here", 1.0, 8),
            reading("oma", "oma", "ok", "reachable", 1.0, 24),
            sandbox_ok(),
        ],
        without_tile(),
        true,
    );
    let keys = title_bar_keys(&world);
    assert!(
        keys.iter().any(|k| k == "titlebar.machines")
            && keys.iter().any(|k| k == "titlebar.garden"),
        "{keys:?}"
    );
    let rects = |world: &mut World| -> Vec<(String, [f64; 4])> {
        keys.iter().map(|k| (k.clone(), world.rect(k))).collect()
    };
    let all_ok = rects(&mut world);
    let window = world.rect("window");
    for (key, [x, _, w, _]) in &all_ok {
        assert!(
            *x >= 0.0 && x + w <= window[2],
            "{key} spans {x}..{}, past the window's edge at {}",
            x + w,
            window[2]
        );
    }
    for (step, readings) in [
        (
            "one busy",
            vec![
                home_busy(),
                reading("oma", "oma", "ok", "reachable", 1.0, 24),
                sandbox_ok(),
            ],
        ),
        (
            "three not ok",
            vec![home_busy(), oma_strained(), sandbox_unreachable()],
        ),
        (
            "all ok again",
            vec![
                reading("home-id", "home", "ok", "here", 1.0, 8),
                reading("oma", "oma", "ok", "reachable", 1.0, 24),
                sandbox_ok(),
            ],
        ),
    ] {
        *served.lock().unwrap() = readings;
        world.advance(Duration::from_secs(10));
        let said = button(&world).unwrap_or_default();
        assert_eq!(
            title_bar_keys(&world),
            keys,
            "{step}: the title bar's items changed ({said})"
        );
        assert_eq!(
            rects(&mut world),
            all_ok,
            "{step}: a title bar item moved ({said})"
        );
    }
    assert_eq!(button(&world).as_deref(), Some("Machines: all ok"));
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
fn with_machine_health_off_nothing_asks_and_neither_the_button_nor_the_chord_opens_machines() {
    let (mut world, _) = start(typical(), without_tile(), false);
    world.advance(Duration::from_secs(30));
    assert_eq!(asked(&world), 0);
    assert_eq!(button(&world), None);
    open_machines(&mut world);
    assert!(world.daemon.sent_of("desktop_dock_tile").is_empty());
    assert!(
        world.runtime_is_at_rest(),
        "machine health off still wakes the window"
    );
}

#[test]
fn the_window_asks_every_ten_seconds_for_the_button_and_every_two_while_the_tile_shows() {
    let (mut world, _) = start(typical(), without_tile(), true);
    assert_eq!(asked(&world), 1, "the button did not ask on start");
    for _ in 0..9 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(asked(&world), 1, "the button asked again before 10 s");
    world.advance(Duration::from_secs(1));
    assert_eq!(asked(&world), 2, "the button did not ask again at 10 s");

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
fn with_only_the_button_on_screen_vitals_that_move_run_no_view_until_a_health_word_changes() {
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
    assert_eq!(button(&world).as_deref(), Some("Machines: home busy"));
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
fn a_changed_reading_redraws_its_row_and_the_button() {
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
        oma.contains("3.0/24") && !oma.contains("strained"),
        "{oma:?}"
    );
    assert_eq!(button(&world).as_deref(), Some("Machines: home busy"));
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
fn each_keystroke_in_the_filter_asks_the_chosen_machine_with_the_whole_filter() {
    let (mut world, _) = start(typical(), with_tile(), true);
    filter(&mut world);
    let before = asks_for_processes(&world).len();
    world.gesture(|app| app.type_text("rus"));

    let asks = asks_for_processes(&world);
    let filters: Vec<Value> = asks[before..].iter().map(|a| a["filter"].clone()).collect();
    assert_eq!(
        filters,
        ["r", "ru", "rus"],
        "each keystroke asks with the filter"
    );
    for ask in &asks[before..] {
        assert_eq!(ask["host"], "oma", "the table asks the chosen machine");
        assert_eq!(ask["sort"], "memory");
    }
    let table = words(&world, "machines.processes");
    for said in [
        "Agent b",
        "6.2 GB",
        "+ 13 more",
        "rustc --crate-name attn_app",
        "2.1 GB",
        "not started by attn",
    ] {
        assert!(
            table.contains(said),
            "the table says {table:?}, not {said:?}"
        );
    }
    let unreadable = words(&world, "machines.process.1204");
    assert!(
        unreadable.contains('—'),
        "a process the machine cannot read says {unreadable:?}"
    );

    chord(&mut world, &Action::MachinesSort);
    let sorted = asks_for_processes(&world)
        .pop()
        .expect("sorting asked nothing");
    assert_eq!(sorted["sort"], "cpu");
    assert_eq!(sorted["filter"], "rus", "sorting dropped the filter");
    assert!(checked(&world, "machines.sort.cpu"), "the switch shows CPU");

    world.gesture(|app| app.click(Target::key("machines.sort.memory")));
    let sorted = asks_for_processes(&world)
        .pop()
        .expect("the switch asked nothing");
    assert_eq!(sorted["sort"], "memory");
    assert_eq!(sorted["filter"], "rus", "the switch dropped the filter");
}

/// The machine's answer with its groups the other way round, as a re-sort would list them.
fn reordered(mut answer: Value) -> Value {
    answer["processes"]["groups"]
        .as_array_mut()
        .expect("the answer lists groups")
        .reverse();
    answer
}

/// Whether the processes list Agent b's group before the one attn did not start.
fn agent_b_first(world: &World) -> bool {
    let rows = words(world, "machines.processes");
    let at = |said: &str| {
        rows.find(said)
            .unwrap_or_else(|| panic!("{said:?} is not in {rows:?}"))
    };
    at("Agent b") < at("not started by attn")
}

fn point_at(world: &mut World, key: &str) {
    let [x, y, w, h] = world.screen().bounds(Target::key(key)).expect("it shows");
    world.gesture(|app| app.move_to((x + w / 2.0, y + h / 2.0)));
}

#[test]
fn the_rows_keep_their_order_while_the_pointer_is_on_them_or_one_is_picked() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.advance(Duration::from_secs(2));
    point_at(&mut world, PROCESS);
    world.daemon.on("machine_processes", |_| {
        reordered(listing("rustc --crate-name attn_app"))
    });
    world.advance(Duration::from_secs(2));
    assert!(agent_b_first(&world), "the rows moved under the pointer");

    world.gesture(|app| app.click(Target::key(PROCESS)));
    point_at(&mut world, "machines.filter");
    world.advance(Duration::from_secs(2));
    assert!(agent_b_first(&world), "the rows moved under the picked one");

    press(&mut world, rune::Key::Escape);
    world.advance(Duration::from_secs(2));
    assert!(
        !agent_b_first(&world),
        "the rows kept their order once none was picked"
    );
}

#[test]
fn a_new_sort_reorders_the_rows_even_while_one_is_picked() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.advance(Duration::from_secs(2));
    world.gesture(|app| app.click(Target::key(PROCESS)));
    world.daemon.on("machine_processes", |_| {
        reordered(listing("rustc --crate-name attn_app"))
    });

    world.gesture(|app| app.click(Target::key("machines.sort.cpu")));

    assert!(!agent_b_first(&world), "the new sort kept the old order");
}

#[test]
fn the_stop_icon_on_a_rows_hover_picks_it_and_sends_term() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.advance(Duration::from_secs(2));
    point_at(&mut world, PROCESS);

    world.gesture(|app| app.click(Target::key(format!("{PROCESS}.stop"))));

    let signals: Vec<Value> = world
        .daemon
        .sent_of("machine_signal")
        .iter()
        .map(|s| s["signal"].clone())
        .collect();
    assert_eq!(signals, [json!("term")]);
    assert!(words(&world, &format!("{PROCESS}.details.stop")).contains("Force kill"));
}

fn checked(world: &World, key: &str) -> bool {
    world
        .screen()
        .get(Target::key(key))
        .states
        .iter()
        .any(|s| s == "checked")
}

const PROCESS: &str = "machines.process.41188";

#[test]
fn a_picked_process_unfolds_its_whole_command_pid_and_user_and_copies_the_command() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.daemon.on("machine_processes", |_| {
        listing("/usr/bin/rustc --crate-name attn_app --edition=2024")
    });
    world.advance(Duration::from_secs(2));
    assert!(
        world
            .screen()
            .find(Target::key(format!("{PROCESS}.details")))
            .is_none(),
        "a process unfolds before it is picked"
    );
    let row = words(&world, PROCESS);
    assert!(
        row.contains("rustc --crate-name attn_app") && !row.contains("/usr/bin/"),
        "the row names the program, not its path: {row:?}"
    );

    world.gesture(|app| app.click(Target::key(PROCESS)));

    assert_eq!(
        words(&world, &format!("{PROCESS}.details.command")),
        "/usr/bin/rustc --crate-name attn_app --edition=2024"
    );
    assert_eq!(words(&world, &format!("{PROCESS}.details.pid")), "41188");
    assert_eq!(words(&world, &format!("{PROCESS}.details.user")), "me");
    world.gesture(|app| app.click(Target::key(format!("{PROCESS}.details.copy"))));
    assert_eq!(
        world.clipboard.text().as_deref().map(String::as_str),
        Some("/usr/bin/rustc --crate-name attn_app --edition=2024")
    );
}

#[test]
fn stop_on_a_picked_process_sends_term_then_force_kill_sends_kill() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.advance(Duration::from_secs(2));
    world.gesture(|app| app.click(Target::key(PROCESS)));
    let stop = format!("{PROCESS}.details.stop");
    assert!(words(&world, &stop).contains("Stop"));

    world.gesture(|app| app.click(Target::key(&stop)));
    assert!(words(&world, PROCESS).contains("TERM sent"));
    assert!(words(&world, &stop).contains("Force kill"));
    world.gesture(|app| app.click(Target::key(&stop)));

    let signals: Vec<Value> = world
        .daemon
        .sent_of("machine_signal")
        .iter()
        .map(|s| s["signal"].clone())
        .collect();
    assert_eq!(signals, [json!("term"), json!("kill")]);
}

#[test]
fn an_agents_group_names_its_role_and_who_delegated_it_and_unfolds_what_attn_knows() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.advance(Duration::from_secs(2));
    let group = "machines.group.session-s-b";
    let row = words(&world, group);
    assert!(
        row.contains("Builder") && row.contains("Agent a"),
        "the group row says {row:?}"
    );

    world.gesture(|app| app.click(Target::key(group)));

    let details = words(&world, &format!("{group}.details"));
    for said in [
        "working",
        "Builder",
        "delegated by Agent a",
        "/work/b",
        "Go to Agent b",
    ] {
        assert!(
            details.contains(said),
            "the details say {details:?}, not {said:?}"
        );
    }
    world.gesture(|app| app.click(Target::key(format!("{group}.details.go"))));
    let shown: Vec<Value> = world
        .daemon
        .sent_of("desktop_show_session")
        .iter()
        .map(|m| m["session_id"].clone())
        .collect();
    assert_eq!(shown, [json!("s-b")]);
}

#[test]
fn an_answer_older_than_the_latest_ask_is_dropped() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world
        .daemon
        .answer_in_turn("machine_processes", (0..8).map(|_| Answer::Hold));
    filter(&mut world);
    world.gesture(|app| app.type_text("ca"));
    let asks = asks_for_processes(&world);
    let (older, newer) = (&asks[asks.len() - 2], &asks[asks.len() - 1]);
    assert_eq!(
        (&older["filter"], &newer["filter"]),
        (&json!("c"), &json!("ca"))
    );

    world
        .daemon
        .reply_to(newer, listing("cargo build --release"));
    world.settle();
    world.daemon.reply_to(older, listing("cat stale-answer"));
    world.settle();

    let table = words(&world, "machines.processes");
    assert!(table.contains("cargo build --release"), "{table:?}");
    assert!(
        !table.contains("cat stale-answer"),
        "the older answer replaced the newer: {table:?}"
    );
}

#[test]
fn the_kill_chord_sends_term_then_kill_to_the_same_pid_and_start_time() {
    let (mut world, _) = start(typical(), with_tile(), true);
    filter(&mut world);
    press(&mut world, rune::Key::Down);
    press(&mut world, rune::Key::Down);

    chord(&mut world, &Action::MachinesKill);
    let mark = words(&world, "machines.process.41188");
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
    assert!(words(&world, "machines.process.41188").contains("KILL sent"));
}

#[test]
fn copy_and_the_unfolded_command_keep_the_commands_own_whitespace() {
    const COMMAND: &str = "claude --settings {\n  \"hooks\":  {}\n}";
    let (mut world, _) = start(typical(), with_tile(), true);
    world.daemon.on("machine_processes", |_| listing(COMMAND));
    world.advance(Duration::from_secs(2));
    world.gesture(|app| app.click(Target::key(PROCESS)));

    let shown = world
        .screen()
        .get(Target::key(format!("{PROCESS}.details.command")))
        .name;
    assert_eq!(shown.as_deref(), Some(COMMAND));
    world.gesture(|app| app.click(Target::key(format!("{PROCESS}.details.copy"))));
    assert_eq!(
        world.clipboard.text().as_deref().map(String::as_str),
        Some(COMMAND)
    );
}

#[test]
fn after_a_refused_kill_both_stop_controls_still_say_force_kill_as_a_press_sends_kill() {
    let (mut world, _) = start(typical(), with_tile(), true);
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
fn a_refused_signal_shows_the_machines_words_on_its_row() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.daemon.on("machine_signal", |_| {
        json!({
            "event": "machine_signal_result",
            "success": false,
            "error": "operation not permitted",
        })
    });
    filter(&mut world);
    press(&mut world, rune::Key::Down);
    press(&mut world, rune::Key::Down);
    chord(&mut world, &Action::MachinesKill);

    let row = words(&world, "machines.process.41188");
    assert!(
        row.contains("operation not permitted"),
        "the row says {row:?}"
    );
}

#[test]
fn the_kill_chord_signals_nothing_once_the_keyboard_left_the_filter() {
    let (mut world, _) = start(typical(), with_tile(), true);
    filter(&mut world);
    press(&mut world, rune::Key::Down);
    press(&mut world, rune::Key::Down);
    world.gesture(|app| app.click(Target::key("terminal.r-a")));
    chord(&mut world, &Action::MachinesKill);
    assert!(world.daemon.sent_of("machine_signal").is_empty());
    assert!(
        !words(&world, "machines.process.41188").contains("TERM"),
        "the row was marked"
    );
}

#[test]
fn the_arrows_keep_the_chosen_row_on_screen() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.daemon.on("machine_processes", |_| many_processes(60));
    filter(&mut world);
    world.advance(Duration::from_secs(2));
    for _ in 0..=60 {
        press(&mut world, rune::Key::Down);
    }
    world.advance(Duration::from_secs(1));
    let [_, y, _, h] = world.rect("machines.process.1060");
    assert!(
        y >= 0.0 && y + h <= 900.0,
        "the chosen row sits at {y}..{} in a window 900 tall",
        y + h
    );
}

fn many_processes(n: i64) -> Value {
    let processes: Vec<Value> = (1..=n)
        .map(|i| {
            json!({
                "pid": 1000 + i,
                "started_at": BUILD_STARTED,
                "name": "worker",
                "command": format!("worker {i}"),
                "user": "victor",
                "cpu_cores": 0.1,
                "memory": 1_000_000
            })
        })
        .collect();
    json!({
        "event": "machine_processes_result",
        "success": true,
        "processes": {
            "groups": [{
                "owner": {"kind": "session", "id": "s-b", "name": "Agent b"},
                "cpu_cores": 0.1 * n as f64,
                "memory": 1_000_000 * n,
                "count": n,
                "processes": processes
            }],
            "total": n,
            "cpu_window_ms": 2000
        }
    })
}

#[test]
fn return_on_a_group_goes_to_its_agent() {
    let (mut world, _) = start(typical(), with_tile(), true);
    filter(&mut world);
    press(&mut world, rune::Key::Down);
    press(&mut world, rune::Key::Enter);
    let shown: Vec<Value> = world
        .daemon
        .sent_of("desktop_show_session")
        .iter()
        .map(|m| m["session_id"].clone())
        .collect();
    assert_eq!(shown, [json!("s-b")]);
}

#[test]
fn a_command_line_that_holds_newlines_shows_on_one_line() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.daemon.on("machine_processes", |_| {
        listing("claude --settings {\n  \"hooks\": {}\n}")
    });
    world.advance(Duration::from_secs(2));
    let row = words(&world, "machines.process.41188");
    assert!(
        row.contains("claude --settings { \"hooks\": {} }") && !row.contains('\n'),
        "the row says {row:?}"
    );
}

#[test]
fn the_chord_from_home_hands_the_filter_the_keyboard_before_the_tile_has_drawn() {
    let (mut world, _) = start_at_home(typical(), vec![desktop(with_tile())], DESKTOP, true);
    chord(&mut world, &Action::MachinesOpen);
    world.advance(Duration::from_secs(1));
    let before = asks_for_processes(&world).len();
    world.gesture(|app| app.type_text("ru"));

    let filters: Vec<Value> = asks_for_processes(&world)[before..]
        .iter()
        .map(|a| a["filter"].clone())
        .collect();
    assert_eq!(filters, ["r", "ru"], "the typing did not reach the filter");
}

#[test]
fn choosing_another_machine_while_reconnecting_drops_the_rows_of_the_one_before() {
    let (mut world, _) = start(typical(), with_tile(), true);
    filter(&mut world);
    press(&mut world, rune::Key::Down);
    press(&mut world, rune::Key::Down);
    assert!(words(&world, "machines.processes").contains("41188"));

    world.daemon.disconnect();
    world.settle();
    world.gesture(|app| app.click(Target::key("machines.card.sandbox")));

    let tile = words(&world, "machines.tile");
    assert!(
        !tile.contains("41188") && !tile.contains("Agent b"),
        "sandbox's tile shows oma's rows: {tile:?}"
    );
    chord(&mut world, &Action::MachinesKill);
    assert!(world.daemon.sent_of("machine_signal").is_empty());
}

#[test]
fn a_folded_machines_tile_asks_at_the_button_rate_without_drawing_its_vitals() {
    let mut agent = pane("a");
    agent["accordion"] = true.into();
    let (mut world, served) = start(typical(), below(agent, tile("m", "machines")), true);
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
fn a_covered_popped_out_machines_tile_stops_asking_until_it_shows_again() {
    let (mut world, _) = start(typical(), with_tile_popped_out(), true);
    let window = world.tile_windows().remove(0).key;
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

#[test]
fn the_cpu_sparkline_restarts_when_a_covered_tile_shows_again() {
    let (mut world, _) = start(typical(), with_tile(), true);
    world.advance(Duration::from_secs(2));
    let one_sample = world.rect("machines.vitals.cpu")[2];
    assert!(one_sample > 0.0);
    for _ in 0..6 {
        world.advance(Duration::from_secs(2));
    }
    assert!(world.rect("machines.vitals.cpu")[2] > one_sample);

    world.cover(true);
    for _ in 0..7 {
        world.advance(Duration::from_secs(10));
    }
    world.cover(false);
    assert_eq!(world.rect("machines.vitals.cpu")[2], one_sample);
}

#[test]
fn an_unchanged_late_reply_wakes_polling_without_requesting_a_new_view() {
    let readings = typical();
    let (mut world, _) = start(readings.clone(), with_tile(), true);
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
