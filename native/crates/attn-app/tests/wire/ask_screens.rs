//! A module's screen in a tab beside an ask, with Surfaces off.

use std::collections::BTreeMap;

use attn_protocol::{AskReference, ModuleScreen, ModuleSourceEvent, TilePoint, TileRequestMessage};
use attn_testkit::{Target, World};
use serde_json::{Value, json};

use super::asks::{ask, click, field_text, has, name, open_sheet, prose, question, type_into};
use super::file_links::{Shown, follow, notice, outpost, to_the_left, to_the_right};

const ANSWER: &str = "asks.q.q1.text.field";

const GRID: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local row = 1
local menu = false
local said = "nothing run"
return {
	render = function()
		return ui.keys({ key = "grid.keys", keys = { { "Down", "next row" } }, onKey = function() row += 1 end }, {
			ui.text(`{attn.subject().path} row {row}`, { key = "grid.row" }),
			ui.text(said, { key = "grid.said" }),
			ui.field({ key = "grid.filter", label = "Filter", keys = { { "Down", "menu" } }, onKey = function() menu = true end }),
			ui.button({ key = "grid.save", label = "Save", onPress = function() store.put("saved", "yes") end }),
			ui.button({ key = "grid.sum", label = "Sum", onPress = function()
				local result = attn.run("sum", { column = 2 })
				said = `{result.outcome} {result.reason or ""}`
			end }),
			ui.button({ key = "grid.other", label = "Other", onPress = function() attn.run("file.open", { path = "/far/towns.csv" }) end }),
			ui.popover({ anchor = "grid.filter", open = menu, label = "Menu", onDismiss = function() menu = false end }, {
				ui.text("Menu", { key = "grid.menu" }),
			}),
		})
	end,
}
"#;

const SLOW_GRID: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local row = 0
task.spawn(function()
	attn.run("rows")
	row = 1
end)
return {
	render = function()
		if row == 0 then
			return ui.col({}, { ui.text("Reading", { key = "grid.reading" }) })
		end
		return ui.keys({ key = "grid.keys", autofocus = true, keys = { { "Down", "next row" } }, onKey = function() row += 1 end }, {
			ui.text(`{attn.subject().path} row {row}`, { key = "grid.row" }),
			ui.text("Two columns", { key = "grid.columns" }),
		})
	end,
}
"#;

fn grid() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "tables".into(),
        title: "Tables".into(),
        profile_id: "work".into(),
        version: 1,
        files: BTreeMap::from([("grid.luau".to_owned(), GRID.to_owned())]),
        screens: vec![ModuleScreen {
            name: "grid".into(),
            place: "tile".into(),
            script: Some("grid.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn half_answered(host: Option<&str>) -> World {
    let words = prose("[cities.csv](/far/cities.csv) and [plan.md](/far/plan.md)");
    let question = question("q1", "text", "Which city first?", &[]);
    let mut asked = ask("a-1", "api", "Cities", 5, vec![words, question.clone()]);
    asked.base_dir = "/far".into();
    asked.host = host.map(str::to_owned);
    asked.references = Some(vec![AskReference {
        kind: "file".into(),
        text: "/far/cities.csv".into(),
        host: host.map(str::to_owned),
        path: "/far/cities.csv".into(),
        line: 1,
    }]);
    let other = ask("a-2", "api", "Second", 4, vec![question]);
    let openers = json!({"csv": {"opener": "tables/grid", "default": "tables/grid", "options": ["tables/grid"]}});
    let openers = openers.to_string();
    let settings = [
        ("modules_enabled", "true"),
        ("tile_calls_enabled", "true"),
        ("surfaces_enabled", "false"),
        ("file_openers.effective", openers.as_str()),
    ];
    let mut state = super::queue::one_desktop(vec![super::asks::api_working()]);
    state.outposts = Some(vec![outpost()]);
    let mut world = super::asks::start_on(state, vec![asked, other], &settings);
    world.daemon.on_file_open(|_| Ok(b"city,people\n".to_vec()));
    world.daemon.emit(grid());
    open_sheet(&mut world);
    click(&mut world, "asks.row.a-1");
    type_into(&mut world, ANSWER, "half a ");
    world
}

fn with_a_table() -> World {
    let mut world = half_answered(None);
    follow(&mut world, Shown::Ask, "cities.csv", 0);
    world
}

fn row(world: &World) -> Option<String> {
    let node = world.screen().find(Target::key("grid.row"))?;
    node.name.or(node.value)
}

fn docked(world: &World) -> Vec<Value> {
    world.daemon.sent_of("desktop_dock_tile")
}

fn at_row(n: usize) -> Option<String> {
    Some(format!("/far/cities.csv row {n}"))
}

#[test]
fn a_table_an_ask_links_opens_beside_it_takes_the_keys_and_gives_them_back_with_one_escape() {
    let mut world = with_a_table();
    assert_eq!(name(&world, "asks.panel.tab.0"), "cities.csv");
    assert_eq!(row(&world), at_row(1));
    world.gesture(|app| app.press("down"));
    assert_eq!(row(&world), at_row(2), "the keyboard went in");

    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.type_text("thou"));
    world.gesture(|app| app.press(to_the_right()));
    world.gesture(|app| app.press("down"));
    world.gesture(|app| app.press(to_the_left()));
    world.gesture(|app| app.type_text("ght"));
    assert_eq!(field_text(&world, ANSWER), "half a thought");
    assert_eq!(row(&world), at_row(3));

    follow(&mut world, Shown::Ask, "cities.csv", 0);
    assert!(!has(&world, "asks.panel.tab.1"), "the same tab");
    world.gesture(|app| app.press("down"));
    assert_eq!(row(&world), at_row(4));
    assert_eq!(docked(&world), Vec::<Value>::new());
    super::asks::rest_but_for_ages(&mut world);
}

#[test]
fn a_table_beside_an_ask_is_as_it_was_after_a_change_of_tab_of_ask_and_closing_the_asks() {
    let mut world = with_a_table();
    world.gesture(|app| app.press("down"));

    follow(&mut world, Shown::Ask, "plan.md", 0);
    assert_eq!(row(&world), None);
    world.gesture(|app| app.press("mod+shift+["));
    assert_eq!(row(&world), at_row(2), "another tab");

    click(&mut world, "asks.row.a-2");
    assert_eq!(row(&world), None);
    click(&mut world, "asks.row.a-1");
    assert_eq!(row(&world), at_row(2), "another ask");

    world.gesture(|app| app.press("escape"));
    assert!(!has(&world, "asks.sheet"));
    open_sheet(&mut world);
    click(&mut world, "asks.row.a-1");
    assert_eq!(row(&world), at_row(2), "closed and opened");
    assert_eq!(field_text(&world, ANSWER), "half a ");

    click(&mut world, "asks.panel.close-tab");
    let told = world.daemon.sent_of("module_screen_report");
    assert_eq!(told.last().unwrap()["runs"], false, "the home hears it");
    click(&mut world, "asks.panel.close-tab");
    follow(&mut world, Shown::Ask, "cities.csv", 0);
    assert_eq!(row(&world), at_row(1), "a closed tab lets its screen go");
}

#[test]
fn a_table_beside_an_ask_puts_data_runs_its_modules_command_and_opens_a_file_in_another_tab() {
    let mut world = with_a_table();
    world.daemon.on("run_module_command", |asked| {
        json!({"event": "run_module_command_result", "request_id": asked["request_id"], "success": true,
            "result": {"command": "sum", "module": "tables", "outcome": "ok", "run_id": asked["run_id"]}})
    });
    click(&mut world, "grid.save");
    let put = world.daemon.sent_of("change_module_data");
    assert_eq!(put.len(), 1, "{}", world.screen());
    assert_eq!(put[0]["module"], "tables");

    click(&mut world, "grid.sum");
    world.settle();
    let run = world.daemon.sent_of("run_module_command");
    assert_eq!(run.len(), 1);
    assert_eq!(run[0]["module"], "tables");
    assert_eq!(run[0]["command"], "sum");
    assert_eq!(run[0]["args"], json!({"column": 2}));
    let subject = json!({"path": "/far/cities.csv"});
    assert_eq!(run[0]["tile"]["subject"], subject, "a program reads it");
    let said = world.screen().get(Target::key("grid.said"));
    assert!(said.name.or(said.value).unwrap().starts_with("ok"));

    click(&mut world, "grid.other");
    world.settle();
    assert_eq!(name(&world, "asks.panel.tab.1"), "towns.csv");
    assert_eq!(docked(&world), Vec::<Value>::new());
}

#[test]
fn escape_beside_an_ask_closes_the_screens_menu_then_leaves_its_field_then_gives_the_keys_back() {
    let mut world = with_a_table();
    click(&mut world, "grid.filter");
    world.gesture(|app| app.type_text("Lu"));
    world.gesture(|app| app.press("down"));
    assert!(has(&world, "grid.menu"));

    world.gesture(|app| app.press("escape"));
    assert!(!has(&world, "grid.menu"));
    world.gesture(|app| app.type_text("nd"));
    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.press("down"));
    assert_eq!(row(&world), at_row(2), "the field let go");
    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.type_text("thought"));
    assert_eq!(field_text(&world, ANSWER), "half a thought");
}

fn with_a_table_that_reads() -> World {
    let mut world = half_answered(None);
    let files = BTreeMap::from([("grid.luau".to_owned(), SLOW_GRID.to_owned())]);
    let version = 2;
    world.daemon.emit(ModuleSourceEvent {
        files,
        version,
        ..grid()
    });
    world.settle();
    follow(&mut world, Shown::Ask, "cities.csv", 0);
    assert!(has(&world, "grid.reading"), "{}", world.screen());
    world
}

#[test]
fn one_escape_leaves_a_table_that_still_reads_its_file() {
    let mut world = with_a_table_that_reads();
    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.type_text("thought"));
    assert_eq!(field_text(&world, ANSWER), "half a thought");
}

#[test]
fn a_table_takes_the_keys_once_it_has_read_its_file() {
    let mut world = with_a_table_that_reads();
    let run = world.daemon.sent_of("run_module_command").remove(0);
    world.daemon.emit(json!({"event": "run_module_command_result", "request_id": run["request_id"], "success": true,
        "result": {"command": "rows", "module": "tables", "outcome": "ok", "run_id": run["run_id"]}}));
    world.settle();
    assert_eq!(row(&world), at_row(1));
    world.gesture(|app| app.press("down"));
    assert_eq!(row(&world), at_row(2));
}

#[test]
fn a_table_on_another_machine_names_it_on_its_tab_and_moves_to_a_tile_of_the_desktop() {
    let mut world = half_answered(Some("box"));
    follow(&mut world, Shown::Ask, "cities.csv", 0);
    assert_eq!(notice(&world), None);
    assert_eq!(name(&world, "asks.panel.tab.0"), "cities.csv · box");
    assert_eq!(row(&world), Some("/brought/cities.csv row 1".into()));

    click(&mut world, "asks.panel.move");
    assert!(!has(&world, "asks.sheet"));
    let tiles = docked(&world);
    assert_eq!(tiles.len(), 1);
    assert_eq!(tiles[0]["tile_kind"], "module");
    let params: Value = serde_json::from_str(tiles[0]["tile_params"].as_str().unwrap()).unwrap();
    let subject = json!({"path": "/brought/cities.csv"});
    assert_eq!(
        params,
        json!({"module": "tables", "screen": "grid", "subject": subject})
    );
    open_sheet(&mut world);
    assert!(!has(&world, "asks.panel"));
    assert_eq!(field_text(&world, ANSWER), "half a ");
}

#[test]
fn a_table_that_takes_remote_files_reads_one_beside_an_ask_on_its_own_machine() {
    let mut world = half_answered(Some("box"));
    let mut takes_remote = grid();
    takes_remote.version = 2;
    takes_remote.screens[0].remote_files = Some(true);
    world.daemon.emit(takes_remote);
    world.settle();
    follow(&mut world, Shown::Ask, "cities.csv", 0);
    assert_eq!(name(&world, "asks.panel.tab.0"), "cities.csv · box");
    assert_eq!(row(&world), at_row(1));
    assert!(world.daemon.sent_of("file_bring").is_empty());

    click(&mut world, "asks.panel.move");
    let params = docked(&world)[0]["tile_params"].clone();
    let params: Value = serde_json::from_str(params.as_str().unwrap()).unwrap();
    let subject = json!({"path": "/far/cities.csv", "machine": "box"});
    assert_eq!(params["subject"], subject);
}

#[test]
fn an_agent_cannot_press_in_a_table_beside_an_ask() {
    let mut world = with_a_table();
    let reports = world.daemon.sent_of("module_screen_report");
    let place = reports.last().expect("the screen reports that it runs");
    let answer = world.agent_asks(TileRequestMessage {
        request_id: "press".into(),
        desktop_id: place["desktop_id"].as_str().unwrap().into(),
        tile_id: place["tile_id"].as_str().unwrap().into(),
        action: "press".into(),
        at: Some(TilePoint { x: 10.0, y: 10.0 }),
        ..TileRequestMessage::new()
    });
    let answer = answer.expect("the window answers");
    assert_eq!(answer["success"], false, "{answer}");
    assert_eq!(answer["refused"], "other_desktop", "{answer}");
    assert_eq!(row(&world), at_row(1));
    assert!(super::asks::sent_answers(&world).is_empty());
}
