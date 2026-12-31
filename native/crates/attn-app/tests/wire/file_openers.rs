use std::collections::BTreeMap;

use attn_protocol::{
    DesktopPane, DesktopTileContentMessage, InitialStateMessage, ModuleScreen, ModuleSourceEvent,
    ProfileID, Session, SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, HOME_MACHINE_ID, Target, World};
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
				local result = attn.run("file.open", { file = "FOLDER/" .. name })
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
        profile_id: ProfileID::new("work"),
        version: 1,
        files: (screens.iter())
            .map(|(screen, script)| (format!("{screen}.luau"), (*script).to_owned()))
            .collect(),
        screens: (screens.iter())
            .map(|(screen, _)| ModuleScreen {
                name: (*screen).into(),
                title: Some((*screen).into()),
                place: attn_protocol::ModulePlace::Tile,
                script: Some(format!("{screen}.luau")),
                ..ModuleScreen::default()
            })
            .collect(),
        ..ModuleSourceEvent::new()
    }
}

fn opening(file_type: &str, opener: &str) -> BTreeMap<String, String> {
    let openers = json!({file_type: {
        "opener": opener,
        "default": "tables/grid",
        "options": ["tables/chart", "tables/grid"],
    }});
    BTreeMap::from([
        ("modules_enabled".into(), "true".into()),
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
            session_id: attn_protocol::SessionID::new("s1"),
            ..super::terminal::pane("t1", "r1")
        }],
        "daemon-1",
    );
    state.sessions = Some(vec![Session {
        id: attn_protocol::SessionID::new("s1"),
        directory: folder.into(),
        profile_id: ProfileID::new("work"),
        ..Session::default()
    }]);
    state.settings = Some(opening("csv", opener));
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

fn file_subject(machine: &str, path: impl Into<String>) -> Value {
    json!({"attn": "file", "machine": machine, "path": path.into()})
}

#[test]
fn a_csv_opens_in_the_opener_of_its_type_from_a_document_a_terminal_and_a_module() {
    let (_held, folder) = folder_with(&["cities.csv"]);
    let in_screen = |screen: &str| {
        let subject = file_subject(HOME_MACHINE_ID, format!("{folder}/cities.csv"));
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
            settings: Some(opening("csv", opener)),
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
fn a_document_and_a_module_show_an_executable_in_its_folder_and_never_run_it() {
    let files = ["setup.exe", "setup.command"];
    let (_held, folder) = folder_with(&files);
    let mut world = start(&folder, "tables/grid", &files);
    for file in files {
        for from in [From::Document, From::Module] {
            open(&mut world, from, file);
            assert!(docked(&world).is_empty(), "{from:?} {file}");
            assert!(world.opened_links().is_empty(), "{from:?} {file}");
            assert!(world.daemon.sent_of("open_markdown").is_empty());
            assert_eq!(
                world.revealed_paths(),
                [format!("{folder}/{file}")],
                "{from:?}"
            );
            let why = text(&world, "notice.text").unwrap_or_default();
            let sentence = format!("attn knows no app for {file}, so it is shown in its folder");
            assert!(why.contains(&sentence), "{from:?} {file}: {why}");
        }
    }

    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(opening("exe", "tables/grid")),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    for from in [From::Document, From::Terminal, From::Module] {
        let before = docked(&world).len();
        open(&mut world, from, "setup.exe");
        let subject = file_subject(HOME_MACHINE_ID, format!("{folder}/setup.exe"));
        assert_eq!(
            docked(&world)[before..],
            [(
                "module".to_owned(),
                json!({"module": "tables", "screen": "grid", "subject": subject})
            )],
            "a screen that declares exe shows the file: {from:?}"
        );
        assert!(world.opened_links().is_empty(), "{from:?} starts nothing");
    }
}

#[test]
fn a_csv_a_chat_card_opens_shows_in_its_tile_on_the_desktop() {
    let (_held, folder) = folder_with(&["cities.csv"]);
    let chat = super::chat_tile::chat_session(None);
    let mut world = super::chat_tile::start_with(Daemon::scripted(), chat, |mut state| {
        (state.settings.get_or_insert_default()).extend(opening("csv", "tables/grid"));
        state
    });
    world.open_desktop();
    let script = (FILES.replace("FILES", "\"cities.csv\"")).replace("FOLDER", &folder);
    let mut card = module("files", &[("files", &script)]);
    card.screens[0].place = attn_protocol::ModulePlace::Chat;
    world.daemon.emit(card);
    world.daemon.emit(module("tables", &[("grid", BLANK)]));
    let rows = json!([{"_tag": "card", "id": "card/k1", "entry": 1, "module": "files",
        "screen": "files", "subject": {}, "text": "The cities"}]);
    let card = super::chat_tile::timeline(rows, super::chat_tile::idle());
    super::chat_tile::emit(&mut world, 1, true, card);
    world.settle_until("the card draws", |world| said(world) == "nothing run");

    world.gesture(|app| app.click(Target::key("open.cities.csv")));
    world.settle();
    let path = format!("{folder}/cities.csv");
    let opened = json!({"module": "tables", "screen": "grid", "subject": file_subject(HOME_MACHINE_ID, path)});
    assert_eq!(docked(&world), [("module".to_owned(), opened)]);
}

/// A screen that opens CSV files, whose one row drags `attn.subject()` (or `FOLDER/FILE`) out and counts its presses.
const ROW: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local presses = 0
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.text(`{presses} presses`, { key = "said" }),
			ui.dragFile({ key = "row", file = attn.subject() or "FOLDER/FILE", onPress = function() presses += 1 end }, { ui.text("FILE") }),
		})
	end,
}
"#;

/// The app with the Tables module's `grid` screen in a tile beside a terminal, CSV files opening
/// in it, and its row dragging `file` out.
fn start_on_grid(folder: &str, file: &str, settings: BTreeMap<String, String>) -> World {
    start_on_grid_of(folder, file, settings, None, |daemon| daemon)
}

fn start_on_grid_of(
    folder: &str,
    file: &str,
    settings: BTreeMap<String, String>,
    subject: Option<Value>,
    placed: impl FnOnce(Daemon) -> Daemon,
) -> World {
    let mut state = super::terminal::showing(vec![super::terminal::pane("t1", "r1")], "daemon-1");
    state.settings = Some(settings);
    let desktop = (state.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let grid = json!({"type": "tile", "tile_id": "grid", "tile_kind": "module",
        "tile_params": json!({"module": "tables", "screen": "grid", "subject": subject}).to_string()});
    desktop.tree_json = row([pane("t1"), grid]).to_string();
    let daemon = placed(Daemon::scripted().state(state));
    let mut world = World::start_sized(daemon, (1600.0, 1000.0));
    let grid = (ROW.replace("FOLDER", folder)).replace("FILE", file);
    world
        .daemon
        .emit(module("tables", &[("grid", &grid), ("chart", BLANK)]));
    world.open_desktop();
    world.settle_until("the grid draws", |world| said(world) == "0 presses");
    world
}

fn middle(world: &World, key: &str) -> (f32, f32) {
    let drawn = world.screen().get(Target::key(key)).key.unwrap_or_default();
    (world.runtime().find(&drawn)).unwrap_or_else(|| panic!("{key} is not laid out"))
}

#[test]
fn files_dropped_on_a_screen_open_as_attn_open_opens_them_when_it_opens_the_type_of_every_one() {
    let names = ["cities.csv", "towns.CSV", "notes.txt"];
    let (_held, folder) = folder_with(&names);
    let path = |name: &str| std::path::PathBuf::from(format!("{folder}/{name}"));
    let mut world = start_on_grid(&folder, "cities.csv", opening("csv", "tables/chart"));
    let at = middle(&world, "said");
    let lit = |world: &World| world.runtime().find("module.grid.drop").is_some();

    world.gesture(|app| {
        app.runtime
            .drag_files(vec![path("cities.csv"), path("notes.txt")], Some(at))
    });
    assert!(!lit(&world));
    world.gesture(|app| {
        app.runtime
            .drop_files(vec![path("cities.csv"), path("notes.txt")], Some(at))
    });
    world.settle();
    assert!(docked(&world).is_empty(), "the screen opens no text file");

    let both = vec![path("cities.csv"), path("towns.CSV")];
    world.gesture(|app| app.runtime.drag_files(both.clone(), Some(at)));
    assert!(lit(&world));
    world.gesture(|app| app.runtime.drop_files(both, Some(at)));
    world.settle();
    let in_chart = |name: &str| {
        let subject = file_subject(HOME_MACHINE_ID, path(name).to_str().unwrap());
        let params = json!({"module": "tables", "screen": "chart", "subject": subject});
        ("module".to_owned(), params)
    };
    assert_eq!(
        docked(&world),
        [in_chart("cities.csv"), in_chart("towns.CSV")],
        "each opens in the opener the person chose for its type"
    );
    assert!(!lit(&world));
    world.advance(std::time::Duration::from_secs(1));
    assert!(world.runtime_is_at_rest());

    let mut in_the_system_app = start_on_grid(&folder, "cities.csv", opening("csv", ""));
    in_the_system_app.gesture(|app| app.runtime.drop_files(vec![path("cities.csv")], Some(at)));
    in_the_system_app.settle();
    assert_eq!(text(&in_the_system_app, "notice.text"), None);
    assert!(
        in_the_system_app.opened_links().is_empty(),
        "a drop starts no program"
    );
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_does_not_leave_by_a_drag() {
    let (_held, folder) = folder_with(&["cities.csv"]);
    let linked = format!("{folder}/linked.csv");
    std::os::unix::fs::symlink(format!("{folder}/cities.csv"), &linked).unwrap();
    let mut world = start_on_grid(&folder, "linked.csv", opening("csv", "tables/grid"));
    assert!(!drags_out(&mut world));
}

/// Whether a drag of the grid's row leaves the window: a drag that starts takes the press, and
/// one that does not leaves it a press.
fn drags_out(world: &mut World) -> bool {
    let before = said(world);
    let from = middle(world, "row");
    world.gesture(|app| {
        app.drag_from(from, (from.0 + 20.0, from.1));
        app.release((from.0 + 1.0, from.1));
    });
    world.settle();
    said(world) == before
}

#[test]
fn a_row_drags_its_file_out_and_a_press_on_it_stays_a_press() {
    let (_held, folder) = folder_with(&["cities.csv"]);
    let mut world = start_on_grid(&folder, "cities.csv", opening("csv", "tables/grid"));
    assert!(drags_out(&mut world));
    assert_eq!(said(&world), "0 presses");
    world.gesture(|app| app.click(Target::key("row")));
    world.settle_until("the press reaches the screen", |world| {
        said(world) == "1 presses"
    });

    let mut missing = start_on_grid(&folder, "gone.csv", opening("csv", "tables/grid"));
    assert!(!drags_out(&mut missing));

    for (machine, drags) in [(HOME_MACHINE_ID, true), ("box", false)] {
        let subject = file_subject(machine, format!("{folder}/cities.csv"));
        let csv = opening("csv", "tables/grid");
        let mut shown = start_on_grid_of(&folder, "cities.csv", csv, Some(subject), |d| d);
        assert_eq!(drags_out(&mut shown), drags, "the file of {machine}");
    }
}

/// The app with a document on `host` that links `/far/cities.csv` there, beside `tiles`.
fn linked_on(
    host: Option<&str>,
    document: Value,
    tiles: Vec<Value>,
    placed: impl FnOnce(Daemon) -> Daemon,
) -> World {
    let mut state = super::terminal::showing(vec![super::terminal::pane("t1", "r1")], "daemon-1");
    state.settings = Some(opening("csv", "tables/grid"));
    state.outposts = Some(vec![super::file_links::outpost()]);
    let desktop = (state.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let leaves = [pane("t1"), document].into_iter().chain(tiles);
    desktop.tree_json = row(leaves.collect::<Vec<_>>()).to_string();
    let desktop = desktop.id.clone();
    let mut world = World::start_sized(placed(Daemon::scripted().state(state)), (3200.0, 1000.0));
    world.daemon.emit(module("tables", &[("grid", BLANK)]));
    world.open_desktop();
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: desktop,
        tile_id: "doc".into(),
        tile_kind: "markdown".into(),
        host: host.map(str::to_owned),
        path: "/far/doc.md".into(),
        content: "[cities](cities.csv)".into(),
        ..DesktopTileContentMessage::new()
    });
    world.settle();
    world
}

fn document() -> Value {
    json!({"type": "tile", "tile_id": "doc", "tile_kind": "markdown",
        "tile_params": json!({"path": "/far/doc.md"}).to_string()})
}

fn in_grid(subject: Value) -> (String, Value) {
    let params = json!({"module": "tables", "screen": "grid", "subject": subject});
    ("module".to_owned(), params)
}

#[test]
fn a_link_to_a_file_on_an_outpost_opens_the_screen_for_it_there() {
    let there = file_subject("box", "/far/cities.csv");
    let mut world = linked_on(Some("box"), document(), vec![], |d| d);
    world.gesture(|app| app.click(Target::role("link").name("cities")));
    world.settle();
    assert_eq!(docked(&world), [in_grid(there.clone())]);
    assert!(world.daemon.sent_of("file_bring").is_empty());

    let by_attn_open = json!({"type": "tile", "tile_id": "tile-module-0a1b", "tile_kind": "module",
        "tile_params": in_grid(there).1.to_string()});
    let mut world = linked_on(Some("box"), document(), vec![by_attn_open], |d| d);
    world.gesture(|app| app.click(Target::role("link").name("cities")));
    world.settle();
    assert_eq!(docked(&world), [], "the tile that shows the file is enough");
}

const PASSES_ON: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.button({ key = "pass", label = "Pass on", onPress = function() attn.run("file.open", { file = attn.subject() }) end })
	end,
}
"#;

#[test]
fn a_screen_that_passes_its_file_on_opens_it_on_the_machine_it_is_on() {
    let there = file_subject("box", "/far/cities.csv");
    let params = json!({"module": "passer", "screen": "on", "subject": there.clone()});
    let passer = json!({"type": "tile", "tile_id": "passer", "tile_kind": "module",
        "tile_params": params.to_string()});
    let mut world = linked_on(None, document(), vec![passer], |d| d);
    world.daemon.emit(module("passer", &[("on", PASSES_ON)]));
    world.settle();
    world.gesture(|app| app.click(Target::role("button").name("Pass on")));
    world.settle();
    assert_eq!(docked(&world), [in_grid(there)]);
}

#[test]
fn a_link_in_a_popped_out_tile_opens_the_screen_in_the_main_window() {
    for (host, subject) in [
        (None, file_subject(HOME_MACHINE_ID, "/far/cities.csv")),
        (Some("box"), file_subject("box", "/far/cities.csv")),
    ] {
        let mut apart = document();
        apart["window"] = json!({"x": 100, "y": 80, "width": 640, "height": 480});
        let mut world = linked_on(host, apart, vec![], |d| d);
        let window = world.tile_windows()[0].key.clone();
        world.tile_gesture(&window, |app| {
            app.click(Target::role("link").name("cities"))
        });
        world.settle();
        assert_eq!(docked(&world), [in_grid(subject)]);
        assert!(world.daemon.sent_of("file_bring").is_empty());
    }
}

#[test]
fn an_app_on_another_machine_than_the_home_opens_files_in_a_module_s_screen() {
    let away = |daemon: Daemon| daemon.relaying_to("mac-1", "oma");
    let mut world = linked_on(None, document(), vec![], away);
    world.gesture(|app| app.click(Target::role("link").name("cities")));
    world.settle();
    assert_eq!(
        docked(&world),
        [in_grid(file_subject(HOME_MACHINE_ID, "/far/cities.csv"))]
    );

    let (_held, folder) = folder_with(&["cities.csv"]);
    let mut world = start_on_grid_of(
        &folder,
        "cities.csv",
        opening("csv", "tables/grid"),
        None,
        away,
    );
    let at = middle(&world, "said");
    let file = std::path::PathBuf::from(format!("{folder}/cities.csv"));
    world.gesture(|app| app.runtime.drop_files(vec![file], Some(at)));
    world.settle();
    let subject = file_subject("mac-1", format!("{folder}/cities.csv"));
    assert_eq!(docked(&world), [in_grid(subject.clone())]);
    assert!(!drags_out(&mut world));

    let mut local_on_outpost = start_on_grid_of(
        &folder,
        "cities.csv",
        opening("csv", "tables/grid"),
        Some(subject),
        away,
    );
    assert!(
        drags_out(&mut local_on_outpost),
        "a tagged file on this outpost machine drags out"
    );
}

#[test]
fn file_open_and_drag_file_reject_untagged_tables() {
    let bad_open = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = "idle"
return {
	render = function()
		return ui.col({}, {
			ui.text(said, { key = "said" }),
			ui.button({ key = "go", label = "Go", onPress = function()
				local r = attn.run("file.open", { path = "/far/cities.csv" })
				said = `{r.outcome}: {r.reason or ""}`
			end }),
		})
	end,
}
"#;
    let params = json!({"module": "bad", "screen": "open"});
    let tile = json!({"type": "tile", "tile_id": "bad", "tile_kind": "module",
        "tile_params": params.to_string()});
    let mut world = linked_on(None, document(), vec![tile], |d| d);
    world.daemon.emit(module("bad", &[("open", bad_open)]));
    world.settle_until("screen draws", |world| said(world) == "idle");
    world.gesture(|app| app.click(Target::role("button").name("Go")));
    world.settle_until("refusal shows", |world| said(world) != "idle");
    assert!(
        said(&world).contains("refused") && said(&world).contains("needs file: a File from attn"),
        "{}",
        said(&world)
    );
    assert!(docked(&world).is_empty());

    let bad_drag = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.dragFile({ key = "row", file = { path = "/far/cities.csv" } }, { ui.text("x") })
	end,
}
"#;
    let drag_params = json!({"module": "baddrag", "screen": "row"});
    let drag_tile = json!({"type": "tile", "tile_id": "baddrag", "tile_kind": "module",
        "tile_params": drag_params.to_string()});
    let mut world = linked_on(None, document(), vec![drag_tile], |d| d);
    world.daemon.emit(module("baddrag", &[("row", bad_drag)]));
    world.settle_until("dragFile error reported", |world| {
        world
            .daemon
            .sent_of("module_screen_report")
            .iter()
            .any(|r| {
                r.to_string()
                    .contains("ui.dragFile needs file: a File from attn")
            })
    });
}
