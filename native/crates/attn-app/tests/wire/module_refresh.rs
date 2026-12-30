use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    InitialStateMessage, ModuleOrigin, ModuleRefreshResultEvent, ModuleScreen, ModuleSourceEvent,
    SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Request, Target, World, message};
use rune::Key;
use serde_json::{Value, json};

use super::drawn_words;
use super::palette;

const BLANK: &str = r#"
local ui = require("@rune/ui")
return { render = function() return ui.text("hello") end }
"#;

fn module_event(name: &str, title: &str, origin: Option<ModuleOrigin>) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: name.into(),
        title: title.into(),
        profile_id: "work".into(),
        version: 1,
        origin,
        files: BTreeMap::from([("screen.luau".to_owned(), BLANK.to_owned())]),
        screens: vec![ModuleScreen {
            name: "main".into(),
            title: Some(title.into()),
            place: "tile".into(),
            script: Some("screen.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn folder_origin(machine: &str, path: &str) -> ModuleOrigin {
    ModuleOrigin {
        kind: "folder".into(),
        machine: Some(machine.into()),
        path: Some(path.into()),
        ..ModuleOrigin::default()
    }
}

fn git_origin(url: &str, git_ref: Option<&str>) -> ModuleOrigin {
    ModuleOrigin {
        kind: "git".into(),
        url: Some(url.into()),
        r#ref: git_ref.map(str::to_owned),
        commit: Some("1234567890abcdef".into()),
        ..ModuleOrigin::default()
    }
}

fn showing(tiles: &[(&str, &str)], active: &str) -> InitialStateMessage {
    let mut state = super::terminal::showing(vec![super::terminal::pane("t1", "r1")], "daemon-1");
    state.home_name = Some("macbook".into());
    state.settings = Some(BTreeMap::from([("modules_enabled".into(), "true".into())]));
    let desktop = (state.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let screens = tiles.iter().map(|(tile_id, module)| {
        json!({"type": "tile", "tile_id": tile_id, "tile_kind": "module",
            "tile_params": json!({"module": module, "screen": "main"}).to_string()})
    });
    desktop.tree_json = row([pane("t1")].into_iter().chain(screens)).to_string();
    desktop.active_pane_id = active.into();
    state
}

fn open_command_palette(world: &mut World) {
    let ev = palette::chord(Action::UiCommandPalette);
    world.gesture(|app| app.key(ev));
    world.settle();
}

fn row_keys(world: &World) -> Vec<String> {
    world
        .screen()
        .all(Target::role("list-box-option"))
        .into_iter()
        .filter_map(|n| n.key)
        .filter(|k| k.starts_with("palette.row."))
        .collect()
}

fn notice_text(world: &World) -> Option<String> {
    world
        .screen()
        .find(Target::key("notice.text"))
        .and_then(|n| n.name)
}

fn refresh_reply(
    request: &Request,
    success: bool,
    version: Option<i64>,
    changed: Option<bool>,
    error: Option<&str>,
) -> Value {
    message(ModuleRefreshResultEvent {
        request_id: request["request_id"].as_str().map(str::to_owned),
        success,
        version,
        changed,
        error: error.map(str::to_owned),
        ..ModuleRefreshResultEvent::new()
    })
}

#[test]
fn palette_offers_reload_for_folder_and_update_for_git_and_pins_on_active_tile() {
    let home = std::env::var("HOME")
        .ok()
        .map(|h| h.trim_end_matches('/').to_owned())
        .filter(|h| !h.is_empty());
    let (local_path, expected_local_target, remote_path) = match home {
        Some(ref home) => (
            format!("{home}/modules/demo"),
            "macbook:~/modules/demo".to_owned(),
            format!("{home}/modules/remote"),
        ),
        None => (
            "/opt/modules/demo".to_owned(),
            "macbook:/opt/modules/demo".to_owned(),
            "/opt/modules/remote".to_owned(),
        ),
    };

    let start_world = |active: &str| {
        let state = showing(&[("m-demo", "demo"), ("m-upkeep", "upkeep")], active);
        let mut world = World::start(palette::daemon(state, vec![]));
        world.daemon.emit(module_event(
            "demo",
            "Demo",
            Some(folder_origin("macbook", &local_path)),
        ));
        world.daemon.emit(module_event(
            "remote",
            "Remote",
            Some(folder_origin("lynx", &remote_path)),
        ));
        world.daemon.emit(module_event(
            "upkeep",
            "Upkeep",
            Some(git_origin("https://github.com/acme/upkeep", Some("v1.2"))),
        ));
        world.daemon.emit(module_event(
            "plain-git",
            "Plain Git",
            Some(git_origin("https://github.com/acme/plain", None)),
        ));
        world.daemon.emit(module_event(
            "sessions",
            "Sessions",
            Some(ModuleOrigin {
                kind: "built_in".into(),
                ..ModuleOrigin::default()
            }),
        ));
        world.daemon.emit(module_event(
            "plugmod",
            "Plugmod",
            Some(ModuleOrigin {
                kind: "plugin".into(),
                plugin: Some("acme".into()),
                ..ModuleOrigin::default()
            }),
        ));
        world.daemon.emit(module_event("legacy", "Legacy", None));
        world.open_desktop();
        world.settle();
        world
    };

    let mut world = start_world("t1");
    open_command_palette(&mut world);
    let keys = row_keys(&world);
    assert!(keys.contains(&"palette.row.command:module-reload-demo".to_owned()));
    assert!(keys.contains(&"palette.row.command:module-reload-remote".to_owned()));
    assert!(keys.contains(&"palette.row.command:module-update-upkeep".to_owned()));
    assert!(keys.contains(&"palette.row.command:module-update-plain-git".to_owned()));
    for absent in [
        "palette.row.command:module-reload-sessions",
        "palette.row.command:module-update-sessions",
        "palette.row.command:module-reload-plugmod",
        "palette.row.command:module-update-plugmod",
        "palette.row.command:module-reload-legacy",
        "palette.row.command:module-update-legacy",
        "palette.row.command:module-update-demo",
        "palette.row.command:module-reload-upkeep",
    ] {
        assert!(!keys.contains(&absent.to_owned()), "unexpected {absent}");
    }

    let demo_row =
        drawn_words(&world, "palette.row.command:module-reload-demo").expect("demo row drawn");
    assert!(
        demo_row.contains("Reload Demo") && demo_row.contains(&expected_local_target),
        "{demo_row}"
    );
    let remote_row =
        drawn_words(&world, "palette.row.command:module-reload-remote").expect("remote row drawn");
    assert!(
        remote_row.contains("Reload Remote") && remote_row.contains(&format!("lynx:{remote_path}")),
        "{remote_row}"
    );
    let upkeep_row =
        drawn_words(&world, "palette.row.command:module-update-upkeep").expect("upkeep row drawn");
    assert!(
        upkeep_row.contains("Update Upkeep")
            && upkeep_row.contains("https://github.com/acme/upkeep (v1.2)"),
        "{upkeep_row}"
    );
    let plain_row = drawn_words(&world, "palette.row.command:module-update-plain-git")
        .expect("plain-git row drawn");
    assert!(
        plain_row.contains("Update Plain Git")
            && plain_row.contains("https://github.com/acme/plain")
            && !plain_row.contains("()"),
        "{plain_row}"
    );

    palette::press(&mut world, Key::Escape);
    world.daemon.emit(SettingsUpdatedMessage {
        profile_id: Some("work".into()),
        settings: Some(BTreeMap::from([("modules_enabled".into(), "false".into())])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    open_command_palette(&mut world);
    let keys_off = row_keys(&world);
    assert!(!keys_off.contains(&"palette.row.command:module-reload-demo".to_owned()));
    assert!(!keys_off.contains(&"palette.row.command:module-update-upkeep".to_owned()));

    let mut demo_active = start_world("m-demo");
    open_command_palette(&mut demo_active);
    let demo_keys = row_keys(&demo_active);
    let reload_pos = demo_keys
        .iter()
        .position(|k| k == "palette.row.command:module-reload-demo")
        .expect("Reload Demo listed");
    let update_pos = demo_keys
        .iter()
        .position(|k| k == "palette.row.command:module-update-upkeep")
        .expect("Update Upkeep listed");
    let new_agent_pos = demo_keys
        .iter()
        .position(|k| k == "palette.row.command:new-agent")
        .expect("New agent listed");
    assert!(
        reload_pos < new_agent_pos && reload_pos < update_pos,
        "Reload Demo should be pinned ahead of unpinned commands: {demo_keys:?}"
    );

    let mut upkeep_active = start_world("m-upkeep");
    open_command_palette(&mut upkeep_active);
    let upkeep_keys = row_keys(&upkeep_active);
    let update_pos = upkeep_keys
        .iter()
        .position(|k| k == "palette.row.command:module-update-upkeep")
        .expect("Update Upkeep listed");
    let reload_pos = upkeep_keys
        .iter()
        .position(|k| k == "palette.row.command:module-reload-demo")
        .expect("Reload Demo listed");
    let new_agent_pos = upkeep_keys
        .iter()
        .position(|k| k == "palette.row.command:new-agent")
        .expect("New agent listed");
    assert!(
        update_pos < new_agent_pos && update_pos < reload_pos,
        "Update Upkeep should be pinned ahead of unpinned commands: {upkeep_keys:?}"
    );
}

#[test]
fn palette_reload_and_update_send_module_refresh_and_show_notices() {
    let state = showing(&[("m-demo", "demo"), ("m-upkeep", "upkeep")], "m-demo");
    let mut world = World::start(palette::daemon(state, vec![]));
    world.daemon.emit(module_event(
        "demo",
        "Demo",
        Some(folder_origin("macbook", "/tmp/demo")),
    ));
    world.daemon.emit(module_event(
        "upkeep",
        "Upkeep",
        Some(git_origin("https://github.com/acme/upkeep", None)),
    ));
    world.open_desktop();
    world.settle();

    let step = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let step_clone = step.clone();
    world.daemon.on("module_refresh", move |req| {
        match step_clone.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
            0 => refresh_reply(req, true, Some(2), Some(true), None),
            1 => refresh_reply(req, true, Some(2), Some(false), None),
            2 => refresh_reply(
                req,
                false,
                None,
                None,
                Some(
                    "source folder macbook:/tmp/demo was not found. If you moved it, run attn module install <new-path>; to recreate it from the running version, run attn module fork demo",
                ),
            ),
            3 => refresh_reply(req, true, Some(3), Some(true), None),
            4 => refresh_reply(req, true, Some(3), Some(false), None),
            _ => refresh_reply(
                req,
                false,
                None,
                None,
                Some(
                    "https://REDACTED@git.example.com/acme/upkeep was saved without its credentials. Run attn module install <git-url> with the authenticated URL to update upkeep",
                ),
            ),
        }
    });

    palette::run_command(&mut world, "Reload Demo");
    world.settle();
    assert_eq!(
        notice_text(&world).as_deref(),
        Some("Reloaded Demo (version 2)")
    );

    palette::run_command(&mut world, "Reload Demo");
    world.settle();
    assert_eq!(
        notice_text(&world).as_deref(),
        Some("Demo is already up to date")
    );

    palette::run_command(&mut world, "Reload Demo");
    world.settle();
    assert_eq!(
        notice_text(&world).as_deref(),
        Some(
            "Could not reload Demo: source folder macbook:/tmp/demo was not found. If you moved it, run attn module install <new-path>; to recreate it from the running version, run attn module fork demo"
        )
    );

    palette::run_command(&mut world, "Update Upkeep");
    world.settle();
    assert_eq!(
        notice_text(&world).as_deref(),
        Some("Updated Upkeep (version 3)")
    );

    palette::run_command(&mut world, "Update Upkeep");
    world.settle();
    assert_eq!(
        notice_text(&world).as_deref(),
        Some("Upkeep is already up to date")
    );

    palette::run_command(&mut world, "Update Upkeep");
    world.settle();
    assert_eq!(
        notice_text(&world).as_deref(),
        Some(
            "Could not update Upkeep: https://REDACTED@git.example.com/acme/upkeep was saved without its credentials. Run attn module install <git-url> with the authenticated URL to update upkeep"
        )
    );

    let sent = world.daemon.sent_of("module_refresh");
    assert_eq!(sent.len(), 6);
    for req in &sent[..3] {
        assert_eq!(req["module"], "demo");
        assert_eq!(req["action"], "reload");
        assert!(req["request_id"].is_string());
    }
    for req in &sent[3..] {
        assert_eq!(req["module"], "upkeep");
        assert_eq!(req["action"], "update");
        assert!(req["request_id"].is_string());
    }

    world.advance(Duration::from_secs(10));
    assert_eq!(notice_text(&world), None);
    assert!(world.runtime_is_at_rest());
}
