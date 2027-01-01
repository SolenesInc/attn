use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{
    ModuleDataChange, ModuleDataChangedEvent, ModuleProblem, ModuleProblemsEvent, ModuleScreen,
    ModuleSourceEvent, ProfileID,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::browser::press;
use super::module_screens::{says, with_notes_sidebar};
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

const TILE_PROBLEM: &str = "tile.module-tile.module.problem";
const TILE_SCRIPT: &str = "tile.module-tile.module.script";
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
        profile_id: ProfileID::new("work"),
        version,
        files,
        screens: places
            .iter()
            .map(|(name, place)| ModuleScreen {
                name: (*name).into(),
                place: attn_protocol::ModulePlace::from_wire(*place),
                script: Some(format!("{name}.luau")),
                ..ModuleScreen::default()
            })
            .collect(),
        ..ModuleSourceEvent::new()
    }
}

/// The probe's screens in a tile beside an agent, in the sidebar and in the title bar.
fn probing(daemon: Daemon, settings: &[(&str, &str)]) -> World {
    let mut message = with_notes_sidebar(one_desktop(vec![session("a1", "working")]));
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

fn module_problems(problems: Vec<ModuleProblem>) -> ModuleProblemsEvent {
    ModuleProblemsEvent {
        module: "probe".into(),
        profile_id: ProfileID::new("work"),
        problems,
        ..ModuleProblemsEvent::new()
    }
}

fn data(path: &[&str], value: Value) -> ModuleDataChangedEvent {
    ModuleDataChangedEvent {
        module: "probe".into(),
        profile_id: ProfileID::new("work"),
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
    .filter(|key| key.ends_with(".module.problem") || key.ends_with(".module.script"))
    .collect()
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
    for notice in [TILE_SCRIPT, SIDEBAR_SCRIPT] {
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

#[test]
fn a_module_tile_shows_the_home_s_problem_when_no_version_runs() {
    let mut message = with_notes_sidebar(one_desktop(vec![session("a1", "working")]));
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
        .emit(module_problems(vec![api_problem.clone()]));
    world.settle_until("the unrun module tile shows the home's problem", |world| {
        says(world, TILE_PROBLEM).as_deref()
            == Some("Probe needs module API 2, but this attn supports 1: update attn on the home's machine.")
    });
    assert_eq!(
        says(&world, &format!("{TILE_PROBLEM}.open")),
        None,
        "problem notices have no file-open button"
    );
    assert!(!close_button(&world, TILE_PROBLEM));
    assert!(world.runtime_is_at_rest(), "a notice draws nothing again");

    let extra = problem(Some("module.toml"), None, "title is required");
    world.daemon.emit(module_problems(vec![api_problem, extra]));
    world.settle_until("the first problem counts the other", |world| {
        says(world, TILE_PROBLEM).as_deref()
            == Some("Probe needs module API 2, but this attn supports 1: update attn on the home's machine. +1")
    });

    world
        .daemon
        .emit(the_probe_module(1, &SCREEN.replace("SAID", "fixed")));
    world.settle_until("fixing the module draws its screen", |world| {
        says(world, "panel.said").as_deref() == Some("fixed")
    });
    assert_eq!(notices(&world), Vec::<String>::new());
}
