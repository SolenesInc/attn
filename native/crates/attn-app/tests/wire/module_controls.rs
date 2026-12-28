use attn_app::Action;
use attn_testkit::{Target, World};

use super::browser::press;
use super::module_escape::module;
use super::module_screens::{in_a_tile_beside_an_agent, says};

const PLAYER: &str = r#"
local ui = require("@rune/ui")
local heard, presses = "", 0
local KEYS = { { "Space", "play" }, { { "Left", "Right" }, "5 s" }, { { ",", "." }, "frame" }, { "x" }, { "z", "" }, { "f", "full screen" } }
local function pressed()
	presses += 1
end
return {
	render = function()
		return ui.keys({ key = "player.keys", keys = KEYS, onKey = function(e) heard ..= `<{e.name}>` end }, {
			ui.col({}, {
				ui.text(`{presses} presses, heard {heard}`, { key = "player.heard" }),
				ui.row({}, {
					ui.button({ key = "player.off", icon = "play", label = "Off", size = "large", disabled = true, onPress = pressed }),
					ui.button({ key = "player.on", icon = "play", label = "On", size = "large", onPress = pressed }),
					ui.spinner({ key = "player.waiting" }),
				}),
				ui.col({ w = 600 }, { ui.keyHints({ key = "player.wide", keys = KEYS }) }),
				ui.col({ w = 180 }, { ui.keyHints({ key = "player.narrow", keys = KEYS }) }),
			}),
		})
	end,
}
"#;

fn player() -> World {
    let mut world = in_a_tile_beside_an_agent(module("player", PLAYER));
    world.settle_until("the screen draws in its tile", |world| {
        says(world, "player.heard").is_some()
    });
    world
}

/// The hints on the line keyed `key`, each with whether all of it shows. A hint that shows in part
/// fails the test.
fn hints(world: &World, key: &str) -> Vec<(String, bool)> {
    let elements = world.runtime().elements();
    let line = (elements.iter())
        .find(|e| e.key.as_deref().is_some_and(|drawn| drawn.ends_with(key)))
        .unwrap_or_else(|| panic!("{key} is drawn"));
    let [left, top, width, height] = line.rect;
    (elements.iter())
        .filter(|e| e.parent.is_some_and(|p| elements[p].path == line.path))
        .map(|hint| {
            let [x, y, w, h] = hint.rect;
            let shows = x >= left && x + w <= left + width && y + h <= top + height;
            assert!(
                shows || y >= top + height,
                "{:?} shows in part: {:?} in {:?}",
                hint.label,
                hint.rect,
                line.rect
            );
            (hint.label.clone().unwrap_or_default(), shows)
        })
        .collect()
}

#[test]
fn a_module_s_key_hints_say_what_its_keys_do_and_leave_out_whole_those_that_do_not_fit() {
    let world = player();
    let said = ["space play", "← → 5 s", ", . frame", "f full screen"];
    let shown = |shows: [bool; 4]| -> Vec<(String, bool)> {
        (said.iter().map(|hint| (*hint).to_owned()).zip(shows)).collect()
    };
    assert_eq!(hints(&world, "player.wide"), shown([true; 4]));
    assert_eq!(
        hints(&world, "player.narrow"),
        shown([true, true, false, false])
    );
}

#[test]
fn an_entry_of_a_module_s_keys_that_names_two_keys_binds_both() {
    let mut world = player();
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    for key in ["left", "right", "x", "f"] {
        world.gesture(|app| app.press(key));
    }
    world.settle();
    assert_eq!(
        says(&world, "player.heard").as_deref(),
        Some("0 presses, heard <Left><Right><x><f>")
    );
}

#[test]
fn a_disabled_icon_button_of_a_module_takes_no_press() {
    let mut world = player();
    for button in ["player.off", "player.on"] {
        world.gesture(|app| app.click(Target::key(button)));
        world.settle();
    }
    assert_eq!(
        says(&world, "player.heard").as_deref(),
        Some("1 presses, heard ")
    );
    assert!(world.screen().get(Target::key("player.off")).is("disabled"));
}

#[test]
fn a_module_s_spinner_is_read_as_work_that_goes_on() {
    let world = player();
    let spinner = world.screen().get(Target::key("player.waiting"));
    assert_eq!(spinner.role, "progress-indicator");
    let [_, _, width, height] = (world.screen())
        .bounds(Target::key("player.waiting"))
        .expect("the spinner stands somewhere");
    assert_eq!((width, height), (14.0, 14.0));
}

#[test]
fn a_module_s_busy_dots_say_their_label_and_stand_still_under_reduced_motion() {
    let mut world = in_a_tile_beside_an_agent(module(
        "worker",
        r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.row({}, {
			ui.busyDots({ key = "dots", label = "Busy" }),
			ui.busyDots({ key = "silent", size = "large" }),
			ui.text("Drafting the letter", { key = "title" }),
		})
	end,
}
"#,
    ));
    world.settle_until("the screen draws in its tile", |world| {
        says(world, "title").is_some()
    });
    let dots = world.screen().get(Target::key("dots"));
    assert_eq!(dots.role, "image");
    assert_eq!(dots.name.as_deref(), Some("Busy"));
    assert!(world.screen().find(Target::key("silent")).is_none());
    assert!(!world.runtime_is_at_rest(), "the dots hop");
    world.reduce_motion();
    world.settle();
    assert!(world.runtime_is_at_rest(), "the dots stand still");
}

/// The light around a picture 36 points wide, where the last frame shows it: how far it reaches
/// and how far it may.
fn glows(world: &World) -> Vec<([f32; 4], [f32; 4])> {
    let scale = world.runtime().env.scale;
    (attn_testkit::drawn(world.runtime()).iter())
        .filter(|drawn| drawn.params[2] > 0.0)
        .map(|drawn| {
            (
                drawn.rect.map(|px| px / scale),
                drawn.clip.map(|px| px / scale),
            )
        })
        .filter(|([_, _, wide, high], _)| wide == high && (37.0..60.0).contains(wide))
        .collect()
}

#[test]
fn a_bot_s_picture_glows_only_while_something_runs_for_it_and_holds_the_glow_still_under_reduced_motion()
 {
    let picture = |props: &str| {
        let mut world = in_a_tile_beside_an_agent(module(
            "picture",
            &format!(
                r#"
local ui = require("@rune/ui")
return {{
	render = function()
		return ui.col({{ gap = 40, align = "center" }}, {{
			ui.text("Above"),
			ui.monogram({{ key = "picture", name = "Iris", size = "regular"{props} }}),
			ui.text("Iris", {{ key = "title" }}),
		}})
	end,
}}
"#
            ),
        ));
        world.settle_until("the screen draws in its tile", |world| {
            says(world, "title").is_some()
        });
        world
    };
    let calm = picture("");
    assert!(glows(&calm).is_empty());
    assert!(calm.runtime_is_at_rest(), "a picture with no sign rests");

    let mut world = picture(", glow = true");
    assert!(!world.runtime_is_at_rest(), "the glow breathes");
    world.reduce_motion();
    world.settle();
    assert!(world.runtime_is_at_rest(), "the glow stands still");
    let [([x, y, wide, high], [left, top, right, bottom])] = glows(&world)[..] else {
        panic!("one glow, got {:?}", glows(&world));
    };
    assert!(
        left <= x && top <= y && right >= x + wide && bottom >= y + high,
        "the light around the picture is not cut off"
    );
}
