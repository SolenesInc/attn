//! Modules as the home sends them all at once, and the data their screens keep in the window or on
//! this machine.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use attn_protocol::{
    LeafMoved, ModuleDataChange, ModuleDataChangedEvent, ModuleLoaded, ModuleLocalData,
    ModuleScreen, ModuleSourceEvent, ModuleSourcesEvent, Profile, ProfileArrangementChangedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World, push};
use rune::prefs::Prefs;
use serde_json::{Value, json};

use super::module_screens::says;
use super::queue::one_desktop;
use super::sidebar::session;

/// Every module of the profile "work" as the home sends them after the initial state.
pub(super) fn every_module(modules: Vec<ModuleSourceEvent>) -> ModuleSourcesEvent {
    every_module_of("work", modules.into_iter().map(|m| (m, Value::Null)))
}

pub(super) fn every_module_of(
    profile: &str,
    modules: impl IntoIterator<Item = (ModuleSourceEvent, Value)>,
) -> ModuleSourcesEvent {
    ModuleSourcesEvent {
        profile_id: profile.into(),
        modules: (modules.into_iter())
            .map(|(module, data)| ModuleLoaded {
                commands: Vec::new(),
                built_in: module.built_in,
                data: serde_json::from_value(data).unwrap_or_default(),
                files: module.files,
                local_data: module.local_data,
                module: module.module,
                programs: Vec::new(),
                screens: module.screens,
                title: module.title,
                version: module.version,
            })
            .collect(),
        ..ModuleSourcesEvent::new()
    }
}

/// Keeps what screens write to the data of `module` as the home does: each change goes to the client
/// before its answer. Returns all it keeps, by the data's name.
pub(super) fn keep_data(world: &World, module: &'static str) -> Arc<Mutex<Value>> {
    let kept = Arc::new(Mutex::new(json!({})));
    let tree = kept.clone();
    world.daemon.on("change_module_data", move |request| {
        assert_eq!(request["module"], json!(module));
        let path: Vec<String> = serde_json::from_value(request["path"].clone()).unwrap();
        let value = request.get("value").filter(|v| !v.is_null()).cloned();
        let (last, parents) = path.split_last().expect("a path");
        let mut tree = tree.lock().unwrap();
        let mut at = &mut *tree;
        for parent in parents {
            if !at[parent].is_object() {
                at[parent] = json!({});
            }
            at = &mut at[parent];
        }
        match value.clone() {
            Some(value) => at[last] = value,
            None => drop(at.as_object_mut().and_then(|held| held.remove(last))),
        }
        vec![
            push(data_changed(module, path, value)),
            json!({"event": "change_module_data_result", "request_id": request["request_id"], "success": true}),
        ]
    });
    kept
}

pub(super) fn data_changed(
    module: &str,
    path: Vec<String>,
    value: Option<Value>,
) -> ModuleDataChangedEvent {
    ModuleDataChangedEvent {
        module: module.into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange { path, value }],
        ..ModuleDataChangedEvent::new()
    }
}

const PRESSED: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local pressed = 0
return {
	render = function()
		local read = store.read
		return ui.col({ grow = 1 }, {
			ui.text(`pressed {pressed} home {read.value("home") or "-"} window {read.value("window") or "-"} machine {read.value("machine") or "-"}`, { key = "NAME.said" }),
			ui.button({ key = "NAME.press", label = "Press NAME", onPress = function()
				pressed += 1
				store.put("window", "seen")
				store.put("machine", "kept")
			end }),
		})
	end,
}
"#;

fn pressed_module(name: &str, version: i64) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: name.into(),
        title: name.into(),
        profile_id: "work".into(),
        version,
        files: BTreeMap::from([(
            "panel.luau".to_owned(),
            PRESSED.replace("NAME", name) + &format!("-- version {version}"),
        )]),
        screens: vec![ModuleScreen {
            name: "panel".into(),
            place: "tile".into(),
            script: Some("panel.luau".into()),
            ..ModuleScreen::default()
        }],
        local_data: [("machine", "machine"), ("window", "window")]
            .map(|(name, place)| ModuleLocalData {
                name: name.into(),
                r#in: place.into(),
            })
            .into(),
        ..ModuleSourceEvent::new()
    }
}

/// An agent beside a tile for the screen of each of `modules`, on the app settings at `prefs`.
fn tiled(modules: &[&str], prefs: &Path) -> World {
    let mut message = one_desktop(vec![session("a1", "working")]);
    (message.settings.get_or_insert_with(BTreeMap::new))
        .insert("modules_enabled".into(), "true".into());
    let desktop = (message.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let tiles = modules.iter().map(|module| {
        json!({"type": "tile", "tile_id": format!("tile-{module}"), "tile_kind": "module",
            "tile_params": json!({"module": module, "screen": "panel"}).to_string()})
    });
    let panes: Vec<Value> = [pane("p0")].into_iter().chain(tiles).collect();
    desktop.tree_json = row(panes).to_string();
    desktop.active_pane_id = "p0".into();
    let mut prefs = Prefs::at(prefs);
    prefs
        .set(
            attn_app::whats_new::SEEN_PREF,
            &attn_app::whats_new::RELEASE.to_owned(),
        )
        .unwrap();
    let mut world =
        World::start_sized_with_prefs(Daemon::scripted().state(message), (4000.0, 1000.0), prefs);
    world.settle();
    world.open_desktop();
    world
}

fn press_in(world: &mut World, module: &str) {
    world.gesture(|app| app.click(Target::key(format!("{module}.press"))));
    world.settle();
}

fn said(world: &World, module: &str) -> Option<String> {
    says(world, &format!("{module}.said"))
}

#[test]
fn a_reconnect_keeps_an_unchanged_module_s_screen_restarts_a_changed_one_and_drops_a_removed_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = tiled(&["gone", "moved", "same"], &dir.path().join("prefs.json"));
    let home = |text: &str| json!({ "home": text });
    world.daemon.emit(every_module_of(
        "work",
        [
            (pressed_module("gone", 1), home("a")),
            (pressed_module("moved", 1), home("a")),
            (pressed_module("same", 1), home("a")),
        ],
    ));
    world.settle();
    for module in ["gone", "moved", "same"] {
        press_in(&mut world, module);
        assert_eq!(
            said(&world, module).as_deref(),
            Some("pressed 1 home a window seen machine kept"),
            "{module}"
        );
    }

    world.reconnect();
    assert_eq!(
        said(&world, "same").as_deref(),
        Some("pressed 1 home a window seen machine kept"),
        "the screen stays while the home has yet to send its modules"
    );
    world.daemon.emit(every_module_of(
        "work",
        [
            (pressed_module("moved", 2), home("a")),
            (pressed_module("same", 1), home("b")),
        ],
    ));
    world.settle();
    assert_eq!(
        said(&world, "same").as_deref(),
        Some("pressed 1 home b window seen machine kept"),
        "an unchanged module's screen runs on over the home's new data"
    );
    assert_eq!(
        said(&world, "moved").as_deref(),
        Some("pressed 0 home a window seen machine kept"),
        "a changed module's screen starts again, over what the app keeps"
    );
    assert_eq!(said(&world, "gone"), None);
    assert!(
        world
            .screen()
            .to_string()
            .contains("No module screen gone/panel in this profile"),
        "the removed module's tile says so"
    );

    world.daemon.emit(every_module_of(
        "work",
        [(pressed_module("gone", 1), home("a"))],
    ));
    world.settle();
    assert_eq!(
        said(&world, "gone").as_deref(),
        Some("pressed 0 home a window - machine kept"),
        "a module that comes back starts with no window data"
    );
}

#[test]
fn what_screens_keep_on_the_machine_is_there_when_the_app_opens_again_and_in_no_other_profile() {
    let dir = tempfile::tempdir().unwrap();
    let prefs = dir.path().join("prefs.json");
    let mut world = tiled(&["same"], &prefs);
    world
        .daemon
        .emit(every_module(vec![pressed_module("same", 1)]));
    world.settle();
    press_in(&mut world, "same");
    assert!(
        world.daemon.sent_of("change_module_data").is_empty(),
        "the home was asked to keep it"
    );
    drop(world);

    let mut world = tiled(&["same"], &prefs);
    world
        .daemon
        .emit(every_module(vec![pressed_module("same", 1)]));
    world.settle();
    assert_eq!(
        said(&world, "same").as_deref(),
        Some("pressed 0 home - window - machine kept"),
        "after the app opened again"
    );

    press_in(&mut world, "same");
    let mut elsewhere = one_desktop(vec![session("a1", "working")])
        .desktops
        .expect("desktops")
        .remove(0);
    elsewhere.id = "d-personal".into();
    elsewhere.profile_id = "personal".into();
    elsewhere.tree_json = json!({"type": "tile", "tile_id": "tile-same", "tile_kind": "module",
        "tile_params": json!({"module": "same", "screen": "panel"}).to_string()})
    .to_string();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "personal".into(),
            name: "Personal".into(),
            current_desktop_id: "d-personal".into(),
            ..Profile::default()
        },
        desktops: vec![elsewhere],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    let mut there = pressed_module("same", 1);
    there.profile_id = "personal".into();
    world
        .daemon
        .emit(every_module_of("personal", [(there, Value::Null)]));
    world.settle();
    assert_eq!(
        said(&world, "same").as_deref(),
        Some("pressed 0 home - window - machine -"),
        "in another profile"
    );
}

/// A tile of the module `same`, in its desktop or in a window of its own.
fn tile(id: &str, popped: bool) -> Value {
    let mut tile = json!({"type": "tile", "tile_id": id, "tile_kind": "module",
        "tile_params": json!({"module": "same", "screen": "panel"}).to_string()});
    if popped {
        tile["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    }
    tile
}

fn arrange(world: &mut World, tiles: Vec<Value>) {
    let mut desktop = one_desktop(vec![session("a1", "working")])
        .desktops
        .expect("desktops")
        .remove(0);
    desktop.tree_json = row([pane("p0")].into_iter().chain(tiles)).to_string();
    desktop.active_pane_id = "p0".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: desktop.id.clone(),
            ..Profile::default()
        },
        desktops: vec![desktop],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

#[test]
fn a_tile_closed_after_a_reconnect_lets_its_screen_go() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = tiled(&["same"], &dir.path().join("prefs.json"));
    let modules = || every_module(vec![pressed_module("same", 1)]);
    world.daemon.emit(modules());
    world.settle();
    world.reconnect();
    world.daemon.emit(modules());
    world.settle();
    press_in(&mut world, "same");
    assert_eq!(
        said(&world, "same").as_deref(),
        Some("pressed 1 home - window seen machine kept")
    );

    arrange(&mut world, Vec::new());
    arrange(&mut world, vec![tile("tile-same", false)]);
    assert_eq!(
        said(&world, "same").as_deref(),
        Some("pressed 0 home - window seen machine kept"),
        "a tile that opens again starts its screen again"
    );
}

#[test]
fn a_popped_out_tile_moved_to_another_desktop_keeps_its_screen_and_window_data() {
    let dir = tempfile::tempdir().unwrap();
    let mut world = tiled(&["same"], &dir.path().join("prefs.json"));
    world
        .daemon
        .emit(every_module(vec![pressed_module("same", 1)]));
    world.settle();
    arrange(&mut world, vec![tile("tile-popped", true)]);
    let window = world.tile_windows()[0].key.clone();
    world.tile_gesture(&window, |d| d.click(Target::key("same.press")));
    world.settle();

    let mut left = one_desktop(vec![session("a1", "working")])
        .desktops
        .expect("desktops")
        .remove(0);
    left.tree_json = pane("p0").to_string();
    left.active_pane_id = "p0".into();
    let moved = |from: &str, to: &str| LeafMoved {
        from_desktop_id: from.into(),
        from_leaf_id: "tile-popped".into(),
        to_desktop_id: to.into(),
        to_leaf_id: "tile-popped".into(),
    };
    for (destination, moves) in [
        ("d-second", vec![moved(&left.id, "d-second")]),
        (
            "d-third",
            vec![moved("d-second", "via"), moved("via", "d-third")],
        ),
        (
            "d-third",
            vec![moved("d-third", "via"), moved("via", "d-third")],
        ),
    ] {
        let mut to = left.clone();
        to.id = destination.into();
        to.tree_json = tile("tile-popped", true).to_string();
        to.panes = Vec::new();
        to.active_pane_id = "tile-popped".into();
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: Profile {
                id: "work".into(),
                name: "Work".into(),
                current_desktop_id: left.id.clone(),
                ..Profile::default()
            },
            desktops: vec![left.clone(), to],
            moved_leaves: Some(moves),
            ..ProfileArrangementChangedMessage::new()
        });
        world.settle();

        let said = (world.tile_screen(&window).find(Target::key("same.said")))
            .and_then(|n| n.name.clone());
        assert_eq!(
            said.as_deref(),
            Some("pressed 1 home - window seen machine kept"),
            "after moving to {destination}"
        );
    }
    world.advance(std::time::Duration::from_secs(1));
    assert!(world.runtime_is_at_rest() && world.tile_windows_are_at_rest());
}

#[test]
fn a_popped_out_tile_and_the_main_window_keep_one_value_on_the_machine_and_window_data_of_their_own()
 {
    let dir = tempfile::tempdir().unwrap();
    let mut counted = pressed_module("same", 1);
    for script in counted.files.values_mut() {
        *script = script.replace(
            r#"store.put("machine", "kept")"#,
            r#"store.put("machine", (store.read.value("machine") or 0) + 1)"#,
        );
    }
    let prefs = dir.path().join("prefs.json");
    let mut world = tiled(&["same"], &prefs);
    world.daemon.emit(every_module(vec![counted.clone()]));
    world.settle();
    let said_in = |world: &World, window: &str| {
        (world.tile_screen(window).find(Target::key("same.said"))).and_then(|n| n.name.clone())
    };

    arrange(
        &mut world,
        vec![tile("tile-same", false), tile("tile-popped", true)],
    );
    let window = world.tile_windows()[0].key.clone();
    world.tile_gesture(&window, |d| d.click(Target::key("same.press")));
    world.settle();
    assert_eq!(
        said(&world, "same").as_deref(),
        Some("pressed 0 home - window - machine 1"),
        "the main window, after a press in the popped-out tile"
    );
    world.advance(std::time::Duration::from_secs(1));
    press_in(&mut world, "same");
    assert_eq!(
        said_in(&world, &window).as_deref(),
        Some("pressed 1 home - window seen machine 2"),
        "the popped-out tile, after a press in the main window"
    );

    arrange(&mut world, vec![tile("tile-same", false)]);
    world.advance(std::time::Duration::from_secs(1));
    press_in(&mut world, "same");
    arrange(
        &mut world,
        vec![tile("tile-same", false), tile("tile-again", true)],
    );
    let window = world.tile_windows()[0].key.clone();
    assert_eq!(
        said_in(&world, &window).as_deref(),
        Some("pressed 0 home - window - machine 3"),
        "a tile popped out later, in a window that showed another"
    );

    world.tile_gesture(&window, |d| d.click(Target::key("same.press")));
    world.settle();
    for popped in [false, true] {
        arrange(
            &mut world,
            vec![tile("tile-same", false), tile("tile-again", popped)],
        );
    }
    let window = world.tile_windows()[0].key.clone();
    assert_eq!(
        said_in(&world, &window).as_deref(),
        Some("pressed 0 home - window - machine 4"),
        "a tile brought back and popped out again starts its screen again over no window data"
    );

    for _ in 0..2 {
        world.tile_gesture(&window, |d| d.click(Target::key("same.press")));
    }
    world.quit_tile_windows();
    drop(world);
    let mut world = tiled(&["same"], &prefs);
    world.daemon.emit(every_module(vec![counted]));
    world.settle();
    assert_eq!(
        said(&world, "same").as_deref(),
        Some("pressed 0 home - window - machine 6"),
        "after the app quit right behind two presses"
    );
}
