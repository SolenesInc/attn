use std::collections::BTreeMap;

use attn_protocol::{
    InitialStateMessage, ModuleCommandRunResult, ModuleDataChange, ModuleDataChangedEvent,
    ModuleScreen, ModuleSourceEvent, RunModuleCommandResultEvent, TilePoint, TileRequestMessage,
};
use attn_testkit::{Answer, Daemon, Target, World, message};
use serde_json::json;

use super::bots::{bot, bot_session};
use super::ledger::shown_session;
use super::markdown_ids::{opened_seeds, said};
use super::queue::{one_desktop, queue, turn};
use super::terminal_ids::{MAPPER, STRANGER, mapped, mapper, resolves};

const MANIFEST: &str = include_str!("../../../../../internal/modules/testdata/board/module.toml");

fn the_board_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "board".into(),
        title: "Board".into(),
        profile_id: "work".into(),
        version: 1,
        files: BTreeMap::from([("module.toml".to_owned(), MANIFEST.to_owned())]),
        screens: vec![ModuleScreen {
            name: "board".into(),
            place: "sidebar".into(),
            script: None,
            surface: Some("board".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn with_the_board_sidebar(mut message: InitialStateMessage, surfaces: bool) -> InitialStateMessage {
    let settings = message.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("surfaces_enabled".into(), surfaces.to_string());
    settings.insert("sidebar.screen".into(), "board/board".into());
    message
}

fn a_board() -> ModuleDataChangedEvent {
    let node = |k: &str, parent: &str, at: &str, p: serde_json::Value| json!({"k": k, "parent": parent, "at": at, "p": p});
    ModuleDataChangedEvent {
        module: "board".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec!["board".into()],
            value: Some(json!({"nodes": {
                "todo": node("col", "", "a0", json!({"head": "Todo"})),
                "c1": node("card", "todo", "a0", json!({"drag": true})),
                "c1.t": node("text", "c1", "a0", json!({"text": "Write the changelog"})),
                "add": node("button", "", "a1", json!({"label": "Add", "actions": {"press": "agent.open"}})),
            }})),
        }],
        ..ModuleDataChangedEvent::new()
    }
}

fn shows(world: &World, text: &str) -> bool {
    let screen = world.screen();
    ["text", "label", "statictext", "static-text"]
        .into_iter()
        .any(|role| screen.find(Target::role(role).name(text)).is_some())
}

#[test]
fn a_surface_screen_draws_its_modules_data_and_a_press_runs_the_modules_own_command() {
    let world = World::start(
        Daemon::scripted().state(with_the_board_sidebar(queue(one_desktop(Vec::new())), true)),
    );
    world.daemon.emit(the_board_module());
    world.daemon.emit(a_board());
    world.daemon.on("run_module_command", |request| {
        message(RunModuleCommandResultEvent {
            request_id: request["request_id"].as_str().map(str::to_owned),
            success: true,
            result: Some(ModuleCommandRunResult {
                command: request["command"].as_str().unwrap_or_default().into(),
                module: request["module"].as_str().unwrap_or_default().into(),
                outcome: "refused".into(),
                reason: Some("the board is full".into()),
                run_id: request["run_id"].as_str().unwrap_or_default().into(),
                ..ModuleCommandRunResult::default()
            }),
            ..RunModuleCommandResultEvent::default()
        })
    });
    let mut world = world;
    world.settle_until("the board draws its card", |world| {
        shows(world, "Write the changelog")
    });

    world.gesture(|app| app.click(Target::role("button").name("Add")));
    world.settle_until("the program's refusal shows at the button", |world| {
        shows(world, "the board is full")
    });
    let sent = world.daemon.sent_of("run_module_command");
    assert_eq!(sent.len(), 1, "one press runs the action once: {sent:?}");
    assert_eq!(sent[0]["module"], "board");
    assert_eq!(
        sent[0]["command"], "agent.open",
        "an action runs the module's own command of its name, never attn's"
    );
    assert_eq!(sent[0]["args"], json!({"surface": "board", "id": "add"}));
    assert!(
        world.daemon.sent_of("desktop_show_session").is_empty(),
        "attn's own agent.open did not run"
    );
}

#[test]
fn a_node_that_names_a_file_drags_it_out_only_while_tile_calls_are_on() {
    let folder = tempfile::tempdir().unwrap();
    let report = folder.path().join("report.pdf");
    std::fs::write(&report, "a report").unwrap();
    for on in [true, false] {
        let mut state = with_the_board_sidebar(queue(one_desktop(Vec::new())), true);
        (state.settings.as_mut().expect("settings"))
            .insert("tile_calls_enabled".into(), on.to_string());
        let mut world = World::start(Daemon::scripted().state(state));
        world.daemon.emit(the_board_module());
        world.daemon.emit(ModuleDataChangedEvent {
            module: "board".into(),
            profile_id: "work".into(),
            changes: vec![ModuleDataChange {
                path: vec!["board".into()],
                value: Some(json!({"nodes": {
                    "report": {"k": "text", "parent": "", "at": "a0",
                        "p": {"text": "The report", "file": report.to_str()}},
                }})),
            }],
            ..ModuleDataChangedEvent::new()
        });
        world.settle_until("the surface draws", |world| shows(world, "The report"));
        let drags = (world.runtime().elements().iter()).any(|element| element.drag_out);
        assert_eq!(drags, on);
    }
}

#[test]
fn a_surface_screen_draws_nothing_while_surfaces_are_off() {
    let world = World::start(Daemon::scripted().state(with_the_board_sidebar(
        queue(one_desktop(Vec::new())),
        false,
    )));
    world.daemon.emit(the_board_module());
    world.daemon.emit(a_board());
    let mut world = world;
    world.settle();
    assert!(
        !shows(&world, "Write the changelog"),
        "the board stays hidden while surfaces_enabled is off"
    );
}

fn with_a_session_surface_tile(surface: &str) -> World {
    let params = json!({"surface": surface, "title": "Release form"}).to_string();
    let tile = json!({
        "type": "tile",
        "tile_id": format!("tile-surface-{surface}"),
        "tile_kind": "surface",
        "tile_params": params,
    });
    let desktop = attn_protocol::Desktop {
        id: "d1".into(),
        profile_id: "work".into(),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "a".into(),
        tree_json: tile.to_string(),
        active_pane_id: format!("tile-surface-{surface}"),
        panes: Vec::new(),
        revision: 1,
        ..attn_protocol::Desktop::default()
    };
    let mut initial = super::sidebar::state(Vec::new(), vec![desktop]);
    let settings = initial.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "false".into());
    settings.insert("surfaces_enabled".into(), "true".into());

    let mut world = World::start(Daemon::scripted().state(initial));
    world.open_desktop();
    world
}

/// What leads the names of the nodes in the drawing of `surface`, once its field `entry` is drawn.
fn drawing_of(world: &World, surface: &str) -> Option<String> {
    (world.screen().all(Target::role("text-input")).into_iter())
        .filter_map(|field| field.name)
        .find_map(|name| Some(name.strip_suffix("/entry")?.to_owned()))
        .filter(|drawing| drawing.ends_with(surface))
}

#[test]
fn a_session_surface_tile_draws_and_sends_surface_action_without_running_a_module_command() {
    let mut world = with_a_session_surface_tile("sf-demo01");
    let node = |k: &str, parent: &str, at: &str, p: serde_json::Value| json!({"k": k, "parent": parent, "at": at, "p": p});
    world.daemon.emit(ModuleDataChangedEvent {
        module: "_surface".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec!["sf-demo01".into()],
            value: Some(json!({"nodes": {
                "f": node("form", "", "a0", json!({"submit": "Ship"})),
                "env": node("choice", "f", "a0", json!({"label": "Target", "options": ["staging", "prod"], "value": "staging"})),
            }})),
        }],
        ..ModuleDataChangedEvent::new()
    });
    world.daemon.on("surface_action", |request| {
        message(attn_protocol::SurfaceActionResultEvent {
            request_id: request["request_id"].as_str().map(str::to_owned),
            success: true,
            outcome: Some("ok".into()),
            ..attn_protocol::SurfaceActionResultEvent::default()
        })
    });

    world.settle_until("the session surface draws its form", |world| {
        shows(world, "Target")
            && world
                .screen()
                .find(Target::role("button").name("Ship"))
                .is_some()
    });

    world.gesture(|app| {
        app.click(Target::key(
            "tile-surface-sf-demo01/_surface.sf-demo01/env.opt.1",
        ))
    });
    world.settle();
    world.gesture(|app| app.click(Target::role("button").name("Ship")));
    world.settle_until("surface_action reaches the daemon", |world| {
        !world.daemon.sent_of("surface_action").is_empty()
    });

    let sent = world.daemon.sent_of("surface_action");
    assert_eq!(sent.len(), 1, "expected 1 surface_action: {sent:?}");
    assert_eq!(sent[0]["surface"], "sf-demo01");
    assert_eq!(sent[0]["action"], "submit");
    assert_eq!(sent[0]["args"]["values"]["env"], "prod");
    assert!(
        world.daemon.sent_of("run_module_command").is_empty(),
        "a session surface must never run a module command"
    );
}

const REVIEWED: &str = "tile-surface-sf-demo01/_surface.sf-demo01";

/// A session's surface with a form whose choice and check wait for its Ship, and beside it each
/// other way that a surface sends something at once: a pick, a button, a key and a set of steps.
fn a_form_to_review() -> ModuleDataChangedEvent {
    let node = |k: &str, parent: &str, at: &str, p: serde_json::Value| json!({"k": k, "parent": parent, "at": at, "p": p});
    ModuleDataChangedEvent {
        module: "_surface".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec!["sf-demo01".into()],
            value: Some(json!({"nodes": {
                "f": node("form", "", "a0", json!({"submit": "Ship"})),
                "env": node("choice", "f", "a0", json!({"options": ["staging", "prod"], "value": "staging"})),
                "notify": node("check", "f", "a1", json!({"label": "Notify"})),
                "entry": node("field", "f", "a2", json!({})),
                "ink": node("choice", "", "a1", json!({"options": ["Teal", "Ochre"], "value": "Teal", "actions": {"change": "paint"}})),
                "mark": node("button", "", "a2", json!({"label": "Mark", "actions": {"press": "mark"}, "keys": {"x": "flag"}})),
                "s": node("steps", "", "a3", json!({"submit": "Send review"})),
                "one": node("text", "s", "a0", json!({"text": "The first item"})),
                "two": node("text", "s", "a1", json!({"text": "The second item"})),
            }})),
        }],
        ..ModuleDataChangedEvent::new()
    }
}

fn agent_presses(world: &mut World, id: &str, request: TileRequestMessage) -> serde_json::Value {
    let answer = world.agent_asks(TileRequestMessage {
        action: "press".into(),
        request_id: id.into(),
        desktop_id: "d1".into(),
        tile_id: "tile-surface-sf-demo01".into(),
        ..request
    });
    answer.unwrap_or_else(|| panic!("the window never answered {id}"))
}

fn agent_presses_keys(world: &mut World, keys: &[&str]) -> serde_json::Value {
    let request = TileRequestMessage {
        keys: Some(keys.iter().map(|&key| key.to_owned()).collect()),
        ..TileRequestMessage::new()
    };
    agent_presses(world, &format!("keys {}", keys.join(" ")), request)
}

fn agent_presses_at(world: &mut World, what: &str, target: Target) -> serde_json::Value {
    let screen = world.screen();
    let [x, y, w, h] = screen.bounds(target).expect("the element shows");
    let [left, top, ..] = screen
        .bounds(Target::key("tile.tile-surface-sf-demo01.script"))
        .expect("the tile shows");
    let request = TileRequestMessage {
        at: Some(TilePoint {
            x: f64::from(x - left + w / 2.0),
            y: f64::from(y - top + h / 2.0),
        }),
        ..TileRequestMessage::new()
    };
    agent_presses(world, what, request)
}

fn assert_only_the_person_answers(what: &str, answer: &serde_json::Value) {
    assert_ne!(answer["success"], true, "{what}: {answer}");
    assert!(
        (answer["error"].as_str()).is_some_and(|why| why.contains("only from the person")),
        "{what}: {answer}"
    );
}

#[test]
fn an_agents_press_moves_through_a_sessions_surface_and_never_answers_it() {
    let mut world = with_a_session_surface_tile("sf-demo01");
    world.daemon.emit(a_form_to_review());
    world.daemon.on("surface_action", |_| {
        message(attn_protocol::SurfaceActionResultEvent {
            success: true,
            outcome: Some("ok".into()),
            ..attn_protocol::SurfaceActionResultEvent::default()
        })
    });
    let node = |id: &str| Target::key(format!("{REVIEWED}/{id}"));
    let button = |name: &str| Target::role("button").name(name);
    world.settle_until("the surface draws", |world| {
        world.screen().find(button("Ship")).is_some()
    });
    world.gesture(|app| app.click(node("env.opt.1")));
    world.gesture(|app| app.click(Target::role("text-input").name(format!("{REVIEWED}/entry"))));
    world.gesture(|app| app.type_text("v2"));
    world.settle();

    let answer = agent_presses_keys(&mut world, &["Right"]);
    assert_eq!(answer["success"], true, "{answer}");
    assert!(shows(&world, "The second item"), "Right goes on");
    let answer = agent_presses_at(&mut world, "Back", button("Back"));
    assert_eq!(answer["success"], true, "{answer}");
    assert!(shows(&world, "The first item"), "Back goes back");

    for (what, target) in [
        ("a pick in the form", node("env.opt.0")),
        ("a check in the form", node("notify")),
        ("the form's Ship", button("Ship")),
        ("a pick that sends", node("ink.opt.1")),
        ("a button", button("Mark")),
        ("Skip", button("Skip")),
        ("Keep & next", button("Keep & next")),
    ] {
        let answer = agent_presses_at(&mut world, what, target);
        assert_only_the_person_answers(what, &answer);
    }
    for key in ["1", "x", "s", "Enter"] {
        let answer = agent_presses_keys(&mut world, &[key]);
        assert_only_the_person_answers(key, &answer);
    }
    assert!(shows(&world, "The first item"), "no step was decided");
    let answer = agent_presses_keys(&mut world, &["Right", "Right", "Enter", "Left"]);
    assert_only_the_person_answers("the steps' summary", &answer);
    assert!(
        world.screen().find(button("Send review")).is_some(),
        "the keys stop at the one that is refused"
    );
    let answer = agent_presses_at(&mut world, "Send review", button("Send review"));
    assert_only_the_person_answers("Send review", &answer);
    let sent = world.daemon.sent_of("surface_action");
    assert!(sent.is_empty(), "no press of the agent's is sent: {sent:?}");

    world.gesture(|app| app.click(button("Ship")));
    world.settle_until("the person's Ship is sent", |world| {
        !world.daemon.sent_of("surface_action").is_empty()
    });
    world.gesture(|app| app.click(button("Send review")));
    world.settle_until("the person's review is sent", |world| {
        world.daemon.sent_of("surface_action").len() > 1
    });
    let sent = world.daemon.sent_of("surface_action");
    assert_eq!(sent.len(), 2, "each of the person's is sent once: {sent:?}");
    assert_eq!(
        sent[0]["args"]["values"],
        json!({"env": "prod", "notify": false, "entry": "v2"})
    );
    let review = &sent[1]["args"]["items"];
    assert_eq!(review["one"]["verdict"], "unseen", "{review}");
}

#[test]
fn an_agents_input_in_a_field_of_a_surface_leaves_the_persons_typing_in_their_terminal() {
    let mut desktop = super::sidebar::desktop(
        "d1",
        "a",
        "Work",
        vec![super::sidebar::pane("d1", "p0", "api")],
    );
    desktop.profile_id = "work".into();
    desktop.panes[0].runtime_id = "rt-api".into();
    desktop.active_pane_id = "p0".into();
    desktop.tree_json =
        json!({"type": "split", "split_id": "s", "direction": "vertical", "children": [
            {"type": "pane", "pane_id": "p0"},
            {"type": "tile", "tile_id": "tile-surface-sf-demo01", "tile_kind": "surface",
                "tile_params": json!({"surface": "sf-demo01"}).to_string()},
        ]})
        .to_string();
    let mut initial = super::sidebar::state(
        vec![super::sidebar::session("api", "working")],
        vec![desktop],
    );
    (initial.settings.get_or_insert_with(BTreeMap::new))
        .insert("surfaces_enabled".into(), "true".into());
    let mut world = World::start_sized(Daemon::scripted().state(initial), (1600.0, 1000.0));
    world.open_desktop();
    let node = |k: &str, parent: &str, p: serde_json::Value| json!({"k": k, "parent": parent, "at": "a0", "p": p});
    world.daemon.emit(ModuleDataChangedEvent {
        module: "_surface".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec!["sf-demo01".into()],
            value: Some(json!({"nodes": {
                "s": node("steps", "", json!({})),
                "entry": node("field", "s", json!({})),
            }})),
        }],
        ..ModuleDataChangedEvent::new()
    });
    let field = || Target::role("text-input").name(format!("{REVIEWED}/entry"));
    world.settle_until("the field draws", |world| {
        world.screen().find(field()).is_some()
    });
    let typed = |world: &mut World, what: &str| {
        let before = world.daemon.sent_of("pty_input").len();
        world.gesture(|app| app.type_text("x"));
        world.settle();
        let typed = world.daemon.sent_of("pty_input");
        let entry = world.screen().get(field()).value.unwrap_or_default();
        assert_eq!((typed.len(), entry.as_str()), (before + 1, ""), "{what}");
        assert_eq!(typed[before]["id"], "rt-api", "{what}");
    };
    typed(&mut world, "before the agent");

    let answer = agent_presses_at(&mut world, "the field", field());
    assert_eq!(answer["success"], true, "{answer}");
    typed(&mut world, "after a press on the field");

    let answer = agent_presses_keys(&mut world, &["e"]);
    assert_only_the_person_answers("e", &answer);
    typed(&mut world, "after e");

    world.gesture(|app| app.click(Target::key(format!("{REVIEWED}/entry"))));
    world.gesture(|app| app.type_text("mine"));
    let entry = world.screen().get(field()).value;
    assert_eq!(entry.as_deref(), Some("mine"), "the person still fills it");
}

/// Sends First from a field that clears, types on while the program answers, and has the program
/// refuse a pick, then gives what the form around both sends.
fn answers_late(
    world: &mut World,
    drawing: &str,
    command: &str,
    ended: impl Fn(&str, Option<&str>) -> serde_json::Value,
) -> serde_json::Value {
    world
        .daemon
        .answer_in_turn(command, [Answer::Hold, Answer::Hold, Answer::Hold]);
    let sent = |world: &World, count: usize| world.daemon.sent_of(command).len() == count;
    let entry = format!("{drawing}/entry");
    let typed = |world: &World| {
        world
            .screen()
            .find(Target::role("text-input").name(&entry))
            .and_then(|field| field.value)
    };
    world.settle_until("the form draws", |world| typed(world).is_some());
    world.gesture(|app| app.click(Target::role("text-input").name(&entry)));
    world.gesture(|app| {
        app.type_text("First");
        app.press("enter");
    });
    world.settle_until("the program hears First", |world| sent(world, 1));
    world.gesture(|app| app.type_text(" and second"));
    let first = world.daemon.sent_of(command).remove(0);
    world.daemon.reply_to(&first, ended("ok", None));
    world.settle();
    assert_eq!(typed(world).as_deref(), Some("First and second"));

    world.gesture(|app| app.click(Target::key(format!("{drawing}/ink.opt.1"))));
    world.settle_until("the program hears the pick", |world| sent(world, 2));
    let pick = world.daemon.sent_of(command).remove(1);
    world
        .daemon
        .reply_to(&pick, ended("refused", Some("Ink unavailable")));
    world.settle_until("the reason shows", |world| shows(world, "Ink unavailable"));

    world.gesture(|app| app.click(Target::role("button").name("Read inputs")));
    world.settle_until("the program hears the form", |world| sent(world, 3));
    world.daemon.sent_of(command)[2]["args"]["values"].clone()
}

fn a_late_form(module: &str, data: &str) -> ModuleDataChangedEvent {
    let node = |k: &str, parent: &str, at: &str, p: serde_json::Value| json!({"k": k, "parent": parent, "at": at, "p": p});
    ModuleDataChangedEvent {
        module: module.into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec![data.into()],
            value: Some(json!({"nodes": {
                "f": node("form", "", "a0", json!({"submit": "Read inputs", "actions": {"submit": "agent.open"}})),
                "entry": node("field", "f", "a0", json!({"clears": true, "actions": {"submit": "agent.open"}})),
                "ink": node("choice", "f", "a1", json!({"options": ["Teal", "Ochre"], "value": "Teal", "actions": {"change": "agent.open"}})),
            }})),
        }],
        ..ModuleDataChangedEvent::new()
    }
}

#[test]
fn a_late_answer_keeps_newer_typing_and_a_refused_pick_goes_back_in_a_modules_surface() {
    let mut world = World::start(
        Daemon::scripted().state(with_the_board_sidebar(queue(one_desktop(Vec::new())), true)),
    );
    world.daemon.emit(the_board_module());
    world.daemon.emit(a_late_form("board", "board"));
    world.settle_until("the board draws its form", |world| {
        drawing_of(world, "/board.board").is_some()
    });
    let drawing = drawing_of(&world, "/board.board").expect("the form is drawn");
    let values = answers_late(
        &mut world,
        &drawing,
        "run_module_command",
        |outcome, reason| {
            message(RunModuleCommandResultEvent {
                success: true,
                result: Some(ModuleCommandRunResult {
                    command: "agent.open".into(),
                    module: "board".into(),
                    outcome: outcome.into(),
                    reason: reason.map(str::to_owned),
                    ..ModuleCommandRunResult::default()
                }),
                ..RunModuleCommandResultEvent::default()
            })
        },
    );
    assert_eq!(values, json!({"entry": "First and second", "ink": "Teal"}));
}

#[test]
fn a_late_answer_keeps_newer_typing_and_a_refused_pick_goes_back_in_a_sessions_surface() {
    let mut world = with_a_session_surface_tile("sf-demo01");
    world.daemon.emit(a_late_form("_surface", "sf-demo01"));
    let values = answers_late(
        &mut world,
        "tile-surface-sf-demo01/_surface.sf-demo01",
        "surface_action",
        |outcome, reason| {
            message(attn_protocol::SurfaceActionResultEvent {
                success: true,
                outcome: Some(outcome.into()),
                reason: reason.map(str::to_owned),
                ..attn_protocol::SurfaceActionResultEvent::default()
            })
        },
    );
    assert_eq!(values, json!({"entry": "First and second", "ink": "Teal"}));
}

#[test]
fn a_session_surface_linked_from_an_ask_draws_beside_the_question() {
    let href = "attn://surface/sf-ask001";
    let asked = super::asks::ask(
        "a-surf",
        "web",
        "Check these items",
        5,
        vec![
            super::asks::prose(&format!("Open [the review]({href}).")),
            super::asks::question("go", "one", "Proceed?", &["Yes", "No"]),
        ],
    );
    let mut world = super::asks::start(
        vec![asked],
        vec![super::asks::api_working(), super::asks::web_waiting()],
    );
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([("surfaces_enabled".into(), "true".into())])),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    let node = |k: &str, parent: &str, at: &str, p: serde_json::Value| json!({"k": k, "parent": parent, "at": at, "p": p});
    world.daemon.emit(ModuleDataChangedEvent {
        module: "_surface".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec!["sf-ask001".into()],
            value: Some(json!({"nodes": {
                "f": node("form", "", "a0", json!({"submit": "Send"})),
                "t": node("text", "f", "a0", json!({"text": "Surface beside the ask"})),
                "env": node("choice", "f", "a1", json!({"label": "Target", "options": ["staging", "prod"], "value": "staging"})),
                "tag": node("field", "f", "a2", json!({"label": "Release tag", "placeholder": "v2.4.0"})),
            }})),
        }],
        ..ModuleDataChangedEvent::new()
    });
    world.daemon.on("surface_action", |request| {
        message(attn_protocol::SurfaceActionResultEvent {
            request_id: request["request_id"].as_str().map(str::to_owned),
            success: true,
            outcome: Some("ok".into()),
            ..attn_protocol::SurfaceActionResultEvent::default()
        })
    });
    super::asks::open_sheet(&mut world);
    world.settle();
    world.gesture(|app| app.click(Target::key(href)));
    world.settle_until("the linked surface draws beside the question", |world| {
        shows(world, "Surface beside the ask")
    });
    assert!(
        super::asks::has(&world, "asks.ask"),
        "the question remains visible beside the surface"
    );

    let field_name = "a-surf-surface-sf-ask001/_surface.sf-ask001/tag";
    world.gesture(|app| app.click(Target::role("text-input").name(field_name)));
    world.settle();
    world.gesture(|app| app.type_text("v2.4.0"));
    world.settle();
    assert_eq!(
        world
            .screen()
            .find(Target::role("text-input").name(field_name))
            .and_then(|n| n.value),
        Some("v2.4.0".to_owned()),
        "clicking a field after another focusable node in an asks-panel surface keeps focus on the field"
    );
    world.gesture(|app| app.click(Target::role("button").name("Send")));
    world.settle_until("the asks-panel surface submits its form", |world| {
        !world.daemon.sent_of("surface_action").is_empty()
    });
    assert_eq!(
        world.daemon.sent_of("surface_action")[0]["args"]["values"]["tag"],
        "v2.4.0"
    );
}

#[test]
fn an_outpost_session_surface_in_the_asks_panel_reads_pictures_from_its_host_and_shows_its_title() {
    const PNG_4X3: &str = "iVBORw0KGgoAAAANSUhEUgAAAAQAAAADCAYAAAC09K7GAAAAEklEQVR4nGP4z8DwHxkzEBQAAGHtF+mRbBMEAAAAAElFTkSuQmCC";
    let href = "attn://surface/sf-out001";
    let asked = super::asks::ask(
        "a-out",
        "web",
        "Check outpost preview",
        5,
        vec![
            super::asks::prose(&format!("Open [preview]({href}).")),
            super::asks::question("go", "one", "Proceed?", &["Yes", "No"]),
        ],
    );
    let mut world = super::asks::start(
        vec![asked],
        vec![super::asks::api_working(), super::asks::web_waiting()],
    );
    world.daemon.emit(attn_protocol::SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([("surfaces_enabled".into(), "true".into())])),
        ..attn_protocol::SettingsUpdatedMessage::new()
    });
    world.daemon.on_file_open(|at| {
        use base64::Engine;
        let on_outpost = at["path"] == json!({"host": "ai-sandbox", "path": "/far/shot.png"});
        (on_outpost.then(|| base64::engine::general_purpose::STANDARD.decode(PNG_4X3)))
            .and_then(Result::ok)
            .ok_or_else(|| "wrong host".to_owned())
    });
    let node = |k: &str, parent: &str, at: &str, p: serde_json::Value| json!({"k": k, "parent": parent, "at": at, "p": p});
    world.daemon.emit(ModuleDataChangedEvent {
        module: "_surface".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec!["sf-out001".into()],
            value: Some(json!({
                "title": "Outpost review",
                "host": "ai-sandbox",
                "nodes": {
                    "img": node("media", "", "a0", json!({"src": "/far/shot.png", "alt": "Deploy preview"})),
                },
            })),
        }],
        ..ModuleDataChangedEvent::new()
    });

    super::asks::open_sheet(&mut world);
    world.settle();
    world.gesture(|app| app.click(Target::key(href)));
    world.settle_until(
        "the outpost surface requests its picture from ai-sandbox",
        |world| !world.daemon.sent_of("file_open").is_empty(),
    );
    world.settle();

    let reads = world.daemon.sent_of("file_open");
    assert_eq!(reads.len(), 1, "expected one file_open: {reads:?}");
    assert_eq!(
        reads[0]["address"],
        json!({"path": {"host": "ai-sandbox", "path": "/far/shot.png"}}),
        "asks-panel surface must read media from the surface's outpost host"
    );
    assert_eq!(
        world
            .screen()
            .find(Target::key("asks.panel.tab.0"))
            .and_then(|n| n.name),
        Some("Outpost review".to_owned()),
        "asks-panel tab shows the session surface's title"
    );
    assert!(
        world
            .screen()
            .descendants(Target::key("asks.panel.script"))
            .into_iter()
            .any(|n| n.role == "image"),
        "the outpost picture draws in the asks panel"
    );
}

#[test]
fn a_press_on_a_link_in_a_surfaces_markdown_opens_the_agent_the_bot_the_seed_or_the_page_it_names()
{
    let mut state = with_the_board_sidebar(queue(one_desktop(vec![turn("a", 30)])), true);
    let sessions = state.sessions.get_or_insert_default();
    sessions.push(bot_session("s-ledger", "ledger", "Ledger", "idle"));
    state.bots = Some(vec![bot("ledger", "Ledger", "s-ledger")]);
    state.seeds = Some(vec![mapped()]);
    let mut world = World::start(Daemon::scripted().state(state));
    world.daemon.emit(the_board_module());
    let text = format!(
        "[Ada](attn://session/a), [Ledger](attn://bot/ledger), [the map](attn://seed/s-7k3f9m), \
         [notes](https://example.test/notes), [the reviewer](attn://session/{MAPPER}) and \
         [a stranger](attn://session/{STRANGER})"
    );
    world.daemon.emit(ModuleDataChangedEvent {
        module: "board".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec!["board".into()],
            value: Some(json!({"nodes": {
                "prose": {"k": "md", "parent": "", "at": "a0", "p": {"text": text}},
            }})),
        }],
        ..ModuleDataChangedEvent::new()
    });
    world.settle_until("the prose draws", |world| {
        let screen = world.screen();
        screen.find(Target::key("attn://bot/ledger")).is_some()
    });
    let press = |world: &mut World, link: &str| {
        world.gesture(|app| app.click(Target::key(link)));
        world.settle();
    };
    press(&mut world, "attn://session/a");
    press(&mut world, "attn://bot/ledger");
    assert_eq!(shown_session(&world), ["a", "s-ledger"]);
    press(&mut world, "attn://seed/s-7k3f9m");
    assert_eq!(opened_seeds(&world), ["s-7k3f9m"]);
    press(&mut world, "https://example.test/notes");
    assert_eq!(world.opened_links(), ["https://example.test/notes"]);

    resolves(&world, vec![mapper()]);
    press(&mut world, &format!("attn://session/{STRANGER}"));
    let notice = world.screen().get(Target::key("notice.text"));
    let said_gone = format!("attn cannot find attn://session/{STRANGER}");
    assert_eq!(notice.name, Some(said_gone));
    press(&mut world, &format!("attn://session/{MAPPER}"));
    assert_eq!(
        said(&world, "name").as_deref(),
        Some("Map where uploads retry"),
        "a closed agent nothing asked about opens with the home's answer"
    );
}
