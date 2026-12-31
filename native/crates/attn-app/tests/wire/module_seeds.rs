//! What a module's screen reads of the garden with `read.seeds`.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use attn_protocol::{
    GardenSearchHit, GardenSearchResultMessage, GardenSeedsChangedMessage, ModuleScreen,
    ModuleSourceEvent, ProfileID, Seed,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::module_screens::says;
use super::queue::one_desktop;
use super::sidebar::session;

const FINDS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local read = store.of("attn").read
local asks = {
	{ closed = true, first = 2 },
	{ closed = true, first = 2, search = "  tap  letter " , worker_of = "iris", ids = { "s-Tap", "s-gone" }, bed = "b-1", plot = "s-plot", tender = "chief", after = "s-Trip" },
	{ bed = false, plot = false, tender = false },
}
local at = 1
local function said(found)
	if not found then
		return "not yet"
	end
	local titles = {}
	for _, seed in found.seeds do
		table.insert(titles, `{seed.title} ({seed.reason or "-"})`)
	end
	return `{#titles} of {found.total}: {table.concat(titles, ", ")}{if found.error then "! " .. found.error else ""}`
end
local function closed_at(found)
	local first = found and found.seeds[1]
	return if first then first.closed_at or "open" else "none"
end
local function refused(reader, ask)
	local ok, why = pcall(reader.seeds, ask)
	return if ok then "taken" else tostring(why)
end
return {
	render = function()
		local found = read.seeds(asks[at])
		return ui.col({ grow = 1 }, {
			ui.button({ key = "next", label = "Next", onPress = function()
				at = (at % #asks) + 1
			end }),
			ui.button({ key = "late", label = "Late", onPress = function()
				read.seeds({})
			end }),
			ui.text(said(found), { key = "found" }),
			ui.text(closed_at(found), { key = "closed" }),
			ui.text(refused(read, { ids = { true } }), { key = "ids" }),
			ui.text(refused(store.read, {}), { key = "own" }),
			ui.text(refused(read, { first = 201 }), { key = "many" }),
			ui.text(refused(read, { bed = "" }), { key = "blank_bed" }),
			ui.text(refused(read, { plot = true }), { key = "true_plot" }),
			ui.text(refused(read, { tender = { "a" } }), { key = "list_tender" }),
			ui.text(refused(read, { nope = "x" }), { key = "unknown" }),
		})
	end,
}
"#;

fn finds_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "finds".into(),
        title: "finds".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([("panel.luau".to_owned(), FINDS.to_owned())]),
        screens: vec![ModuleScreen {
            name: "panel".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("panel.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

/// A tile of a screen that reads the garden, and every search that the home was asked for and has yet to answer.
struct Reading {
    world: World,
    asked: Arc<Mutex<Vec<Value>>>,
}

impl Reading {
    fn open() -> Reading {
        let mut state = one_desktop(vec![session("a1", "working")]);
        (state.settings.get_or_insert_default()).insert("modules_enabled".into(), "true".into());
        let desktop = &mut state.desktops.as_mut().expect("one desktop")[0];
        let tile = json!({"type": "tile", "tile_id": "t", "tile_kind": "module",
            "tile_params": json!({"module": "finds", "screen": "panel"}).to_string()});
        desktop.tree_json = row(vec![pane("p0"), tile]).to_string();
        let daemon = Daemon::scripted().state(state);
        let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
        let heard = asked.clone();
        daemon.on("garden_search", move |request| {
            heard
                .lock()
                .unwrap()
                .push(serde_json::to_value(request).unwrap());
            vec![]
        });
        let mut world = World::start_sized(daemon, (1600.0, 900.0));
        world.open_desktop();
        world.daemon.emit(finds_module());
        world.settle();
        Reading { world, asked }
    }

    fn says(&self, key: &str) -> String {
        says(&self.world, key).unwrap_or_default()
    }

    fn press(&mut self, key: &str) {
        (self.world).input_at_rest(|app| app.click(Target::key(key)));
    }

    /// The one search that waits for an answer.
    fn takes(&self) -> Value {
        let mut asked = self.asked.lock().unwrap();
        assert_eq!(asked.len(), 1, "searches that wait: {asked:?}");
        asked.remove(0)
    }

    fn asks_nothing(&self, when: &str) {
        assert_eq!(*self.asked.lock().unwrap(), Vec::<Value>::new(), "{when}");
    }

    fn answers(&mut self, request: &Value, answer: Result<(&[&str], i64), &str>) {
        let (titles, total) = answer.unwrap_or_default();
        let hits = titles.iter().map(|title| GardenSearchHit {
            seed: Seed {
                id: format!("s-{title}"),
                title: (*title).into(),
                status: "harvested".into(),
                reason: Some("done".into()),
                state_changed_at: "2026-11-02T08:00:00Z".into(),
                ..Seed::default()
            },
            ..GardenSearchHit::default()
        });
        self.world.daemon.emit(GardenSearchResultMessage {
            request_id: request["request_id"].as_str().unwrap().into(),
            success: answer.is_ok(),
            error: answer.err().map(Into::into),
            hits: hits.collect(),
            total,
            ..GardenSearchResultMessage::new()
        });
        self.world.settle();
    }

    fn garden_changes(&mut self) {
        self.world.daemon.emit(GardenSeedsChangedMessage {
            profile_id: ProfileID::new("work"),
            order: vec!["s-new".into()],
            total: 1,
            seeds: vec![Seed {
                id: "s-new".into(),
                title: "New".into(),
                status: "planted".into(),
                ..Seed::default()
            }],
            ..GardenSeedsChangedMessage::new()
        });
        self.world.settle();
    }
}

#[test]
fn a_screen_reads_the_seeds_that_fit_and_keeps_the_former_ones_until_a_changed_ask_is_answered() {
    let mut reading = Reading::open();
    assert_eq!(reading.says("found"), "not yet");
    let first = reading.takes();
    assert_eq!(
        (&first["is"], &first["limit"]),
        (&json!(["closed"]), &json!(2))
    );
    assert!(
        first["terms"].is_null() && first["worker_of"].is_null() && first["after"].is_null(),
        "{first}"
    );
    reading.answers(&first, Ok((&["Tap", "Trip"], 7)));
    assert_eq!(reading.says("found"), "2 of 7: Tap (done), Trip (done)");
    assert_eq!(reading.says("closed"), "2026-11-02T08:00:00Z");
    reading.asks_nothing("once the seeds are there");

    reading.press("next");
    assert_eq!(reading.says("found"), "2 of 7: Tap (done), Trip (done)");
    let second = reading.takes();
    assert_eq!(second["terms"], json!(["tap", "letter"]));
    assert_eq!(second["worker_of"], "iris");
    assert_eq!(second["ids"], json!(["s-Tap", "s-gone"]));
    assert_eq!(second["bed_id"], "b-1");
    assert!(second["no_bed"].is_null());
    assert_eq!(second["plot_id"], "s-plot");
    assert!(second["no_plot"].is_null());
    assert_eq!(second["tender_id"], "chief");
    assert!(second["no_tender"].is_null());
    assert_eq!(second["after"], "s-Trip");
    reading.answers(&second, Ok((&["Tap"], 1)));
    assert_eq!(reading.says("found"), "1 of 1: Tap (done)");

    reading.press("next");
    let third = reading.takes();
    assert_eq!(third["no_bed"], true);
    assert!(third["bed_id"].is_null());
    assert_eq!(third["no_plot"], true);
    assert!(third["plot_id"].is_null());
    assert_eq!(third["no_tender"], true);
    assert!(third["tender_id"].is_null());
    reading.answers(&third, Ok((&[], 0)));
    assert_eq!(reading.says("found"), "0 of 0: ");
}

#[test]
fn a_screen_reads_the_garden_again_when_it_changes_one_search_at_a_time() {
    let mut reading = Reading::open();
    let first = reading.takes();
    reading.garden_changes();
    reading.garden_changes();
    reading.asks_nothing("while a search waits for its answer");
    reading.answers(&first, Ok((&["Tap"], 1)));
    let again = reading.takes();
    reading.answers(&again, Err("the garden is closed"));
    assert_eq!(
        reading.says("found"),
        "1 of 1: Tap (done)! the garden is closed"
    );
    reading.asks_nothing("after a refusal, until the garden changes");
    reading.garden_changes();
    let last = reading.takes();
    reading.answers(&last, Ok((&[], 0)));
    assert_eq!(reading.says("found"), "0 of 0: ");
}

#[test]
fn a_first_search_that_fails_gives_no_seeds_and_says_why() {
    let mut reading = Reading::open();
    let first = reading.takes();
    reading.answers(&first, Err("the garden is closed"));
    assert_eq!(reading.says("found"), "0 of 0: ! the garden is closed");
}

#[test]
fn a_wrong_read_of_the_garden_says_what_is_wrong() {
    let mut reading = Reading::open();
    for (key, want) in [
        ("own", "Call store.of(\"attn\").read.seeds"),
        ("ids", "ids is not a list of text"),
        ("many", "first must be from 1 to 200, got 201"),
        ("blank_bed", "bed is empty. Pass an id or false"),
        ("true_plot", "plot is not an id or false"),
        ("list_tender", "tender is not an id or false"),
        (
            "unknown",
            "unknown field \"nope\". Use only search, closed, worker_of, bed, plot, tender, ids, first, or after",
        ),
    ] {
        let said = reading.says(key);
        assert!(said.contains(want), "{key}: {said:?}");
    }
    reading.press("late");
    let screen = reading.world.screen().to_string();
    assert!(
        screen.contains("read.seeds: call only while render runs"),
        "{screen}"
    );
}
