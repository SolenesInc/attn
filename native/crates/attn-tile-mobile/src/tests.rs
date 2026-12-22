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
