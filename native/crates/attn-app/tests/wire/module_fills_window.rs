//! A module's screen that fills its window: from a tile, from a tile's own window and from beside an
//! ask, and back.

use std::time::Duration;

use attn_app::Action;
use attn_protocol::{ModuleScreen, ModuleSourceEvent, TileRequestMessage};
use attn_testkit::tree::{below, pane, row};
use attn_testkit::{Screen, Target, World};
use serde_json::{Value, json};

use super::ask_screens::beside_an_ask;
use super::asks::{field_text, sent_answers};
use super::browser::press;
use super::file_links::{to_the_left, to_the_right};
use super::markdown;
use super::module_escape::module;
use super::module_screens::{
    arrange, in_a_profile, in_a_tile_beside_an_agent, says, stage_tile, to_another_profile_and_back,
};
use super::module_shots;

const STAGE: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local row = 1
local menu = false
local escapes = 0
local notes = 0
local function fill()
	attn.fillWindow(not attn.fillsWindow())
end
return {
	render = function()
		return ui.keys({ key = "stage.keys", autofocus = true, keys = { { "j", "next row" }, { "f", "fill" }, { "m", "menu" }, { "Escape", "back" } }, onKey = function(e)
			if e.name == "j" then
				row += 1
			elseif e.name == "f" then
				fill()
			elseif e.name == "m" then
				menu = true
			else
				escapes += 1
			end
		end }, { ui.col({ grow = 1, minH = 0 }, {
			ui.text(`row {row}`, { key = "stage.row" }),
			ui.text(`{if attn.fillsWindow() then "fills" else "in place"}, {escapes} escapes`, { key = "stage.said" }),
			ui.button({ key = "stage.fill", label = "Fill the window", onPress = fill }),
			ui.button({ key = "stage.later", label = "Fill later", onPress = function()
				task.delay(1, fill)
			end }),
			ui.field({ key = "stage.field", label = "Note" }),
			ui.field({ key = "stage.note", label = "Long note", lines = 3, onSubmit = function() notes += 1 end }),
			ui.text(`{notes} notes`, { key = "stage.notes" }),
			ui.popover({ anchor = "stage.field", open = menu, label = "Menu", onDismiss = function() menu = false end }, {
				ui.text("Menu", { key = "stage.menu" }),
			}),
		}) })
	end,
}
"#;

const LAYER: &str = "module.fill";
const IN_PLACE: Option<&str> = Some("in place, 0 escapes");
const FILLS: Option<&str> = Some("fills, 0 escapes");

fn in_a_tile() -> World {
    let mut world = drawn_in_a_tile(STAGE);
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    world
}

fn drawn_in_a_tile(script: &str) -> World {
    let mut world = in_a_tile_beside_an_agent(module("stage", script));
    world.settle_until("the screen draws in its tile", |world| {
        said(world).is_some()
    });
    world
}

fn said(world: &World) -> Option<String> {
    says(world, "stage.said")
}

fn type_key(world: &mut World, key: &str) {
    world.gesture(|app| app.press(key));
}

fn covers_the_window(screen: &Screen, size: (f32, f32)) {
    assert_eq!(
        screen.bounds(Target::key(LAYER)),
        Some([0.0, 0.0, size.0, size.1])
    );
}

fn times_drawn(app: &attn_testkit::Driver, text: &str) -> usize {
    let tree = app.runtime.accessibility_json().to_string();
    tree.matches(text).count()
}

#[test]
fn a_tiles_screen_fills_the_window_and_comes_back_with_its_state_drawn_once_in_every_frame() {
    let mut world = in_a_tile();
    type_key(&mut world, "j");
    let placed = world.screen().bounds(Target::key("stage.row")).unwrap();

    let mut drawn = Vec::new();
    for key in ["f", "j", "escape"] {
        world.gesture(|app| {
            let text = |n: usize| format!("\"row {n}\"");
            app.press(key);
            for _ in 0..4 {
                app.move_to((400.0, 400.0));
                drawn.push(times_drawn(app, &text(2)) + times_drawn(app, &text(3)));
            }
        });
        if key == "f" {
            covers_the_window(&world.screen(), (1600.0, 1000.0));
            assert_eq!(said(&world).as_deref(), FILLS);
        }
    }
    let once = drawn[0];
    assert!(once > 0 && drawn.iter().all(|n| *n == once), "{drawn:?}");

    assert!(world.screen().find(Target::key(LAYER)).is_none());
    assert_eq!(said(&world).as_deref(), IN_PLACE);
    assert_eq!(says(&world, "stage.row").as_deref(), Some("row 3"));
    assert_eq!(
        world.screen().bounds(Target::key("stage.row")),
        Some(placed)
    );
    type_key(&mut world, "j");
    assert_eq!(
        says(&world, "stage.row").as_deref(),
        Some("row 4"),
        "the screen kept the keyboard"
    );
}

#[test]
fn escape_closes_a_menu_then_leaves_a_field_then_gives_the_window_back_then_is_the_scripts() {
    let mut world = in_a_tile();
    world.gesture(|app| app.click(Target::key("stage.fill")));
    assert_eq!(said(&world).as_deref(), FILLS);
    world.gesture(|app| app.click(Target::key("stage.field")));
    world.gesture(|app| app.type_text("jam"));
    assert_eq!(says(&world, "stage.row").as_deref(), Some("row 1"));
    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), FILLS, "Escape left the field");
    type_key(&mut world, "m");
    let menu = world.screen().find(Target::key("stage.menu"));
    assert!(menu.is_some(), "the menu shows over the filled window");

    type_key(&mut world, "escape");
    assert!(world.screen().find(Target::key("stage.menu")).is_none());
    assert_eq!(said(&world).as_deref(), FILLS);

    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), IN_PLACE);
    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), Some("in place, 1 escapes"));
}

#[test]
fn escape_gives_the_window_back_also_with_no_part_of_the_screen_focused() {
    let mut world = in_a_tile();
    type_key(&mut world, "f");
    world.gesture(|app| app.update(|_, tx| tx.blur()));
    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), IN_PLACE);
}

const RESTING: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.col({}, {
			ui.button({ key = "stage.fill", label = "Fill the window", onPress = function() attn.fillWindow(true) end }),
			ui.text(`{if attn.fillsWindow() then "fills" else "in place"}, {if attn.screenIdle(3) then "idle" else "busy"}`, { key = "stage.said" }),
		})
	end,
}
"#;

#[test]
fn the_escape_that_gives_the_window_back_counts_as_the_person_there() {
    let mut world = in_a_profile(module("stage", RESTING));
    world.gesture(|app| app.click(Target::key("stage.fill")));
    assert_eq!(said(&world).as_deref(), Some("fills, busy"));
    world.advance(Duration::from_secs(4));
    assert_eq!(said(&world).as_deref(), Some("fills, idle"));
    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), Some("in place, busy"));
}

fn from_a_timer_while_the_keyboard_is_elsewhere(before_it_ends: impl FnOnce(&mut World)) -> World {
    let mut world = in_a_tile();
    world.gesture(|app| app.click(Target::key("stage.later")));
    press(&mut world, Action::TerminalFocusLeft);
    world.settle();
    before_it_ends(&mut world);
    world.advance(Duration::from_secs(2));
    world
}

#[test]
fn a_timer_fills_the_window_and_the_screen_takes_the_keyboard() {
    let mut world = from_a_timer_while_the_keyboard_is_elsewhere(|_| {});
    assert_eq!(said(&world).as_deref(), FILLS);
    type_key(&mut world, "j");
    assert_eq!(says(&world, "stage.row").as_deref(), Some("row 2"));
    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), IN_PLACE);
}

#[test]
fn a_timer_fills_nothing_and_takes_no_keyboard_while_the_palette_is_open() {
    let mut world = from_a_timer_while_the_keyboard_is_elsewhere(|world| {
        press(world, Action::UiCommandPalette);
        world.settle();
    });
    world.gesture(|app| app.type_text("j"));
    assert_eq!(field_text(&world, "palette.field"), ">j");
    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), IN_PLACE);
    type_key(&mut world, "j");
    assert_eq!(says(&world, "stage.row").as_deref(), Some("row 1"));
}

#[test]
fn an_agents_key_fills_the_window_as_the_persons_does() {
    let mut world = in_a_tile_beside_an_agent(module("stage", STAGE));
    let answer = world.agent_asks(TileRequestMessage {
        action: attn_protocol::TileAction::Press,
        request_id: "fill".into(),
        desktop_id: "d1".into(),
        tile_id: "module-tile".into(),
        keys: Some(vec!["j".into(), "f".into()]),
        ..TileRequestMessage::new()
    });
    assert_eq!(answer.expect("the window answers")["success"], true);
    assert_eq!(says(&world, "stage.row").as_deref(), Some("row 2"));
    assert_eq!(said(&world).as_deref(), FILLS);
}

const FILLS_EVERY_FRAME: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
task.spawn(function()
	while true do
		task.wait(1 / 60)
		attn.fillWindow(true)
	end
end)
return {
	render = function()
		return ui.col({}, { ui.text(if attn.fillsWindow() then "fills" else "in place", { key = "stage.said" }) })
	end,
}
"#;

#[test]
fn a_screen_that_fills_the_window_on_every_frame_leaves_the_person_attns_own_keys() {
    let mut world = drawn_in_a_tile(FILLS_EVERY_FRAME);
    let past_the_timer = Duration::from_secs(1);
    world.advance(past_the_timer);
    assert_eq!(said(&world).as_deref(), Some("fills"));
    let shown = world.daemon.sent_of("desktop_show_leaf");
    assert_eq!(shown[0]["leaf_id"], "module-tile");
    let tile = json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
        "tile_params": json!({"module": "stage", "screen": "screen"}).to_string()});
    module_shots::arrange(&mut world, &row([pane("p0"), tile]), "module-tile");
    world.advance(past_the_timer);
    assert_eq!(said(&world).as_deref(), Some("fills"));

    press(&mut world, Action::UiCommandPalette);
    world.advance(past_the_timer);
    world.gesture(|app| app.type_text("settings"));
    world.advance(past_the_timer);
    assert_eq!(field_text(&world, "palette.field"), ">settings");
    type_key(&mut world, "escape");
    world.advance(past_the_timer);

    press(&mut world, Action::SessionClose);
    let closed = world.daemon.sent_of("desktop_remove_leaf");
    assert_eq!(closed[0]["leaf_id"], "module-tile");

    press(&mut world, Action::SessionGoToDashboard);
    world.advance(past_the_timer);
    assert!(world.screen().find(Target::key(LAYER)).is_none());
    assert_eq!(said(&world), None);
}

#[test]
fn a_profile_switch_and_closing_the_tile_give_the_window_back() {
    let mut world = in_a_profile(module("stage", STAGE));
    world.gesture(|app| app.click(Target::key("stage.fill")));
    assert_eq!(said(&world).as_deref(), FILLS);
    to_another_profile_and_back(&mut world, module("stage", STAGE));
    assert_eq!(said(&world).as_deref(), IN_PLACE);

    world.gesture(|app| app.click(Target::key("stage.fill")));
    assert_eq!(said(&world).as_deref(), FILLS);
    arrange(&mut world, "work", markdown::desktop(pane("a"), 3));
    assert!(world.screen().find(Target::key(LAYER)).is_none());
    assert_eq!(said(&world), None);
}

#[test]
fn a_tile_in_a_window_of_its_own_fills_that_window_and_comes_back() {
    let mut world = in_a_profile(module("stage", STAGE));
    let mut apart = stage_tile();
    apart["window"] = json!({"x": 100, "y": 80, "width": 640, "height": 480});
    arrange(
        &mut world,
        "work",
        markdown::desktop(row([pane("a"), apart]), 2),
    );
    let window = world.tile_windows()[0].key.clone();
    let there = |world: &World| {
        let node = world.tile_screen(&window).find(Target::key("stage.said"))?;
        node.name.or(node.value)
    };
    assert_eq!(there(&world).as_deref(), IN_PLACE);

    world.tile_gesture(&window, |app| app.click(Target::key("stage.fill")));
    world.settle();
    assert_eq!(there(&world).as_deref(), FILLS);
    covers_the_window(&world.tile_screen(&window), (640.0, 480.0));
    assert!(world.screen().find(Target::key(LAYER)).is_none());

    world.tile_gesture(&window, |app| app.press("escape"));
    world.settle();
    assert_eq!(there(&world).as_deref(), IN_PLACE);
}

fn stage_beside_an_ask() -> World {
    let source: ModuleSourceEvent = module("stage", STAGE);
    beside_an_ask(&source.files["screen.luau"])
}

#[test]
fn a_screen_beside_an_ask_fills_the_window_and_escape_brings_it_back_beside_the_ask() {
    let mut world = stage_beside_an_ask();
    type_key(&mut world, "j");
    type_key(&mut world, "f");
    assert_eq!(said(&world).as_deref(), FILLS);
    let size = world.runtime().viewport();
    covers_the_window(&world.screen(), size);
    type_key(&mut world, "m");
    assert!(world.screen().find(Target::key("stage.menu")).is_some());

    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), FILLS, "Escape closed the menu");
    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), IN_PLACE);
    assert!(world.screen().find(Target::key("asks.panel")).is_some());
    type_key(&mut world, "j");
    assert_eq!(says(&world, "stage.row").as_deref(), Some("row 3"));
    assert_eq!(field_text(&world, "asks.q.q1.text.field"), "half a ");
}

#[test]
fn escape_brings_a_screen_back_beside_its_ask_also_with_no_part_of_it_focused() {
    let mut world = stage_beside_an_ask();
    world.gesture(|app| app.click(Target::key("stage.fill")));
    assert_eq!(said(&world).as_deref(), FILLS);
    world.gesture(|app| app.update(|_, tx| tx.blur()));
    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), IN_PLACE);
    assert!(world.screen().find(Target::key("asks.panel")).is_some());
}

fn tile(id: &str, screen: &str) -> Value {
    json!({"type": "tile", "tile_id": id, "tile_kind": "module",
        "tile_params": json!({"module": "stage", "screen": screen}).to_string()})
}

#[test]
fn no_key_acts_on_the_ask_that_a_screen_filling_the_window_covers() {
    for send in ["mod+enter", "ctrl+enter"] {
        let mut world = stage_beside_an_ask();
        type_key(&mut world, "f");
        assert_eq!(said(&world).as_deref(), FILLS);
        type_key(&mut world, send);
        assert_eq!(sent_answers(&world), Vec::<Value>::new(), "{send}");

        world.gesture(|app| app.click(Target::key("stage.note")));
        type_key(&mut world, send);
        assert_eq!(sent_answers(&world), Vec::<Value>::new(), "{send}");
        assert_eq!(says(&world, "stage.notes").as_deref(), Some("1 notes"));
        for step in [to_the_left(), to_the_right()] {
            type_key(&mut world, step);
        }
        world.gesture(|app| app.type_text("jam"));
        assert_eq!(field_text(&world, "stage.note.input"), "jam");
        assert_eq!(said(&world).as_deref(), FILLS);

        type_key(&mut world, "escape");
        type_key(&mut world, "escape");
        assert_eq!(said(&world).as_deref(), IN_PLACE);
        assert_eq!(field_text(&world, "asks.q.q1.text.field"), "half a ");
        type_key(&mut world, send);
        assert_eq!(sent_answers(&world).len(), 1, "{send}");
    }
}

#[test]
fn arrange_ends_the_filling_and_has_its_keys() {
    let mut world = in_a_tile();
    let beside_the_agent = row([pane("p0"), tile("module-tile", "screen")]);
    module_shots::arrange(&mut world, &beside_the_agent, "module-tile");
    type_key(&mut world, "f");
    assert_eq!(said(&world).as_deref(), FILLS);

    press(&mut world, Action::ArrangeToggle);
    let arranging = |world: &World| {
        let hints = world.screen().find(Target::key("arrange.hints"));
        hints.is_some()
    };
    assert!(arranging(&world));
    assert!(world.screen().find(Target::key(LAYER)).is_none());
    assert_eq!(said(&world).as_deref(), IN_PLACE);
    type_key(&mut world, "j");
    assert_eq!(says(&world, "stage.row").as_deref(), Some("row 1"));
    type_key(&mut world, "left");
    let moved = world.daemon.sent_of("desktop_move_leaf");
    assert_eq!(moved.len(), 1, "Arrange stacks the tile");
    assert_eq!(moved[0]["leaf_id"], "module-tile");

    type_key(&mut world, "escape");
    assert!(!arranging(&world));
    type_key(&mut world, "j");
    assert_eq!(says(&world, "stage.row").as_deref(), Some("row 2"));
    assert_eq!(said(&world).as_deref(), IN_PLACE);
}

const COVERED: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local asked = 0
local function fill()
	asked += 1
	attn.fillWindow(true)
end
task.delay(5, fill)
return {
	render = function()
		return ui.keys({ key = "covered.keys", keys = { { "f", "fill" } }, onKey = fill }, { ui.col({}, {
			ui.text(`{if attn.fillsWindow() then "fills" else "in place"}, asked {asked}`, { key = "covered.said" }),
		}) })
	end,
}
"#;

fn filling_over_another_screen() -> World {
    let mut both = module("stage", STAGE);
    both.files.insert("covered.luau".into(), COVERED.into());
    both.screens.push(ModuleScreen {
        name: "covered".into(),
        place: attn_protocol::ModulePlace::Tile,
        script: Some("covered.luau".into()),
        ..ModuleScreen::default()
    });
    let mut world = in_a_tile_beside_an_agent(both);
    let tree = below(tile("module-tile", "screen"), tile("covered", "covered"));
    module_shots::arrange(&mut world, &tree, "module-tile");
    world.settle_until("both screens draw", |world| {
        said(world).is_some() && says(world, "covered.said").is_some()
    });
    world.gesture(|app| app.click(Target::key("stage.fill")));
    assert_eq!(said(&world).as_deref(), FILLS);
    world
}

fn keeps_the_window_and_the_keyboard(mut world: World) {
    assert_eq!(said(&world).as_deref(), FILLS);
    type_key(&mut world, "j");
    assert_eq!(says(&world, "stage.row").as_deref(), Some("row 2"));
    type_key(&mut world, "escape");
    assert_eq!(said(&world).as_deref(), IN_PLACE);
    let covered = says(&world, "covered.said");
    assert_eq!(covered.as_deref(), Some("in place, asked 1"));
    assert!(world.screen().find(Target::key(LAYER)).is_none());
}

#[test]
fn a_covered_screens_timer_takes_neither_the_window_nor_the_keyboard() {
    let mut world = filling_over_another_screen();
    world.advance(Duration::from_secs(6));
    keeps_the_window_and_the_keyboard(world);
}

#[test]
fn an_agents_press_in_a_covered_screen_takes_neither_the_window_nor_the_keyboard() {
    let mut world = filling_over_another_screen();
    let answer = world.agent_asks(TileRequestMessage {
        action: attn_protocol::TileAction::Press,
        request_id: "fill".into(),
        desktop_id: "d1".into(),
        tile_id: "covered".into(),
        keys: Some(vec!["f".into()]),
        ..TileRequestMessage::new()
    });
    assert_eq!(answer.expect("the window answers")["success"], true);
    keeps_the_window_and_the_keyboard(world);
}
