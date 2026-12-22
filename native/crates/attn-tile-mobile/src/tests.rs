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

/// The phone app opening the module's screen with what it `saved` of the module's data.
fn opened(saved: &Value) -> View {
    let mut view = View::new(LayerHost::new(spec(), Phone::new(true), SIZE));
    let files = json!({ "counter.luau": COUNTER }).to_string();
    view.set_module("counter", "counter.luau", &files).unwrap();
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
