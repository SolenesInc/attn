use std::collections::BTreeMap;

use attn_protocol::{
    InitialStateMessage, ModuleCommandRunResult, ModuleDataChange, ModuleDataChangedEvent,
    ModuleScreen, ModuleSourceEvent, RunModuleCommandResultEvent,
};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::json;

use super::queue::{one_desktop, queue};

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
