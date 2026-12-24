use serde_json::{Value, json};

use crate::headless::LayerHost;
use crate::{Phone, View, spec};

const SIZE: (f32, f32) = (300.0, 200.0);

const COUNTER: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
return {
	render = function()
		local count = store.read.value("count")
		return ui.col({}, {
			ui.text(`count {count or "-"} open {store.read.value("open") or "-"}`, { key = "said" }),
			ui.button({ key = "add", label = "Add", onPress = function()
				store.put("count", (count or 0) + 1)
				store.put("open", "yes")
			end }),
			ui.button({ key = "clear", label = "Clear", onPress = function() store.remove("count") end }),
		})
	end,
}
"#;

const OPENER: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said, tried = "nothing", false
local function open()
	local got = attn.run("agent.open", { id = "a1" })
	said = `{got.outcome} {got.reason or ""}`
end
return {
	render = function()
		if not tried then
			tried = true
			task.delay(0, open)
		end
		return ui.col({}, { ui.text(said, { key = "said" }), ui.button({ key = "open", label = "Open", onPress = open }) })
	end,
}
"#;

const SETTLED: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.agentRow({
			key = "row", name = "Maple", harness = "claude", state = "idle",
			settling = { firesAt = "2026-01-01T00:00:00Z" },
		})
	end,
}
"#;

fn module(name: &str, source: &str) -> View {
    let mut view = View::new(LayerHost::new(spec(), Phone::new(true), SIZE));
    let entry = format!("{name}.luau");
    let files = json!({ entry.as_str(): source }).to_string();
    view.set_module(name, &entry, &files).unwrap();
    view
}

/// The phone app opening the module's screen with what it `saved` of the module's data.
fn opened(saved: &Value) -> View {
    let mut view = module("counter", COUNTER);
    let names = json!({ "count": "machine", "open": "window" });
    view.set_kept(&json!({ "module": "counter", "names": names, "saved": saved }).to_string())
        .unwrap();
    view.shown(true);
    frames(&mut view);
    view
}

fn frames(view: &mut View) {
    for _ in 0..3 {
        view.frame();
    }
}

fn tap(view: &mut View, key: &str) {
    let part = attn_tile::part_key("phone", key);
    let (x, y) = (view.host.runtime().find(&part)).unwrap_or_else(|| panic!("no {part}"));
    view.touch(1, 0, x, y, 0.0);
    view.touch(1, 2, x, y, 0.05);
    frames(view);
}

fn says(view: &View, text: &str) -> bool {
    (view.host.runtime().accessibility_json().to_string()).contains(text)
}

/// Puts what the screen saved since the last call into `saved`, as the phone app does.
fn save(view: &mut View, saved: &mut Value) {
    let saves = view.take_saves().expect("the screen saved");
    for save in serde_json::from_str::<Vec<Value>>(&saves).unwrap() {
        assert_eq!(save["module"], "counter");
        let name = save["name"].as_str().unwrap();
        match save.get("value") {
            Some(value) => saved[name] = value.clone(),
            None => drop(saved.as_object_mut().unwrap().remove(name)),
        }
    }
}

#[test]
fn machine_data_a_screen_writes_outlasts_the_app_and_window_data_does_not() {
    let mut saved = json!({});
    let mut view = opened(&saved);
    assert!(says(&view, "count - open -"));
    tap(&mut view, "add");
    tap(&mut view, "add");
    assert!(says(&view, "count 2 open yes"));
    view.shown(false);
    save(&mut view, &mut saved);
    assert_eq!(
        saved,
        json!({ "count": 2 }),
        "as the app goes to the background right behind a press"
    );
    drop(view);

    let mut view = opened(&saved);
    assert!(says(&view, "count 2 open -"), "after the app starts again");
    tap(&mut view, "clear");
    view.shown(false);
    save(&mut view, &mut saved);
    assert!(says(&opened(&saved), "count - open -"), "after a removal");
}

#[test]
fn a_screen_opens_an_agent_from_a_press_and_not_from_a_timer() {
    let mut view = module("opener", OPENER);
    let agent = json!({ "path": ["attn", "sessions", "a1"], "value": { "id": "a1" } });
    view.feed(&json!({ "reset": true, "changes": [agent] }).to_string())
        .unwrap();
    view.shown(true);
    frames(&mut view);
    assert!(says(&view, "refused attn.run(\\\"agent.open\\\")"));
    assert_eq!(view.take_asks(), None);
    tap(&mut view, "open");
    assert!(view.take_asks().is_some_and(|asked| asked.contains("a1")));
}

#[test]
fn a_settling_line_whose_time_is_up_leaves_the_phone_at_rest() {
    let mut view = module("settled", SETTLED);
    view.shown(true);
    frames(&mut view);
    assert!(says(&view, "Settling"));
    assert!(!view.frame().animating);
}

const NOTES: &str = r#"
local ui = require("@rune/ui")
local notes = {}
return {
	render = function()
		local rows = {}
		for i, note in notes do
			rows[i] = ui.text(note, { key = "note" .. i })
		end
		return ui.col({ gap = 8 }, {
			ui.col({}, rows),
			ui.field({ key = "add", placeholder = "Add a note", clears = true, onSubmit = function(e)
				table.insert(notes, e.text)
			end }),
			ui.field({ key = "long", lines = 4 }),
		})
	end,
}
"#;

fn card(name: &str, source: &str) -> View {
    let mut view = module(name, source);
    view.set_fits(true);
    view.shown(true);
    frames(&mut view);
    view
}

fn field(view: &View) -> Option<(String, u64, u64)> {
    let editor: Value = serde_json::from_str(&view.editor()?).unwrap();
    Some((
        editor["text"].as_str()?.to_owned(),
        editor["start"].as_u64()?,
        editor["end"].as_u64()?,
    ))
}

#[test]
fn the_phones_keyboard_edits_the_field_a_person_tapped() {
    let mut view = card("notes", NOTES);
    assert_eq!(field(&view), None);
    tap(&mut view, "add.input");
    assert_eq!(field(&view), Some((String::new(), 0, 0)));
    for (text, start, end) in [
        ("H", 1, 1),
        ("Helo", 4, 4),
        ("Hello", 5, 5),
        ("Hello 😀", 8, 8),
        ("Hello 😀 café", 13, 13),
        ("Hello café", 6, 10),
        ("Hello tea", 9, 9),
    ] {
        view.typed(text, start, end);
        assert!(
            !view.frame().edited,
            "attn changed what the keyboard wrote: {text}"
        );
        assert_eq!(
            field(&view),
            Some((text.to_owned(), start as u64, end as u64))
        );
        assert!(says(&view, text), "{text}");
    }
    view.typed("Hello te", 8, 8);
    view.typed("Hello ten", 9, 9);
    view.typed("Hello ten cups", 14, 14);
    assert!(!view.frame().edited, "three edits before one frame");
    view.key("Enter", true, false);
    assert!(view.frame().edited);
    frames(&mut view);
    assert_eq!(field(&view), Some((String::new(), 0, 0)));
    assert!(says(&view, "Hello ten cups"));
    view.leave_field();
    frames(&mut view);
    assert_eq!(field(&view), None);
}

#[test]
fn a_card_reports_its_own_height_whatever_the_views_is() {
    let mut view = card("notes", NOTES);
    let short = view.frame().height;
    view.resize(300.0, 1.0, 1.0);
    frames(&mut view);
    assert_eq!(view.frame().height, short);
    view.resize(300.0, short, 1.0);
    frames(&mut view);
    tap(&mut view, "add.input");
    view.typed("One more", 8, 8);
    view.key("Enter", true, false);
    frames(&mut view);
    let taller = view.frame().height;
    assert!(taller > short + 10.0, "{short} then {taller}");
    view.resize(300.0, 2000.0, 1.0);
    frames(&mut view);
    assert_eq!(view.frame().height, taller);
}
