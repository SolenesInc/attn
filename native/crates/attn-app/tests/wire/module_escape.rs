use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{ModuleScreen, ModuleSourceEvent, ProfileID, Session};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Node, Target, World};
use serde_json::json;

use super::browser::press;
use super::module_screens::{in_a_tile_beside_an_agent, says, with_notes_sidebar};
use super::queue::{answer_shows, one_desktop};
use super::sidebar::session;

pub(super) fn module(name: &str, source: &str) -> ModuleSourceEvent {
    placed(name, source, "tile")
}

fn placed(name: &str, source: &str, place: &str) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: name.into(),
        title: name.into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("screen.luau".to_owned(), source.to_owned())]),
        screens: vec![ModuleScreen {
            name: "screen".into(),
            place: attn_protocol::ModulePlace::from_wire(place),
            script: Some("screen.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn text_input(world: &World, key: &str) -> Option<Node> {
    let screen = world.screen();
    screen.find(Target::key(key))?;
    (screen.descendants(Target::key(key)).into_iter()).find(|node| node.role == "text-input")
}

fn focused_in(world: &World, key: &str) -> bool {
    text_input(world, key).is_some_and(|field| field.is("focused"))
}

const BACKS_OUT: &str = r#"
local ui = require("@rune/ui")
local menu = false
local backing = true
local said = "nothing"
local focus = "never focused"
local heard = 0
return {
	render = function()
		local children = {
			ui.text(said, { key = "escapes.said" }),
			ui.text(focus, { key = "escapes.focus" }),
			ui.row({ key = "escapes.anchor", w = 20, h = 20 }, { ui.text("...") }),
			ui.field({ key = "escapes.field", label = "Note", keys = { { "Down", "menu" } },
				onKey = function() menu = true end,
				onFocus = function(e) focus = if e.focused then "focused" else "let go" end }),
		}
		if menu then
			table.insert(children, ui.popover({ anchor = "escapes.anchor", open = true, label = "Menu", onDismiss = function()
				menu = false
				said = "dismissed"
			end }, { ui.text("Menu", { key = "escapes.menu" }) }))
		end
		local keys = if backing then { { "Escape", "back" } } else { { "Enter", "again" } }
		return ui.keys({ key = "escapes.keys", keys = keys, onKey = function(e)
			if e.name == "Escape" then
				backing = false
				said = "backed out"
			else
				heard += 1
				said = `the screen's keys {heard}`
			end
		end }, { ui.col({ grow = 1, minH = 0 }, children) })
	end,
}
"#;

#[test]
fn escape_closes_the_popover_then_runs_the_screens_key_then_the_field_lets_go_then_the_tile_is_left()
 {
    let mut world = in_a_tile_beside_an_agent(module("escapes", BACKS_OUT));
    world.settle_until("the screen draws in its tile", |world| {
        text_input(world, "escapes.field").is_some()
    });
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    world.gesture(|app| app.click(Target::key("escapes.field")));
    world.gesture(|app| app.type_text("hi"));
    world.gesture(|app| app.press("down"));
    world.settle_until("the field's key opens the popover", |world| {
        world.screen().find(Target::key("escapes.menu")).is_some()
    });

    world.gesture(|app| app.press("escape"));
    world.settle_until("Escape closes the popover first", |world| {
        world.screen().find(Target::key("escapes.menu")).is_none()
    });
    assert_eq!(says(&world, "escapes.said").as_deref(), Some("dismissed"));
    assert!(
        focused_in(&world, "escapes.field"),
        "the field keeps the keyboard"
    );

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert_eq!(
        says(&world, "escapes.said").as_deref(),
        Some("backed out"),
        "the screen's ui.keys that names Escape runs next, the field focused inside it"
    );
    assert!(
        focused_in(&world, "escapes.field"),
        "and the field keeps the keyboard"
    );

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert!(
        !focused_in(&world, "escapes.field"),
        "with Escape no longer named, the field lets go"
    );
    assert_eq!(
        says(&world, "escapes.focus").as_deref(),
        Some("let go"),
        "onFocus heard it"
    );
    assert_eq!(
        text_input(&world, "escapes.field")
            .and_then(|field| field.value)
            .as_deref(),
        Some("hi"),
        "the field keeps its text"
    );
    world.gesture(|app| app.press("enter"));
    assert_eq!(
        says(&world, "escapes.said").as_deref(),
        Some("the screen's keys 1"),
        "the screen's keys have the keyboard"
    );

    world.gesture(|app| app.press("escape"));
    world.settle();
    world.gesture(|app| app.press("enter"));
    world.settle();
    assert_eq!(
        says(&world, "escapes.said").as_deref(),
        Some("the screen's keys 1"),
        "the last Escape left the tile, so ↩ goes back in and the screen hears nothing"
    );
    assert_eq!(
        world
            .automate("state", serde_json::json!({"of": "window"}))
            .unwrap()["keyboard"]["pane"],
        "module-tile",
        "and attn's keyboard stays on the tile, for ↩ to go back in"
    );
}

#[test]
fn in_the_sidebar_the_last_escape_gives_attn_its_keys_back_after_the_screens_key_and_the_field() {
    let mut state = one_desktop(vec![session("a1", "working")]);
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("sidebar.screen".into(), "escapes/screen".into());
    settings.insert("queue_mode_enabled".into(), "true".into());
    let mut world = World::start(Daemon::scripted().state(state));
    world.daemon.emit(placed("escapes", BACKS_OUT, "sidebar"));
    world.settle_until("the screen draws in the sidebar", |world| {
        text_input(world, "escapes.field").is_some()
    });
    world.gesture(|app| app.click(Target::key("escapes.field")));
    world.gesture(|app| app.type_text("hi"));

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert_eq!(says(&world, "escapes.said").as_deref(), Some("backed out"));
    assert!(focused_in(&world, "escapes.field"));

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert!(!focused_in(&world, "escapes.field"), "the field lets go");
    assert_eq!(says(&world, "escapes.focus").as_deref(), Some("let go"));
    world.gesture(|app| app.press("enter"));
    assert_eq!(
        says(&world, "escapes.said").as_deref(),
        Some("the screen's keys 1"),
        "the screen's keys have the keyboard"
    );

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert!(world.screen().focused().is_none(), "attn has its keys back");
    world.gesture(|app| app.press("enter"));
    world.settle();
    assert_eq!(
        says(&world, "escapes.said").as_deref(),
        Some("the screen's keys 1"),
        "the screen hears no more keys"
    );
    assert_eq!(
        text_input(&world, "escapes.field")
            .and_then(|field| field.value)
            .as_deref(),
        Some("hi")
    );
}

const ALWAYS_ESCAPE: &str = r#"
local ui = require("@rune/ui")
local heard = 0
return {
	render = function()
		return ui.keys({ key = "always.keys", keys = { { "Escape", "back" } }, onKey = function()
			heard += 1
		end }, { ui.col({}, {
			ui.text(`heard {heard}`, { key = "always.heard" }),
			ui.field({ key = "always.field", label = "Note" }),
		}) })
	end,
}
"#;

fn keyboard_pane(world: &mut World) -> String {
    let state = world
        .automate("state", serde_json::json!({"of": "window"}))
        .unwrap();
    state["keyboard"]["pane"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn a_screen_that_always_names_escape_blocks_neither_the_palette_nor_the_move_to_another_tile() {
    for in_the_field in [true, false] {
        let mut world = in_a_tile_beside_an_agent(module("always", ALWAYS_ESCAPE));
        world.settle_until("the screen draws in its tile", |world| {
            text_input(world, "always.field").is_some()
        });
        let mut shown = one_desktop(vec![session("a1", "working")]);
        let (mut profiles, mut desktops) = (
            shown.profiles.take().unwrap(),
            shown.desktops.take().unwrap(),
        );
        let screen = json!({"module": "always", "screen": "screen"}).to_string();
        let tile = json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
            "tile_params": screen});
        desktops[0].tree_json = row([pane("p0"), tile]).to_string();
        answer_shows(&world.daemon, profiles.remove(0), desktops);
        press(&mut world, Action::TerminalFocusRight);
        world.settle();
        if in_the_field {
            world.gesture(|app| app.click(Target::key("always.field")));
            assert!(focused_in(&world, "always.field"));
        }
        assert_eq!(keyboard_pane(&mut world), "module-tile");

        press(&mut world, Action::UiCommandPalette);
        world.settle();
        assert!(
            world.screen().find(Target::key("palette.dialog")).is_some(),
            "the palette opens, the field focused: {in_the_field}"
        );
        world.gesture(|app| app.press("escape"));
        world.settle();
        assert!(world.screen().find(Target::key("palette.dialog")).is_none());
        assert_eq!(
            says(&world, "always.heard").as_deref(),
            Some("heard 0"),
            "Escape closed attn's palette before the screen heard it"
        );

        press(&mut world, Action::TerminalFocusLeft);
        world.settle();
        assert_eq!(
            keyboard_pane(&mut world),
            "p0",
            "attn's key moved to the agent's tile, the field focused: {in_the_field}"
        );
    }
}

const TWIN: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local open = false
return {
	render = function()
		local children = {
			ui.row({ key = "twin.anchor", w = 20, h = 20 }, { ui.text("...") }),
			ui.field({ key = "twin.field", label = "Reply" }),
		}
		if open then
			table.insert(children, ui.popover({ anchor = "twin.anchor", open = true, label = "Twin menu", onDismiss = function()
				open = false
			end }, { ui.text("menu", { key = "twin.menu" }) }))
		end
		return ui.keys({ key = "twin.keys", keys = { { "Enter", "reply" }, { "Down", "menu" } }, onKey = function(e)
			if e.name == "Enter" then
				attn.focus("twin.field")
			else
				open = true
			end
		end }, { ui.col({ grow = 1, minH = 0 }, children) })
	end,
}
"#;

fn two_tiles(left: &str, right: &str) -> World {
    let mut message = with_notes_sidebar(one_desktop(vec![session("a1", "working")]));
    (message.settings.as_mut().expect("settings")).remove("sidebar.screen");
    let desktop = (message.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let tile = |id: &str, module: &str| {
        let named = serde_json::json!({"module": module, "screen": "screen"});
        serde_json::json!({"type": "tile", "tile_id": id, "tile_kind": "module",
            "tile_params": named.to_string()})
    };
    desktop.tree_json = row([pane("p0"), tile("left", left), tile("right", right)]).to_string();
    desktop.active_pane_id = "right".into();
    let mut world = World::start_sized(Daemon::scripted().state(message), (1800.0, 1000.0));
    for name in [left, right] {
        world.daemon.emit(module(name, TWIN));
    }
    world.settle();
    world.open_desktop();
    world.settle_until("both tiles draw the screen", |world| {
        field_in(world, "left").is_some() && field_in(world, "right").is_some()
    });
    world
}

fn field_in(world: &World, tile: &str) -> Option<Node> {
    let drawn = world
        .screen()
        .descendants(Target::key(format!("tile.{tile}.script")));
    drawn.into_iter().find(|node| node.role == "text-input")
}

fn replying_in(world: &World, tile: &str) -> bool {
    field_in(world, tile).is_some_and(|field| field.is("focused"))
}

fn menus(world: &World) -> Vec<Node> {
    world.screen().all(Target::key("twin.menu"))
}

fn span_of(world: &World, key: &str) -> (f32, f32) {
    let [x, _, w, _] =
        (world.screen().bounds(Target::key(key))).unwrap_or_else(|| panic!("{key} is drawn"));
    (x, x + w)
}

#[test]
fn a_part_s_key_reaches_only_its_own_drawing_whether_one_screen_shows_twice_or_two_modules_key_alike()
 {
    for (left, right) in [("twin", "twin"), ("twin", "other")] {
        let mut world = two_tiles(left, right);
        world.gesture(|app| app.press("enter"));
        world.settle_until("attn.focus hands the keyboard to a field", |world| {
            replying_in(world, "right") || replying_in(world, "left")
        });
        assert!(
            replying_in(&world, "right") && !replying_in(&world, "left"),
            "the caller's own field takes it, not the other drawing's: {left} and {right}"
        );

        world.gesture(|app| app.press("escape"));
        world.gesture(|app| app.press("down"));
        world.settle_until("the popover opens", |world| !menus(world).is_empty());
        let menus = menus(&world);
        assert_eq!(menus.len(), 1, "one drawing opened one popover");
        let (at, _) = span_of(&world, "twin.menu");
        let [x, _, w, _] = (world.runtime().presented("tile.right.script"))
            .expect("the right tile")
            .0;
        let (start, end) = (x, x + w);
        assert!(
            (start..end).contains(&at),
            "the popover opens beside the caller's own anchor, in the tile from {start} to {end}: it is at {at}"
        );
    }
}

const TWIN_ICON: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local open = false
return {
	render = function()
		local children = {
			ui.button("Alerts", { key = "twin.icon", icon = "bell", onPress = function() end }),
		}
		if open then
			table.insert(children, ui.popover({ anchor = "twin.icon", open = true, label = "Icon menu", onDismiss = function()
				open = false
			end }, { ui.text("icon menu", { key = "twin.icon.menu" }) }))
		end
		return ui.keys({ key = "twin.icon.keys", keys = { { "Enter", "focus" }, { "Down", "menu" } }, onKey = function(e)
			if e.name == "Enter" then
				attn.focus("twin.icon")
			else
				open = true
			end
		end }, { ui.col({ grow = 1, minH = 0 }, children) })
	end,
}
"#;

fn icon_button_in(world: &World, tile: &str) -> Option<Node> {
    let drawn = world
        .screen()
        .descendants(Target::key(format!("tile.{tile}.script")));
    drawn.into_iter().find(|node| node.role == "button")
}

#[test]
fn an_icon_button_s_key_reaches_only_its_own_drawing_for_focus_and_popover_anchors() {
    let mut message = with_notes_sidebar(one_desktop(vec![session("a1", "working")]));
    (message.settings.as_mut().expect("settings")).remove("sidebar.screen");
    let desktop = (message.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    let tile = |id: &str| {
        let named = serde_json::json!({"module": "twin-icon", "screen": "screen"});
        serde_json::json!({"type": "tile", "tile_id": id, "tile_kind": "module",
            "tile_params": named.to_string()})
    };
    desktop.tree_json = row([pane("p0"), tile("left"), tile("right")]).to_string();
    desktop.active_pane_id = "right".into();
    let mut world = World::start_sized(Daemon::scripted().state(message), (1800.0, 1000.0));
    world.daemon.emit(module("twin-icon", TWIN_ICON));
    world.settle();
    world.open_desktop();
    world.settle_until("both tiles draw the icon button", |world| {
        icon_button_in(world, "left").is_some() && icon_button_in(world, "right").is_some()
    });

    world.gesture(|app| app.press("enter"));
    world.settle();
    assert!(
        icon_button_in(&world, "right").is_some_and(|b| b.is("focused"))
            && !icon_button_in(&world, "left").is_some_and(|b| b.is("focused")),
        "attn.focus reaches only the caller's own icon button"
    );

    world.gesture(|app| app.press("down"));
    world.settle_until("the popover opens", |world| {
        world.screen().find(Target::key("twin.icon.menu")).is_some()
    });
    let (at, _) = span_of(&world, "twin.icon.menu");
    let [x, _, w, _] = (world.runtime().presented("tile.right.script"))
        .expect("the right tile")
        .0;
    let (start, end) = (x, x + w);
    assert!(
        (start..end).contains(&at),
        "the popover opens beside the caller's own icon button, in the tile from {start} to {end}: it is at {at}"
    );
}

const WHEN_EMPTY_IN_KEYS: &str = r#"
local ui = require("@rune/ui")
local said = "nothing"
return {
	render = function()
		return ui.keys({ key = "whenempty.keys", keys = { { "Escape", "outer" } }, onKey = function()
			said = "outer"
		end }, { ui.col({ grow = 1, minH = 0 }, {
			ui.text(said, { key = "whenempty.said" }),
			ui.field({ key = "whenempty.field", label = "Note",
				keys = { { "Escape", "field" } },
				whenEmpty = { "Escape" },
				onKey = function() said = "field" end }),
		}) })
	end,
}
"#;

#[test]
fn escape_skips_a_non_empty_field_whose_escape_is_when_empty_and_runs_it_when_empty() {
    let mut world = in_a_tile_beside_an_agent(module("whenempty", WHEN_EMPTY_IN_KEYS));
    world.settle_until("the screen draws in its tile", |world| {
        text_input(world, "whenempty.field").is_some()
    });
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    world.gesture(|app| app.click(Target::key("whenempty.field")));
    world.gesture(|app| app.type_text("hi"));

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert_eq!(
        says(&world, "whenempty.said").as_deref(),
        Some("outer"),
        "while the field holds text, Escape reaches the enclosing ui.keys"
    );
    assert!(
        focused_in(&world, "whenempty.field"),
        "the field keeps the keyboard when enclosing ui.keys handles Escape"
    );

    world.gesture(|app| app.press("backspace"));
    world.gesture(|app| app.press("backspace"));
    world.gesture(|app| app.press("escape"));
    world.settle();
    assert_eq!(
        says(&world, "whenempty.said").as_deref(),
        Some("field"),
        "once the field is empty, its own Escape handler runs"
    );
}

const WHEN_EMPTY_ALONE: &str = r#"
local ui = require("@rune/ui")
local said = "nothing"
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.text(said, { key = "alone.said" }),
			ui.field({ key = "alone.field", label = "Note",
				keys = { { "Escape", "field" } },
				whenEmpty = { "Escape" },
				onKey = function() said = "field" end }),
		})
	end,
}
"#;

const NO_ON_KEY_ALONE: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.field({ key = "alone.field", label = "Note",
				keys = { { "Escape", "field" } } }),
		})
	end,
}
"#;

#[test]
fn escape_lets_go_of_a_field_that_will_not_handle_escape_and_then_leaves_the_tile() {
    for (name, source, text) in [
        ("whenempty-alone", WHEN_EMPTY_ALONE, "hi"),
        ("no-onkey-alone", NO_ON_KEY_ALONE, ""),
    ] {
        let mut world = in_a_tile_beside_an_agent(module(name, source));
        world.settle_until("the screen draws in its tile", |world| {
            text_input(world, "alone.field").is_some()
        });
        press(&mut world, Action::TerminalFocusRight);
        world.settle();
        world.gesture(|app| app.click(Target::key("alone.field")));
        if !text.is_empty() {
            world.gesture(|app| app.type_text(text));
        }
        assert!(focused_in(&world, "alone.field"), "{name}: field focused");

        world.gesture(|app| app.press("escape"));
        world.settle();
        assert!(
            !focused_in(&world, "alone.field"),
            "{name}: first Escape lets go of the field without re-focusing it"
        );

        world.gesture(|app| app.press("escape"));
        world.settle();
        world.gesture(|app| app.press("enter"));
        world.settle();
        assert!(
            focused_in(&world, "alone.field"),
            "{name}: second Escape left the tile so Enter goes back in and focuses the field"
        );
    }
}

const A_ROW_AND_A_FIELD: &str = r#"
local ui = require("@rune/ui")
local menu = false
return {
	render = function()
		local children = {
			ui.agentRow({ key = "mine.row", id = "a1", name = "Ash", harness = "claude", state = "working",
				chain = { label = "Chain", mark = { icon = "role-chain" } } }),
			ui.field({ key = "mine.field", label = "Note", keys = { { "Down", "menu" } }, onKey = function()
				menu = true
			end }),
		}
		if menu then
			table.insert(children, ui.popover({ anchor = "mine.field", open = true, label = "Menu", onDismiss = function()
				menu = false
			end }, { ui.text("Menu", { key = "mine.menu" }) }))
		end
		return ui.col({ grow = 1, minH = 0 }, children)
	end,
}
"#;

#[test]
fn a_hovered_card_goes_at_escape_before_the_field_lets_go_and_as_the_screen_opens_its_menu() {
    let delegate = Session {
        dispatcher_session_id: Some(attn_protocol::SessionID::new("a1")),
        ..session("a2", "working")
    };
    let mut state = one_desktop(vec![session("a1", "working"), delegate]);
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("sidebar.screen".into(), "mine/screen".into());
    settings.insert("queue_mode_enabled".into(), "true".into());
    let mut world = World::start(Daemon::scripted().state(state));
    world
        .daemon
        .emit(placed("mine", A_ROW_AND_A_FIELD, "sidebar"));
    world.settle_until("the screen draws in the sidebar", |world| {
        text_input(world, "mine.field").is_some()
    });
    let card = |world: &World| {
        world
            .screen()
            .find(Target::key("mine.row.chain.popover"))
            .is_some()
    };
    let hover = |world: &mut World| {
        let [x, y, _, h] = (world.screen().bounds(Target::key("mine.row"))).expect("the row");
        world.gesture(|app| app.move_to((x + 60.0, y + h / 2.0)));
        world.advance(std::time::Duration::from_secs(1));
        assert!(card(world), "the hover opens the card");
    };
    world.gesture(|app| app.click(Target::key("mine.field")));
    hover(&mut world);

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert!(!card(&world), "Escape closes the card first");
    assert!(
        focused_in(&world, "mine.field"),
        "the field keeps the keyboard"
    );

    world.gesture(|app| app.move_to((900.0, 700.0)));
    hover(&mut world);
    world.gesture(|app| app.press("down"));
    world.settle();
    assert!(world.screen().find(Target::key("mine.menu")).is_some());
    assert!(!card(&world), "the card goes under the screen's menu");
}

const CONTROLS_IN_ROWS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn = require("@attn/attn")
local said, outer = "", ""
local agents = store.of("attn").list("sessions", {
	order = function(s) return { "all", s.id } end,
	row = function(s)
		return ui.row({ w = "full", h = 40 }, {
			ui.field({ key = "rows.field", label = "Note", keys = { { "Escape", "Revert" }, { "Down", "Keys" } }, onKey = function(e)
				if e.name == "Down" then attn.focus("rows.keys") else said ..= "[field]" end
			end }),
			ui.keys({ key = "rows.keys", keys = { { "Escape", "Back" } }, onKey = function() said ..= "[row]" end,
				onText = function(e) said ..= e.text end }, { ui.text(s.id, {}) }),
		})
	end,
})
return {
	render = function()
		return ui.keys({ key = "rows.outer", keys = { { "Escape", "Close" } }, onKey = function() outer ..= "[outer]" end,
			onText = function(e) outer ..= e.text end }, {
			ui.col({ grow = 1, minH = 0 }, {
				ui.text("row: " .. said, { key = "rows.said" }),
				ui.text("outer: " .. outer, { key = "rows.outer-said" }),
				ui.list({ key = "rows.list", from = agents, rowHeight = 40 }),
			}),
		})
	end,
}
"#;

#[test]
fn a_rows_field_and_keys_hear_escape_and_text_before_the_keys_around_the_list_after_a_redraw() {
    let mut world = in_a_tile_beside_an_agent(module("rows", CONTROLS_IN_ROWS));
    world.settle_until("the row draws its field", |world| {
        text_input(world, "rows.field").is_some()
    });
    press(&mut world, Action::TerminalFocusRight);
    world.gesture(|app| app.type_text("a"));
    world.settle();
    assert_eq!(
        says(&world, "rows.outer-said").as_deref(),
        Some("outer: a"),
        "the row's keys hear nothing while the keyboard is outside them"
    );

    world.gesture(|app| app.click(Target::key("rows.field")));
    world.gesture(|app| app.type_text("hi"));
    world.gesture(|app| app.press("escape"));
    world.gesture(|app| app.press("escape"));
    world.settle();
    let row = |world: &World| says(world, "rows.said");
    assert_eq!(row(&world).as_deref(), Some("row: [field][field]"));
    assert!(focused_in(&world, "rows.field"));
    let field = text_input(&world, "rows.field").and_then(|field| field.value);
    assert_eq!(field.as_deref(), Some("hi"));

    world.gesture(|app| app.press("down"));
    world.gesture(|app| app.type_text("b"));
    world.clipboard.set_text("cd");
    world.gesture(|app| app.press("mod+v"));
    world.gesture(|app| app.press("escape"));
    world.settle();
    assert_eq!(row(&world).as_deref(), Some("row: [field][field]bcd[row]"));
    assert_eq!(says(&world, "rows.outer-said").as_deref(), Some("outer: a"));
    world.settle();
    assert!(world.runtime_is_at_rest());
}
