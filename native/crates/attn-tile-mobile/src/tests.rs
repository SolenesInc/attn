use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::headless::LayerHost;
use crate::{Contact, Phone, View, spec};

const SIZE: (f32, f32) = (300.0, 200.0);

const COUNTER: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
return {
	render = function()
		local count = store.read.value("count")
		return ui.col({}, {
			ui.text(`count {count or "-"}`, { key = "said" }),
			ui.button({ key = "add", label = "Add", onPress = function()
				store.put("count", (count or 0) + 1)
			end }),
			ui.button({ key = "clear", label = "Clear", onPress = function() store.remove("count") end }),
		})
	end,
}
"#;

const OPENER: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = "nothing"
local function open()
	local got = attn.run("agent.open", { id = "a1" })
	said = `{got.outcome} {got.reason or ""} {got.run or "no run"}`
end
return {
	render = function()
		return ui.col({}, { ui.text(said, { key = "said" }), ui.button({ key = "open", label = "Open", onPress = open }) })
	end,
}
"#;

const SAYS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.col({}, { ui.button({ key = "say", label = "Say", onPress = function()
			attn.run("agent.message", { id = "s1", text = "Look", picture = true })
		end }) })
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
    let mut view = View::new(LayerHost::new(spec(), Phone::new(true, 1.0), SIZE));
    let entry = format!("{name}.luau");
    let files = json!({ entry.as_str(): source }).to_string();
    view.set_module(name, &entry, &files, "").unwrap();
    view
}

fn frames(view: &mut View) {
    for _ in 0..3 {
        view.frame();
    }
}

fn tap(view: &mut View, key: &str) {
    tap_part(view, &attn_tile::part_key("phone", key));
}

fn tap_part(view: &mut View, part: &str) {
    let (x, y) = (view.host.runtime().find(part)).unwrap_or_else(|| panic!("no {part}"));
    view.touch(1, 0, x, y, 0.0);
    view.touch(1, 2, x, y, 0.05);
    frames(view);
}

fn says(view: &View, text: &str) -> bool {
    (view.host.runtime().accessibility_json().to_string()).contains(text)
}

#[test]
fn a_card_writes_its_data_at_the_home_and_shows_what_the_home_sends_back() {
    let mut view = module("counter", COUNTER);
    view.shown(true);
    frames(&mut view);
    tap(&mut view, "add");
    let write = asked(&mut view);
    assert_eq!(
        (&write["path"], &write["value"]),
        (&json!(["count"]), &json!(1))
    );
    assert!(says(&view, "count -"), "the home has not taken it yet");
    let took =
        json!({ "module": "counter", "changes": [{ "path": ["counter", "count"], "value": 1 }] });
    view.feed(&took.to_string()).unwrap();
    answer(&mut view, &json!({ "id": write["id"], "outcome": "ok" }));
    assert!(says(&view, "count 1"));
    tap(&mut view, "clear");
    let removal = asked(&mut view);
    assert_eq!(removal["path"], json!(["count"]));
    assert!(removal.get("value").is_none());
}

#[test]
fn a_screen_opens_an_agent_and_hears_how_it_ended() {
    let mut view = module("opener", OPENER);
    view.shown(true);
    frames(&mut view);
    tap(&mut view, "open");
    let ask = asked(&mut view);
    assert_eq!(
        (&ask["command"], &ask["args"]),
        (&json!("agent.open"), &json!({ "id": "a1" }))
    );
    answer(
        &mut view,
        &json!({ "id": ask["id"], "outcome": "refused", "reason": "no such agent" }),
    );
    assert!(says(&view, "refused no such agent no run"));
}

/// The one thing the screen asked since the last call.
fn asked(view: &mut View) -> Value {
    let asked: Vec<Value> = serde_json::from_str(&view.take_asks().expect("an ask")).unwrap();
    let [ask] = asked.as_slice() else {
        panic!("one ask, not {asked:?}")
    };
    ask.clone()
}

fn answer(view: &mut View, answer: &Value) {
    view.answer(&answer.to_string()).unwrap();
    frames(view);
}

const VOTE: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn = require("@attn/attn")
local from_attn = require("@attn/store").of("attn")
local subject = attn.subject() or {}
local said, tried, menu = "nothing", false, false
local function tell(got)
	said = `{got.outcome} {got.reason or "-"} {if got.run then "run" else "-"} {if got.result then got.result.total else "-"}`
end
local function own()
	tell(attn.run("count", { by = 2 }))
end
return {
	render = function()
		if not tried then
			tried = true
			task.delay(0, own)
		end
		local seed = from_attn.read.value("seeds", subject.seed)
		if not seed then return nil end
		return ui.col({}, {
			ui.text(`{seed.title} {store.read.value("votes", "a") or 0} {said}`, { key = "said" }),
			ui.button({ key = "vote", label = "Vote", onPress = function() tell(store.put("votes", "a", 1)) end }),
			ui.button({ key = "clear", label = "Clear", onPress = function() tell(store.remove("votes", "a")) end }),
			ui.button({ key = "more", label = "More", onPress = function() menu = true end }),
			ui.snoozeMenu({
				key = "snooze", anchor = "more", open = menu, name = "Maple",
				onPick = function() menu = false end, onWait = function() end, onDismiss = function() menu = false end,
			}),
			if subject.ask then ui.ask({ key = "question", ask = subject.ask }) else nil,
		})
	end,
}
"#;

fn feed(view: &mut View, module: &str, reset: bool, changes: &Value) {
    let fed = json!({ "module": module, "reset": reset, "changes": changes });
    view.feed(&fed.to_string()).unwrap();
    frames(view);
}

fn vote(subject: &Value) -> View {
    let mut view = View::new(LayerHost::new(spec(), Phone::new(true, 1.0), SIZE));
    let files = json!({ "vote.luau": VOTE }).to_string();
    view.set_module("vote", "vote.luau", &files, &subject.to_string())
        .unwrap();
    view.set_fits(true, false);
    view.shown(true);
    frames(&mut view);
    view
}

#[test]
fn a_card_reads_and_writes_the_homes_data_and_runs_its_modules_commands() {
    let mut view = vote(&json!({ "seed": "s-1" }));
    let run = asked(&mut view);
    assert_eq!(run["command"], "count");
    assert_eq!(run["args"], json!({ "by": 2 }));
    assert_eq!(view.frame().height, 0.0, "a render that returns nil");

    let seed = json!([{ "path": ["attn", "seeds", "s-1"], "value": { "title": "Plan" } }]);
    feed(&mut view, "attn", true, &seed);
    assert!(view.frame().height > 40.0);
    let votes = json!([{ "path": ["vote", "votes", "a"], "value": 3 }]);
    feed(&mut view, "vote", true, &votes);
    assert!(says(&view, "Plan 3 nothing"));
    answer(
        &mut view,
        &json!({ "id": run["id"], "outcome": "ok", "result": { "total": 5 } }),
    );
    assert!(says(&view, "Plan 3 ok - run 5"));

    tap(&mut view, "vote");
    let put = asked(&mut view);
    assert_eq!(
        (&put["path"], &put["value"]),
        (&json!(["votes", "a"]), &json!(1))
    );
    answer(
        &mut view,
        &json!({ "id": put["id"], "outcome": "refused", "reason": "too late" }),
    );
    assert!(says(&view, "refused too late - -"));
    tap(&mut view, "clear");
    let removed = asked(&mut view);
    assert_eq!(removed["path"], json!(["votes", "a"]));
    assert!(removed.get("value").is_none());
    answer(
        &mut view,
        &json!({ "id": removed["id"], "outcome": "unknown" }),
    );
    assert!(says(&view, "unknown - - -"));

    feed(&mut view, "vote", true, &json!([]));
    assert!(says(&view, "Plan 0"), "attn's data stays");
}

const ACTS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn = require("@attn/attn")
local said = "nothing"
task.delay(0, function()
	local settled = attn.run("session.settle", { id = "s-1" })
	local counted = attn.run("count")
	local kept = store.put("votes", "a", 1)
	said = `settled {settled.outcome}, counted {counted.outcome}, kept {kept.outcome}`
end)
return {
	render = function()
		return ui.text(said, { key = "said" })
	end,
}
"#;

#[test]
fn a_card_runs_commands_and_writes_the_homes_data_from_a_timer() {
    let mut view = card("acts", ACTS);
    for want in [
        json!({ "command": "session.settle", "args": { "id": "s-1" } }),
        json!({ "command": "count" }),
        json!({ "path": ["votes", "a"], "value": 1 }),
    ] {
        let ask = asked(&mut view);
        for (name, value) in want.as_object().unwrap() {
            assert_eq!(&ask[name], value, "{ask}");
        }
        answer(&mut view, &json!({ "id": ask["id"], "outcome": "ok" }));
    }
    assert!(says(&view, "settled ok, counted ok, kept ok"));
}

fn part_of_role<'a>(part: &'a Value, role: &str) -> Option<&'a Value> {
    if part["role"] == role {
        return Some(part);
    }
    let mut children = part["children"].as_array()?.iter();
    children.find_map(|child| part_of_role(child, role))
}

#[test]
fn a_menu_of_a_card_has_room_and_a_question_opens_on_the_phones_page() {
    let mut view = vote(&json!({ "seed": "s-1", "ask": "k-1" }));
    view.take_asks();
    let changes = json!([
        { "path": ["attn", "seeds", "s-1"], "value": { "title": "Plan" } },
        { "path": ["attn", "asks", "k-1"], "value": { "subject": "Which day?" } },
    ]);
    feed(&mut view, "attn", true, &changes);
    assert!(says(&view, "Which day?"));
    let closed = view.frame().height;
    view.resize(300.0, closed, 1.0);
    frames(&mut view);
    tap(&mut view, "question.open");
    let ask = asked(&mut view);
    assert_eq!(
        (&ask["command"], &ask["args"]),
        (&json!("asks.show"), &json!({ "id": "k-1" }))
    );
    let answered = json!([
        { "path": ["attn", "asks", "k-1"] },
        { "path": ["attn", "asks_answered", "k-1"], "value": { "subject": "Which day?" } },
    ]);
    feed(&mut view, "attn", false, &answered);
    assert!(says(&view, "Which day?") && says(&view, "See the answer"));
    tap(&mut view, "more");
    let open = view.frame().height;
    assert!(open > closed, "{closed} then {open}");
    view.resize(300.0, open, 1.0);
    frames(&mut view);
    for item in ["For 30 minutes", "Wait until…"] {
        assert!(says(&view, item), "{item}");
    }
    let drawn = view.host.runtime().accessibility_json().to_string();
    let drawn: Value = serde_json::from_str(&drawn).unwrap();
    let menu = part_of_role(&drawn, "menu").expect("a menu");
    let [_, y, _, h] = [0, 1, 2, 3].map(|i| menu["bounds"][i].as_f64().unwrap());
    assert!(h > 300.0, "the menu is squeezed to {h}");
    assert!(y + h <= f64::from(open));
    view.key("Escape", true, false);
    frames(&mut view);
    assert_eq!(view.frame().height, closed);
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
    view.set_fits(true, false);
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

const POSTER: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.col({}, {
			ui.image({ key = "shot", src = "photos/shot.png", alt = "The harbour", w = 120, h = 80 }),
		})
	end,
}
"#;

#[test]
fn a_screens_picture_shows_from_the_file_the_phone_saved_and_is_let_go_while_hidden() {
    let file = std::env::temp_dir().join(format!("attn-tile-mobile-{}.svg", std::process::id()));
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="40" height="20" fill="#f00"/></svg>"##;
    std::fs::write(&file, svg).unwrap();
    let held = |view: &View| view.host.runtime().state.pictures.bytes();
    let gets = |view: &mut View, ended: Value| {
        let ask = asked(view);
        assert_eq!(ask["picture"], "photos/shot.png");
        let mut ended = ended;
        ended["id"] = ask["id"].clone();
        answer(view, &ended);
        view.host.runtime().state.pictures.wait();
        frames(view);
    };

    let mut view = module("poster", POSTER);
    view.shown(true);
    frames(&mut view);
    gets(
        &mut view,
        json!({ "outcome": "refused", "reason": "no such file" }),
    );
    assert!(says(&view, "The harbour"));
    assert_eq!((held(&view), view.take_asks()), (0, None));

    view.shown(false);
    view.shown(true);
    frames(&mut view);
    gets(&mut view, json!({ "outcome": "ok", "file": file.to_str() }));
    let bytes = held(&view);
    assert!(bytes > 0, "the picture is decoded");
    assert_eq!(view.take_asks(), None, "one read of it is enough");

    view.shown(false);
    assert_eq!(held(&view), 0, "a hidden view holds no picture");
    view.shown(true);
    frames(&mut view);
    gets(&mut view, json!({ "outcome": "unknown" }));
    assert_eq!(held(&view), bytes, "without the home, the saved file shows");
    std::fs::remove_file(&file).unwrap();
}

const FINISHED: &str = r#"
local ui = require("@rune/ui")
local read = require("@attn/store").of("attn").read
return {
	render = function()
		local found = read.seeds({ closed = true, worker_of = "b-1", ids = { "s-1", "s-2" }, bed = "b-9", plot = false, tender = "chief", first = 20, after = "s-3" })
		if not found then
			return ui.text("not yet", { key = "said" })
		end
		local titles = {}
		for i, seed in found.seeds do
			titles[i] = seed.title
		end
		return ui.text(`{table.concat(titles, ", ")} of {found.total}, {found.error or "no error"}`, { key = "said" })
	end,
}
"#;

#[test]
fn a_card_reads_the_garden_through_the_phone_app_and_again_once_seeds_change() {
    let mut view = card("finished", FINISHED);
    let ask = asked(&mut view);
    assert_eq!(
        ask["seeds"],
        json!({
            "search": "",
            "closed": true,
            "worker_of": "b-1",
            "ids": ["s-1", "s-2"],
            "bed_id": "b-9",
            "no_plot": true,
            "tender_id": "chief",
            "first": 20,
            "after": "s-3"
        })
    );
    assert!(says(&view, "not yet"));
    answer(
        &mut view,
        &json!({ "id": ask["id"], "outcome": "ok", "result": { "seeds": [{ "id": "s-1", "title": "Sort the receipts" }], "total": 3 } }),
    );
    assert!(says(&view, "Sort the receipts of 3, no error"));
    assert_eq!(view.take_asks(), None, "an answered ask is not made again");

    let garden_changed = json!({ "module": "attn", "reset": false, "changes": [], "garden": true });
    view.feed(&garden_changed.to_string()).unwrap();
    frames(&mut view);
    view.shown(false);
    assert_eq!(
        view.take_writes(),
        None,
        "what it reads waits until it shows"
    );
    view.shown(true);
    let again = asked(&mut view);
    assert_eq!(again["seeds"], ask["seeds"]);
    answer(
        &mut view,
        &json!({ "id": again["id"], "outcome": "unknown", "reason": "Studio is not connected" }),
    );
    assert!(says(
        &view,
        "Sort the receipts of 3, Studio is not connected"
    ));

    view.shown(false);
    view.feed(&garden_changed.to_string()).unwrap();
    frames(&mut view);
    assert_eq!(view.take_asks(), None, "a card out of view asks nothing");
    view.shown(true);
    frames(&mut view);
    assert_eq!(asked(&mut view)["seeds"], ask["seeds"]);
}

#[test]
fn a_card_that_reads_one_whole_seed_hears_that_the_phone_cannot() {
    let mut view = card(
        "whole",
        r#"
local ui = require("@rune/ui")
local read = require("@attn/store").of("attn").read
return {
	render = function()
		local whole = read.seed("s-gate")
		return ui.text(if whole then `{#whole.checks} of {whole.notes_total}: {whole.error}` else "not yet")
	end,
}
"#,
    );
    assert!(says(&view, "0 of 0: Could not read the seed"));
    assert_eq!(view.take_asks(), None);
}

fn bots_files() -> BTreeMap<String, String> {
    let folder = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../../internal/modules/builtin/bots");
    let scripts = std::fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().path());
    let scripts = scripts.filter(|path| path.extension().is_some_and(|kind| kind == "luau"));
    scripts
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read_to_string(&path).unwrap())
        })
        .collect()
}

fn bots_screen_with(
    files: BTreeMap<String, String>,
    entry: &str,
    subject: &Value,
    changes: &Value,
) -> View {
    let mut view = View::new(LayerHost::new(
        spec(),
        Phone::new(true, 1.0),
        (390.0, 700.0),
    ));
    let files = json!(files).to_string();
    view.set_module("bots", entry, &files, &subject.to_string())
        .unwrap();
    feed(&mut view, "attn", true, changes);
    view.shown(true);
    frames(&mut view);
    view
}

fn bots_screen(entry: &str, subject: &Value, changes: &Value) -> View {
    bots_screen_with(bots_files(), entry, subject, changes)
}

fn bots_details_data() -> Value {
    json!([
        { "path": ["attn", "bots", "b-iris"], "value": {
            "id": "b-iris", "name": "Iris", "session_id": "iris", "folder": "~/iris",
            "description": "Keeps the week in order", "instructions": "Ask before you spend money.",
            "memory": [{ "fact": 1, "versions": [
                { "version": 2, "text": "The rent limit is 4 000 a month", "removed": false, "saved_at": "2026-11-12T08:57:00Z",
                    "quote": { "words": "4 000 is fine", "at": "2026-11-12T08:57:00Z" } },
                { "version": 1, "text": "The rent limit is 3 500 a month", "removed": false, "saved_at": "2026-11-10T08:57:00Z" },
            ] }],
            "skills": [{
                "skill": "pay-a-bill", "title": "Pay a bill", "description": "When a bill arrives",
                "steps": "Check the **sum**", "version": 1, "files": [
                    { "path": "notes.md", "full_path": "/iris/notes.md", "size": 19, "text": "See **bank** rules." },
                    { "path": "scripts/sum.py", "full_path": "/iris/sum.py", "size": 8, "text": "return 3" },
                    { "path": "stamp.png", "full_path": "/iris/stamp.png", "size": 90 },
                ],
            }],
        } },
        { "path": ["attn", "automations", "7"], "value": {
            "id": 7, "name": "Monday tidy-up", "when": "Mondays at 08:00", "prompt": "Sort the invoices.",
            "bot": "b-iris", "enabled": false, "removed": false, "revision": 1, "runs": [], "session": "tidy",
        } },
    ])
}

fn bots_details(subject: &Value) -> View {
    bots_screen("page.luau", subject, &bots_details_data())
}

fn finds(view: &mut View, seeds: &Value) {
    while let Some(asks) = view.take_asks() {
        let asks: Vec<Value> = serde_json::from_str(&asks).unwrap();
        for ask in asks {
            assert!(ask["seeds"].is_object(), "the details only read: {ask}");
            let of_the_bot =
                ask["seeds"]["worker_of"] == "b-iris" && ask["seeds"]["closed"] == true;
            let seeds = if of_the_bot { seeds } else { &json!([]) };
            answer(
                view,
                &json!({ "id": ask["id"], "outcome": "ok", "result": { "seeds": seeds, "total": 1 } }),
            );
        }
    }
}

#[test]
fn a_bots_details_show_every_tab_and_a_worker_that_finished_weeks_ago_and_change_nothing() {
    let mut view = bots_details(&json!({ "bot": "b-iris" }));
    assert!(says(&view, "Keeps the week in order"));
    assert!(says(&view, "~/iris"));
    assert!(!says(&view, "Remove bot"));

    tap(&mut view, "tab.instructions");
    assert!(says(&view, "Ask before you spend money."));
    assert!(!says(&view, "Save"));

    tap(&mut view, "tab.memory");
    assert!(says(&view, "You said “4 000 is fine” · 12 Nov"));
    tap(&mut view, "memory.1.open");
    assert!(says(&view, "Before: The rent limit is 3 500 a month"));
    for change in ["+ Add", "Edit", "Remove"] {
        assert!(!says(&view, change), "{change}");
    }

    tap(&mut view, "tab.skills");
    assert!(!says(&view, "New skill"));
    tap(&mut view, "skill.pay-a-bill.open");
    assert!(says(&view, "When a bill arrives") && says(&view, "Check the sum"));
    tap(&mut view, "file.stamp.png.open");
    assert_eq!(view.take_asks(), None);
    let changes_nothing = |view: &View| !says(view, "Edit") && !says(view, "Remove");
    assert!(changes_nothing(&view));
    tap(&mut view, "file.scripts/sum.py.open");
    assert!(says(&view, "return 3") && changes_nothing(&view));

    tap(&mut view, "tab.routines");
    assert!(says(&view, "Mondays at 08:00"));
    assert!(!says(&view, "New routine"));
    tap(&mut view, "routine.7.open");
    assert!(says(&view, "Sort the invoices."));
    for change in ["Run now", "Edit", "Remove"] {
        assert!(!says(&view, change), "{change}");
    }
    assert_eq!(view.take_asks(), None);

    tap(&mut view, "tab.workers");
    let passport = json!([{
        "id": "s-1", "title": "Passport appointment", "agent": "worker-1", "status": "harvested",
        "reason": "Booked for the 3rd", "created_at": "2026-01-05T08:00:00Z", "closed_at": "2026-01-05T09:00:00Z",
    }]);
    finds(&mut view, &passport);
    assert!(says(&view, "Booked for the 3rd"));
    tap_part(&mut view, "worker.s-1");
    assert_eq!(asked(&mut view)["args"]["url"], "attn://session/worker-1");
}

#[test]
fn a_bots_details_open_on_the_tab_they_are_asked_for() {
    let mut view = bots_details(&json!({ "bot": "b-iris", "tab": "workers" }));
    finds(&mut view, &json!([]));
    assert!(says(&view, "No workers yet."));
}

#[test]
fn a_bots_skills_show_on_a_phone_without_ui_editor() {
    let mut files = bots_files();
    files.insert(
        "without_editor.luau".into(),
        "require(\"@rune/ui\").editor = nil\nreturn require(\"./page\")\n".into(),
    );
    let mut view = bots_screen_with(
        files,
        "without_editor.luau",
        &json!({ "bot": "b-iris", "tab": "skills/pay-a-bill" }),
        &bots_details_data(),
    );
    assert!(says(&view, "When a bill arrives") && says(&view, "Check the sum"));
    tap(&mut view, "file.notes.md.open");
    assert!(says(&view, "See bank rules."));
    tap(&mut view, "file.back");
    tap(&mut view, "file.scripts/sum.py.open");
    assert!(says(&view, "return 3"));
}

#[test]
fn the_line_of_two_bots_opens_in_place_hops_while_the_other_bot_works_and_shows_its_question() {
    let asked = json!({
        "id": "bm-1", "from": "b-iris", "text": "What can a home cost?", "answer_wanted": true,
        "sent_at": "2026-12-28T10:41:00Z",
    });
    let exchange = |messages: Value, ask: Option<&str>| {
        json!({ "path": ["attn", "bot_exchanges", "bm-1"], "value": {
            "id": "bm-1", "from": "b-iris", "from_name": "Iris", "to": "b-ledger", "to_name": "Ledger",
            "messages": messages, "ask": ask,
        } })
    };
    let ledger_is =
        |state: &str| json!({ "path": ["attn", "sessions", "ledger", "state"], "value": state });
    let bot = |id: &str, name: &str, session: &str| json!({ "path": ["attn", "bots", id], "value": { "id": id, "name": name, "session_id": session } });
    let mut view = bots_screen(
        "exchange.luau",
        &json!({ "exchange": "bm-1", "session": "iris" }),
        &json!([
            bot("b-iris", "Iris", "iris"),
            bot("b-ledger", "Ledger", "ledger"),
            { "path": ["attn", "sessions", "ledger"], "value": { "id": "ledger", "state": "working" } },
            exchange(json!([asked]), None),
        ]),
    );
    view.set_fits(true, false);
    frames(&mut view);
    assert!(says(&view, "Asked Ledger, busy, What can a home cost?"));
    assert!(view.frame().wake_after.is_some(), "the dots hop");
    feed(&mut view, "attn", false, &json!([ledger_is("idle")]));
    frames(&mut view);
    assert!(says(&view, "Asked Ledger, What can a home cost?"));
    assert!(view.frame().wake_after.is_none(), "Ledger stopped");

    let question = json!({ "path": ["attn", "asks", "a-1"], "value": { "subject": "Move 5 000 kr?", "session": "ledger" } });
    feed(
        &mut view,
        "attn",
        false,
        &json!([question, exchange(json!([asked]), Some("a-1"))]),
    );
    assert!(says(&view, "Ledger asks you, Move 5 000 kr?"));
    tap(&mut view, "exchange.question");
    let ask = self::asked(&mut view);
    assert_eq!(
        (&ask["command"], &ask["args"]),
        (&json!("asks.show"), &json!({ "id": "a-1" }))
    );

    let answer = json!({
        "id": "bm-2", "from": "b-ledger", "text": "18 000 kr at most.\nWith electricity.", "answer_wanted": false,
        "sent_at": "2026-12-28T10:42:00Z",
    });
    feed(
        &mut view,
        "attn",
        false,
        &json!([exchange(json!([asked, answer]), None)]),
    );
    assert!(says(&view, "Ledger answered, 18 000 kr at most."));
    assert!(!says(&view, "With electricity."));
    let folded = view.frame().height;
    tap(&mut view, "exchange.head");
    assert!(says(&view, "What can a home cost?") && says(&view, "With electricity."));
    assert!(view.frame().height > folded);
}

const STEPS: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local sent = "nothing"
return {
	render = function()
		return ui.col({ gap = 8 }, {
			ui.text(`holds [{attn.text("steps")}], sent [{sent}]`, { key = "said" }),
			ui.editor({ key = "steps", label = "Steps", onSubmit = function(e) sent = e.text end }),
			ui.editor({ key = "read", readOnly = true, text = "Run **both** checks" }),
			ui.editor({ key = "code", readOnly = true, language = "py", text = "return 3" }),
			ui.editor({ key = "plain", readOnly = true, language = "unheard-of", text = "return 3" }),
		})
	end,
}
"##;

#[test]
fn a_card_reads_markdown_and_code_formatted_and_writes_an_editor_as_a_field_of_lines() {
    let mut view = card("steps", STEPS);
    assert!(says(&view, "Run both checks"));
    let pixels = |view: &mut View, key: &str| {
        let part = attn_tile::part_key("phone", key);
        let drawn = view.host.runtime_mut().capture_subtree_pixels(&part);
        drawn.expect("the part is drawn").rgba().to_vec()
    };
    assert!(pixels(&mut view, "code") != pixels(&mut view, "plain"));

    tap(&mut view, "steps.input");
    view.typed("Lint", 4, 4);
    view.key("Enter", true, false);
    frames(&mut view);
    assert_eq!(field(&view), Some(("Lint\n".to_owned(), 5, 5)));
    assert!(says(&view, "holds [Lint\\n]"));
}

const HEARS_TOUCHES: &str = r#"
local ui = require("@rune/ui")
local heard = {}
return {
	render = function()
		return ui.touch({
			onTouch = function(e)
				table.insert(heard, `{e.phase} {if e.pen then "pen" else "finger"} {e.x}`)
			end,
		}, { ui.box({ w = 300, h = 200 }, { ui.text(table.concat(heard, ", "), { key = "heard" }) }) })
	end,
}
"#;

fn contact(id: u64, phase: i32, x: f32, time: f64) -> Contact {
    let (pen, size) = (false, 20.0);
    Contact {
        id,
        phase,
        x,
        y: 100.0,
        time,
        pen,
        size,
    }
}

#[test]
fn a_screen_hears_each_finger_and_pen_and_nothing_of_the_hand_that_writes() {
    let mut view = module("touches", HEARS_TOUCHES);
    view.shown(true);
    frames(&mut view);
    let pen = |phase, x, time| Contact {
        pen: true,
        size: 1.0,
        ..contact(1, phase, x, time)
    };
    let palm = |phase, x, time| Contact {
        size: 70.0,
        ..contact(3, phase, x, time)
    };
    view.contact(contact(2, 0, 10.0, 1.0));
    view.contact(pen(0, 20.0, 1.1));
    view.contact(contact(2, 1, 11.0, 1.2));
    view.contact(palm(0, 90.0, 1.2));
    view.contact(pen(1, 21.0, 1.3));
    view.contact(pen(2, 22.0, 1.4));
    view.contact(palm(2, 91.0, 1.5));
    view.contact(contact(2, 2, 12.0, 1.5));
    view.contact(palm(0, 92.0, 9.0));
    view.contact(contact(4, 0, 30.0, 9.0));
    view.contact(contact(4, 2, 31.0, 9.1));
    frames(&mut view);
    let heard = "down finger 10, cancel finger 10, down pen 20, move pen 21, up pen 22, \
                 down finger 30, up finger 31";
    assert!(says(&view, heard));
}

const PAGED: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local on = "p1"
local list = store.list("pages", "p1", { order = function(_, _, key) return { "all", key } end })
return {
	render = function()
		local said = if not store.read.loaded("pages", on) then "waiting" elseif store.read.value("pages", on) then "drawn" else "empty"
		return ui.col({}, {
			ui.text(`{on} {said} {list:len()}`, { key = "said" }),
			ui.button({ key = "turn", label = "Turn", onPress = function() on = "p" .. (tonumber(string.sub(on, 2)) :: number + 1) end }),
		})
	end,
}
"#;

fn wants(view: &mut View) -> Vec<Value> {
    let asked = view.take_asks().unwrap_or("[]".into());
    let asked: Vec<Value> = serde_json::from_str(&asked).unwrap();
    asked.into_iter().map(|ask| ask["wants"].clone()).collect()
}

#[test]
fn a_screen_asks_once_for_each_page_it_reads_and_takes_none_for_empty_until_it_arrives() {
    let mut view = module("paged", PAGED);
    let page = |n: i32| json!({"path": ["paged", "pages", format!("p{n}")], "withheld": true});
    feed(&mut view, "paged", true, &json!([page(1), page(2)]));
    view.shown(true);
    frames(&mut view);
    assert!(says(&view, "p1 waiting 0"));
    assert_eq!(wants(&mut view), [json!([["pages", "p1"]])]);
    frames(&mut view);
    assert_eq!(wants(&mut view), Vec::<Value>::new());

    let given = json!([
        {"path": ["paged", "pages", "p1"]},
        {"path": ["paged", "pages", "p1", "a"], "value": {"x": 1}},
    ]);
    feed(&mut view, "paged", false, &given);
    frames(&mut view);
    assert!(says(&view, "p1 drawn 1"));

    tap(&mut view, "turn");
    frames(&mut view);
    assert!(says(&view, "p2 waiting 1"));
    assert_eq!(wants(&mut view), [json!([["pages", "p2"]])]);
    tap(&mut view, "turn");
    frames(&mut view);
    assert!(says(&view, "p3 empty 1"));
    assert_eq!(wants(&mut view), [json!([["pages", "p3"]])]);

    feed(&mut view, "paged", false, &json!([page(3)]));
    frames(&mut view);
    assert!(says(&view, "p3 waiting 1"));
    assert_eq!(wants(&mut view), Vec::<Value>::new());
}

#[test]
fn a_page_that_arrives_with_a_reconnect_stays_whether_it_was_withheld_or_empty_before() {
    let item = json!([{"path": ["paged", "pages", "p1", "a"], "value": {"x": 1}}]);
    for before in [json!({"withheld": true}), json!({"value": {}})] {
        let mut view = module("paged", PAGED);
        let mut page = json!({"path": ["paged", "pages", "p1"]});
        (page.as_object_mut().unwrap()).extend(before.as_object().unwrap().clone());
        feed(&mut view, "paged", true, &json!([page]));
        view.shown(true);
        frames(&mut view);
        feed(&mut view, "paged", true, &item);
        frames(&mut view);
        assert!(says(&view, "p1 drawn 1"), "after {before}");
    }
}

#[test]
fn a_message_whose_screen_the_person_left_takes_no_picture_once_they_are_back() {
    let mut view = module("says", SAYS);
    view.set_fits(false, false);
    view.shown(true);
    feed(&mut view, "says", true, &json!([]));
    frames(&mut view);
    view.take_asks();
    tap(&mut view, "say");
    let asked = view.take_asks().expect("the app does not have the message");
    assert!(asked.contains("awaits_picture"), "{asked}");
    view.shown(false);
    view.shown(true);
    for _ in 0..200 {
        view.frame();
    }
    assert_eq!(view.take_asks(), None);
}

const NAMES: &str = r#"
local ui = require("@rune/ui")
local rows, drags = 0, 0
return {
	render = function()
		return ui.col({ gap = 12 }, {
			ui.text(`{rows} rows, {drags} drags`, { key = "said" }),
			ui.text("ag-7yd2rk built it", { key = "passive" }),
			ui.text("2026-01-02, Re-Read", { key = "none" }),
			ui.row({ key = "row", role = "button", label = "The row", h = 30, onPress = function() rows += 1 end }, {
				ui.text("s-8yn82w", { key = "held" }),
			}),
			ui.button({ key = "button", label = "ag-7yd2rk", onPress = function() rows += 1 end }),
			ui.editor({ key = "read", readOnly = true, text = "WRITTEN" }),
			ui.box({ key = "handle", h = 30, onDrag = function(e) if e.phase == "up" then drags += 1 end end }, {
				ui.text("s-8yn82w", { key = "dragged" }),
			}),
			ui.field({ key = "field", label = "Seed" }),
		})
	end,
}
"#;

fn held(view: &mut View, (x, y): (f32, f32)) {
    view.touch(1, 0, x, y, 0.0);
    for _ in 0..60 {
        view.frame();
    }
    view.touch(1, 2, x, y, 1.0);
    frames(view);
}

/// What the person's touches named since the last call, and whether each was a hold.
fn named(view: &mut View) -> Vec<(String, bool)> {
    let asked = view
        .take_asks()
        .map_or(json!([]), |asks| serde_json::from_str(&asks).unwrap());
    (asked.as_array().unwrap().iter())
        .map(|ask| {
            assert!(ask["command"].is_null(), "{ask}");
            let said = |field: &str| ask[field].as_str().unwrap().to_owned();
            (said("named"), ask["held"].as_bool().unwrap())
        })
        .collect()
}

#[test]
fn a_tap_on_an_id_in_a_list_opens_the_row_that_holds_it() {
    let mut view = module(
        "listed",
        r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local opened = "none"
local rows = store.list("rows", {
	order = function(_, _, key) return { "all", key } end,
	row = function(item, _, at) return ui.listRow({ key = at.key, title = item.title }) end,
})
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.text(`opened {opened}`),
			ui.list({ key = "list", from = rows, onOpen = function(e) opened = e.key end }),
		})
	end,
}
"#,
    );
    let rows = json!([
        {"path": ["listed", "rows", "first"], "value": {"title": "s-8yn82w"}},
        {"path": ["listed", "rows", "second"], "value": {"title": "read-only login"}},
    ]);
    feed(&mut view, "listed", true, &rows);
    view.resize(390.0, 700.0, 1.0);
    view.shown(true);
    frames(&mut view);
    for (word, key) in [("s-8yn82w", "first"), ("read-only", "second")] {
        let links = view.host.runtime().links(&format!("attn-word:{word}"));
        let [x, y, w, h] = links.last().unwrap_or_else(|| panic!("no {word}")).lines[0];
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        view.touch(1, 0, x, y, 0.0);
        view.touch(1, 2, x, y, 0.05);
        frames(&mut view);
        assert!(says(&view, &format!("opened {key}")), "{word}");
    }
}

#[test]
fn a_touch_on_an_id_goes_to_the_phone_app_or_to_the_control_that_holds_it() {
    let written = "See s-8yn82w, [the fix](attn://seed/s-8yn82w) and \
                   [Heron](http://attn.localhost/#session/3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f)";
    let mut view = module("names", &NAMES.replace("WRITTEN", written));
    view.resize(390.0, 700.0, 1.0);
    view.shown(true);
    frames(&mut view);
    let part = |view: &View, key: &str| {
        let element = (view.host.runtime().elements().into_iter())
            .find(|element| element.key.as_deref() == Some(&attn_tile::part_key("phone", key)));
        let [x, y, _, h] = element.unwrap_or_else(|| panic!("no {key}")).rect;
        (x + 12.0, y + h / 2.0)
    };
    let tapped = |view: &mut View, (x, y): (f32, f32)| {
        view.touch(1, 0, x, y, 0.0);
        view.touch(1, 2, x, y, 0.05);
        frames(view);
    };

    let passive = part(&view, "passive");
    tapped(&mut view, passive);
    let at = json!([passive.0, passive.1]);
    let asked_at = asked(&mut view);
    assert_eq!(asked_at["named"], "ag-7yd2rk");
    assert_eq!((&asked_at["held"], &asked_at["at"]), (&json!(false), &at));
    let none = part(&view, "none");
    tapped(&mut view, none);
    assert_eq!(named(&mut view), []);

    for (rows, key, id) in [(1, "held", "s-8yn82w"), (2, "button", "ag-7yd2rk")] {
        let at = match key {
            "button" => view
                .host
                .runtime()
                .find(&attn_tile::part_key("phone", key))
                .unwrap(),
            _ => part(&view, key),
        };
        tapped(&mut view, at);
        assert!(
            says(&view, &format!("{rows} rows")),
            "a tap presses what holds the id"
        );
        assert_eq!(named(&mut view), []);
        held(&mut view, at);
        assert_eq!(named(&mut view), [(id.to_owned(), true)]);
        assert!(
            says(&view, &format!("{rows} rows")),
            "a hold presses nothing"
        );
    }

    let (x, y) = part(&view, "dragged");
    view.touch(1, 0, x, y, 0.0);
    for step in 1..=8 {
        view.touch(1, 1, x + 5.0 * step as f32, y, 0.02 * f64::from(step));
        view.frame();
    }
    view.touch(1, 2, x + 40.0, y, 0.2);
    frames(&mut view);
    assert!(
        says(&view, "1 drags"),
        "a drag that starts on an id is the script's"
    );
    assert_eq!(named(&mut view), []);

    let link = |view: &View, href: &str| {
        let links = view.host.runtime().links(href);
        let [x, y, w, h] = links.last().unwrap_or_else(|| panic!("no {href}")).lines[0];
        (x + w / 2.0, y + h / 2.0)
    };
    let bare = link(&view, "attn-word:s-8yn82w");
    tapped(&mut view, bare);
    assert_eq!(named(&mut view), [("s-8yn82w".to_owned(), false)]);
    for href in [
        "attn://seed/s-8yn82w",
        "http://attn.localhost/#session/3f9a2c4e-8b1d-4c6e-9a7f-2d5e8c1b4a6f",
    ] {
        let at = link(&view, href);
        held(&mut view, at);
        assert_eq!(named(&mut view), [(href.to_owned(), true)]);
        tapped(&mut view, at);
        let opened = asked(&mut view);
        assert_eq!(opened["command"], "link.open");
        assert_eq!(opened["args"]["url"], href);
    }
}
