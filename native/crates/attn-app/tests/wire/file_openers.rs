use std::collections::BTreeMap;

use attn_protocol::{
    DesktopPane, DesktopTileContentMessage, InitialStateMessage, ModuleScreen, ModuleSourceEvent,
    Session, SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use rune::{Mods, PhysicalInput};
use serde_json::{Value, json};

const BLANK: &str = r#"
local ui = require("@rune/ui")
return { render = function() return ui.text("a table") end }
"#;

/// A screen with a button for each of `FILES` that opens it, and what the last one said.
const FILES: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = "nothing run"
local runs = 0
return {
	render = function()
		local children = { ui.text(said, { key = "said" }) }
		for _, name in { FILES } do
			table.insert(children, ui.row({ key = "open." .. name, h = 20, role = "button", label = "Open " .. name, onPress = function()
				local result = attn.run("file.open", { path = "FOLDER/" .. name })
				runs += 1
				said = `{runs}: {result.outcome} {result.reason or ""}`
			end }, { ui.text(name) }))
		end
		return ui.col({ grow = 1, minH = 0 }, children)
	end,
}
"#;

fn module(name: &str, screens: &[(&str, &str)]) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: name.into(),
        title: name.into(),
        profile_id: "work".into(),
        version: 1,
        files: (screens.iter())
            .map(|(screen, script)| (format!("{screen}.luau"), (*script).to_owned()))
            .collect(),
        screens: (screens.iter())
            .map(|(screen, _)| ModuleScreen {
                name: (*screen).into(),
                title: Some((*screen).into()),
                place: "tile".into(),
                script: Some(format!("{screen}.luau")),
                ..ModuleScreen::default()
            })
            .collect(),
        ..ModuleSourceEvent::new()
    }
}

fn opening_csv_in(opener: &str) -> BTreeMap<String, String> {
    let openers = json!({"csv": {
        "opener": opener,
        "default": "tables/grid",
        "options": ["tables/chart", "tables/grid"],
    }});
    BTreeMap::from([
        ("modules_enabled".into(), "true".into()),
        ("tile_calls_enabled".into(), "true".into()),
        ("file_openers.effective".into(), openers.to_string()),
    ])
}

#[derive(Clone, Copy, Debug)]
enum From {
    Document,
    Terminal,
    Module,
}

/// The app with a terminal in `folder` beside a markdown document and a module's screen, and
/// CSV files opening in `opener`.
fn start(folder: &str, opener: &str, files: &[&str]) -> World {
    let mut state: InitialStateMessage = super::terminal::showing(
        vec![DesktopPane {
            session_id: "s1".into(),
            ..super::terminal::pane("t1", "r1")
        }],
        "daemon-1",
    );
    state.sessions = Some(vec![Session {
        id: "s1".into(),
        directory: folder.into(),
        profile_id: "work".into(),
        ..Session::default()
    }]);
    state.settings = Some(opening_csv_in(opener));
    let desktop = (state.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let document = json!({"type": "tile", "tile_id": "doc", "tile_kind": "markdown",
        "tile_params": json!({"path": format!("{folder}/doc.md")}).to_string()});
    let screen = json!({"type": "tile", "tile_id": "files", "tile_kind": "module",
        "tile_params": json!({"module": "files", "screen": "files"}).to_string()});
    desktop.tree_json = row([pane("t1"), document, screen]).to_string();
    let desktop = desktop.id.clone();

    let mut world = World::start_sized(Daemon::scripted().state(state), (3200.0, 1000.0));
    let names: Vec<String> = files.iter().map(|file| format!("{file:?}")).collect();
    let files_screen = (FILES.replace("FILES", &names.join(", "))).replace("FOLDER", folder);
    world
        .daemon
        .emit(module("tables", &[("grid", BLANK), ("chart", BLANK)]));
    world
        .daemon
        .emit(module("files", &[("files", &files_screen)]));
    world.open_desktop();
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: desktop,
        tile_id: "doc".into(),
        tile_kind: "markdown".into(),
        path: format!("{folder}/doc.md"),
        content: (files.iter())
            .map(|file| format!("[open {file}]({file})\n\n"))
            .collect(),
        ..DesktopTileContentMessage::new()
    });
    super::terminal::output(&world, 1, format!("{folder}/{}\r\n", files[0]).as_bytes());
    world.settle_until("the module's screen draws", |world| {
        said(world) == "nothing run"
    });
    world
}

fn text(world: &World, key: &str) -> Option<String> {
    let node = world.screen().find(Target::key(key))?;
    node.name.or(node.value)
}

fn said(world: &World) -> String {
    text(world, "said").unwrap_or_default()
}

fn open(world: &mut World, from: From, file: &str) {
    match from {
        From::Document => world.gesture(|app| app.click(Target::key(file))),
        From::Module => {
            let before = said(world);
            world.gesture(|app| app.click(Target::key(format!("open.{file}"))));
            world.settle_until("the command gives its outcome", |world| {
                said(world) != before
            });
        }
        From::Terminal => {
            let held = Mods {
                logo: crate::wire::mac(),
                cmd: true,
                ctrl: !crate::wire::mac(),
                ..Mods::default()
            };
            world.gesture(|app| app.runtime.physical_input(PhysicalInput::Modifiers(held)));
            let at = super::terminal::cell(world, 3, 0);
            world.gesture(|app| {
                app.runtime.pointer_down(at.0, at.1);
                app.runtime.pointer_up(at.0, at.1);
            });
            let released = PhysicalInput::Modifiers(Mods::default());
            world.gesture(|app| app.runtime.physical_input(released));
        }
    }
    world.settle();
}

fn docked(world: &World) -> Vec<(String, Value)> {
    (world.daemon.sent_of("desktop_dock_tile").iter())
        .map(|tile| {
            let params = tile["tile_params"].as_str().unwrap_or_default();
            (
                tile["tile_kind"].as_str().unwrap_or_default().to_owned(),
                serde_json::from_str(params).unwrap_or_default(),
            )
        })
        .collect()
}

fn folder_with(files: &[&str]) -> (tempfile::TempDir, String) {
    let held = tempfile::tempdir().unwrap();
    let folder = held.path().canonicalize().unwrap();
    for file in files {
        std::fs::write(folder.join(file), "city,people\n").unwrap();
    }
    (held, folder.to_string_lossy().into_owned())
}

#[test]
fn a_csv_opens_in_the_opener_of_its_type_from_a_document_a_terminal_and_a_module() {
    let (_held, folder) = folder_with(&["cities.csv"]);
    let in_screen = |screen: &str| {
        let subject = json!({"path": format!("{folder}/cities.csv")});
        json!({"module": "tables", "screen": screen, "subject": subject})
    };
    let mut world = start(&folder, "tables/grid", &["cities.csv"]);
    for (opener, kind, params) in [
        ("tables/grid", "module", in_screen("grid")),
        ("tables/chart", "module", in_screen("chart")),
        (
            "notebook",
            "notebook",
            json!({"root": folder, "path": "cities.csv"}),
        ),
    ] {
        world.daemon.emit(SettingsUpdatedMessage {
            settings: Some(opening_csv_in(opener)),
            ..SettingsUpdatedMessage::new()
        });
        world.settle();
        for from in [From::Document, From::Terminal, From::Module] {
            let before = docked(&world).len();
            open(&mut world, from, "cities.csv");
            assert_eq!(
                docked(&world)[before..],
                [(kind.to_owned(), params.clone())],
                "{from:?} in {opener}"
            );
        }
    }
    assert!(world.opened_links().is_empty());
}

#[cfg(unix)]
#[test]
fn a_document_and_a_module_open_neither_an_executable_nor_a_symbolic_link() {
    let files = ["setup.command", "setup.exe", "linked.csv"];
    let (_held, folder) = folder_with(&["cities.csv", files[0], files[1]]);
    let linked = format!("{folder}/linked.csv");
    std::os::unix::fs::symlink(format!("{folder}/cities.csv"), linked).unwrap();
    let mut world = start(&folder, "tables/grid", &files);
    for file in files {
        for from in [From::Document, From::Module] {
            open(&mut world, from, file);
            assert!(docked(&world).is_empty(), "{from:?} {file}");
            assert!(world.opened_links().is_empty(), "{from:?} {file}");
            assert!(world.daemon.sent_of("open_markdown").is_empty());
        }
        assert!(said(&world).contains("refused"), "{file}: {}", said(&world));
    }
}
