//! Controls drawn in the rows and heads of a `ui.list`, which stay drawn while the screen around them
//! is drawn again.

#[allow(dead_code)]
mod world;

use attn_tile::store::{Change, path};
use attn_tile::{Data, Escape, Keep, Kept, part_key};
use rune::{Key, KeyEvent, Mods};
use world::Window;

const SCREEN: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local heard, built = "", 0

local function hears(name)
	return function() heard ..= " " .. name end
end
local function field(name)
	return ui.field({ key = name, label = name, keys = { { "Escape", "Revert" } }, onKey = hears(name) })
end
local function close(name)
	return function()
		heard ..= " close-" .. name
		store.put("open", "")
	end
end
local function controls(name, read)
	local open = read("open") or ""
	return ui.row({ key = "body-" .. name, w = "full", h = 40 }, {
		ui.box({ key = "anchor-" .. name, w = 20, h = 20 }, {}),
		field("field-" .. name),
		ui.keys({ key = "keys-" .. name, keys = { { "x", "Mark" }, { "Escape", "Unmark" } }, onKey = hears("keys-" .. name) }, {
			ui.text("mark " .. name, {}),
		}),
		ui.menu({
			key = "menu-" .. name, anchor = "anchor-" .. name, open = open == "menu " .. name, label = "menu of " .. name,
			items = { { key = "one", label = "pick " .. name } },
			onPick = hears("pick-" .. name), onDismiss = close("menu-" .. name),
		}),
		ui.popover({ anchor = "anchor-" .. name, open = open == "popover " .. name, onDismiss = close("popover-" .. name) }, {
			ui.text("popover of " .. name, {}),
		}),
	})
end

local items = store.list("items", {
	order = function(it) return { it.section, it.rank, it.id } end,
	head = function(section) return controls(section, store.read.value) end,
	row = function(it, read)
		built += 1
		if it.bare then
			return ui.keys({ key = "keys-" .. it.id, keys = { "Escape" }, onKey = hears("keys-" .. it.id) }, { ui.text(it.id, {}) })
		end
		return controls(it.id, read.value)
	end,
})

return {
	render = function()
		return ui.keys({ key = "outer", keys = { { "Escape", "Close" }, { "x", "Outer" } }, onKey = hears("outer") }, {
			ui.col({ grow = 1, minH = 0, w = "full" }, {
				ui.text("marker " .. (store.read.value("marker") or "none"), {}),
				ui.text("heard" .. heard, {}),
				ui.text("built " .. built, {}),
				field("above"),
				ui.list({ key = "entries", from = items, rowHeight = 40 }),
				ui.popover({ anchor = "entries/b", open = store.read.value("open") == "outside" }, { ui.text("from outside", {}) }),
			}),
		})
	end,
}
"#;

fn item(id: &str, section: &str, rank: i64, bare: bool) -> Change {
    let fields = [
        ("id", Data::from(id)),
        ("section", Data::from(section)),
        ("rank", Data::Integer(rank)),
        ("bare", Data::Bool(bare)),
    ];
    Change::put(
        vec!["s".into(), "items".into(), id.into()],
        Data::Map(fields.map(|(name, value)| (name.to_owned(), value)).into()),
    )
}

fn window(items: Vec<Change>) -> Window {
    let mut window = Window::screens(&[("s", SCREEN)], (600.0, 400.0), |world| {
        world
            .scripts
            .keep_fields(|world| world.scripts.fields_mut());
        let names = Kept::from([("s".to_owned(), [("open".to_owned(), Keep::Window)].into())]);
        let _ = world.scripts.keep("p", names, |_, _| None);
        world.scripts.apply(items);
    });
    window.frames(2);
    window.frames_until_placed();
    window.frames(2);
    window
}

fn three() -> Window {
    window(vec![
        item("a", "one", 1, false),
        item("b", "one", 2, false),
        item("c", "one", 3, true),
    ])
}

fn apply(window: &mut Window, changes: Vec<Change>) {
    window.update(|world| world.scripts.apply(changes));
    window.frames(1);
    window.frames_until_placed();
    window.frames(2);
}

fn set(window: &mut Window, name: &str, value: &str) {
    apply(
        window,
        vec![Change::put(path(&["s", name]), Data::from(value))],
    );
}

/// How many elements draw `text`, under an open menu too.
fn drawn(window: &Window, text: &str) -> usize {
    let elements = window.rt.elements();
    let of = elements.iter().filter(|e| e.text.as_deref() == Some(text));
    of.count()
}

fn shows(window: &Window, text: &str) -> bool {
    drawn(window, text) == 1
}

fn heard(window: &Window) -> String {
    (window.rt.elements().into_iter())
        .find_map(|e| Some(e.text?.strip_prefix("heard")?.trim().to_owned()))
        .expect("the screen says what it heard")
}

fn click(window: &mut Window, key: &str) {
    let (x, y) = (window.rt.find(key)).unwrap_or_else(|| panic!("{key} is drawn"));
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(2);
}

fn press(window: &mut Window, key: Key) {
    window.rt.key(KeyEvent {
        key,
        mods: Mods::default(),
    });
    window.frames(2);
}

fn text_in(window: &Window, field: &str) -> String {
    let key = format!("{}.input", part_key("s", field));
    fn value(node: &serde_json::Value, key: &str) -> Option<String> {
        if node["key"] == key {
            return node["value"].as_str().map(str::to_owned);
        }
        (node["children"].as_array()?.iter()).find_map(|child| value(child, key))
    }
    value(&window.tree(), &key).unwrap_or_else(|| panic!("{field} is drawn"))
}

/// Where the app would send Escape, as `attn-app` asks before the element with the keyboard does.
fn escape_goes_to(window: &mut Window) -> &'static str {
    let mut to = "";
    window.update_tx(|world, tx| {
        to = match world.scripts.escape(&"s".to_owned(), tx) {
            Escape::Field => "field",
            Escape::Keys(_) => "keys",
            Escape::LetGo(_) => "let go",
            Escape::Leave => "leave",
            Escape::Disarmed => "disarmed",
        }
    });
    to
}

fn layers(window: &Window) -> usize {
    window.world().scripts.popovers(&"s".to_owned()).len()
}

#[test]
fn a_field_in_a_row_or_a_head_shows_what_is_typed_and_hears_escape_first_after_a_redraw() {
    let mut window = three();
    for name in ["above", "field-a", "field-one"] {
        click(&mut window, &format!("{}.input", part_key("s", name)));
        for letter in ["n", "o"] {
            press(&mut window, Key::Text(letter.into()));
        }
        assert_eq!(text_in(&window, name), "no", "{name} shows each letter");
        set(&mut window, "marker", name);
        press(&mut window, Key::Text("w".into()));
        assert_eq!(text_in(&window, name), "now", "{name} keeps the keyboard");
        assert_eq!(escape_goes_to(&mut window), "field", "{name}");
        press(&mut window, Key::Escape);
        assert!(heard(&window).ends_with(name), "{name}: {}", heard(&window));
    }
    assert_eq!(heard(&window), "above field-a field-one", "each heard once");
}

#[test]
fn keys_in_a_row_or_a_head_run_once_before_the_ones_around_the_list_after_a_redraw() {
    let mut window = three();
    for name in ["keys-b", "keys-one"] {
        window.update_tx(|_, tx| tx.focus(part_key("s", name), true));
        window.frames(2);
        set(&mut window, "marker", name);
        press(&mut window, Key::Text("x".into()));
        assert!(heard(&window).ends_with(name), "{}", heard(&window));
        assert_eq!(escape_goes_to(&mut window), "keys", "{name}");
    }
    assert_eq!(heard(&window), "keys-b keys-one");
}

#[test]
fn keys_that_are_a_whole_row_hear_escape_under_the_key_the_list_draws_the_row_as() {
    let mut window = three();
    window.update_tx(|_, tx| tx.focus(part_key("s", "entries/c"), true));
    window.frames(2);
    set(&mut window, "marker", "moved");
    window.update_tx(|world, tx| {
        let Escape::Keys(keys) = world.scripts.escape(&"s".to_owned(), tx) else {
            panic!("the row's keys bind Escape");
        };
        let ev = KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        };
        keys.press(world, &ev, tx);
    });
    window.frames(2);
    assert_eq!(heard(&window), "keys-c");
}

#[test]
fn a_menu_and_a_popover_of_a_row_or_a_head_open_stay_through_a_redraw_and_close() {
    for name in ["a", "one"] {
        for kind in ["menu", "popover"] {
            let mut window = three();
            let shown = match kind {
                "menu" => format!("pick {name}"),
                _ => format!("popover of {name}"),
            };
            assert!(!shows(&window, &shown));
            set(&mut window, "open", &format!("{kind} {name}"));
            assert!(shows(&window, &shown), "{kind} {name} opens");
            set(&mut window, "marker", "moved");
            assert!(shows(&window, "marker moved"));
            assert!(shows(&window, &shown), "{kind} {name} stays");
            assert_eq!(window.world().scripts.with_modals(), ["s"]);
            press(&mut window, Key::Escape);
            window.frames(2);
            assert_eq!(heard(&window), format!("close-{kind}-{name}"));
            assert!(!shows(&window, &shown), "{kind} {name} closes");
            assert_eq!(layers(&window), 0);
            assert!(window.world().scripts.with_modals().is_empty());
            assert!(window.world().scripts.with_popovers().is_empty());
        }
    }
}

#[test]
fn a_menu_opens_in_the_frame_its_row_is_built_in() {
    let mut window = three();
    window.update(|world| {
        let open = Change::put(path(&["s", "open"]), Data::from("menu a"));
        world.scripts.apply(vec![open]);
    });
    window.frames(1);
    assert!(shows(&window, "pick a"));
}

#[test]
fn a_field_in_a_row_keeps_its_caret_while_each_letter_draws_its_row_again() {
    let mut window = three();
    click(&mut window, &format!("{}.input", part_key("s", "field-a")));
    for letter in ["a", "d"] {
        press(&mut window, Key::Text(letter.into()));
    }
    press(&mut window, Key::Left);
    for letter in ["b", "c"] {
        press(&mut window, Key::Text(letter.into()));
    }
    assert_eq!(text_in(&window, "field-a"), "abcd");
}

const CHANGING: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local heard = ""
local items = store.list("items", {
	order = function(it) return { "one", it.id } end,
	row = function(it)
		return ui.keys({ key = "keys-" .. it.id, keys = { { it.binds, "Act" } }, onKey = function() heard ..= " " .. it.does end }, {
			ui.text(it.id, {}),
		})
	end,
})
return {
	render = function()
		return ui.keys({ key = "outer", keys = { { "Escape", "Close" } }, onKey = function() heard ..= " outer" end }, {
			ui.col({ grow = 1, minH = 0 }, {
				ui.text("heard" .. heard, {}),
				ui.list({ key = "entries", from = items, rowHeight = 40 }),
			}),
		})
	end,
}
"#;

fn binding(binds: &str, does: &str) -> Change {
    let fields = [("id", "a"), ("binds", binds), ("does", does)];
    Change::put(
        path(&["s", "items", "a"]),
        Data::Map(
            fields
                .map(|(name, value)| (name.to_owned(), Data::from(value)))
                .into(),
        ),
    )
}

fn escape_in(window: &mut Window) {
    window.update_tx(|world, tx| {
        let Escape::Keys(keys) = world.scripts.escape(&"s".to_owned(), tx) else {
            panic!("some ui.keys bind Escape");
        };
        let ev = KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        };
        keys.press(world, &ev, tx);
    });
    window.frames(2);
}

#[test]
fn a_row_drawn_with_other_keys_answers_those_and_no_longer_the_ones_before() {
    let mut window = Window::screens(&[("s", CHANGING)], (600.0, 400.0), |world| {
        world.scripts.apply(vec![binding("Escape", "first")]);
    });
    window.frames(2);
    window.frames_until_placed();
    window.frames(2);
    window.update_tx(|_, tx| tx.focus(part_key("s", "entries/a"), true));
    window.frames(2);
    escape_in(&mut window);
    apply(&mut window, vec![binding("Escape", "second")]);
    escape_in(&mut window);
    apply(&mut window, vec![binding("x", "third")]);
    escape_in(&mut window);
    press(&mut window, Key::Text("x".into()));
    assert_eq!(heard(&window), "first second outer third");
}

#[test]
fn a_field_with_the_keyboard_scrolled_away_and_back_hears_escape_and_keeps_its_text() {
    let mut window = many(200);
    let field = format!("{}.input", part_key("s", "field-n0001"));
    click(&mut window, &field);
    press(&mut window, Key::Text("n".into()));
    scroll(&mut window, 4000.0);
    assert_eq!(escape_goes_to(&mut window), "keys", "the field is gone");
    scroll(&mut window, 0.0);
    assert_eq!(text_in(&window, "field-n0001"), "n");
    click(&mut window, &field);
    press(&mut window, Key::Text("o".into()));
    assert_eq!(text_in(&window, "field-n0001"), "no");
    assert_eq!(escape_goes_to(&mut window), "field");
}

fn many(n: i64) -> Window {
    window(
        (0..n)
            .map(|i| item(&format!("n{i:04}"), "one", i, false))
            .collect(),
    )
}

fn scroll(window: &mut Window, to: f32) {
    window.update_tx(|_, tx| tx.scroll_to_instant(part_key("s", "entries"), 0.0, to));
    window.frames(3);
}

#[test]
fn a_row_that_leaves_takes_its_controls_with_it() {
    type Leaves = fn(&mut Window);
    let ways: [(&str, Leaves); 4] = [
        ("scrolled out", |window| scroll(window, 4000.0)),
        ("removed", |window| {
            apply(window, vec![Change::remove(path(&["s", "items", "n0001"]))]);
        }),
        ("replaced", |window| {
            apply(window, vec![item("n0001", "one", 1, true)]);
        }),
        ("moved out of view", |window| {
            apply(window, vec![item("n0001", "one", 900, false)]);
        }),
    ];
    for (way, leave) in ways {
        let mut window = many(200);
        set(&mut window, "open", "popover n0001");
        assert_eq!(layers(&window), 1, "{way}");
        leave(&mut window);
        assert_eq!(layers(&window), 0, "{way}");
        assert!(!shows(&window, "popover of n0001"), "{way}");
        assert!(window.world().scripts.with_modals().is_empty(), "{way}");
        press(&mut window, Key::Escape);
        assert!(
            !heard(&window).contains("n0001"),
            "{way}: {}",
            heard(&window)
        );
    }
}

#[test]
fn a_row_scrolled_back_in_has_its_controls_again() {
    let mut window = many(200);
    set(&mut window, "open", "popover n0001");
    for _ in 0..3 {
        scroll(&mut window, 4000.0);
        assert_eq!(layers(&window), 0);
        scroll(&mut window, 0.0);
        assert_eq!(layers(&window), 1);
    }
    set(&mut window, "open", "");
    click(
        &mut window,
        &format!("{}.input", part_key("s", "field-n0001")),
    );
    set(&mut window, "marker", "moved");
    assert_eq!(escape_goes_to(&mut window), "field");
}

#[test]
fn rows_that_change_places_keep_their_own_controls() {
    let mut window = three();
    click(&mut window, &format!("{}.input", part_key("s", "field-a")));
    apply(
        &mut window,
        vec![item("a", "one", 9, false), item("b", "one", 1, false)],
    );
    assert_eq!(escape_goes_to(&mut window), "field");
    press(&mut window, Key::Escape);
    assert_eq!(heard(&window), "field-a");
    set(&mut window, "open", "menu b");
    press(&mut window, Key::Enter);
    assert_eq!(heard(&window), "field-a pick-b");
}

#[test]
fn a_new_version_of_the_screen_draws_the_open_menu_with_its_own_handlers() {
    let mut window = three();
    set(&mut window, "open", "menu a");
    window.update(|world| {
        world.screens[0].2 = world::files(&SCREEN.replace("\"pick-\"", "\"newly-\""));
    });
    window.frames(3);
    window.frames_until_placed();
    window.frames(2);
    assert!(shows(&window, "pick a"));
    press(&mut window, Key::Enter);
    assert_eq!(heard(&window), "newly-a");
}

#[test]
fn a_popover_that_render_hangs_beside_a_row_opens_under_that_row() {
    let mut window = three();
    let top = |window: &Window| {
        let elements = window.rt.elements();
        let shown = elements
            .iter()
            .find(|e| e.text.as_deref() == Some("from outside"));
        shown.expect("the popover is open").rect[1]
    };
    set(&mut window, "open", "outside");
    let (_, row) = window
        .rt
        .find(&part_key("s", "entries/b"))
        .expect("the row");
    let before = top(&window);
    assert!((row..row + 40.0).contains(&before), "{before} beside {row}");
    set(&mut window, "marker", "moved");
    assert_eq!(top(&window), before);
    apply(&mut window, vec![item("b", "one", 0, false)]);
    assert_eq!(top(&window), before - 40.0, "it follows its row");
}

const ONLY_A_POPOVER: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local items = store.list("items", {
	order = function(it) return { "one", it.id } end,
	row = function(it, read)
		return ui.row({ h = 40 }, { ui.keys({ key = "keys", keys = { "x" }, onKey = function() end }, {
			ui.popover({ anchor = "entries/a", open = read.value("open") == "a" }, { ui.text("alone", {}) }),
		}) })
	end,
})
return {
	render = function() return ui.list({ key = "entries", from = items, rowHeight = 40 }) end,
}
"#;

#[test]
fn a_popover_alone_inside_a_rows_keys_opens_and_closes() {
    let mut window = Window::screens(&[("s", ONLY_A_POPOVER)], (600.0, 400.0), |world| {
        let names = [("open".to_owned(), Keep::Window)];
        let names = Kept::from([("s".to_owned(), names.into())]);
        let _ = world.scripts.keep("p", names, |_, _| None);
        world.scripts.apply(vec![item("a", "one", 1, false)]);
    });
    window.frames(2);
    window.frames_until_placed();
    window.frames(2);
    set(&mut window, "open", "a");
    assert!(shows(&window, "alone"));
    set(&mut window, "open", "");
    assert!(!shows(&window, "alone"));
}

/// How many rows the screen built until now, which its render says from before its rows are built.
fn built(window: &mut Window) -> usize {
    set(window, "marker", "count");
    set(window, "marker", "counted");
    (window.rt.elements().into_iter())
        .find_map(|e| e.text?.strip_prefix("built ")?.parse().ok())
        .expect("the screen says how many rows it built")
}

#[test]
fn a_long_list_of_rows_with_controls_builds_the_rows_in_view_and_rests() {
    let mut window = many(5000);
    set(&mut window, "open", "popover n0001");
    let first = built(&mut window);
    assert!(first < 100, "{first} of 5000 rows were built");
    window.frames(30);
    let at_rest = |window: &Window| (window.stats("s").entries, window.world().view_ms.get());
    let before = at_rest(&window);
    window.frames(60);
    assert_eq!(at_rest(&window), before, "nothing runs or draws at rest");
    assert!(!window.rt.animating && window.rt.wake_deadline().is_none());
    set(&mut window, "open", "");
    click(
        &mut window,
        &format!("{}.input", part_key("s", "field-n0002")),
    );
    let before = built(&mut window);
    for marker in ["1", "2", "3"] {
        set(&mut window, "marker", marker);
    }
    assert_eq!(built(&mut window), before, "a redraw builds no row again");
    press(&mut window, Key::Text("n".into()));
    assert_eq!(
        built(&mut window),
        before + 1,
        "a letter builds its row again"
    );
}

const GUIDE: &str = include_str!("../../../../internal/modules/luau.md");

#[test]
fn the_guides_row_with_controls_works_as_printed() {
    let (_, example) = GUIDE
        .split_once("## Controls in a row")
        .expect("the guide has it");
    let (_, example) = example.split_once("```luau\n").expect("an example");
    let (example, _) = example.split_once("```").expect("the example ends");
    let script = format!(
        r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
{example}
return {{
	render = function()
		return ui.col({{ grow = 1, minH = 0 }}, {{
			ui.text("heard" .. (store.read.value("notes", "milk") or ""), {{}}),
			ui.list({{ key = "tasks", from = tasks }}),
		}})
	end,
}}
"#
    );
    let mut window = Window::screens(&[("s", &script)], (600.0, 400.0), |world| {
        world
            .scripts
            .keep_fields(|world| world.scripts.fields_mut());
        let kept = ["tasks", "notes", "open"].map(|name| (name.to_owned(), Keep::Window));
        let names = Kept::from([("s".to_owned(), kept.into())]);
        let _ = world.scripts.keep("p", names, |_, _| None);
        let title = [("title".to_owned(), Data::from("Buy milk"))];
        let task = Change::put(path(&["s", "tasks", "milk"]), Data::Map(title.into()));
        world.scripts.apply(vec![task]);
    });
    window.frames(2);
    window.frames_until_placed();
    window.frames(2);
    click(
        &mut window,
        &format!("{}.input", part_key("s", "note-milk")),
    );
    press(&mut window, Key::Text("m".into()));
    press(&mut window, Key::Enter);
    assert_eq!(heard(&window), "m");
    click(&mut window, &part_key("s", "more-milk"));
    assert!(shows(&window, "Remove"));
    press(&mut window, Key::Escape);
    assert!(!shows(&window, "Remove"));
    press(&mut window, Key::Text("x".into()));
    assert!(window.rt.find(&part_key("s", "tasks/milk")).is_none());
}

const RENAMES: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local heard = ""
local function hears(name) return function() heard ..= " " .. name end end
local items = store.list("items", {
	order = function(it) return { "one", it.id } end,
	row = function(it)
		if it.mode == "field" then
			return ui.field({ key = "rename", label = "rename", keys = { { "Escape", "Cancel" } }, onKey = hears("field") })
		elseif it.mode == "keys" then
			return ui.keys({ key = "editing", keys = { { "Escape", "Cancel" } }, onKey = hears("keys") }, { ui.text(it.id, {}) })
		end
		return ui.row({ key = "plain" }, { ui.text(it.id, {}) })
	end,
})
return {
	render = function()
		return ui.keys({ key = "outer", keys = { { "Escape", "Close" } }, onKey = hears("outer") }, {
			ui.col({ grow = 1, minH = 0 }, {
				ui.text("heard" .. heard, {}),
				ui.list({ key = "entries", from = items, rowHeight = 40 }),
			}),
		})
	end,
}
"#;

fn mode(mode: &str) -> Vec<Change> {
    let fields = [("id", "a"), ("mode", mode)];
    vec![Change::put(
        path(&["s", "items", "a"]),
        Data::Map(
            fields
                .map(|(name, value)| (name.to_owned(), Data::from(value)))
                .into(),
        ),
    )]
}

#[test]
fn a_row_whose_whole_element_turns_into_another_control_has_that_one_alone() {
    let mut window = Window::screens(&[("s", RENAMES)], (600.0, 400.0), |world| {
        world
            .scripts
            .keep_fields(|world| world.scripts.fields_mut());
        world.scripts.apply(mode("plain"));
    });
    window.frames(2);
    window.frames_until_placed();
    window.frames(2);
    let focus = |window: &mut Window| {
        window.update_tx(|_, tx| tx.focus(part_key("s", "entries/a"), true));
        window.frames(2);
    };
    apply(&mut window, mode("keys"));
    focus(&mut window);
    escape_in(&mut window);
    apply(&mut window, mode("field"));
    let (x, y) = window
        .rt
        .find(&part_key("s", "entries/a"))
        .expect("the row");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(2);
    assert_eq!(escape_goes_to(&mut window), "field");
    apply(&mut window, mode("keys"));
    focus(&mut window);
    escape_in(&mut window);
    apply(&mut window, mode("plain"));
    focus(&mut window);
    escape_in(&mut window);
    assert_eq!(heard(&window), "keys keys outer");
}

#[test]
fn a_rows_keys_hear_nothing_while_the_keyboard_is_in_no_row() {
    let mut window = three();
    window.update_tx(|world, tx| {
        tx.blur();
        let ev = KeyEvent {
            key: Key::Text("x".into()),
            mods: Mods::default(),
        };
        let keys = world.scripts.keys(&"s".to_owned(), tx);
        assert!(keys.iter().any(|keys| keys.press(world, &ev, tx)));
    });
    window.frames(2);
    escape_in(&mut window);
    assert_eq!(heard(&window), "outer outer");
}

const REVIEWS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local heard = ""

local function hears(name)
	return function() heard ..= " " .. name end
end
local function controls(name)
	return ui.keys({ key = "keys-" .. name, keys = { { "x", "Mark" }, { "Escape", "Unmark" } }, onKey = hears("keys-" .. name) }, {
		ui.col({ w = "full" }, {
			ui.text("this is " .. name, { key = "in-" .. name }),
			ui.field({ key = "field-" .. name, label = name, keys = { { "Escape", "Revert" } }, onKey = hears("field-" .. name) }),
			ui.popover({ anchor = "in-" .. name, open = true }, { ui.text("popover of " .. name, {}) }),
		}),
	})
end
local function steps(key, second)
	return ui.steps({ key = key, onSubmit = function(event) heard ..= " " .. event.items[key .. "-1"].verdict end }, {
		ui.text("start of " .. key, { key = key .. "-1" }),
		second,
	})
end

local rows = store.list("items", {
	order = function(it) return { it.section, it.id } end,
	row = function(it) return steps(it.id, controls(it.id)) end,
})
local inside = store.list("inside", {
	order = function(it) return { it.section, it.id } end,
	row = function(it) return controls(it.id) end,
})

return {
	render = function()
		return ui.col({ grow = 1, minH = 0, w = "full" }, {
			ui.text("heard" .. heard, {}),
			ui.list({ key = "entries", from = rows, rowHeight = 160 }),
			steps("whole", ui.col({ key = "held", h = 160, w = "full" }, { ui.list({ key = "within", from = inside, rowHeight = 60, grow = 1 }) })),
		})
	end,
}
"#;

#[test]
fn a_step_not_shown_opens_nothing_in_a_row_or_around_a_list() {
    let row = |list: &str, id: &str| {
        let fields = [("id", Data::from(id)), ("section", Data::from("one"))];
        Change::put(
            path(&["s", list, id]),
            Data::Map(fields.map(|(name, value)| (name.to_owned(), value)).into()),
        )
    };
    let mut window = Window::screens(&[("s", REVIEWS)], (600.0, 700.0), |world| {
        world.scripts.show_surfaces(true);
        world
            .scripts
            .keep_fields(|world| world.scripts.fields_mut());
        world
            .scripts
            .apply(vec![row("items", "a"), row("inside", "b")]);
    });
    window.frames(2);
    window.frames_until_placed();
    window.frames(2);
    let popovers = |window: &mut Window| {
        window.frames_until_placed();
        window.frames(2);
        let mut open = 0;
        window.update(|world| open = world.scripts.with_popovers().len());
        let of = |name| drawn(window, &format!("popover of {name}"));
        (open, of("a"), of("b"))
    };

    assert!(shows(&window, "start of a") && shows(&window, "start of whole"));
    assert_eq!(popovers(&mut window), (0, 0, 0));

    click(&mut window, &part_key("s", "a.next"));
    assert_eq!(popovers(&mut window), (1, 1, 0));
    click(&mut window, &part_key("s", "a.back"));
    assert_eq!(popovers(&mut window), (0, 0, 0));

    click(&mut window, &part_key("s", "whole.next"));
    assert_eq!(popovers(&mut window), (1, 0, 1));
    click(&mut window, &part_key("s", "whole.back"));
    assert_eq!(popovers(&mut window), (0, 0, 0));
}

const FOCUSES_A_ROW: &str = r#"
local attn = require("@attn/attn")
local ui = require("@rune/ui")
local store = require("@attn/store")
local heard = ""

local items = store.list("items", {
	order = function(it) return { it.section, it.id } end,
	row = function(it)
		return ui.keys({ key = "keys-" .. it.id, keys = { { "x", "Mark" } }, onKey = function() heard ..= " " .. it.id end }, {
			ui.field({ key = "field-" .. it.id, label = it.id }),
		})
	end,
})

return {
	render = function()
		return ui.keys({ key = "outer", keys = { { "f", "Go to b" } }, onKey = function() attn.focus("field-b") end }, {
			ui.col({ grow = 1, minH = 0 }, {
				ui.text("heard" .. heard, {}),
				ui.field({ key = "persons", label = "persons" }),
				ui.list({ key = "entries", from = items, rowHeight = 40 }),
			}),
		})
	end,
}
"#;

#[test]
fn an_agents_key_reaches_the_row_that_its_last_one_asked_the_keyboard_for() {
    let mut window = Window::screens(&[("s", FOCUSES_A_ROW)], (600.0, 400.0), |world| {
        world
            .scripts
            .keep_fields(|world| world.scripts.fields_mut());
        world
            .scripts
            .apply(vec![item("a", "one", 1, false), item("b", "one", 2, false)]);
    });
    window.frames(2);
    window.frames_until_placed();
    window.frames(2);
    click(&mut window, &part_key("s", "persons.input"));
    let agent_gives = |window: &mut Window, key: &str| {
        let mut taken = false;
        window.update_tx(|world, tx| {
            let _tag = rune::input_tag::scope(Some("agent's".into()));
            let ev = KeyEvent {
                key: Key::Text(key.into()),
                mods: Mods::default(),
            };
            let keys = world.scripts.agents_keys(&"s".to_owned(), tx);
            taken = keys.iter().any(|keys| keys.press(world, &ev, tx));
        });
        window.frames(2);
        taken
    };
    assert!(!agent_gives(&mut window, "x"), "no row hears it yet");
    assert!(agent_gives(&mut window, "f"));
    assert!(agent_gives(&mut window, "x"));
    assert_eq!(heard(&window), "b");
    press(&mut window, Key::Text("x".into()));
    assert_eq!(text_in(&window, "persons"), "x");
    assert_eq!(heard(&window), "b", "the person's key stays in their field");
}
