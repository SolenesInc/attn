use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{
    ModuleDataChange, ModuleDataChangedEvent, ModuleFolderEvent, ModuleProblem, ModuleScreen,
    ModuleSourceEvent,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::browser::press;
use super::module_screens::{says, with_modules};
use super::queue::one_desktop;
use super::sidebar::session;

const SCREEN: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local rows = require("./lib/rows")
local marks = store.list("marks", {
	order = function(mark, read, key)
		if mark.bad then
			error("order went wrong")
		end
		return { "kept", key }
	end,
	row = function(mark, read, at)
		return ui.text("mark", {})
	end,
})
return {
	render = function()
		if store.read.value("broken") then
			error("draw went wrong")
		end
		return ui.col({ gap = 4 }, {
			ui.button({ key = "KEY.handler", label = "Handler", onPress = function()
				error("handler went wrong")
			end }),
			ui.button({ key = "KEY.rows", label = "Rows", onPress = function()
				rows.fail()
			end }),
			ui.text("SAID", { key = "KEY.said" }),
			ui.list({ key = "KEY.marks", from = marks, scrollY = false }),
		})
	end,
}
"#;

const ROWS: &str = r#"
return {
	fail = function()
		error("rows went wrong")
	end,
}
"#;

const TILE_FOLDER: &str = "tile.module-tile.module.folder";
const TILE_SCRIPT: &str = "tile.module-tile.module.script";
const SIDEBAR_FOLDER: &str = "tile.sidebar.module.folder";
const SIDEBAR_SCRIPT: &str = "tile.sidebar.module.script";

fn the_probe_module(version: i64, script: &str) -> ModuleSourceEvent {
    let places = [("panel", "tile"), ("side", "sidebar"), ("top", "title-bar")];
    let mut files: BTreeMap<String, String> = places
        .iter()
        .map(|(name, _)| (format!("{name}.luau"), script.replace("KEY", name)))
        .collect();
    files.insert("lib/rows.luau".into(), ROWS.into());
    ModuleSourceEvent {
        module: "probe".into(),
        title: "Probe".into(),
        profile_id: "work".into(),
        version,
        files,
        screens: places
            .iter()
            .map(|(name, place)| ModuleScreen {
                name: (*name).into(),
                place: (*place).into(),
                script: Some(format!("{name}.luau")),
                ..ModuleScreen::default()
            })
            .collect(),
        ..ModuleSourceEvent::new()
    }
}

/// The probe's screens in a tile beside an agent, in the sidebar and in the title bar.
fn probing(daemon: Daemon, settings: &[(&str, &str)]) -> World {
    let mut message = with_modules(one_desktop(vec![session("a1", "working")]));
    let all = message.settings.as_mut().expect("settings");
    all.insert("queue_mode_enabled".into(), "true".into());
    all.insert("sidebar.screen".into(), "probe/side".into());
    all.extend((settings.iter()).map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
    let desktop = (message.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let tile = json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
        "tile_params": json!({"module": "probe", "screen": "panel"}).to_string()});
    desktop.tree_json = row([pane("p0"), tile]).to_string();
    desktop.active_pane_id = "p0".into();
    let mut world = World::start_sized(daemon.state(message), (1600.0, 1000.0));
    world
        .daemon
        .emit(the_probe_module(1, &SCREEN.replace("SAID", "one")));
    world.settle();
    press(&mut world, Action::DesktopSelect1);
    draws(&mut world, "one");
    world
}

fn draws(world: &mut World, said: &str) {
    world.settle_until(said, |world| {
        ["panel.said", "side.said", "top.said"]
            .iter()
            .all(|key| says(world, key).as_deref() == Some(said))
    });
}

fn problem(file: Option<&str>, line: Option<i64>, text: &str) -> ModuleProblem {
    ModuleProblem {
        file: file.map(str::to_owned),
        line,
        text: text.into(),
    }
}

fn folder(path: &str, problems: Vec<ModuleProblem>) -> ModuleFolderEvent {
    ModuleFolderEvent {
        module: "probe".into(),
        profile_id: "work".into(),
        folder: path.into(),
        problems,
        ..ModuleFolderEvent::new()
    }
}

fn data(path: &[&str], value: Value) -> ModuleDataChangedEvent {
    ModuleDataChangedEvent {
        module: "probe".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: path.iter().map(|part| (*part).to_owned()).collect(),
            value: Some(value),
        }],
        ..ModuleDataChangedEvent::new()
    }
}

fn breaks_render(broken: bool) -> ModuleDataChangedEvent {
    data(&["broken"], json!(broken))
}

fn close_button(world: &World, notice: &str) -> bool {
    let key = format!("{notice}.dismiss");
    (world
        .screen()
        .descendants(Target::key("window"))
        .into_iter())
    .any(|node| node.key.as_deref() == Some(key.as_str()))
}

fn close(world: &mut World, notice: &str) {
    let key = format!("{notice}.dismiss");
    world.gesture(|app| app.click(Target::key(key.as_str())));
    world.settle();
}

/// Every notice about a module's problem the window shows, by its key.
fn notices(world: &World) -> Vec<String> {
    (world
        .screen()
        .descendants(Target::key("window"))
        .into_iter())
    .filter_map(|node| node.key)
    .filter(|key| key.ends_with(".module.folder") || key.ends_with(".module.script"))
    .collect()
}

fn top_of(world: &World, key: &str) -> f32 {
    let all = world.runtime().elements();
    let drawn = |e: &&rune::ElementInfo| {
        (e.key.as_deref()).is_some_and(|k| k == key || k.ends_with(&format!(":{key}")))
    };
    all.iter().find(drawn).expect(key).rect[1]
}

#[test]
fn a_folder_s_problem_shows_above_the_tile_s_and_the_sidebar_s_screen_until_the_folder_has_none() {
    let mut world = probing(Daemon::scripted(), &[]);
    world.daemon.emit(folder("/modules/probe", vec![]));
    world.settle();
    assert_eq!(notices(&world), Vec::<String>::new());

    let syntax = problem(Some("side.luau"), Some(3), "expected 'end', got <eof>");
    world
        .daemon
        .emit(folder("/modules/probe", vec![syntax.clone()]));
    world.settle_until("the problem shows in both places", |world| {
        [TILE_FOLDER, SIDEBAR_FOLDER]
            .iter()
            .all(|key| says(world, key).as_deref() == Some("expected 'end', got <eof>"))
    });
    assert_eq!(notices(&world).len(), 2, "the title bar shows none");
    draws(&mut world, "one");
    for (notice, screen) in [(TILE_FOLDER, "panel.said"), (SIDEBAR_FOLDER, "side.said")] {
        assert!(
            top_of(&world, notice) < top_of(&world, screen),
            "{notice} stands above the version that still runs"
        );
    }
    assert!(world.runtime_is_at_rest(), "a notice draws nothing again");

    let title = problem(Some("module.toml"), None, "title is required");
    world
        .daemon
        .emit(folder("/modules/probe", vec![syntax, title]));
    world.settle_until("the first problem counts the other", |world| {
        [TILE_FOLDER, SIDEBAR_FOLDER]
            .iter()
            .all(|key| says(world, key).as_deref() == Some("expected 'end', got <eof> +1"))
    });

    world.daemon.emit(folder("/modules/probe", vec![]));
    world.settle_until("the notices go", |world| notices(world).is_empty());
    draws(&mut world, "one");
}

#[test]
fn a_script_s_error_shows_above_its_screen_until_render_succeeds_or_another_version_runs() {
    let mut world = probing(Daemon::scripted(), &[]);
    for (handler, notice) in [
        ("panel.handler", TILE_SCRIPT),
        ("side.handler", SIDEBAR_SCRIPT),
    ] {
        world.gesture(|app| app.click(Target::key(handler)));
        world.settle_until("the handler's error shows", |world| {
            says(world, notice).is_some_and(|said| said.contains("handler went wrong"))
        });
    }
    world.gesture(|app| app.click(Target::key("top.handler")));
    world.settle();
    let mut shown = notices(&world);
    shown.sort();
    assert_eq!(
        shown,
        [TILE_SCRIPT, SIDEBAR_SCRIPT],
        "none in the title bar"
    );
    draws(&mut world, "one");
    assert!(world.runtime_is_at_rest());

    world
        .daemon
        .emit(the_probe_module(2, &SCREEN.replace("SAID", "two")));
    draws(&mut world, "two");
    assert_eq!(
        notices(&world),
        Vec::<String>::new(),
        "another version has raised nothing"
    );

    world.daemon.emit(breaks_render(true));
    world.settle_until("the failing render's error shows", |world| {
        [TILE_SCRIPT, SIDEBAR_SCRIPT]
            .iter()
            .all(|key| says(world, key).is_some_and(|said| said.contains("draw went wrong")))
    });
    assert_eq!(notices(&world).len(), 2, "none in the title bar");
    world.daemon.emit(breaks_render(false));
    draws(&mut world, "two");
    assert_eq!(
        notices(&world),
        Vec::<String>::new(),
        "a render that succeeds clears it"
    );

    world
        .daemon
        .emit(the_probe_module(3, "error(\"start went wrong\")"));
    world.settle_until("the card of a screen that failed to start shows", |world| {
        ["tile.module-tile.script.card", "tile.sidebar.script.card"]
            .iter()
            .all(|key| says(world, key).is_some_and(|said| said.contains("start went wrong")))
    });
    assert_eq!(
        notices(&world),
        Vec::<String>::new(),
        "the card says it alone"
    );
}

#[test]
fn a_handler_s_or_an_order_function_s_error_closes_until_the_script_raises_one_again() {
    let mut world = probing(Daemon::scripted(), &[]);
    let syntax = problem(Some("side.luau"), Some(3), "expected 'end'");
    world.daemon.emit(folder("/modules/probe", vec![syntax]));
    for (handler, notice) in [
        ("panel.handler", TILE_SCRIPT),
        ("side.handler", SIDEBAR_SCRIPT),
    ] {
        for _ in 0..2 {
            world.gesture(|app| app.click(Target::key(handler)));
            world.settle_until("the same error shows again", |world| {
                says(world, notice).is_some()
            });
            close(&mut world, notice);
            assert_eq!(says(&world, notice), None);
        }
    }

    world
        .daemon
        .emit(data(&["marks", "a"], json!({"bad": true})));
    world.settle_until("the order function's error shows", |world| {
        [TILE_SCRIPT, SIDEBAR_SCRIPT]
            .iter()
            .all(|key| says(world, key).is_some_and(|said| said.contains("order went wrong")))
    });
    close(&mut world, TILE_SCRIPT);
    assert_eq!(says(&world, TILE_SCRIPT), None);
    assert!(
        says(&world, SIDEBAR_SCRIPT).is_some(),
        "each drawing's notice closes on its own"
    );

    world.daemon.emit(breaks_render(true));
    world.settle_until("the failing render's error shows", |world| {
        [TILE_SCRIPT, SIDEBAR_SCRIPT]
            .iter()
            .all(|key| says(world, key).is_some_and(|said| said.contains("draw went wrong")))
    });
    for notice in [TILE_FOLDER, SIDEBAR_FOLDER, TILE_SCRIPT, SIDEBAR_SCRIPT] {
        assert!(says(&world, notice).is_some());
        assert!(!close_button(&world, notice), "{notice} is still true");
    }
}

#[test]
fn a_script_s_notice_shows_its_error_s_first_line_and_the_home_is_told_the_whole_of_it() {
    let mut world = probing(Daemon::scripted(), &[]);
    world.gesture(|app| app.click(Target::key("panel.rows")));
    world.settle_until("the error shows", |world| {
        says(world, TILE_SCRIPT).is_some()
    });
    assert_eq!(
        says(&world, TILE_SCRIPT).as_deref(),
        Some("runtime error: lib/rows.luau:4: rows went wrong")
    );
    close(&mut world, TILE_SCRIPT);
    let told = world.daemon.sent_of("module_screen_report");
    let last = (told.iter().rev())
        .find(|report| report["tile_id"] == "module-tile")
        .expect("a report of the tile's screen");
    let problem = last["problem"].as_str().expect("the problem still stands");
    assert!(
        problem.contains("rows went wrong") && problem.contains("stack traceback"),
        "{problem}"
    );
}

/// The last report of the probe's screen in the tile: the version it runs and its warnings.
fn warned(world: &World) -> (i64, Vec<String>) {
    let told = world.daemon.sent_of("module_screen_report");
    let last = (told.iter().rev())
        .find(|report| report["tile_id"] == "module-tile")
        .expect("a report of the tile's screen");
    let warnings = last.get("warnings").and_then(Value::as_array);
    (
        last["version"].as_i64().expect("a version"),
        (warnings.into_iter().flatten())
            .filter_map(|warning| warning.as_str().map(str::to_owned))
            .collect(),
    )
}

#[test]
fn a_colour_with_no_name_leaves_the_screen_drawn_and_reaches_the_home_once_until_another_version_runs()
 {
    let mut world = probing(Daemon::scripted(), &[]);
    let nameless = SCREEN.replace(
        "ui.text(\"SAID\", { key = \"KEY.said\" })",
        "ui.text(\"two\", { key = \"KEY.said\", color = \"nosuch\" }),
			ui.text(\"again\", { color = \"nosuch\" })",
    );
    assert!(nameless.contains("nosuch"));
    world.daemon.emit(the_probe_module(2, &nameless));
    draws(&mut world, "two");
    assert_eq!(
        warned(&world),
        (2, vec!["unknown colour nosuch".to_owned()])
    );
    assert_eq!(notices(&world), Vec::<String>::new());
    assert!(world.runtime_is_at_rest());

    world
        .daemon
        .emit(the_probe_module(3, &SCREEN.replace("SAID", "three")));
    draws(&mut world, "three");
    assert_eq!(warned(&world), (3, vec![]));
}

fn label(world: &World, notice: &str) -> Option<String> {
    says(world, &format!("{notice}.open"))
}

fn press_open(world: &mut World, notice: &str) {
    let key = format!("{notice}.open");
    world.gesture(|app| app.click(Target::key(key.as_str())));
    world.settle();
}

#[test]
fn a_problem_s_button_opens_its_file_at_its_line_as_a_terminal_s_link_does() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("lib")).unwrap();
    std::fs::write(dir.path().join("lib/rows.luau"), ROWS).unwrap();
    std::fs::write(dir.path().join("panel.luau"), SCREEN).unwrap();
    std::fs::write(dir.path().join("module.toml"), "").unwrap();
    let root = dir.path().to_str().unwrap().to_owned();
    let editor = [
        ("editor_executable", "nvim"),
        ("editor_in_terminal_enabled", "true"),
    ];
    let daemon = Daemon::scripted();
    daemon.on(
        "spawn_session",
        |r| json!({"event": "spawn_result", "id": r["id"], "success": true}),
    );
    let mut world = probing(daemon, &editor);
    let commands = |world: &World| -> Vec<String> {
        (world.daemon.sent_of("spawn_session").iter())
            .filter_map(|r| r["command"].as_str().map(str::to_owned))
            .collect()
    };

    let syntax = problem(Some("panel.luau"), Some(3), "expected 'end'");
    world.daemon.emit(folder(&root, vec![syntax]));
    world.settle_until("the folder's button names the file and line", |world| {
        label(world, TILE_FOLDER).as_deref() == Some("panel.luau:3")
    });
    press_open(&mut world, TILE_FOLDER);
    assert_eq!(commands(&world), [format!("nvim +3 {root}/panel.luau")]);

    world.gesture(|app| app.click(Target::key("panel.handler")));
    world.settle_until("the error in the screen's own script names it", |world| {
        label(world, TILE_SCRIPT).as_deref() == Some("panel.luau:23")
    });
    world.gesture(|app| app.click(Target::key("panel.rows")));
    world.settle_until("an error in another file names that file", |world| {
        label(world, TILE_SCRIPT).as_deref() == Some("lib/rows.luau:4")
    });
    press_open(&mut world, TILE_SCRIPT);
    assert_eq!(
        commands(&world)[1..],
        [format!("nvim +4 {root}/lib/rows.luau")]
    );

    let title = problem(Some("module.toml"), None, "title is required");
    world.daemon.emit(folder(&root, vec![title]));
    world.settle_until("a problem with no line names its file", |world| {
        label(world, TILE_FOLDER).as_deref() == Some("module.toml")
    });

    world
        .daemon
        .emit(folder(&root, vec![problem(None, None, "it is too large")]));
    world.settle_until("the problem with no file shows", |world| {
        says(world, TILE_FOLDER).as_deref() == Some("it is too large")
    });
    assert_eq!(label(&world, TILE_FOLDER), None, "and has no button");
}

#[test]
fn a_problem_s_button_opens_its_file_with_the_system_wherever_the_home_is() {
    let syntax = || problem(Some("side.luau"), Some(3), "expected 'end'");
    let mut world = probing(Daemon::scripted(), &[]);
    world.daemon.emit(folder("/modules/probe", vec![syntax()]));
    world.settle_until("the problem shows", |world| {
        label(world, SIDEBAR_FOLDER).is_some()
    });
    press_open(&mut world, SIDEBAR_FOLDER);
    assert_eq!(world.opened_links(), ["file:///modules/probe/side.luau"]);

    let mut world = probing(Daemon::scripted().relaying_to("mac", "oma"), &[]);
    world.daemon.emit(folder("/modules/probe", vec![syntax()]));
    world.settle_until("the problem shows", |world| {
        label(world, SIDEBAR_FOLDER).is_some()
    });
    press_open(&mut world, SIDEBAR_FOLDER);
    assert_eq!(world.opened_links(), ["file:///brought/side.luau"]);
}

#[test]
fn a_module_tile_shows_the_home_s_problem_when_no_version_runs() {
    let mut message = with_modules(one_desktop(vec![session("a1", "working")]));
    let desktop = (message.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let tile = json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
        "tile_params": json!({"module": "probe", "screen": "panel"}).to_string()});
    desktop.tree_json = row([pane("p0"), tile]).to_string();
    desktop.active_pane_id = "p0".into();

    let mut world = World::start_sized(Daemon::scripted().state(message), (1600.0, 1000.0));
    world.settle();
    press(&mut world, Action::DesktopSelect1);

    let api_problem = problem(
        Some("module.toml"),
        Some(3),
        "Probe needs module API 2, but this attn supports 1: update attn on the home's machine.",
    );
    world
        .daemon
        .emit(folder("/modules/probe", vec![api_problem]));
    world.settle_until("the unrun module tile shows the home's problem", |world| {
        says(world, TILE_FOLDER).as_deref()
            == Some("Probe needs module API 2, but this attn supports 1: update attn on the home's machine.")
    });
    assert_eq!(label(&world, TILE_FOLDER).as_deref(), Some("module.toml:3"));
    press_open(&mut world, TILE_FOLDER);
    assert_eq!(world.opened_links(), ["file:///modules/probe/module.toml"]);

    world
        .daemon
        .emit(the_probe_module(1, &SCREEN.replace("SAID", "fixed")));
    world.daemon.emit(folder("/modules/probe", vec![]));
    world.settle_until("fixing the module draws its screen", |world| {
        says(world, "panel.said").as_deref() == Some("fixed")
    });
}
