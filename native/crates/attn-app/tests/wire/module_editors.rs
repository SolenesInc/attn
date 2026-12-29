use attn_app::Action;
use attn_testkit::{Node, Target, World};

use super::browser::press;
use super::module_escape::module;
use super::module_screens::{in_a_tile_beside_an_agent, says};

const WRITES: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local sent = "nothing"
local changes = 0
return {
	render = function()
		return ui.keys({ key = "editors.keys", keys = { { "f", "Fill" } }, onKey = function()
			attn.setText("editors.steps", "Put **here**")
			attn.focus("editors.steps")
		end }, { ui.col({ grow = 1, minH = 0, scrollY = true, gap = 12 }, {
			ui.text(`holds [{attn.text("editors.steps")}]`, { key = "editors.holds" }),
			ui.text(`{changes} changes, sent [{sent}]`, { key = "editors.said" }),
			ui.editor({ key = "editors.steps", label = "Steps",
				onChange = function() changes += 1 end,
				onSubmit = function(e) sent = e.text end }),
			ui.editor({ key = "editors.read", readOnly = true, text = "Only **read**" }),
			ui.editor({ key = "editors.script", label = "Script", language = "py" }),
		}) })
	end,
}
"##;

fn editor(world: &World, key: &str, label: &str) -> Node {
    (world.screen().descendants(Target::key(key)).into_iter())
        .find(|node| node.name.as_deref() == Some(label))
        .expect("the part draws an editor")
}

fn writes_in(world: &World) -> [bool; 2] {
    [("editors.steps", "Steps"), ("editors.script", "Script")]
        .map(|(key, label)| editor(world, key, label).is("focused"))
}

fn draws(world: &World, key: &str, words: &str) -> bool {
    (world.screen().descendants(Target::key(key)).iter())
        .any(|node| node.role == "label" && node.name.as_deref() == Some(words))
}

fn writing() -> World {
    let mut world = in_a_tile_beside_an_agent(module("editors", WRITES));
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    world
}

#[test]
fn markdown_typed_in_a_modules_editor_is_formatted_read_and_sent_and_outlives_a_reload() {
    let mut world = writing();
    let [x, y, w, h] = (world.screen().bounds(Target::key("editors.steps"))).unwrap();
    world.gesture(|app| app.click_at((x + w / 2.0, y + h - 8.0)));
    world.gesture(|app| app.type_text("Run **it**"));
    world.gesture(|app| app.press("enter"));
    world.gesture(|app| app.type_text("twice"));
    world.settle();

    let text = "Run **it**\ntwice";
    let holds = format!("holds [{text}]");
    assert_eq!(says(&world, "editors.holds"), Some(holds.clone()));
    assert!(draws(&world, "editors.steps", "Run it"));
    assert_eq!(
        says(&world, "editors.said").as_deref(),
        Some("16 changes, sent [nothing]"),
    );

    world.gesture(|app| app.press("mod+enter"));
    let sent = format!("16 changes, sent [{text}]");
    assert_eq!(says(&world, "editors.said"), Some(sent));
    assert_eq!(
        editor(&world, "editors.steps", "Steps").value.as_deref(),
        Some(text)
    );

    let reloaded = WRITES.replace("changes, sent", "changes since, sent");
    world.daemon.emit(module("editors", &reloaded));
    world.settle_until("the module draws again from its new source", |world| {
        says(world, "editors.said").as_deref() == Some("0 changes since, sent [nothing]")
    });
    assert_eq!(says(&world, "editors.holds"), Some(holds));
    world.gesture(|app| app.press("mod+z"));
    world.settle();
    assert_eq!(
        says(&world, "editors.holds").as_deref(),
        Some("holds [Run **it**\n]"),
        "the reload keeps what the person can undo"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_module_fills_and_focuses_its_editor_and_tab_and_escape_leave_it() {
    let mut world = writing();
    assert_eq!(writes_in(&world), [false, false]);
    world.gesture(|app| app.press("f"));
    world.settle();
    assert_eq!(writes_in(&world), [true, false]);
    assert_eq!(
        says(&world, "editors.holds").as_deref(),
        Some("holds [Put **here**]")
    );
    assert_eq!(
        says(&world, "editors.said").as_deref(),
        Some("0 changes, sent [nothing]"),
        "only the person's changes run onChange"
    );

    world.gesture(|app| app.type_text("f"));
    world.settle();
    assert_eq!(
        says(&world, "editors.holds").as_deref(),
        Some("holds [fPut **here**]"),
        "typing keeps what the script put there, and the screen's own key does not hear it"
    );

    world.gesture(|app| app.press("tab"));
    world.settle();
    assert_eq!(
        writes_in(&world),
        [false, true],
        "past the part that is read only"
    );
    world.gesture(|app| app.press("shift+tab"));
    world.settle();
    assert_eq!(writes_in(&world), [true, false]);

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert_eq!(writes_in(&world), [false, false]);
    world.gesture(|app| app.press("f"));
    world.settle();
    assert_eq!(
        says(&world, "editors.holds").as_deref(),
        Some("holds [Put **here**]"),
        "the screen's keys have the keyboard again"
    );
    assert!(world.runtime_is_at_rest());
}

const SAVES: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local editing = true
return {
	render = function()
		return ui.keys({ key = "saves.keys", keys = { { "e", "Edit" } }, onKey = function() editing = true end }, {
			ui.col({ grow = 1, minH = 0, scrollY = true }, {
				if editing
					then ui.editor({ key = "saves.steps", label = "Steps", onSubmit = function() editing = false end })
					else ui.editor({ key = "saves.read", readOnly = true, text = attn.text("saves.steps") }),
			}),
		})
	end,
}
"##;

#[test]
fn an_editor_that_left_the_screen_with_the_keyboard_comes_back_without_a_caret() {
    let mut world = in_a_tile_beside_an_agent(module("saves", SAVES));
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    let has_caret = |world: &World| {
        (world
            .screen()
            .descendants(Target::key("saves.steps"))
            .iter())
        .any(|node| (node.key.as_deref()).is_some_and(|key| key.ends_with(".caret")))
    };
    world.gesture(|app| app.press("tab"));
    world.gesture(|app| app.type_text("Run **it**"));
    world.settle();
    assert!(has_caret(&world));

    world.gesture(|app| app.press("mod+enter"));
    world.settle();
    assert!(draws(&world, "saves.read", "Run it"));

    press(&mut world, Action::TerminalFocusRight);
    world.gesture(|app| app.press("e"));
    world.settle();
    assert!(!has_caret(&world), "the screen's keys have the keyboard");
    assert_eq!(
        editor(&world, "saves.steps", "Steps").value.as_deref(),
        Some("Run **it**")
    );
}

const COLOURS: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local code = "def main():\n    return 3"
for _, language in { "py", "python", "unheard-of" } do
	attn.setText(language, code)
end
return {
	render = function()
		return ui.col({ grow = 1, minH = 0, scrollY = true, gap = 12 }, {
			ui.editor({ key = "py", label = "Code", language = "py" }),
			ui.editor({ key = "python", label = "Code", language = "python" }),
			ui.editor({ key = "unheard-of", label = "Code", language = "unheard-of" }),
		})
	end,
}
"##;

#[test]
fn a_modules_editor_colours_code_by_the_name_or_the_extension_of_its_language() {
    let mut world = in_a_tile_beside_an_agent(module("colours", COLOURS));
    world.settle();
    let [py, python, unheard_of] =
        ["py", "python", "unheard-of"].map(|key| world.pixels_when(key, |_| true).rgba().to_vec());
    assert!(py == python, "the extension and the name colour alike");
    assert!(py != unheard_of, "a language attn does not know is plain");
}
