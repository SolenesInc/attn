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

#[test]
fn a_session_surface_tile_draws_and_sends_surface_action_without_running_a_module_command() {
    let params = json!({"surface": "sf-demo01", "title": "Release form"}).to_string();
    let tile = json!({
        "type": "tile",
        "tile_id": "tile-surface-sf-demo01",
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
        active_pane_id: "tile-surface-sf-demo01".into(),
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
    world.daemon.on("tile_asset_read", |r| {
        let on_outpost = r.get("host").and_then(|v| v.as_str()) == Some("ai-sandbox")
            && r["path"] == "/far/shot.png";
        message(attn_protocol::TileAssetReadResultMessage {
            request_id: r["request_id"].as_str().map(str::to_owned),
            success: on_outpost,
            data_uri: on_outpost.then(|| format!("data:image/png;base64,{PNG_4X3}")),
            error: (!on_outpost).then(|| "wrong host".to_owned()),
            ..attn_protocol::TileAssetReadResultMessage::new()
        })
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
        |world| !world.daemon.sent_of("tile_asset_read").is_empty(),
    );
    world.settle();

    let reads = world.daemon.sent_of("tile_asset_read");
    assert_eq!(reads.len(), 1, "expected one tile_asset_read: {reads:?}");
    assert_eq!(reads[0]["path"], "/far/shot.png");
    assert_eq!(
        reads[0]["host"], "ai-sandbox",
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
            .descendants(Target::key("asks.panel.surface"))
            .into_iter()
            .any(|n| n.role == "image"),
        "the outpost picture draws in the asks panel"
    );
}
