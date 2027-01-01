#[expect(
    dead_code,
    reason = "shared test harness module; each integration test uses a subset"
)]
mod world;

use std::collections::BTreeMap;
use std::time::Duration;

use attn_tile::store::{Change, path};
use attn_tile::{Data, Report, part_key};
use world::{Window, World};

const ITEMS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn = require("@attn/attn")

local said = "nothing"
local items = store.of("t").list("items", {
	order = function(it, read)
		if it.hidden then
			return nil
		end
		if read.value("by") == "name" then
			return { "shown", it.name, it.id }
		end
		return { "shown", it.rank, it.id }
	end,
	row = function(it, read, at)
		return ui.text((if at.selected then "at " else "") .. "item " .. it.name, {})
	end,
})

return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.text("said " .. said, {}),
			ui.text(items:count("shown") .. " shown", {}),
			ui.list({ key = "items", from = items, onOpen = function(event)
				local done = attn.run("session show", { id = event.key })
				said = done.outcome .. " " .. event.key .. " " .. (done.reason or "")
			end }),
		})
	end,
}
"#;

fn item(name: &str, rank: i64) -> Change {
    Change::put(
        vec!["t".into(), "items".into(), format!("id-{name}")],
        Data::Map(
            [
                ("id".to_owned(), Data::from(format!("id-{name}"))),
                ("name".to_owned(), Data::from(name)),
                ("rank".to_owned(), Data::Integer(rank)),
            ]
            .into(),
        ),
    )
}

fn said(window: &Window) -> String {
    window.rt.accessibility_json().to_string()
}

fn order(window: &Window) -> Vec<String> {
    let text = said(window);
    let mut at: Vec<(usize, String)> = ["ash", "birch", "cedar", "dogwood"]
        .iter()
        .filter_map(|name| Some((text.find(&format!("item {name}"))?, (*name).to_owned())))
        .collect();
    at.sort();
    at.into_iter().map(|(_, name)| name).collect()
}

/// What the `items` screen's script raised.
fn raised(window: &Window) -> Option<String> {
    (window.world().scripts.raised(&"items".to_owned())).map(|raised| raised.text)
}

fn loaded() -> Window {
    let mut window = Window::screen("items", ITEMS);
    window.update(|world| {
        world.scripts.apply(vec![
            item("ash", 3),
            item("birch", 1),
            item("cedar", 2),
            Change::put(path(&["t", "by"]), Data::from("rank")),
        ])
    });
    window.frames(3);
    window
}

#[test]
fn a_screen_lists_kept_items_in_its_order_and_moves_one_that_changes() {
    let mut window = loaded();
    assert_eq!(order(&window), ["birch", "cedar", "ash"]);
    assert!(said(&window).contains("3 shown"), "{}", said(&window));

    window.update(|world| world.scripts.apply(vec![item("ash", 0)]));
    window.frames(2);
    assert_eq!(order(&window), ["ash", "birch", "cedar"]);

    window.update(|world| {
        world.scripts.apply(vec![Change::remove(vec![
            "t".into(),
            "items".into(),
            "id-birch".into(),
        ])])
    });
    window.frames(2);
    assert_eq!(order(&window), ["ash", "cedar"]);
    assert!(said(&window).contains("2 shown"), "{}", said(&window));
}

#[test]
fn a_value_every_item_reads_places_every_item_again_and_the_order_follows_it() {
    let mut window = loaded();
    window.update(|world| {
        world
            .scripts
            .apply(vec![Change::put(path(&["t", "by"]), Data::from("name"))])
    });
    window.frames(2);
    assert_eq!(order(&window), ["ash", "birch", "cedar"]);
    let keys = window.world().scripts.order(&"items".to_owned());
    assert_eq!(
        keys.as_deref(),
        Some(&["id-ash".to_owned(), "id-birch".into(), "id-cedar".into()][..])
    );
}

#[test]
fn a_failing_order_function_leaves_its_item_out_and_places_the_rest() {
    let source = ITEMS.replace(
        "\t\tif it.hidden then",
        "\t\tif it.name == \"birch\" then\n\t\t\terror(\"no rank\")\n\t\tend\n\t\tif it.hidden then",
    );
    let mut window = Window::screen("items", &source);
    window.update(|world| {
        world
            .scripts
            .apply(vec![item("ash", 3), item("birch", 1), item("cedar", 2)])
    });
    window.frames(3);
    assert_eq!(order(&window), ["cedar", "ash"]);
    let reports = window.world_mut().scripts.reports();
    assert!(
        matches!(
            reports.as_slice(),
            [Report { problem: Some(problem), line: Some(10), .. }] if problem.contains("no rank")
        ),
        "{reports:?}"
    );
}

#[test]
fn a_hidden_screen_keeps_its_order_current_without_drawing_rows() {
    let mut window = loaded();
    window.update(|world| {
        world.shown.clear();
        world.scripts.apply(vec![item("cedar", 0)]);
    });
    window.frames(2);
    let keys = window.world().scripts.order(&"items".to_owned());
    assert_eq!(
        keys.as_deref(),
        Some(&["id-cedar".to_owned(), "id-birch".into(), "id-ash".into()][..])
    );
    assert!(!said(&window).contains("item cedar"), "{}", said(&window));
}

#[test]
fn a_command_runs_from_the_persons_key_and_the_screen_shows_its_outcome() {
    let mut window = loaded();
    let (x, y) = window
        .rt
        .find(&part_key("items", "items"))
        .expect("the list is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(1);
    for key in [rune::Key::Down, rune::Key::Enter] {
        window.rt.key(rune::KeyEvent {
            key,
            mods: rune::Mods::default(),
        });
        window.frames(1);
    }
    let called = std::mem::take(&mut window.world_mut().called);
    let [call] = <[_; 1]>::try_from(called).expect("one command ran");
    assert_eq!(call.command, "session show");
    assert_eq!(
        call.args,
        Data::Map([("id".to_owned(), Data::from("id-birch"))].into())
    );
    call.outcome
        .refused("the agent is on a machine that is off");
    window.frames(2);
    assert!(
        said(&window).contains("said refused id-birch the agent is on a machine that is off"),
        "{}",
        said(&window)
    );
}

#[test]
fn a_command_run_while_a_screen_draws_is_refused_with_the_modules_line() {
    let source = ITEMS.replace(
        "\treturn ui.col({ grow = 1 }, {",
        "\ttask.spawn(function() attn.run(\"session show\", { id = \"id-ash\" }) end)\n\t\treturn ui.col({ grow = 1 }, {",
    );
    let mut window = Window::screen("items", &source);
    window.frames(2);
    let reports = window.world_mut().scripts.reports();
    assert!(
        matches!(
            reports.as_slice(),
            [Report { problem: Some(problem), line: Some(_), .. }]
                if problem.contains("not while it draws or orders a list")
        ),
        "{reports:?}"
    );
    assert!(window.world().called.is_empty());
}

#[test]
fn an_item_is_read_only_and_a_write_is_reported_with_the_modules_line() {
    let source = ITEMS.replace(
        "\t\tif it.hidden then",
        "\t\tit.rank = 0\n\t\tif it.hidden then",
    );
    let mut window = Window::screen("items", &source);
    window.update(|world| world.scripts.apply(vec![item("ash", 3)]));
    window.frames(2);
    let reports = window.world_mut().scripts.reports();
    assert!(
        matches!(
            reports.as_slice(),
            [Report { problem: Some(problem), line: Some(9), .. }]
                if problem.contains("readonly")
        ),
        "{reports:?}"
    );
}

const SESSIONS: &str = include_str!("../../../../internal/modules/builtin/sessions/sessions.luau");
const BESIDE: [(&str, &str); 5] = [
    (
        "rules.luau",
        include_str!("../../../../internal/modules/builtin/sessions/rules.luau"),
    ),
    (
        "desktops.luau",
        include_str!("../../../../internal/modules/builtin/sessions/desktops.luau"),
    ),
    (
        "groups.luau",
        include_str!("../../../../internal/modules/builtin/sessions/groups.luau"),
    ),
    (
        "tree.luau",
        include_str!("../../../../internal/modules/builtin/sessions/tree.luau"),
    ),
    (
        "row.luau",
        include_str!("../../../../internal/modules/builtin/sessions/row.luau"),
    ),
];

fn session(id: &str, hidden: bool) -> Change {
    Change::put(
        vec!["attn".into(), "sessions".into(), id.into()],
        Data::Map(
            [
                ("id".to_owned(), Data::from(id)),
                ("label".to_owned(), Data::from(id)),
                ("agent".to_owned(), Data::from("claude")),
                ("state".to_owned(), Data::from("idle")),
                ("hidden".to_owned(), Data::Bool(hidden)),
            ]
            .into(),
        ),
    )
}

#[test]
fn the_shipped_sessions_screen_lists_a_hidden_session_only_in_queue_mode_with_hidden_shown() {
    let setting = |key: &str, on: bool| {
        Change::put(path(&["attn", "settings", key]), Data::from(on.to_string()))
    };
    let mut window = Window::screen_beside("sessions", SESSIONS, &BESIDE);
    window.update(|world| {
        world.scripts.apply(vec![
            session("placed", false),
            session("hidden", true),
            Change::put(
                path(&["attn", "placements", "placed"]),
                Data::Map(
                    [
                        ("desktop".to_owned(), Data::from("d1")),
                        ("order".to_owned(), Data::Integer(0)),
                    ]
                    .into(),
                ),
            ),
            Change::put(
                path(&["attn", "desktops", "d1"]),
                Data::Map(
                    [
                        ("order_key".to_owned(), Data::from("a0")),
                        ("slot".to_owned(), Data::Integer(1)),
                    ]
                    .into(),
                ),
            ),
            setting("queue_mode_enabled", false),
            setting("queue_show_hidden_sessions", true),
        ])
    });
    window.frames(3);
    let keys = |window: &Window| window.world().scripts.order(&"sessions".to_owned());
    assert_eq!(keys(&window).as_deref(), Some(&["placed".to_owned()][..]));

    window.update(|world| {
        world
            .scripts
            .apply(vec![setting("queue_mode_enabled", true)])
    });
    window.frames(3);
    assert_eq!(
        keys(&window).as_deref(),
        Some(&["placed".to_owned(), "hidden".into()][..])
    );
}

#[test]
fn the_shipped_sessions_screen_lists_a_bot_session_only_while_bots_is_off() {
    let setting = |key: &str, on: bool| {
        Change::put(path(&["attn", "settings", key]), Data::from(on.to_string()))
    };
    let placed = |id: &str, order: i64| {
        Change::put(
            path(&["attn", "placements", id]),
            Data::Map(
                [
                    ("desktop".to_owned(), Data::from("d1")),
                    ("order".to_owned(), Data::Integer(order)),
                ]
                .into(),
            ),
        )
    };
    let mut window = Window::screen_beside("sessions", SESSIONS, &BESIDE);
    window.update(|world| {
        world.scripts.apply(vec![
            session("regular", false),
            Change::put(
                path(&["attn", "sessions", "s-ledger"]),
                Data::Map(
                    [
                        ("id".to_owned(), Data::from("s-ledger")),
                        ("label".to_owned(), Data::from("Ledger")),
                        ("agent".to_owned(), Data::from("claude")),
                        ("state".to_owned(), Data::from("idle")),
                        ("bot".to_owned(), Data::from("ledger")),
                        ("turn_owed".to_owned(), Data::Bool(true)),
                    ]
                    .into(),
                ),
            ),
            placed("regular", 0),
            placed("s-ledger", 1),
            Change::put(
                path(&["attn", "desktops", "d1"]),
                Data::Map(
                    [
                        ("order_key".to_owned(), Data::from("a0")),
                        ("slot".to_owned(), Data::Integer(1)),
                    ]
                    .into(),
                ),
            ),
            setting("queue_mode_enabled", true),
            setting("chat_agents_enabled", true),
            setting("bots_enabled", false),
        ])
    });
    window.frames(3);
    let keys = |window: &Window| window.world().scripts.order(&"sessions".to_owned());
    assert_eq!(
        keys(&window).as_deref(),
        Some(&["s-ledger".to_owned(), "regular".into()][..])
    );

    window.update(|world| world.scripts.apply(vec![setting("bots_enabled", true)]));
    window.frames(3);
    assert_eq!(keys(&window).as_deref(), Some(&["regular".to_owned()][..]));

    window.update(|world| {
        world
            .scripts
            .apply(vec![setting("chat_agents_enabled", false)])
    });
    window.frames(3);
    assert_eq!(
        keys(&window).as_deref(),
        Some(&["s-ledger".to_owned(), "regular".into()][..])
    );
}

#[test]
fn the_shipped_sessions_screen_draws_simple_rows_without_desktop_data_and_opens_with_agent_open() {
    let mut window = Window::screen_beside("sessions", SESSIONS, &BESIDE);
    window.update(|world| {
        world.scripts.apply(vec![
            Change::put(
                path(&["attn", "sessions", "placed"]),
                Data::Map(
                    [
                        ("id".to_owned(), Data::from("placed")),
                        ("label".to_owned(), Data::from("placed")),
                        ("agent".to_owned(), Data::from("claude")),
                        ("state".to_owned(), Data::from("waiting_input")),
                        ("turn_owed".to_owned(), Data::Bool(true)),
                    ]
                    .into(),
                ),
            ),
            Change::put(
                path(&["attn", "placements", "placed"]),
                Data::Map(
                    [
                        ("desktop".to_owned(), Data::from("d1")),
                        ("order".to_owned(), Data::Integer(0)),
                    ]
                    .into(),
                ),
            ),
            Change::put(
                path(&["attn", "settings", "sidebar_harness_logos_enabled"]),
                Data::from("true"),
            ),
        ])
    });
    window.frames(3);
    let tree = said(&window);
    assert!(tree.contains("Open placed"), "{tree}");
    assert!(tree.contains("1 waiting"), "{tree}");
    assert!(!tree.contains("script failed"), "{tree}");
    let (x, y) = window
        .rt
        .find(&part_key("sessions", "agents/placed"))
        .expect("the agent's row is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(2);
    let called: Vec<String> = std::mem::take(&mut window.world_mut().called)
        .into_iter()
        .map(|call| call.command)
        .collect();
    assert_eq!(called, ["agent.open"]);
}

#[test]
fn closed_ui_menu_accepts_width_and_ui_keys_keeps_a_keyed_scrolling_column_scrollable() {
    let script = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		local rows = {
			ui.row({ key = "jump", h = 20, role = "button", label = "jump", onPress = function()
				attn.scrollIntoView("row.35")
			end }, { ui.text("jump", { size = 12 }) }),
		}
		for i = 1, 40 do
			table.insert(rows, ui.row({ key = "row." .. i, h = 24 }, { ui.text("Row " .. i, { size = 13 }) }))
		end
		table.insert(rows, ui.menu({ key = "m", anchor = "jump", open = false, width = 220, items = {} }))
		return ui.keys({
			key = "k",
			keys = { { "j", "jump" } },
			onKey = function()
				attn.scrollIntoView("row.35")
			end,
		}, {
			ui.col({ key = "scroll", grow = 1, w = "full", h = "full", scrollY = true }, rows),
		})
	end,
}
"#;
    let mut window = Window::screen("scroll-menu", script);
    window.frames(3);
    let tree_text = said(&window);
    assert!(!tree_text.contains("script failed"), "{tree_text}");
    let scroll_y = |window: &Window| -> f64 {
        let tree = window.tree();
        let node = find(&tree, "tile.scroll-menu.render")
            .unwrap_or_else(|| panic!("keys scroll container drawn: {tree}"));
        node["scroll"][1]
            .as_f64()
            .expect("the wrapped column scrolls")
    };
    assert_eq!(scroll_y(&window), 0.0);
    let tree = window.tree();
    let bounds = &find(&tree, &part_key("scroll-menu", "jump")).expect("jump button")["bounds"];
    let at = |i: usize| bounds[i].as_f64().expect("bounds") as f32;
    let (x, y) = (at(0) + at(2) / 2.0, at(1) + at(3) / 2.0);
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(30);
    assert!(
        scroll_y(&window) > 0.0,
        "keyed scrolling col inside ui.keys must scroll: {}",
        scroll_y(&window)
    );
}

const AGES: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local items = store.of("t").list("items", {
	order = function(it, read)
		return { "all", it.id }
	end,
	row = function(it, read, at)
		return ui.text(it.id .. " " .. math.floor(read.since(it.at) / 60) .. "m ago", {})
	end,
})
return {
	render = function()
		return ui.list({ key = "items", from = items })
	end,
}
"#;

#[test]
fn a_row_that_shows_an_age_draws_it_again_when_the_minute_turns() {
    let mut window = Window::screen("ages", AGES);
    window.update(|world| {
        world.scripts.set_now("2026-12-19T10:05:00Z");
        world.scripts.apply(vec![Change::put(
            vec!["t".into(), "items".into(), "a".into()],
            Data::Map(
                [
                    ("id".to_owned(), Data::from("a")),
                    ("at".to_owned(), Data::from("2026-12-19T10:00:00Z")),
                ]
                .into(),
            ),
        )])
    });
    window.frames(3);
    assert!(said(&window).contains("a 5m ago"), "{}", said(&window));

    window.update(|world| world.scripts.set_now("2026-12-19T10:06:00Z"));
    window.frames(3);
    assert!(said(&window).contains("a 6m ago"), "{}", said(&window));
}

const AGE_IN_RENDER: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
return {
	render = function()
		return ui.text(math.floor(store.read.since("2026-12-19T10:00:00Z") / 60) .. "m ago", {})
	end,
}
"#;

#[test]
fn a_render_that_shows_an_age_draws_it_again_when_the_minute_turns() {
    let mut window = Window::screen("ages", AGE_IN_RENDER);
    window.update(|world| world.scripts.set_now("2026-12-19T10:05:00Z"));
    window.frames(3);
    assert!(said(&window).contains("5m ago"), "{}", said(&window));

    window.update(|world| world.scripts.set_now("2026-12-19T10:06:00Z"));
    window.frames(3);
    assert!(said(&window).contains("6m ago"), "{}", said(&window));
}

const AGES_BEHIND_A_BUTTON: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local shown = true
local renders = 0
local items = store.of("t").list("items", {
	order = function(it, read)
		return { "all", it.id }
	end,
	row = function(it, read, at)
		return ui.text(it.id .. " " .. math.floor(read.since(it.at) / 60) .. "m ago", {})
	end,
})
return {
	render = function()
		renders += 1
		local children = {
			ui.text("renders " .. renders, {}),
			ui.button({ label = "Hide", onPress = function()
				shown = false
			end }),
		}
		if shown then
			table.insert(children, ui.list({ key = "items", from = items }))
		end
		return ui.col({ grow = 1 }, children)
	end,
}
"#;

#[test]
fn a_list_no_longer_drawn_stops_drawing_the_screen_again_each_minute() {
    let mut window = Window::screen("ages", AGES_BEHIND_A_BUTTON);
    window.update(|world| {
        world.scripts.set_now("2026-12-19T10:05:00Z");
        world.scripts.apply(vec![Change::put(
            vec!["t".into(), "items".into(), "a".into()],
            Data::Map(
                [
                    ("id".to_owned(), Data::from("a")),
                    ("at".to_owned(), Data::from("2026-12-19T10:00:00Z")),
                ]
                .into(),
            ),
        )])
    });
    window.frames(3);
    assert!(said(&window).contains("a 5m ago"), "{}", said(&window));

    let hide = window
        .rt
        .elements()
        .into_iter()
        .find(|e| e.label.as_deref() == Some("Hide"))
        .expect("the Hide button is drawn");
    let [x, y, w, h] = hide.rect;
    window.rt.pointer_down(x + w / 2.0, y + h / 2.0);
    window.rt.pointer_up(x + w / 2.0, y + h / 2.0);
    window.frames(3);
    assert!(!said(&window).contains("m ago"), "{}", said(&window));
    let before = said(&window);

    window.update(|world| world.scripts.set_now("2026-12-19T10:06:00Z"));
    window.frames(3);
    assert_eq!(
        said(&window),
        before,
        "the screen draws nothing new when the minute turns"
    );
}

const ROW_RUNS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn = require("@attn/attn")
local items = store.of("t").list("items", {
	order = function(it, read)
		return { "all", it.id }
	end,
	row = function(it, read, at)
		task.spawn(function()
			attn.run("session show", { id = it.id })
		end)
		return ui.text(it.id, {})
	end,
})
return {
	render = function()
		return ui.list({ key = "items", from = items })
	end,
}
"#;

#[test]
fn a_command_run_while_a_row_is_built_is_refused_with_the_modules_line() {
    let mut window = Window::screen("rows", ROW_RUNS);
    window.update(|world| world.scripts.apply(vec![item("ash", 1)]));
    window.frames(3);
    let reports = window.world_mut().scripts.reports();
    assert!(
        matches!(
            reports.as_slice(),
            [Report { problem: Some(problem), line: Some(_), .. }]
                if problem.contains("not while it draws or orders a list")
        ),
        "{reports:?}"
    );
    assert!(window.world().called.is_empty());
}

fn many(window: &mut Window, n: i64) {
    window.update(|world| {
        world.scripts.apply(
            (0..n)
                .map(|i| item(&format!("i{i:02}"), i))
                .chain([Change::put(path(&["t", "by"]), Data::from("rank"))])
                .collect(),
        )
    });
    window.frames(3);
}

fn list_node(node: &serde_json::Value) -> Option<&serde_json::Value> {
    if node["key"] == part_key("items", "items") {
        return Some(node);
    }
    node["children"].as_array()?.iter().find_map(list_node)
}

fn cursor_and_scroll(window: &Window) -> (Option<String>, serde_json::Value) {
    let tree = window.tree();
    let list = list_node(&tree).expect("the list is drawn").clone();
    let rows = list["children"][0]["children"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let at = rows
        .iter()
        .filter_map(|row| row["name"].as_str())
        .find_map(|name| {
            name.split_once("at ")
                .map(|(_, rest)| rest.rsplit(' ').next().unwrap_or("").to_owned())
        });
    (at, list["scroll"][1].clone())
}

#[test]
fn a_new_version_of_the_screen_keeps_the_lists_cursor_and_scroll() {
    let mut window = Window::screen("items", ITEMS);
    many(&mut window, 40);
    let (x, y) = window
        .rt
        .find(&part_key("items", "items"))
        .expect("the list is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(1);
    for _ in 0..30 {
        window.rt.key(rune::KeyEvent {
            key: rune::Key::Down,
            mods: rune::Mods::default(),
        });
        window.frames(1);
    }
    window.frames(2);
    let before = cursor_and_scroll(&window);
    assert_eq!(before.0.as_deref(), Some("i29"), "{}", said(&window));
    assert_ne!(before.1, 0.0, "the list scrolled: {}", said(&window));

    let applied = ITEMS.replace("\"item \" .. it.name", "\"entry \" .. it.name");
    window.update(|world| {
        world.screens[0].2 = std::sync::Arc::new(std::collections::BTreeMap::from([(
            world::SCREEN.to_owned(),
            applied,
        )]))
    });
    window.frames(3);
    assert!(said(&window).contains("entry i29"), "{}", said(&window));
    assert_eq!(cursor_and_scroll(&window), before, "{}", said(&window));
}

const HEADED: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")

local items
items = store.of("t").list("items", {
	order = function(it, read)
		return { if it.rank % 2 == 0 then "even" else "odd", it.rank, it.id }
	end,
	row = function(it, read, at)
		return ui.text((if at.selected then "at " else "") .. "item " .. it.name, {})
	end,
	head = function(section)
		return ui.text("head " .. section .. " " .. items:count(section), {})
	end,
})

return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.text("sections " .. table.concat(items:sections(), ","), {}),
			ui.list({ key = "items", from = items }),
		})
	end,
}
"#;

fn lines(window: &Window) -> Vec<String> {
    let tree = window.tree();
    let list = list_node(&tree).expect("the list is drawn").clone();
    (list["children"][0]["children"]
        .as_array()
        .cloned()
        .unwrap_or_default())
    .iter()
    .filter_map(|row| row["name"].as_str().map(str::to_owned))
    .collect()
}

#[test]
fn a_list_with_a_head_function_shows_each_sections_head_in_its_one_scroll() {
    let mut window = Window::screen("items", HEADED);
    window.update(|world| {
        world.scripts.apply(vec![
            item("ash", 3),
            item("birch", 2),
            item("cedar", 1),
            item("dogwood", 4),
        ])
    });
    window.frames(3);
    assert_eq!(
        lines(&window),
        [
            "head even 2",
            "item birch",
            "item dogwood",
            "head odd 2",
            "item cedar",
            "item ash"
        ]
    );
    assert!(
        said(&window).contains("sections even,odd"),
        "{}",
        said(&window)
    );

    let (x, y) = window
        .rt
        .find(&part_key("items", "items"))
        .expect("the list is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(1);
    for _ in 0..3 {
        window.rt.key(rune::KeyEvent {
            key: rune::Key::Down,
            mods: rune::Mods::default(),
        });
        window.frames(1);
    }
    assert!(
        lines(&window).contains(&"at item cedar".to_owned()),
        "the cursor walks items, not heads: {:?}",
        lines(&window)
    );

    window.update(|world| {
        world
            .scripts
            .apply(vec![item("birch", 5), item("dogwood", 7)])
    });
    window.frames(3);
    assert_eq!(
        lines(&window),
        [
            "head odd 4",
            "at item cedar",
            "item ash",
            "item birch",
            "item dogwood"
        ]
    );
    assert!(said(&window).contains("sections odd"), "{}", said(&window));
}

#[test]
fn an_item_taken_away_while_its_list_is_placed_again_leaves_it_across_a_new_version() {
    let placed_over_turns = ITEMS.replace(
        "if it.hidden then",
        "local t0 = os.clock()\n\t\twhile os.clock() - t0 < 0.003 do end\n\t\tif it.hidden then",
    );
    let mut window = Window::screen("items", &placed_over_turns);
    window.update(|world| {
        world.scripts.apply(vec![
            item("ash", 3),
            item("birch", 1),
            item("cedar", 2),
            item("dogwood", 4),
            Change::put(path(&["t", "by"]), Data::from("rank")),
        ])
    });
    window.frames(20);
    assert_eq!(order(&window), ["birch", "cedar", "ash", "dogwood"]);

    window.update(|world| {
        world.scripts.apply(vec![
            Change::put(path(&["t", "by"]), Data::from("name")),
            Change::remove(path(&["t", "items", "id-dogwood"])),
        ])
    });
    let applied = placed_over_turns.replace("\"item \" .. it.name", "\"entry \" .. it.name");
    window.update(|world| {
        world.screens[0].2 = std::sync::Arc::new(std::collections::BTreeMap::from([(
            world::SCREEN.to_owned(),
            applied,
        )]))
    });
    window.frames(20);
    let mut shown = lines(&window);
    shown.sort();
    assert_eq!(
        shown,
        ["entry ash", "entry birch", "entry cedar"],
        "{}",
        said(&window)
    );
}

#[test]
fn an_item_taken_away_leaves_its_list_at_once_while_the_others_wait_for_their_place() {
    let one_item_a_turn = ITEMS.replace(
        "if it.hidden then",
        "local t0 = os.clock()\n\t\twhile os.clock() - t0 < 0.006 do end\n\t\tif it.hidden then",
    );
    let mut window = Window::screen("items", &one_item_a_turn);
    window.update(|world| {
        world.scripts.apply(vec![
            item("ash", 3),
            item("birch", 1),
            item("cedar", 2),
            Change::put(path(&["t", "by"]), Data::from("rank")),
        ])
    });
    window.frames(1);
    window.frames_until_placed();
    window.frames(1);
    assert_eq!(order(&window), ["birch", "cedar", "ash"]);

    window.update(|world| {
        world.scripts.apply(vec![
            Change::put(path(&["t", "by"]), Data::from("name")),
            Change::remove(path(&["t", "items", "id-cedar"])),
        ])
    });
    window.frames(1);
    assert!(window.world().scripts.placing(), "the others still wait");
    assert_eq!(raised(&window), None);
    assert_eq!(order(&window), ["birch", "ash"]);
    assert!(said(&window).contains("2 shown"), "{}", said(&window));

    window.frames_until_placed();
    window.frames(1);
    assert_eq!(raised(&window), None);
    assert_eq!(order(&window), ["ash", "birch"]);
}

#[test]
fn a_screen_that_owes_drawing_time_draws_no_row_or_head_for_an_item_taken_away() {
    let named = HEADED.replace("items:count(section)", "items:items(section, 1)[1].name");
    let mut window = Window::screen("items", &named);
    window.update(|world| world.scripts.apply(vec![item("ash", 1), item("cedar", 2)]));
    window.frames(1);
    window.frames_until_placed();
    let owe = |window: &mut Window, change: Change| {
        window.update(|world| {
            world.update_ms = 16.0;
            world.scripts.apply(vec![change]);
        });
        window.frames(1);
    };
    for rank in 2..12 {
        owe(&mut window, item("cedar", 2 * rank));
    }
    assert_eq!(
        lines(&window),
        ["head even cedar", "item cedar", "head odd ash", "item ash"]
    );
    let turns = window.stats("items").turns;
    owe(
        &mut window,
        Change::remove(path(&["t", "items", "id-cedar"])),
    );
    assert_eq!(window.stats("items").turns, turns, "the screen owes time");
    assert_eq!(raised(&window), None);
    assert_eq!(lines(&window), ["head odd ash", "item ash"]);
}

#[test]
fn an_item_taken_away_and_put_back_as_another_draws_what_it_is_now() {
    let mut window = loaded();
    window.update(|world| world.scripts.apply(vec![item("birch", 0)]));
    window.frames(3);
    assert_eq!(order(&window), ["birch", "cedar", "ash"]);

    window.update(|world| {
        world
            .scripts
            .apply(vec![Change::remove(path(&["t", "items", "id-birch"]))]);
        let Change { path, .. } = item("birch", 1);
        world.scripts.apply(vec![Change {
            path,
            ..item("dogwood", 1)
        }]);
    });
    window.frames(3);
    assert_eq!(order(&window), ["dogwood", "cedar", "ash"]);
}

#[test]
fn the_last_item_a_turn_places_is_drawn_though_nothing_else_changed() {
    let one_item_a_turn = ITEMS.replace(
        "if it.hidden then",
        "local t0 = os.clock()\n\t\twhile os.clock() - t0 < 0.006 do end\n\t\tif it.hidden then",
    );
    let mut window = Window::screen("items", &one_item_a_turn);
    window.update(|world| {
        world
            .scripts
            .apply(vec![item("ash", 1), item("birch", 2), item("cedar", 3)])
    });
    window.frames(10);
    assert_eq!(order(&window), ["ash", "birch", "cedar"]);
}

#[test]
fn a_head_and_a_row_that_count_another_list_are_drawn_again_when_its_items_are_placed() {
    let counted = HEADED
        .replace(
            "return {\n\trender",
            r#"tally = store.of("t").list("items", {
	order = function(it)
		local t0 = os.clock()
		while os.clock() - t0 < 0.006 do end
		return { "all", it.id }
	end,
})

return {
	render"#,
        )
        .replace("local items\n", "local items, tally\n")
        .replace("items:count(section)", "tally:count(\"all\")")
        .replace(
            "\"item \" .. it.name",
            "\"item \" .. it.name .. \" of \" .. tally:len()",
        );
    let mut window = Window::screen("items", &counted);
    window.update(|world| {
        world
            .scripts
            .apply(vec![item("ash", 1), item("birch", 3), item("cedar", 5)])
    });
    window.frames(10);
    assert_eq!(
        lines(&window),
        [
            "head odd 3",
            "item ash of 3",
            "item birch of 3",
            "item cedar of 3"
        ]
    );
}

#[test]
fn a_screen_that_owes_drawing_time_draws_all_it_placed_once_it_has_a_turn_again() {
    let mut window = Window::screen("items", ITEMS);
    window.frames(2);
    window.update(|world| world.update_ms = 16.0);
    for (rank, name) in ["ash", "birch", "cedar"].into_iter().enumerate() {
        window.update(|world| world.scripts.apply(vec![item(name, rank as i64)]));
        window.frames(1);
    }
    window.frames(30);
    assert_eq!(order(&window), ["ash", "birch", "cedar"]);
    assert!(said(&window).contains("3 shown"), "{}", said(&window));
}

/// The tops that the row of `item` passes through while a screen that owes drawing time waits for
/// its turn to draw the change that `apply` makes, each once in a row.
fn tops_after_a_debt(item: &str, apply: impl FnOnce(&mut World, Vec<Change>)) -> Vec<f32> {
    let mut window = loaded();
    let mut rank = 10;
    let mut owe = |window: &mut Window| {
        rank += 1;
        window.update(|world| {
            world.update_ms = 16.0;
            world.scripts.apply(vec![self::item("cedar", rank)]);
        });
        window.frames(1);
    };
    for _ in 0..10 {
        owe(&mut window);
    }
    let turns = window.stats("items").turns;
    window.update(|world| {
        apply(
            world,
            vec![Change::put(path(&["t", "by"]), Data::from("name"))],
        )
    });
    let mut sampler = rune::motion_gate::Sampler::new(&mut window.rt, 60.0);
    for frame in 0..60 {
        sampler.before(&mut window.rt);
        let awake = window.rt.frame(world::FRAME);
        sampler.frame(&mut window.rt, awake);
        if frame == 0 {
            assert_eq!(window.stats("items").turns, turns, "the screen owes time");
            window.update(|world| world.update_ms = 0.0);
        }
    }
    assert_eq!(order(&window), ["ash", "birch", "cedar"]);
    let track = (sampler.rec.tracks.iter())
        .find(|track| track.path.ends_with(item))
        .unwrap_or_else(|| panic!("{item} is drawn"));
    let mut tops: Vec<f32> = track.frames.iter().map(|(_, at)| at.rect[1]).collect();
    tops.dedup();
    tops
}

#[test]
fn a_press_slides_the_rows_of_a_screen_that_owes_drawing_time_and_another_change_does_not() {
    let pressed = tops_after_a_debt("id-ash", |world, changes| {
        world.scripts.apply_pressed(changes)
    });
    assert!(pressed.len() > 2, "it jumps: {pressed:?}");

    let unasked = tops_after_a_debt("id-ash", |world, changes| world.scripts.apply(changes));
    assert_eq!(unasked.len(), 2, "it moves once: {unasked:?}");
}

#[test]
fn a_head_that_reads_a_value_is_drawn_again_when_the_value_changes() {
    let named = HEADED.replace(
        "\"head \" .. section .. \" \" .. items:count(section)",
        "\"head \" .. (store.of(\"t\").read.value(\"names\", section) or section)",
    );
    let mut window = Window::screen("items", &named);
    window.update(|world| {
        world.scripts.apply(vec![
            item("ash", 3),
            item("birch", 2),
            Change::put(path(&["t", "names", "even"]), Data::from("Evens")),
        ])
    });
    window.frames(3);
    assert!(
        lines(&window).contains(&"head Evens".to_owned()),
        "{:?}",
        lines(&window)
    );

    window.update(|world| {
        world.scripts.apply(vec![Change::put(
            path(&["t", "names", "even"]),
            Data::from("Pairs"),
        )])
    });
    window.frames(3);
    assert!(
        lines(&window).contains(&"head Pairs".to_owned()),
        "{:?}",
        lines(&window)
    );
}

const COUNTS_ANOTHER_LIST: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")

local tally
local built = {}
local function build(name)
	built[name] = (built[name] or 0) + 1
	return name .. " build " .. built[name]
end

local items = store.of("t").list("items", {
	order = function(it, read)
		return { "shown", it.rank, it.id }
	end,
	row = function(it, read, at)
		return ui.text("item " .. it.name .. ROW, {})
	end,
	head = function(section)
		return ui.text("head" .. HEAD, {})
	end,
})
tally = store.of("t").list("items", {
	order = function(it, read)
		local t0 = os.clock()
		while os.clock() - t0 < 0.006 do end
		return { read.value("tallied") or "all", it.id }
	end,
})

return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.text("late " .. tally:count("late"), {}),
			ui.list({ key = "items", from = items }),
		})
	end,
}
"#;

/// The screen above, whose rows and head show `row` and `head`, with its lists placed.
fn counting_another_list(row: &str, head: &str) -> Window {
    let source = COUNTS_ANOTHER_LIST
        .replace("ROW", row)
        .replace("HEAD", head);
    let mut window = Window::screen("items", &source);
    window.update(|world| {
        world
            .scripts
            .apply(vec![item("ash", 1), item("birch", 2), item("cedar", 3)])
    });
    window.frames(10);
    window
}

#[test]
fn a_head_and_a_row_that_ask_another_list_show_what_it_holds_once_it_is_placed() {
    for (asked, all, late) in [
        ("#tally:items(\"late\")", "0", "3"),
        ("#tally:keys(\"late\")", "0", "3"),
        ("table.concat(tally:sections())", "all", "late"),
    ] {
        let shown = format!("\" \" .. {asked}");
        let mut window = counting_another_list(&shown, &shown);
        let expected = |held: &str| {
            ["head", "item ash", "item birch", "item cedar"].map(|line| format!("{line} {held}"))
        };
        assert_eq!(
            lines(&window),
            expected(all),
            "{asked} after the first load"
        );

        window.update(|world| {
            world.scripts.apply(vec![Change::put(
                path(&["t", "tallied"]),
                Data::from("late"),
            )])
        });
        window.frames(10);
        assert_eq!(lines(&window), expected(late), "{asked} after a change");
    }
}

#[test]
fn a_row_that_asks_its_own_list_shows_what_it_holds_once_another_item_is_placed() {
    let counted = HEADED.replace(
        "\"item \" .. it.name",
        "\"item \" .. it.name .. \" of \" .. items:len()",
    );
    let mut window = Window::screen("items", &counted);
    window.update(|world| world.scripts.apply(vec![item("ash", 3), item("birch", 2)]));
    window.frames(3);
    window.update(|world| world.scripts.apply(vec![item("cedar", 1)]));
    window.frames(3);
    assert_eq!(
        lines(&window),
        [
            "head even 1",
            "item birch of 3",
            "head odd 2",
            "item cedar of 3",
            "item ash of 3"
        ]
    );
}

#[test]
fn a_head_and_a_row_that_ask_no_other_list_are_not_built_again_when_one_changes() {
    let mut window = counting_another_list("build(\" \" .. it.name)", "build(\" \" .. section)");
    let before = lines(&window);
    assert_eq!(before.len(), 4, "{before:?}");

    window.update(|world| {
        world.scripts.apply(vec![Change::put(
            path(&["t", "tallied"]),
            Data::from("late"),
        )])
    });
    window.frames(10);
    assert!(said(&window).contains("late 3"), "{}", said(&window));
    assert_eq!(lines(&window), before);
}

const SHARED: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")

local said = "nothing"
local folded: { string } = {}
local items
items = store.of("t").list("items", {
	order = function(it, read)
		if it.rank >= 5 then
			return { "big", it.rank, it.id }
		end
		return { if it.rank % 2 == 0 then "even" else "odd", it.rank, it.id }
	end,
	row = function(it, read, at)
		return ui.text((if at.selected then "at " else "") .. "item " .. it.name, {})
	end,
	head = function(section)
		return ui.row({ key = "head-" .. section, role = "button", label = "head " .. section, onPress = function()
			folded = if #folded == 0 then { section } else {}
		end }, { ui.text("head " .. section, {}) })
	end,
})

local function opened(list)
	return function(event)
		said = list .. " " .. event.key
	end
end

return {
	render = function()
		return ui.col({ key = "all", grow = 1, minH = 0, scrollY = true }, {
			ui.text("said " .. said, {}),
			ui.well({ key = "band" }, {
				ui.list({ key = "first", from = items, sections = { "odd" }, scrollY = false, onOpen = opened("first") }),
			}),
			ui.text("between", {}),
			ui.list({ key = "rest", from = items, sections = { "even", "big" }, folded = folded, scrollY = false, onOpen = opened("rest") }),
		})
	end,
}
"#;

fn shown_in_order(window: &Window) -> Vec<String> {
    let text = said(window);
    let mut at: Vec<(usize, String)> = [
        "head odd",
        "head even",
        "head big",
        "between",
        "at item r1",
        "item r1",
        "item r2",
        "item r3",
        "item r4",
        "item r5",
        "item r6",
    ]
    .iter()
    .filter_map(|line| {
        let quoted = format!("\"{line}\"");
        Some((text.find(&quoted)?, (*line).to_owned()))
    })
    .collect();
    at.sort();
    at.into_iter().map(|(_, line)| line).collect()
}

fn keyed_named(node: &serde_json::Value, name: &str) -> Option<String> {
    if node["name"] == name {
        return node["key"].as_str().map(str::to_owned);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|child| keyed_named(child, name))
}

fn down(window: &mut Window, times: usize) {
    for _ in 0..times {
        window.rt.key(rune::KeyEvent {
            key: rune::Key::Down,
            mods: rune::Mods::default(),
        });
        window.frames(1);
    }
}

#[test]
fn lists_in_one_scroll_draw_their_sections_in_the_order_named_and_one_cursor_walks_them_all() {
    let mut window = Window::screen("items", SHARED);
    window.update(|world| {
        world.scripts.apply(
            (1..=6)
                .map(|rank| item(&format!("r{rank}"), rank))
                .collect(),
        )
    });
    window.frames(3);
    assert_eq!(
        shown_in_order(&window),
        [
            "head odd",
            "item r1",
            "item r3",
            "between",
            "head even",
            "item r2",
            "item r4",
            "head big",
            "item r5",
            "item r6"
        ],
        "{}",
        said(&window)
    );

    let (x, y) = window
        .rt
        .find(&part_key("items", "first"))
        .expect("the first list is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(1);
    down(&mut window, 3);
    assert!(
        said(&window).contains("at item r2"),
        "the cursor walks from the first list into the second: {}",
        said(&window)
    );
    let focused = (window.rt.elements().into_iter()).find(|e| e.focused);
    assert_eq!(
        focused.and_then(|e| e.key),
        Some(part_key("items", "rest")),
        "the keyboard goes along with the cursor"
    );
    window.rt.key(rune::KeyEvent {
        key: rune::Key::Enter,
        mods: rune::Mods::default(),
    });
    window.frames(2);
    assert!(
        said(&window).contains("said rest id-r2"),
        "Return opens with the onOpen of the list that draws the row: {}",
        said(&window)
    );

    let tree = window.tree();
    let head = keyed_named(&tree, "head even").expect("the head of even is drawn");
    let (x, y) = window.rt.find(&head).expect("the head of even is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(2);
    assert_eq!(
        shown_in_order(&window),
        [
            "head odd",
            "item r1",
            "item r3",
            "between",
            "head even",
            "head big",
            "item r5",
            "item r6"
        ],
        "a folded section keeps its head and hides its items: {}",
        said(&window)
    );

    let (x, y) = window
        .rt
        .find(&part_key("items", "first"))
        .expect("the first list is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(1);
    down(&mut window, 3);
    assert!(
        said(&window).contains("at item r5"),
        "the cursor passes over a folded section: {}",
        said(&window)
    );
}

#[test]
fn a_focused_list_that_empties_hands_the_keys_to_another_list_of_its_kept_list_and_back() {
    let mut window = Window::screen("items", SHARED);
    window.update(|world| {
        world.scripts.apply(
            (1..=4)
                .map(|rank| item(&format!("r{rank}"), rank))
                .collect(),
        )
    });
    window.frames(3);
    let (x, y) = window
        .rt
        .find(&part_key("items", "first"))
        .expect("the first list is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(1);
    down(&mut window, 1);
    assert!(said(&window).contains("at item r1"), "{}", said(&window));

    window.update(|world| {
        world.scripts.apply(vec![
            Change::remove(vec!["t".into(), "items".into(), "id-r1".into()]),
            Change::remove(vec!["t".into(), "items".into(), "id-r3".into()]),
        ])
    });
    window.frames(3);
    down(&mut window, 1);
    assert!(
        said(&window).contains("at item r2"),
        "Down walks the other list once the focused one empties: {}",
        said(&window)
    );

    window.update(|world| {
        world.scripts.apply(vec![
            Change::remove(vec!["t".into(), "items".into(), "id-r2".into()]),
            Change::remove(vec!["t".into(), "items".into(), "id-r4".into()]),
        ])
    });
    window.frames(3);
    window.update(|world| world.scripts.apply(vec![item("r2", 2)]));
    window.frames(3);
    down(&mut window, 1);
    assert!(
        said(&window).contains("at item r2"),
        "a list that emptied with nothing else to take the keys takes them back once it has rows: {}",
        said(&window)
    );
}

const UNROWED: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")

local items = store.of("t").list("items", {
	order = function(it, read)
		return { if it.rank % 2 == 0 then "even" else "odd", store.desc(it.name), it.id }
	end,
})

local function joined(list)
	local names = {}
	for _, it in list do
		table.insert(names, it.name)
	end
	return table.concat(names, ",")
end

return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.text("items " .. joined(items:items()), {}),
			ui.text("keys " .. table.concat(items:keys(), ","), {}),
			ui.text("odd items " .. joined(items:items("odd", 1)), {}),
			ui.text("odd keys " .. table.concat(items:keys("odd", 1), ","), {}),
			ui.text("count " .. items:count("odd") .. " of " .. items:len(), {}),
			ui.text("sections " .. table.concat(items:sections(), ","), {}),
		})
	end,
}
"#;

#[test]
fn a_kept_list_without_a_row_gives_its_items_keys_counts_and_sections_in_order() {
    let mut window = Window::screen("items", UNROWED);
    window.update(|world| {
        world.scripts.apply(vec![
            item("ash", 3),
            item("birch", 2),
            item("cedar", 1),
            item("dogwood", 4),
        ])
    });
    window.frames(3);
    let text = said(&window);
    for line in [
        "items dogwood,birch,cedar,ash",
        "keys id-dogwood,id-birch,id-cedar,id-ash",
        "odd items cedar",
        "odd keys id-cedar",
        "count 2 of 4",
        "sections even,odd",
    ] {
        assert!(text.contains(line), "want {line:?} in {text}");
    }
}

#[test]
fn a_list_drawn_from_a_kept_list_without_a_row_stops_with_an_error_naming_row() {
    let drawn = UNROWED.replace(
        "ui.text(\"sections \"",
        "ui.list({ key = \"items\", from = items }),\n\t\t\tui.text(\"sections \"",
    );
    let mut window = Window::screen("items", &drawn);
    window.update(|world| world.scripts.apply(vec![item("ash", 3)]));
    window.frames(3);
    let text = said(&window);
    assert!(
        text.contains("this store.list has no row"),
        "want the error naming row in {text}"
    );
}

const DESCENDING: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")

local items = store.of("t").list("items", {
	order = function(it, read)
		local by = read.value("by")
		local part = if by == "number" then it.rank elseif by == "boolean" then it.rank % 2 == 0 else it.name
		return { "all", store.desc(part), it.name }
	end,
})

return {
	render = function()
		return ui.text("keys " .. table.concat(items:keys("all"), ","), {})
	end,
}
"#;

#[test]
fn kept_desc_orders_text_numbers_and_booleans_in_reverse_inside_a_section() {
    let mut window = Window::screen("items", DESCENDING);
    window.update(|world| {
        world.scripts.apply(vec![
            item("ash", 3),
            item("birch", 2),
            item("cedar", 1),
            Change::put(path(&["t", "by"]), Data::from("text")),
        ])
    });
    window.frames(3);
    assert!(
        said(&window).contains("keys id-cedar,id-birch,id-ash"),
        "{}",
        said(&window)
    );
    window.update(|world| {
        world
            .scripts
            .apply(vec![Change::put(path(&["t", "by"]), Data::from("number"))])
    });
    window.frames(3);
    assert!(
        said(&window).contains("keys id-ash,id-birch,id-cedar"),
        "{}",
        said(&window)
    );
    window.update(|world| {
        world
            .scripts
            .apply(vec![Change::put(path(&["t", "by"]), Data::from("boolean"))])
    });
    window.frames(3);
    assert!(
        said(&window).contains("keys id-birch,id-ash,id-cedar"),
        "{}",
        said(&window)
    );
}

const DELAYED: &str = r#"
local ui = require("@rune/ui")
local status, fired, renders = "", 0, 0
return {
	render = function()
		renders += 1
		return ui.col({ grow = 1 }, {
			ui.button({ key = "go", label = "Go", onPress = function()
				status = "sent"
				task.delay(1, function()
					status = "hidden"
					fired += 1
				end)
			end }),
			ui.text("status " .. status .. " fired " .. fired .. " renders " .. renders, {}),
		})
	end,
}
"#;

fn renders(window: &Window) -> u32 {
    let text = said(window);
    let at = text.find("renders ").expect("the render count") + "renders ".len();
    text[at..]
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|n| n.parse().ok())
        .expect("a render count")
}

#[test]
fn a_function_given_to_task_delay_runs_once_draws_nothing_while_it_waits_and_its_change_is_drawn() {
    let mut window = Window::screen("delayed", DELAYED);
    window.frames(3);
    let (x, y) = window
        .rt
        .find(&part_key("delayed", "go"))
        .expect("the button is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(2);
    assert!(
        said(&window).contains("status sent fired 0"),
        "{}",
        said(&window)
    );
    let waiting = renders(&window);
    let deadline = window.rt.wake_deadline();
    assert!(deadline.is_some(), "the delay asks the host to wake it");
    for frame in 0..30 {
        let animating = window.rt.frame(world::FRAME);
        assert!(
            !animating,
            "frame {frame} of the wait asks for the next frame"
        );
        assert_eq!(
            window.rt.wake_deadline(),
            deadline,
            "frame {frame} of the wait moved the wake"
        );
    }
    assert_eq!(renders(&window), waiting, "{}", said(&window));

    window.frames(60);
    assert!(
        said(&window).contains("status hidden fired 1"),
        "{}",
        said(&window)
    );
    assert_eq!(renders(&window), waiting + 1, "{}", said(&window));
}

const SIZED: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		local size = attn.size()
		return ui.col({ grow = 1 }, { ui.text("box " .. math.floor(size.w) .. "x" .. math.floor(size.h), {}) })
	end,
}
"#;

#[test]
fn a_screen_that_reads_its_box_in_render_is_drawn_again_when_its_size_changes() {
    let mut window = Window::screen("sized", SIZED);
    window.frames(3);
    assert!(said(&window).contains("box 300x200"), "{}", said(&window));
    window.update(|world| world.cell = (240.0, 120.0));
    window.frames(3);
    assert!(
        said(&window).contains("box 240x120"),
        "the screen draws its new size: {}",
        said(&window)
    );
}

const REVEALS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		local parts = {}
		for i = 1, 40 do
			table.insert(parts, ui.text("part " .. i, { key = "part." .. i, h = 20 }))
		end
		return ui.col({ grow = 1, minH = 0 }, {
			ui.row({ key = "reveal", h = 20, role = "button", label = "reveal", onPress = function()
				attn.scrollIntoView("part.30")
			end }, { ui.text("reveal") }),
			ui.col({ key = "parts", grow = 1, minH = 0, scrollY = true }, parts),
		})
	end,
}
"#;

fn find<'a>(node: &'a serde_json::Value, key: &str) -> Option<&'a serde_json::Value> {
    if node["key"] == key {
        return Some(node);
    }
    node["children"]
        .as_array()?
        .iter()
        .find_map(|n| find(n, key))
}

fn scroll_of(window: &Window, screen: &str) -> f64 {
    let tree = window.tree();
    let cell = find(&tree, &format!("cell.{screen}")).expect("the screen is drawn");
    let parts = find(cell, &part_key(screen, "parts")).expect("the scrolling column is drawn");
    parts["scroll"][1].as_f64().expect("the column scrolls")
}

#[test]
fn scroll_into_view_brings_a_part_of_a_scrolling_column_into_view_in_its_own_drawing_only() {
    let mut window = Window::screen("a", REVEALS);
    window.update(|world| {
        let files = world.screens[0].2.clone();
        world.screens.push(("b".to_owned(), "b".to_owned(), files));
        world.shown.insert("b".to_owned());
    });
    window.frames(3);
    assert_eq!(
        (scroll_of(&window, "a"), scroll_of(&window, "b")),
        (0.0, 0.0)
    );
    let tree = window.tree();
    let cell = find(&tree, "cell.b").expect("the second drawing is drawn");
    let bounds = &find(cell, &part_key("b", "reveal")).expect("its button is drawn")["bounds"];
    let at = |i: usize| bounds[i].as_f64().expect("bounds are numbers") as f32;
    let (x, y) = (at(0) + at(2) / 2.0, at(1) + at(3) / 2.0);
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(30);
    let (a, b) = (scroll_of(&window, "a"), scroll_of(&window, "b"));
    assert!(
        b > 0.0,
        "the pressed drawing scrolls part 30 into view: {b}"
    );
    assert_eq!(a, 0.0, "the other drawing of the screen stays where it was");
}

const REVEALS_A_ROW: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.col({ grow = 1, minH = 0 }, {
			ui.row({ key = "reveal", h = 20, role = "button", label = "reveal", onPress = function()
				attn.scrollIntoView("file 300.txt")
			end }, { ui.text("reveal") }),
			ui.virtualList({ key = "parts", count = 400, estimatedRowHeight = 20, grow = 1, minH = 0, version = 1,
				rowKey = function(i) return `file {i}.txt` end,
				renderRow = function(i) return ui.row({ h = 20 }, { ui.text(`file {i}.txt`) }) end }),
		})
	end,
}
"#;

#[test]
fn scroll_into_view_brings_a_row_of_a_virtual_list_that_is_not_built_yet_into_view() {
    let mut window = Window::screen("a", REVEALS_A_ROW);
    window.frames(3);
    assert!(!said(&window).contains("file 300.txt"));
    let tree = window.tree();
    let bounds = &find(&tree, &part_key("a", "reveal")).expect("its button is drawn")["bounds"];
    let at = |i: usize| bounds[i].as_f64().expect("bounds are numbers") as f32;
    let (x, y) = (at(0) + at(2) / 2.0, at(1) + at(3) / 2.0);
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(30);
    assert!(scroll_of(&window, "a") > 0.0);
    assert!(said(&window).contains("file 300.txt"), "{}", said(&window));
}

#[test]
fn a_module_screen_s_ui_keys_without_a_key_is_refused_with_what_to_give() {
    let source = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.col({}, { ui.keys({ keys = { { "Escape", "back" } } }, { ui.text("hi", {}) }) })
	end,
}
"#;
    let mut window = Window::screen("unkeyed", source);
    window.frames(2);
    let reports = window.world_mut().scripts.reports();
    assert!(
        reports.iter().any(|report| report
            .problem
            .as_deref()
            .is_some_and(|problem| problem.contains("ui.keys needs key"))),
        "{reports:?}"
    );
}

const WRITES: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local said = "nothing"
return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.text(said, {}),
			ui.button({ key = "send", label = "Send", onPress = function()
				local sent = attn.run("reply", { text = "hi" })
				store.put("inbox", "draft", { text = "hi", outcome = sent.outcome })
				local saved = store.put("inbox", "reason", sent.reason or "")
				said = "saved " .. sent.outcome .. " " .. saved.outcome
			end }),
			ui.button({ key = "move", label = "Move", onPress = function()
				store.put("done", "a", "a")
				local moved = store.remove("todo", "a")
				said = "moved " .. moved.outcome
			end }),
			ui.button({ key = "twice", label = "Twice", onPress = function()
				attn.run("reply", { text = "one" })
				attn.run("reply", { text = "two" })
			end }),
			ui.button({ key = "after", label = "After", onPress = function()
				store.put("todo", "b", "b")
				attn.run("reply", { text = "late" })
			end }),
		})
	end,
}
"#;

fn press(window: &mut Window, screen: &str, key: &str) {
    let (x, y) = window
        .rt
        .find(&part_key(screen, key))
        .unwrap_or_else(|| panic!("{key} is drawn"));
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(2);
}

fn the_one_call(window: &mut Window) -> attn_tile::Called {
    let called = std::mem::take(&mut window.world_mut().called);
    <[_; 1]>::try_from(called)
        .unwrap_or_else(|called| {
            panic!(
                "want one call, got {:?}",
                called.iter().map(|c| &c.command).collect::<Vec<_>>()
            )
        })
        .into_iter()
        .next()
        .expect("one call")
}

fn problems(window: &mut Window) -> Vec<String> {
    (window.world_mut().scripts.reports().into_iter())
        .filter_map(|report| report.problem)
        .collect()
}

#[test]
fn a_handler_writes_its_modules_data_after_its_command_each_write_once_the_one_before_answered() {
    let mut window = Window::screen("writes", WRITES);
    window.frames(2);

    press(&mut window, "writes", "send");
    let call = the_one_call(&mut window);
    assert_eq!(call.command, "reply");
    call.outcome
        .refused("program telegram of glance, which runs command reply, is not running");
    window.frames(2);
    let first = the_one_call(&mut window);
    assert_eq!(
        first.write,
        Some(Change::put(
            path(&["inbox", "draft"]),
            Data::Map(
                [
                    ("text".to_owned(), Data::from("hi")),
                    ("outcome".to_owned(), Data::from("refused")),
                ]
                .into()
            )
        ))
    );
    window.frames(2);
    assert!(
        window.world().called.is_empty(),
        "the second write waits for the first one's answer"
    );
    first.outcome.ok();
    window.frames(2);
    let second = the_one_call(&mut window);
    assert_eq!(
        second.write,
        Some(Change::put(
            path(&["inbox", "reason"]),
            Data::from("program telegram of glance, which runs command reply, is not running"),
        ))
    );
    second.outcome.ok();
    window.frames(2);
    assert!(
        said(&window).contains("saved refused ok"),
        "{}",
        said(&window)
    );

    press(&mut window, "writes", "move");
    let put = the_one_call(&mut window);
    assert_eq!(
        put.write,
        Some(Change::put(path(&["done", "a"]), Data::from("a")))
    );
    put.outcome.ok();
    window.frames(2);
    let remove = the_one_call(&mut window);
    assert_eq!(remove.write, Some(Change::remove(path(&["todo", "a"]))));
    remove.outcome.ok();
    window.frames(2);
    assert!(said(&window).contains("moved ok"), "{}", said(&window));
    assert_eq!(problems(&mut window), Vec::<String>::new());
}

#[test]
fn a_handler_runs_a_command_after_the_command_or_the_write_it_waited_for() {
    let mut window = Window::screen("writes", WRITES);
    window.frames(2);
    for (button, is_write) in [("twice", false), ("after", true)] {
        press(&mut window, "writes", button);
        let call = the_one_call(&mut window);
        assert_eq!(call.write.is_some(), is_write);
        call.outcome.ok();
        window.frames(2);
        let after = the_one_call(&mut window);
        assert_eq!(after.command, "reply", "{button}'s second call");
        after.outcome.ok();
        window.frames(2);
        assert_eq!(problems(&mut window), Vec::<String>::new());
    }
}

#[test]
fn a_write_from_render_or_from_a_row_is_an_error() {
    let from_render = ITEMS.replace(
        "\treturn ui.col({ grow = 1 }, {",
        "\ttask.spawn(function() store.put(\"t\", \"x\", 1) end)\n\t\treturn ui.col({ grow = 1 }, {",
    );
    let from_row = ROW_RUNS.replace(
        "attn.run(\"session show\", { id = it.id })",
        "store.put(\"t\", it.id, 1)",
    );
    for (name, source) in [("render", from_render), ("row", from_row)] {
        let mut window = Window::screen("items", &source);
        window.update(|world| world.scripts.apply(vec![item("ash", 1)]));
        window.frames(3);
        let problems = problems(&mut window);
        assert!(
            !problems.is_empty()
                && problems
                    .iter()
                    .all(|p| p.contains("not while it draws or orders a list")),
            "{name}: {problems:?}"
        );
        assert!(window.world().called.is_empty(), "{name} wrote");
    }
}

fn from(call: &attn_tile::Called) -> &str {
    let Data::Map(args) = &call.args else {
        panic!("{:?} has no args", call.args)
    };
    args["from"].as_str().expect("from is text")
}

const DRAGS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.drag({ key = "handle", onDrag = function(event)
				if event.phase == "move" or event.phase == "up" then
					attn.run("reply", { from = event.phase })
				end
			end }, { ui.row({ w = 80, h = 40 }, { ui.text("handle", {}) }) }),
		})
	end,
}
"#;

#[test]
fn a_drags_moves_and_its_drop_each_run_their_command() {
    let mut window = Window::screen("drags", DRAGS);
    window.frames(2);
    let (x, y) = window
        .rt
        .find(&part_key("drags", "handle"))
        .expect("the handle is drawn");
    window.rt.pointer_move(x, y);
    window.rt.pointer_down(x, y);
    window.frames(1);
    window.rt.pointer_move(x + 30.0, y + 10.0);
    window.frames(1);
    window.rt.pointer_move(x + 60.0, y + 20.0);
    window.frames(1);
    window.rt.pointer_up(x + 60.0, y + 20.0);
    window.frames(2);
    let called = std::mem::take(&mut window.world_mut().called);
    let (drop, moves) = called.split_last().expect("the drag ran its commands");
    assert_eq!(from(drop), "up");
    assert!(
        !moves.is_empty() && moves.iter().all(|c| from(c) == "move"),
        "{moves:?}"
    );
}

const VOLUME: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local volume, changes, renders = 0.5, 0, 0
return {
	render = function()
		renders += 1
		local by = store.of("t").read.value("by") or "nobody"
		return ui.col({ grow = 1, w = "full" }, {
			ui.row({ w = 212 }, {
				ui.slider({ key = "volume", label = "Volume", value = volume, onChange = function(event)
					volume = event.value
					changes += 1
				end }),
			}),
			ui.row({ w = 212 }, { ui.slider({ key = "off", label = "Off", value = 0.25, disabled = true }) }),
			ui.text(`{changes} changes to {string.format("%.2f", volume)} by {by} in {renders} renders`, {}),
		})
	end,
}
"#;

const MIXER_IN_A_COLUMN: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.col({ grow = 1, w = "full" }, {
			ui.slider({ key = "volume", label = "Volume", value = 0.5 }),
			ui.text("below"),
		})
	end,
}
"#;

fn stands(window: &Window, slider: &str) -> f64 {
    let node = slider_named(window, slider);
    (node["range"][0].as_f64()).unwrap_or_else(|| panic!("{slider} says no value: {node}"))
}

fn slider_named(window: &Window, slider: &str) -> serde_json::Value {
    fn find<'a>(node: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
        if node["role"] == "slider" && node["name"] == name {
            return Some(node);
        }
        match node {
            serde_json::Value::Array(all) => all.iter().find_map(|n| find(n, name)),
            serde_json::Value::Object(all) => all.values().find_map(|n| find(n, name)),
            _ => None,
        }
    }
    let tree = window.tree();
    let node = find(&tree, slider);
    node.cloned()
        .unwrap_or_else(|| panic!("no slider {slider}: {tree}"))
}

#[test]
fn a_slider_follows_a_drag_by_itself_and_tells_the_script_once_as_the_person_lets_go() {
    let mut window = Window::screen("mixer", VOLUME);
    window.frames(3);
    assert_eq!(stands(&window, "Volume"), 0.5);
    let (x, y) = window.rt.find(&part_key("mixer", "volume")).unwrap();
    window.rt.pointer_down(x, y);
    window.frames(1);
    for along in [20.0, 40.0, 60.0] {
        window.rt.pointer_move(x + along, y);
        window.frames(1);
    }
    assert!((stands(&window, "Volume") - 0.8).abs() < 0.01);
    assert!(
        said(&window).contains("0 changes to 0.50 by nobody in 1 renders"),
        "{}",
        said(&window)
    );

    window.update(|world| {
        world.scripts.apply(vec![Change::put(
            path(&["t", "by"]),
            Data::from("the clock"),
        )]);
    });
    window.frames(3);
    assert!(said(&window).contains("0 changes to 0.50 by the clock"));
    assert!((stands(&window, "Volume") - 0.8).abs() < 0.01);

    window.rt.pointer_up(x + 60.0, y);
    window.frames(3);
    assert!(
        said(&window).contains("1 changes to 0.80"),
        "{}",
        said(&window)
    );
    assert!((stands(&window, "Volume") - 0.8).abs() < 0.01);
}

#[test]
fn a_slider_in_a_column_leaves_the_height_to_what_grows() {
    let mut window = Window::screen("mixer", MIXER_IN_A_COLUMN);
    window.frames(3);
    let bounds = slider_named(&window, "Volume")["bounds"].clone();
    let (width, height) = (bounds[2].as_f64().unwrap(), bounds[3].as_f64().unwrap());
    assert!(width > 290.0 && height < 30.0, "{width} by {height}");
}

#[test]
fn a_slider_stands_where_it_stood_after_a_new_version_of_the_screen() {
    let mut window = Window::screen("mixer", VOLUME);
    window.frames(3);
    let gone = format!("{}.gone", part_key("mixer", "volume"));
    let stood = window.rt.find(&gone);
    window.update(|world| {
        world.screens[0].2 = std::sync::Arc::new(std::collections::BTreeMap::from([(
            world::SCREEN.to_owned(),
            VOLUME.replace("nobody", "somebody"),
        )]))
    });
    window.frames(3);
    assert!(said(&window).contains("somebody"), "{}", said(&window));
    assert_eq!(window.rt.find(&gone), stood);
}

#[test]
fn a_drag_that_the_person_escapes_puts_the_slider_back_and_tells_the_script_nothing() {
    let mut window = Window::screen("mixer", VOLUME);
    window.frames(3);
    let (x, y) = window.rt.find(&part_key("mixer", "volume")).unwrap();
    window.rt.pointer_down(x, y);
    window.rt.pointer_move(x + 60.0, y);
    window.frames(1);
    assert!((stands(&window, "Volume") - 0.8).abs() < 0.01);
    window.rt.key(rune::KeyEvent {
        key: rune::Key::Escape,
        mods: rune::Mods::default(),
    });
    window.rt.pointer_up(x + 60.0, y);
    window.frames(3);
    assert_eq!(stands(&window, "Volume"), 0.5);
    assert!(
        said(&window).contains("0 changes to 0.50"),
        "{}",
        said(&window)
    );
}

#[test]
fn a_slider_moves_with_the_keys_and_a_disabled_one_does_not_move() {
    let mut window = Window::screen("mixer", VOLUME);
    window.frames(3);
    let (x, y) = window.rt.find(&part_key("mixer", "off")).unwrap();
    window.rt.pointer_down(x + 60.0, y);
    window.rt.pointer_up(x + 60.0, y);
    window.frames(2);
    assert_eq!(stands(&window, "Off"), 0.25);

    for (key, changes, volume) in [
        (rune::Key::Right, 1, "0.55"),
        (rune::Key::Left, 2, "0.50"),
        (rune::Key::Home, 3, "0.00"),
        (rune::Key::Left, 4, "0.00"),
        (rune::Key::End, 5, "1.00"),
    ] {
        window.update_tx(|_, tx| tx.focus(part_key("mixer", "volume"), true));
        window.rt.key(rune::KeyEvent {
            key: key.clone(),
            mods: rune::Mods::default(),
        });
        window.frames(2);
        let now = said(&window);
        assert!(
            now.contains(&format!("{changes} changes to {volume}")),
            "{key:?}: {now}"
        );
    }
}

#[test]
fn a_slider_without_what_it_needs_says_so() {
    for (props, says) in [
        (r#"label = "L", value = 0"#, "ui.slider: needs a key"),
        (r#"key = "s", value = 0"#, "ui.slider: needs label"),
        (r#"key = "s", label = "L""#, "ui.slider: needs value"),
        (
            r#"key = "s", label = "L", value = 0 / 0"#,
            "ui.slider: needs value",
        ),
    ] {
        let mut window = Window::screen(
            "part",
            &format!(
                "local ui = require(\"@rune/ui\")\nreturn {{ render = function() return ui.slider({{ {props} }}) end }}"
            ),
        );
        window.frames(2);
        let problems = problems(&mut window);
        assert!(
            problems.iter().any(|p| p.contains(says)),
            "{props}: {problems:?}"
        );
    }
}

#[test]
fn module_screen_every_frame_rebuilds_only_on_true() {
    const SOURCE: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local renders = 0
local frames = 0
local wantRebuild = false
attn.everyFrame(true)
return {
	frame = function(_dt)
		frames += 1
		if wantRebuild then
			wantRebuild = false
			return true
		end
		if frames == 2 then
			return false
		end
		return nil
	end,
	render = function()
		renders += 1
		return ui.col({ grow = 1 }, {
			ui.text(`renders={renders} frames={frames}`, {}),
			ui.button({ key = "rebuild", label = "Rebuild", onPress = function() wantRebuild = true end }),
		})
	end,
}
"#;
    let mut window = Window::screen("loop", SOURCE);
    window.frames(2);
    let settled = said(&window);
    window.frames(10);
    assert_eq!(
        said(&window),
        settled,
        "nil and false returns from frame must not rebuild parts"
    );
    press(&mut window, "loop", "rebuild");
    window.frames(3);
    let rebuilt = said(&window);
    assert_ne!(
        rebuilt, settled,
        "true return from frame must rebuild parts: {rebuilt}"
    );
    assert!(
        rebuilt.contains("renders=2 frames=13"),
        "frames ran quietly before rebuild: {rebuilt}"
    );
    let after_rebuild = rebuilt;
    window.frames(5);
    assert_eq!(
        said(&window),
        after_rebuild,
        "subsequent nil frames stay quiet"
    );
}

#[test]
fn a_hex_color_on_a_canvas_is_the_one_a_box_shows() {
    const SCRIPT: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local cv = attn.canvas("ink")
cv:rect(0, 0, 100, 60, "#336699")
cv:rect(100, 0, 100, 60, "#33669980")
return {
	render = function()
		return ui.col({ grow = 1, w = "full", h = "full", fill = "#000000" }, {
			ui.canvas({ key = "ink", w = 200, h = 60 }),
			ui.row({}, {
				ui.box({ w = 100, h = 60, fill = "#336699" }),
				ui.box({ w = 100, h = 60, fill = "#33669980" }),
			}),
		})
	end,
}
"##;
    let mut window = Window::screen("swatches", SCRIPT);
    window.frames(3);
    assert!(problems(&mut window).is_empty(), "the screen draws");
    let canvas = (window.rt.elements().into_iter())
        .find(|e| e.path.ends_with(&part_key("swatches", "ink")))
        .expect("the canvas is drawn");
    let pixels = window.rt.capture_subtree_pixels("root").expect("capture");
    let (rgba, (width, _)) = (pixels.rgba(), pixels.size());
    let [left, top, ..] = canvas.rect;
    let scale = width as f32 / world::CELL.0;
    let at = |x: f32, y: f32| {
        let (x, y) = ((left + x) * scale, (top + y) * scale);
        let at = (y as usize * width as usize + x as usize) * 4;
        [rgba[at], rgba[at + 1], rgba[at + 2]]
    };
    for (x, hex) in [(50.0, "#336699"), (150.0, "#33669980")] {
        let (drawn, shown) = (at(x, 30.0), at(x, 90.0));
        assert!(
            drawn.iter().zip(shown).all(|(a, b)| a.abs_diff(b) <= 2),
            "{hex} is {drawn:?} on the canvas and {shown:?} in a box"
        );
    }
}

#[test]
fn module_screen_canvas_uses_unprefixed_key_and_rejects_view_draw_prop() {
    const GOOD: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local cv = attn.canvas("ink")
cv:rect(0, 0, 200, 120, "#ff0000")
return {
	render = function()
		return ui.col({ grow = 1, w = "full", h = "full", pad = 20 }, {
			ui.canvas({ key = "ink", w = 100, h = 60 }),
		})
	end,
}
"##;
    let mut window = Window::screen("paint-box", GOOD);
    window.frames(3);
    assert!(
        problems(&mut window).is_empty(),
        "valid module canvas errored"
    );
    let box_el = window
        .rt
        .elements()
        .into_iter()
        .find(|e| e.path.ends_with(&part_key("paint-box", "ink")))
        .expect("prefixed canvas element exists");
    let pixels = window.rt.capture_subtree_pixels("root").expect("capture");
    let (w, h) = pixels.size();
    let rgba = pixels.rgba();
    let red = (0..(w * h) as usize)
        .filter(|&i| {
            let at = i * 4;
            rgba[at] > 200 && rgba[at + 1] < 60 && rgba[at + 2] < 60 && rgba[at + 3] > 200
        })
        .count();
    assert!(
        red > 100,
        "module canvas {:?} painted {red} red pixels",
        box_el.rect
    );

    const BAD_PROP: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local _ = attn.canvas("ink")
return {
	render = function()
		return ui.canvas({ draw = "ink", w = 100, h = 60 })
	end,
}
"#;
    let mut bad = Window::screen("bad-canvas", BAD_PROP);
    bad.frames(2);
    let reports = bad.world_mut().scripts.reports();
    assert!(
        reports.iter().any(|r| r.problem.is_some()),
        "module ui.canvas without key (using draw) must fail: {reports:?}"
    );
}

fn key_event(key: rune::Key, shift: bool) -> rune::KeyEvent {
    rune::KeyEvent {
        key,
        mods: rune::Mods {
            shift,
            ..rune::Mods::default()
        },
    }
}

fn focus_screen(window: &mut Window, name: &str) {
    let key = format!("tile.{name}.render");
    let (x, y) = window.rt.find(&key).expect("screen root is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(1);
}

#[test]
fn space_presses_the_control_that_has_the_keyboard_inside_ui_keys_that_hear_typing() {
    const SOURCE: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local presses, heard = 0, ""
local rows = store.of("t").list("items", {
	order = function(_, _, key)
		return { "all", key }
	end,
	row = function(_, _, at)
		return ui.text(at.key, {})
	end,
})
return {
	render = function()
		return ui.col({}, {
			ui.keys({
				key = "typing",
				onText = function(e)
					heard ..= `<{e.text}>`
				end,
			}, {
				ui.col({}, {
					ui.text(`presses={presses} heard={heard}`, {}),
					ui.button({ key = "inside", label = "Inside", onPress = function()
						presses += 1
						attn.focus("rows")
					end }),
					ui.list({ key = "rows", from = rows, scrollY = false, onOpen = function() end }),
				}),
			}),
		})
	end,
}
"#;
    let mut window = Window::screen("typing", SOURCE);
    window.update(|world| world.scripts.apply(vec![item("ash", 1)]));
    window.frames(3);
    let space = || key_event(rune::Key::Text(" ".into()), false);
    let type_ = |window: &mut Window, key| {
        window.rt.key(key);
        window.frames(2);
        said(window)
    };

    let tab = || key_event(rune::Key::Tab, false);
    type_(&mut window, tab());
    let on_the_keys = type_(&mut window, space());
    assert!(on_the_keys.contains("presses=0 heard=< >"), "{on_the_keys}");
    type_(&mut window, tab());
    let a_letter = type_(&mut window, key_event(rune::Key::Text("a".into()), false));
    assert!(a_letter.contains("presses=0 heard=< ><a>"), "{a_letter}");
    let on_the_button = type_(&mut window, space());
    assert!(
        on_the_button.contains("presses=1 heard=< ><a>"),
        "{on_the_button}"
    );
    let on_the_list = type_(&mut window, space());
    assert!(
        on_the_list.contains("presses=1 heard=< ><a>< >"),
        "{on_the_list}"
    );
}

#[test]
fn module_screen_key_held_and_reappear_work_across_hide_and_show() {
    const SOURCE: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local reappeared = 0
local disappeared = 0
local lastAway = -1
local heldAtFrame = "none"
local tryRunInReappear = false
attn.everyFrame(true)
return {
	disappear = function()
		disappeared += 1
	end,
	reappear = function(away)
		reappeared += 1
		lastAway = away
		if tryRunInReappear then
			tryRunInReappear = false
			attn.run("reply", { from = "reappear" })
		end
	end,
	frame = function(_dt)
		local now = if attn.keyHeld("Right") and attn.keyHeld("right") then "right" else "none"
		if now ~= heldAtFrame then
			heldAtFrame = now
			return true
		end
		return false
	end,
	render = function()
		return ui.keys({
			key = "k",
			keys = { { "Right", "steer" }, { "x", "arm" } },
			onKey = function(e)
				if e.name == "x" then tryRunInReappear = true end
			end,
			autofocus = true,
		}, {
			ui.text(`held={heldAtFrame} disappeared={disappeared} reappeared={reappeared} away={string.format("%.2f", lastAway)}`, {}),
		})
	end,
}
"#;
    let mut window = Window::screen("live-keys", SOURCE);
    window.frames(3);
    focus_screen(&mut window, "live-keys");
    assert!(
        said(&window).contains("held=none disappeared=0 reappeared=0"),
        "neither must fire on initial mount: {}",
        said(&window)
    );
    window.rt.key(key_event(rune::Key::Right, false));
    window.frames(2);
    assert!(
        said(&window).contains("held=right"),
        "keyHeld must report true while Right is held: {}",
        said(&window)
    );

    window.update(|w| {
        w.shown.remove("live-keys");
    });
    window.frames(10);
    window.update(|w| {
        w.shown.insert("live-keys".to_owned());
    });
    window.frames(3);
    let after = said(&window);
    assert!(
        after.contains("held=none disappeared=1 reappeared=1"),
        "hide must clear held keys and invoke disappear once, and show must invoke reappear once: {after}"
    );
    assert!(
        !after.contains("away=0.00") && !after.contains("away=-1"),
        "reappear must receive positive away seconds: {after}"
    );

    focus_screen(&mut window, "live-keys");
    window.rt.key(key_event(rune::Key::Text("x".into()), false));
    window.frames(1);
    window.update(|w| {
        w.shown.remove("live-keys");
    });
    window.frames(2);
    window.update(|w| {
        w.shown.insert("live-keys".to_owned());
    });
    window.frames(2);
    assert!(
        window.world().called.is_empty(),
        "reappear must not run attn.run commands"
    );
    let reports = window.world_mut().scripts.reports();
    assert!(
        reports.iter().any(|r| r.problem.is_some()),
        "attn.run in reappear must be refused: {reports:?}"
    );
}

#[test]
fn check_rejects_broken_luau_scripts_with_file_line_and_reason() {
    let dir = std::env::temp_dir().join(format!(
        "attn-tile-check-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let cases = [
        (
            "local x = = 1\nreturn {}\n",
            Some(1_u32),
            "Expected identifier",
        ),
        (
            "local missing = nil\nreturn { render = function() end, value = missing.field }\n",
            Some(2_u32),
            "attempt to index nil",
        ),
        (
            "return { draw = function() end }\n",
            None,
            "returns no render function",
        ),
        (
            "local kept = require(\"@attn/kept\")\nreturn { render = function() end }\n",
            None,
            "@attn/kept",
        ),
    ];
    for (script, want_line, want_reason) in cases {
        std::fs::write(dir.join("board.luau"), script).unwrap();
        let problems = attn_tile::module::check(&dir, "board", &["board.luau".to_owned()]);
        assert!(
            problems
                .iter()
                .any(|p| p.file.as_deref() == Some("board.luau")
                    && p.line == want_line
                    && p.text.contains(want_reason)),
            "checking {script:?} gave {problems:?}, want board.luau:{want_line:?} containing {want_reason:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn reference_modules_check_and_run_their_frames_keys_and_drags_with_no_strike() {
    let root = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../../examples/modules");
    for name in ["board", "motion", "game", "paint"] {
        let dir = root.join(name);
        let script_name = format!("{name}.luau");
        let check_problems =
            attn_tile::module::check(&dir, name, std::slice::from_ref(&script_name));
        assert!(
            check_problems.is_empty(),
            "{name}: attn-module-check failed: {check_problems:?}"
        );
        let source = std::fs::read_to_string(dir.join(&script_name))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut window = Window::screen(name, &source);
        window.update(|w| w.update_ms = 2.0);
        window.frames(30);
        focus_screen(&mut window, name);

        match name {
            "board" => {
                window.rt.key(key_event(rune::Key::Right, true));
                window.frames(3);
                let call = the_one_call(&mut window);
                assert!(
                    matches!(call.write, Some(Change { value: Some(_), .. })),
                    "expected a store.put write, got {:?}",
                    call.write
                );
                call.outcome.ok();
                window.frames(2);
            }
            "motion" => {
                window.rt.key(key_event(rune::Key::Text("n".into()), false));
                window.frames(10);
                window.rt.key(key_event(rune::Key::Text("o".into()), false));
                window.frames(5);
            }
            "game" => {
                window.rt.key(key_event(rune::Key::Enter, false));
                window.frames(10);
                window.rt.key(key_event(rune::Key::Right, false));
                window.frames(10);
                window.rt.key_up(key_event(rune::Key::Right, false));
                window.update(|w| {
                    w.shown.remove(name);
                });
                window.frames(5);
                window.update(|w| {
                    w.shown.insert(name.to_owned());
                });
                window.frames(3);
                assert!(
                    said(&window).contains("Paused while hidden"),
                    "game must pause on reappear: {}",
                    said(&window)
                );
                focus_screen(&mut window, name);
                window.rt.key(key_event(rune::Key::Text("p".into()), false));
                window.frames(10);
            }
            "paint" => {
                window.rt.pointer_down(150.0, 140.0);
                for step in 1..=10 {
                    window
                        .rt
                        .pointer_move(150.0 + step as f32 * 4.0, 140.0 + step as f32 * 2.0);
                    window.frames(1);
                }
                window.rt.pointer_up(190.0, 160.0);
                window.frames(3);
                assert!(
                    said(&window).contains("2 strokes"),
                    "paint focus click + drag must record strokes: {}",
                    said(&window)
                );
                window.rt.key(key_event(rune::Key::Text("z".into()), false));
                window.frames(2);
                assert!(
                    said(&window).contains("1 strokes"),
                    "paint z must undo: {}",
                    said(&window)
                );
                window.rt.key(key_event(rune::Key::Text("z".into()), true));
                window.frames(2);
                assert!(
                    said(&window).contains("2 strokes"),
                    "paint shifted z must redo: {}",
                    said(&window)
                );
                window.rt.key(key_event(rune::Key::Text("c".into()), false));
                window.frames(2);
                assert!(
                    said(&window).contains("0 strokes"),
                    "paint c must clear: {}",
                    said(&window)
                );
            }
            _ => unreachable!(),
        }

        let stats = window.stats(name);
        let reports = window.world_mut().scripts.reports();
        assert!(
            stats.strikes == 0
                && stats.stopped.is_none()
                && reports.iter().all(|r| r.runs && r.problem.is_none()),
            "{name}: {stats:?} {reports:?}"
        );
    }
}

#[test]
fn the_example_game_saves_its_best_score_as_the_game_ends() {
    let mut window = Window::screen("game", &world::example("game"));
    window.update(|w| w.update_ms = 2.0);
    window.frames(30);
    focus_screen(&mut window, "game");
    window.rt.key(key_event(rune::Key::Enter, false));
    window.rt.key(key_event(rune::Key::Right, false));
    for _ in 0..7200 {
        window.frames(1);
        if said(&window).contains("Game over") {
            break;
        }
    }
    assert!(said(&window).contains("Game over"), "{}", said(&window));
    window.frames(2);
    let saved = the_one_call(&mut window).write.expect("the game writes");
    assert_eq!(saved.path, path(&["scores", "best"]));
    assert!(
        matches!(saved.value, Some(Data::Integer(best)) if best > 0),
        "{:?}",
        saved.value
    );
}

#[test]
fn module_screen_key_held_clears_when_focus_leaves_child_or_window_deactivates() {
    const SOURCE: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local heldAtFrame = "none"
attn.everyFrame(true)
return {
	frame = function(_dt)
		local now = if attn.keyHeld("Right") then "right" else "none"
		if now ~= heldAtFrame then
			heldAtFrame = now
			return true
		end
		return false
	end,
	render = function()
		return ui.col({ grow = 1 }, {
			ui.keys({
				key = "k",
				keys = { { "Right", "steer" } },
			}, {
				ui.col({}, {
					ui.text(`held={heldAtFrame}`, {}),
					ui.button({ key = "inside", label = "Inside", onPress = function() end }),
				}),
			}),
			ui.button({ key = "outside", label = "Outside", onPress = function() end }),
		})
	end,
}
"#;
    let mut window = Window::screen("child-keys", SOURCE);
    window.frames(3);

    press(&mut window, "child-keys", "inside");
    window.rt.key(key_event(rune::Key::Right, false));
    window.frames(2);
    assert!(
        said(&window).contains("held=right"),
        "holding Right while child button has focus must register in keyHeld: {}",
        said(&window)
    );

    press(&mut window, "child-keys", "outside");
    window.frames(2);
    assert!(
        said(&window).contains("held=none"),
        "moving focus from a child of ui.keys to an outside button must clear keyHeld: {}",
        said(&window)
    );

    press(&mut window, "child-keys", "inside");
    window.rt.key(key_event(rune::Key::Right, false));
    window.frames(2);
    assert!(
        said(&window).contains("held=right"),
        "holding Right again must register in keyHeld: {}",
        said(&window)
    );

    window.rt.window_focus(false);
    window.frames(2);
    window.rt.window_focus(true);
    window.frames(2);
    assert!(
        said(&window).contains("held=none"),
        "window deactivation while a child of ui.keys has focus must clear keyHeld: {}",
        said(&window)
    );
}

#[test]
fn module_screen_every_frame_called_from_render_wakes_on_demand_host() {
    const SOURCE: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_t = store.of("t")
local attn = require("@attn/attn")
local frames = 0
return {
	frame = function(_dt)
		frames += 1
		if frames >= 2 then
			attn.everyFrame(false)
			return true
		end
		return false
	end,
	render = function()
		if from_t.read.value("go") == true and frames < 2 then
			attn.everyFrame(true)
		end
		return ui.text(`frames={frames}`, {})
	end,
}
"#;
    let mut window = Window::screen("render-loop", SOURCE);
    window.frames(3);
    window.world_mut().scripts.reports();
    let woken = |w: &Window| w.world().wakes.load(std::sync::atomic::Ordering::SeqCst);
    let before = woken(&window);
    window.update(|world| {
        world
            .scripts
            .apply(vec![Change::put(path(&["t", "go"]), Data::Bool(true))]);
    });
    window.frames(1);
    assert!(
        woken(&window) > before,
        "attn.everyFrame(true) called during render must wake an on-demand host"
    );
    window.frames(3);
    assert!(
        said(&window).contains("frames=2"),
        "frame loop started from render must run frames: {}",
        said(&window)
    );
}

#[test]
fn a_screen_calling_read_passed_in_render_draws_again_when_that_time_passes() {
    const SOURCE: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local from_t = store.of("t")
return {
	render = function()
		local limit = from_t.read.value("until")
		local active = limit ~= nil and limit ~= "" and not from_t.read.passed(limit)
		return ui.text(if active then "limited" else "clear", {})
	end,
}
"#;
    let mut window = Window::screen("deadline", SOURCE);
    window.update(|world| {
        world.scripts.set_now("2026-12-19T10:00:00Z");
        world.scripts.apply(vec![Change::put(
            path(&["t", "until"]),
            Data::from("2026-12-19T11:00:30+01:00"),
        )]);
    });
    window.frames(3);
    assert!(
        said(&window).contains("limited"),
        "future deadline must read as not passed: {}",
        said(&window)
    );

    window.update(|world| world.scripts.set_now("2026-12-19T10:00:29Z"));
    window.frames(2);
    assert!(
        said(&window).contains("limited"),
        "one second before deadline must stay limited: {}",
        said(&window)
    );

    window.update(|world| world.scripts.set_now("2026-12-19T10:00:30Z"));
    window.frames(2);
    assert!(
        said(&window).contains("clear"),
        "once deadline passes, render must re-run on its own and clear: {}",
        said(&window)
    );
}

#[test]
fn store_reads_own_module_and_other_modules_in_parts_including_dots_and_slashes() {
    const SOURCE: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn = require("@attn/attn")

local other = store.of("other")
local own_items = store.list("items", {
	order = function(it, read, key)
		return { "all", key }
	end,
	row = function(it, read, at)
		return ui.text("own:" .. at.key .. "=" .. tostring(it.label) .. ":" .. tostring(read.value("tag")), {})
	end,
})
local other_items = other.list("items", {
	order = function(it, read, key)
		return { "all", key }
	end,
	row = function(it, read, at)
		return ui.text("other:" .. at.key .. "=" .. tostring(it.label) .. ":" .. tostring(read.value("tag")) .. "/" .. tostring(store.read.value("tag")), {})
	end,
})

return {
	render = function()
		local own_val = store.read.value("items", "v1.2/a", "label")
		local other_val = other.read.value("items", "org/repo.1", "label")
		local readonly = tostring(other.put == nil) .. "," .. tostring(other.remove == nil) .. "," .. tostring(store.read.item == nil)
		local time_ok = tostring(store.read.timeLabel("2026-12-19T10:00:00Z") ~= "") .. "," .. tostring(store.read.clock == nil) .. "," .. tostring(attn.box == nil)
		return ui.col({ grow = 1 }, {
			ui.text("vals=" .. tostring(own_val) .. "|" .. tostring(other_val), {}),
			ui.text("flags=" .. readonly .. "|" .. time_ok, {}),
			ui.list({ key = "own", from = own_items, scrollY = false }),
			ui.list({ key = "other", from = other_items, scrollY = false }),
		})
	end,
}
"#;
    let mut window = Window::screen("mymod", SOURCE);
    window.update(|world| {
        world.scripts.set_now("2026-12-19T10:05:00Z");
        world.scripts.apply(vec![
            Change::put(path(&["mymod", "tag"]), Data::from("mine")),
            Change::put(
                path(&["mymod", "items", "v1.2/a"]),
                Data::Map([("label".to_owned(), Data::from("alpha"))].into()),
            ),
            Change::put(path(&["other", "tag"]), Data::from("theirs")),
            Change::put(
                path(&["other", "items", "org/repo.1"]),
                Data::Map([("label".to_owned(), Data::from("beta"))].into()),
            ),
        ]);
    });
    window.frames(3);
    let out = said(&window);
    assert!(out.contains("vals=alpha|beta"), "{out}");
    assert!(out.contains("flags=true,true,true|true,true,true"), "{out}");
    assert!(out.contains("own:v1.2/a=alpha:mine"), "{out}");
    assert!(out.contains("other:org/repo.1=beta:theirs/mine"), "{out}");
    assert_eq!(problems(&mut window), Vec::<String>::new());
}

#[test]
fn store_bad_arguments_and_retired_kept_require_error_clearly() {
    const BAD_ARGS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")

local sync_cases = {
	{ "list-empty", function() store.list() end, "store.list: path needs at least one part" },
	{ "list-no-path", function() store.list({ order = function() return nil end }) end, "store.list: path needs at least one part" },
	{ "list-no-spec", function() store.list("items") end, "store.list: spec table is missing" },
	{ "list-empty-part", function() store.list("", { order = function() return nil end }) end, "store.list: part 1 is empty" },
	{ "list-nil-part", function() store.list(nil, { order = function() return nil end }) end, "store.list: part 1 is nil" },
	{ "list-num-part", function() store.list(123, { order = function() return nil end }) end, "store.list: part 1 is not text" },
	{ "read-empty", function() store.read.value() end, "read.value: path needs at least one part" },
	{ "read-nil", function() store.read.value(nil) end, "read.value: part 1 is nil" },
	{ "read-empty-str", function() store.read.value("") end, "read.value: part 1 is empty" },
	{ "read-num", function() store.read.value(42) end, "read.value: part 1 is not text" },
	{ "of-nil", function() store.of() end, "store.of: owner is nil" },
	{ "of-empty", function() store.of("") end, "store.of: owner is empty" },
	{ "of-num", function() store.of(9) end, "store.of: owner is not text" },
}

local write_cases = {
	{ "put-empty", function() store.put() end, "store.put: path needs at least one part" },
	{ "put-no-val", function() store.put("a") end, "store.put: value is nil" },
	{ "put-nil-val", function() store.put("a", nil) end, "store.put: value is nil" },
	{ "put-empty-part", function() store.put("", 1) end, "store.put: part 1 is empty" },
	{ "put-num-part", function() store.put(123, 1) end, "store.put: part 1 is not text" },
	{ "remove-empty", function() store.remove() end, "store.remove: path needs at least one part" },
	{ "remove-empty-part", function() store.remove("") end, "store.remove: part 1 is empty" },
	{ "remove-nil-part", function() store.remove(nil) end, "store.remove: part 1 is nil" },
	{ "remove-num-part", function() store.remove(7) end, "store.remove: part 1 is not text" },
}

local function check_all(cases)
	for _, c in cases do
		local ok, err = pcall(c[2])
		if ok then
			return "did-not-error:" .. c[1]
		end
		if not string.find(tostring(err), c[3], 1, true) then
			return "bad-msg:" .. c[1] .. "=" .. tostring(err)
		end
	end
	return "ok"
end

local sync_summary = check_all(sync_cases)
local write_summary = "pending"

return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.text("sync=" .. sync_summary .. " writes=" .. write_summary, {}),
			ui.button({ key = "check-writes", label = "Check writes", onPress = function()
				write_summary = check_all(write_cases)
			end }),
		})
	end,
}
"#;
    let mut window = Window::screen("badargs", BAD_ARGS);
    window.frames(3);
    press(&mut window, "badargs", "check-writes");
    let out = said(&window);
    assert!(out.contains("sync=ok writes=ok"), "{out}");
    assert_eq!(problems(&mut window), Vec::<String>::new());

    const RETIRED_KEPT: &str = r#"
local ui = require("@rune/ui")
local kept = require("@attn/kept")
return {
	render = function()
		return ui.text(tostring(kept), {})
	end,
}
"#;
    let mut retired = Window::screen("retired", RETIRED_KEPT);
    retired.frames(2);
    let retired_problems = problems(&mut retired);
    assert!(
        retired_problems.iter().any(|p| p.contains("@attn/kept")),
        "requiring @attn/kept must fail: {retired_problems:?}"
    );
}

const WRITES_UNPRESSED: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local function write()
	store.put("seen", WHEN, true)
end
attn.everyFrame(WHEN == "frame")
if WHEN == "timer" then
	task.delay(0.1, write)
end
local framed = false
return {
	frame = function()
		if not framed then
			framed = true
			task.spawn(write)
		end
		return nil
	end,
	render = function()
		return ui.col({}, { ui.row({ key = "pill", w = 60, h = 20, role = "button", label = "pill", onHover = function()
			if WHEN == "hover" then
				write()
			end
		end }, { ui.text("pill", {}) }) })
	end,
}
"#;

fn hover(window: &mut Window, screen: &str, key: &str) {
    let (x, y) = (window.rt.find(&part_key(screen, key))).expect("the part is drawn");
    window.rt.pointer_move(x, y);
    window.frames(3);
}

#[test]
fn a_hover_a_frame_and_a_timer_write_data_at_the_home() {
    for when in ["hover", "frame", "timer"] {
        let source = WRITES_UNPRESSED.replace("WHEN", &format!("{when:?}"));
        let mut window = Window::screen("unpressed", &source);
        window.frames(2);
        if when == "hover" {
            hover(&mut window, "unpressed", "pill");
        }
        window.frames(10);
        assert_eq!(
            the_one_call(&mut window).write,
            Some(Change::put(path(&["seen", when]), Data::Bool(true))),
            "{when}"
        );
        assert_eq!(problems(&mut window), Vec::<String>::new(), "{when}");
    }
}

const DROPS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local said = "nothing"
local kept = store.list("kept", { order = function(it) return { "all", it.id } end })
return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.text("left " .. said, {}),
			ui.button({ key = "drop", label = "Drop", onPress = function()
				store.remove("kept", "b")
				local left = {}
				for i, it in ipairs(kept:items()) do
					left[i] = it.id
				end
				said = table.concat(left, ",")
			end }),
		})
	end,
}
"#;

#[test]
fn the_items_a_handler_reads_right_after_it_removes_one_have_no_hole() {
    let mut window = Window::screen("keeps", DROPS);
    let kept = |id: &str| {
        let item = Data::Map([("id".to_owned(), Data::from(id))].into());
        Change::put(path(&["keeps", "kept", id]), item)
    };
    window.update(|world| world.scripts.apply(["a", "b", "c"].map(kept).into()));
    window.frames(1);
    window.frames_until_placed();
    press(&mut window, "keeps", "drop");
    let removed = the_one_call(&mut window);
    let mut change = removed.write.expect("a write");
    change.path.insert(0, "keeps".into());
    window.update(|world| world.scripts.apply(vec![change]));
    removed.outcome.ok();
    window.frames(2);
    assert!(said(&window).contains("left a,c"), "{}", said(&window));
    assert_eq!(problems(&mut window), Vec::<String>::new());
}

const READS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local said = {}
local function read(from)
	local got = attn.run("rows", { from = from })
	said[#said + 1] = `{from} {got.outcome} {got.result and got.result.count or got.reason}`
end
task.spawn(read, "start")
attn.everyFrame(true)
local framed = false
return {
	frame = function()
		if not framed then
			framed = true
			task.spawn(read, "frame")
			task.delay(0.1, read, "timer")
		end
		return nil
	end,
	render = function()
		return ui.text(table.concat(said, ", "), {})
	end,
}
"#;

#[test]
fn a_screen_reads_with_no_press_as_it_starts_from_a_frame_and_from_a_timer_and_gets_the_result() {
    let mut window = Window::screen("reads", READS);
    let mut asked = Vec::new();
    for _ in 0..12 {
        window.frames(1);
        for call in std::mem::take(&mut window.world_mut().called) {
            asked.push(from(&call).to_owned());
            let count = Data::Integer(asked.len() as i64);
            call.outcome
                .answered(Data::Map([("count".to_owned(), count)].into()));
        }
    }
    window.frames(2);
    assert_eq!(asked, ["start", "frame", "timer"]);
    assert!(
        said(&window).contains("start ok 1, frame ok 2, timer ok 3"),
        "{}",
        said(&window)
    );
    assert_eq!(problems(&mut window), Vec::<String>::new());
}

const VIRTUAL_ROW_RUNS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.virtualList({ key = "rows", count = 100, estimatedRowHeight = 24, grow = 1, minH = 0,
			renderRow = function(i)
				task.spawn(function() attn.run("rows", { first = i }) end)
				return ui.text(tostring(i), {})
			end })
	end,
}
"#;

#[test]
fn a_command_run_while_a_virtual_list_builds_a_row_is_refused_with_the_modules_line() {
    let mut window = Window::screen("rows", VIRTUAL_ROW_RUNS);
    window.frames(3);
    let problems = problems(&mut window);
    assert!(
        !problems.is_empty()
            && problems
                .iter()
                .all(|p| p.contains("not while it draws or orders a list")),
        "{problems:?}"
    );
    assert!(window.world().called.is_empty());
}

/// Asks again on every answer, and counts what a timer runs beside it. Every item placed runs its
/// order function, so a window that changes one each frame keeps it past its budget. 60,000 steps
/// take at most 2.4 ms of CPU by the receipt of `HEAVY` in `tiles.rs`, under the watchdog's cut, and
/// dwarf the frame of the tile beside it, which so pays little of what each frame costs.
const ASKS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local attn = require("@attn/attn")
local answers, ticks = 0, 0
local items = store.of("t").list("items", { order = function(it)
	local x = 0
	for i = 1, 60000 do x += i % 7 end
	return { "all", it.id }
end })
task.spawn(function()
	while true do
		answers += attn.run("rows", {}).result
	end
end)
task.spawn(function()
	while task.wait(0.02) do
		ticks += 1
	end
end)
return {
	render = function()
		return ui.text(`answers {answers} ticks {ticks}`, {})
	end,
}
"#;

const MOVES: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
attn.everyFrame(true)
return {
	frame = function() return nil end,
	render = function() return ui.text("moves", {}) end,
}
"#;

/// Close to the most one entry may take, which each frame of a tile past its budget then costs.
const COSTLY_MS: f64 = 8.0;
const LIGHT_MS: f64 = 1.0;

fn answer_all(window: &mut Window) {
    for call in std::mem::take(&mut window.world_mut().called) {
        window.update(|_| call.outcome.answered(Data::Integer(1)));
    }
}

/// Runs a frame for each of `ranks`, in which the `asks` screen places its item again and which
/// costs the window `ms`.
fn past_its_budget(window: &mut Window, ranks: std::ops::Range<i64>, ms: f64) {
    for rank in ranks {
        window.update(|world| {
            world.update_ms = ms;
            world.scripts.apply(vec![item("ash", rank)]);
        });
        window.frames(1);
    }
}

#[test]
fn a_screen_past_its_drawing_budget_draws_the_answer_to_its_command_and_nothing_else() {
    let mut window = Window::screen("asks", ASKS);
    window.frames(2);
    past_its_budget(&mut window, 0..20, 2.0 * COSTLY_MS);
    let held = said(&window);
    past_its_budget(&mut window, 20..50, 2.0 * COSTLY_MS);
    assert_eq!(said(&window), held, "a timer earns no turn past the budget");
    assert!(held.contains("answers 0"), "{held}");

    answer_all(&mut window);
    past_its_budget(&mut window, 50..52, 2.0 * COSTLY_MS);
    assert!(said(&window).contains("answers 1"), "{}", said(&window));

    window.update(|world| {
        world.shown.remove("asks");
    });
    let turns = window.stats("asks").turns;
    answer_all(&mut window);
    past_its_budget(&mut window, 52..82, 2.0 * COSTLY_MS);
    assert_eq!(
        window.stats("asks").turns,
        turns,
        "a hidden screen's answer waits until it shows"
    );
}

#[test]
fn a_screen_past_its_drawing_budget_draws_an_answer_when_scripts_are_followed_twice_in_its_frame() {
    let mut window = Window::screen("asks", ASKS);
    window.frames(2);
    past_its_budget(&mut window, 0..60, 2.0 * COSTLY_MS);
    answer_all(&mut window);
    window.update(|world| world.follows_twice = true);
    past_its_budget(&mut window, 60..62, 2.0 * COSTLY_MS);
    assert!(said(&window).contains("answers 1"), "{}", said(&window));
}

#[test]
fn a_costly_screen_that_asks_again_on_every_answer_leaves_the_tile_beside_it_every_turn() {
    let mut window = Window::screens(&[("asks", ASKS), ("moves", MOVES)], world::CELL, |_| ());
    window.frames(2);
    past_its_budget(&mut window, 0..60, COSTLY_MS + LIGHT_MS);
    let (asks, moves) = (window.stats("asks"), window.stats("moves"));
    for rank in 60..180 {
        answer_all(&mut window);
        past_its_budget(&mut window, rank..rank + 1, COSTLY_MS + LIGHT_MS);
    }
    let (asked, moved) = (window.stats("asks"), window.stats("moves"));
    assert_eq!(
        (moved.turns - moves.turns, moved.skipped - moves.skipped),
        (120, 0),
        "{moved:?}"
    );
    let earned = asked.turns - asks.turns;
    assert!(
        (10..=20).contains(&earned),
        "two seconds of answers earned {earned} turns"
    );
}

const COLOURED: &str = r##"
local ui = require("@rune/ui")
local store = require("@attn/store")
local items = store.of("t").list("items", {
	order = function(it)
		return { "shown", it.rank, it.id }
	end,
	head = function(section)
		return ui.text("head", { key = "head", color = "accent" })
	end,
	row = function(it)
		return ui.words("row " .. it.name, { key = "row", color = "accent" })
	end,
})
return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.text("own", { key = "own", color = "accent" }),
			ui.col({}, ui.each({ { id = "kept", at = 1 } }, "id", "at", function()
				return ui.text("kept", { color = "accent" })
			end)),
			ui.words("Said", { key = "said", type = "heading", color = "accent" }),
			ui.head({ key = "owed", name = { { text = 13, type = "heading", color = "accent" }, { text = "waiting" } } }),
			ui.list({ key = "items", from = items }),
		})
	end,
}
"##;

fn inks_of(window: &Window, words: &[&str]) -> Vec<Option<rune::Color>> {
    let elements = window.rt.elements();
    (words.iter())
        .map(|said| {
            let drawn = elements.iter().find(|e| e.text.as_deref() == Some(said));
            drawn
                .unwrap_or_else(|| panic!("{said} is drawn"))
                .text_color
        })
        .collect()
}

#[test]
fn a_screen_draws_in_the_scheme_its_host_gives_and_all_of_it_again_when_that_changes() {
    let mut window = Window::screen("coloured", COLOURED);
    window.update(|world| world.scripts.apply(vec![item("ash", 1)]));
    window.frames(3);
    let everything = ["own", "kept", "Said", "13", "head", "row ash"];
    let accent = |scheme: &attn_ui::colors::ColorScheme| Some(scheme.colors(true).ui.accent);
    let attn = attn_ui::colors::scheme_for(None);
    let tokyo = std::rc::Rc::new(attn_ui::colors::scheme_for(Some("tokyo-night")).clone());
    assert_ne!(accent(attn), accent(&tokyo), "the two schemes differ");
    assert_eq!(inks_of(&window, &everything), [accent(attn); 6]);

    window.update(|world| world.scripts.draw_in(&tokyo));
    window.frames(2);
    assert_eq!(inks_of(&window, &everything), [accent(&tokyo); 6]);
}

/// The problems a screen has whose render returns `part`.
fn drawing(part: &str) -> Vec<String> {
    let source = format!(
        "local ui = require(\"@rune/ui\")\nlocal live = ui.live and ui.live(0)\nreturn {{ render = function() return ui.col({{}}, {{ {part} }}) end }}"
    );
    let mut window = Window::screen("part", &source);
    window.update(|world| {
        world
            .scripts
            .set_logos(1, attn_tile::screen::Logos::default)
    });
    window.frames(2);
    problems(&mut window)
}

const ASKS_NAMED: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local items = store.of("t").list("items", {
	order = function(it)
		return { "all", it.rank, it.id }
	end,
	row = function(it)
		return ui.row({}, { ui.ask({ key = "row." .. it.id, ask = it.name }) })
	end,
})
return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.ask({ key = "top", ask = "a-top" }),
			ui.list({ key = "items", from = items }),
		})
	end,
}
"#;

fn draw_asks(window: &mut Window) {
    window.update(|world| {
        world.scripts.draw_asks(attn_tile::AsksOf {
            draw: |world: &World, part| {
                let said = world.asks.get(part.ask)?;
                Some(rune::text(said.clone()).label(said.clone()).key(part.key))
            },
            reads: |world| {
                use std::hash::{DefaultHasher, Hash, Hasher};
                let mut h = DefaultHasher::new();
                world.asks.hash(&mut h);
                h.finish()
            },
        })
    });
}

#[test]
fn a_screen_and_its_list_rows_draw_the_asks_they_name_and_draw_them_again_when_they_move() {
    let mut window = Window::screen("asks", ASKS_NAMED);
    draw_asks(&mut window);
    window.update(|world| {
        world.asks = BTreeMap::from([
            ("a-top".to_owned(), "Which store?".to_owned()),
            ("a-ash".to_owned(), "Which tree?".to_owned()),
        ]);
        world
            .scripts
            .apply(vec![item("a-ash", 1), item("a-gone", 2)]);
    });
    window.frames(3);
    assert!(
        said(&window).contains("Which store?") && said(&window).contains("Which tree?"),
        "{}",
        said(&window)
    );
    assert_eq!(
        window.rt.state.scripts.asks_named(),
        ["a-ash", "a-gone", "a-top"].map(str::to_owned).into()
    );

    window.update(|world| {
        world.asks.insert("a-ash".into(), "Ash it is".into());
        world.asks.remove("a-top");
        world.asks.insert("a-gone".into(), "Back again".into());
    });
    window.frames(3);
    let now = said(&window);
    assert!(
        now.contains("Ash it is") && now.contains("Back again") && !now.contains("Which"),
        "{now}"
    );
}

#[test]
fn an_ask_with_no_id_or_where_no_asks_are_given_says_so() {
    let source = |part: &str| {
        format!(
            "local ui = require(\"@rune/ui\")\nreturn {{ render = function() return ui.col({{}}, {{ {part} }}) end }}"
        )
    };
    let mut without = Window::screen("part", &source(r#"ui.ask({ ask = "a-1" })"#));
    without.frames(2);
    assert!(
        (problems(&mut without).iter())
            .any(|p| p.contains("ui.ask draws only where attn gives screens its asks"))
    );
    let mut nameless = Window::screen("part", &source(r#"ui.ask({ key = "it" })"#));
    draw_asks(&mut nameless);
    nameless.frames(2);
    assert!(
        (problems(&mut nameless).iter()).any(|p| p.contains("ui.ask needs ask = the id of an ask"))
    );
}

#[test]
fn a_part_attn_draws_refuses_a_prop_that_sets_its_look_and_names_both() {
    for (part, element, prop) in [
        (r##"ui.words("Hi", { size = 20 })"##, "ui.words", "size"),
        (r##"ui.well({ fill = "accent" }, {})"##, "ui.well", "fill"),
        (
            r##"ui.button("Go", { key = "go", px = 4 })"##,
            "ui.button",
            "px",
        ),
        (
            r##"ui.switch({ label = "On", opacity = 0.5 })"##,
            "ui.switch",
            "opacity",
        ),
        (
            r##"ui.field({ key = "f", radius = 9 })"##,
            "ui.field",
            "radius",
        ),
        (
            r##"ui.popover({ anchor = "a", shadow = "md" }, {})"##,
            "ui.popover",
            "shadow",
        ),
        (
            r##"ui.menu({ key = "m", anchor = "a", border = "accent" })"##,
            "ui.menu",
            "border",
        ),
        (
            r##"ui.logo({ harness = "codex", pad = 2 })"##,
            "ui.logo",
            "pad",
        ),
        (
            r##"ui.listRow({ key = "r", title = "Ash", fill = "accent" })"##,
            "ui.listRow",
            "fill",
        ),
        (
            r##"ui.head({ key = "h", name = "Crew", color = "accent" })"##,
            "ui.head",
            "color",
        ),
        (
            r##"ui.note("Empty", { key = "n", size = 9 })"##,
            "ui.note",
            "size",
        ),
        (r##"ui.gap("group", { pad = 2 })"##, "ui.gap", "pad"),
        (
            r##"ui.column({ key = "c", px = 2 }, {})"##,
            "ui.column",
            "px",
        ),
        (
            r##"ui.pill({ key = "p", label = "All", look = "quiet", radius = 2 })"##,
            "ui.pill",
            "radius",
        ),
        (
            r##"ui.foldRow({ key = "f", label = "2 more", onPress = print, weight = 700 })"##,
            "ui.foldRow",
            "weight",
        ),
        (
            r##"ui.agentRow({ key = "a", name = "Ash", harness = "codex", state = "idle", radius = 2 })"##,
            "ui.agentRow",
            "radius",
        ),
        (
            r##"ui.dot({ state = "idle", w = 3, fill = "accent" })"##,
            "ui.dot",
            "fill",
        ),
        (
            r##"ui.busyDots({ color = "accent" })"##,
            "ui.busyDots",
            "color",
        ),
        (
            r##"ui.askMark({ count = 1, color = "accent" })"##,
            "ui.askMark",
            "color",
        ),
        (
            r##"ui.crewPill({ key = "p", kind = "resting", name = "Ash", onStart = print, fill = "accent" })"##,
            "ui.crewPill",
            "fill",
        ),
        (
            r##"ui.pillStrip({ key = "s", label = "Crew", px = 2 }, {})"##,
            "ui.pillStrip",
            "px",
        ),
        (
            r##"ui.desktopChip({ key = "d", name = "Work", slot = 1, border = "accent" })"##,
            "ui.desktopChip",
            "border",
        ),
        (
            r##"ui.chipStrip({ key = "c", name = "Work", pad = 2 }, {})"##,
            "ui.chipStrip",
            "pad",
        ),
        (
            r##"ui.waitingPill({ key = "w", waiting = 1, fill = "accent" })"##,
            "ui.waitingPill",
            "fill",
        ),
        (
            r##"ui.runsChip({ key = "r", runs = 1, px = 2 })"##,
            "ui.runsChip",
            "px",
        ),
        (
            r##"ui.criticalNotice({ key = "c", count = 1, radius = 2 })"##,
            "ui.criticalNotice",
            "radius",
        ),
        (
            r##"ui.snoozeMenu({ key = "z", anchor = "a", radius = 2 })"##,
            "ui.snoozeMenu",
            "radius",
        ),
        (
            r##"ui.refusal("Taken", { key = "why", color = "accent" })"##,
            "ui.refusal",
            "color",
        ),
        (
            r##"ui.errorBox("Denied", { key = "why", fill = "accent" })"##,
            "ui.errorBox",
            "fill",
        ),
        (
            r##"ui.ask({ ask = "a-1", border = "accent" })"##,
            "ui.ask",
            "border",
        ),
    ] {
        let problems = drawing(part);
        assert!(
            (problems.iter()).any(|p| p.contains(element) && p.contains(&format!("`{prop}`"))),
            "{part}: {problems:?}"
        );
    }
    for allowed in [
        r##"ui.words("Hi", { key = "hi", type = "small", color = "dimmed", mt = 4, grow = 1 })"##,
        r##"ui.button("Go", { key = "go", w = 90, help = "Goes" })"##,
        r##"ui.words("Hi", { opacity = live })"##,
    ] {
        assert_eq!(drawing(allowed), Vec::<String>::new(), "{allowed}");
    }
}

const TABLE: &str = include_str!("../../../../examples/modules/table/viewer.luau");
const TABLE_ROWS: i64 = 150_000;

/// Answers the viewer's "rows" as the module's program does, for a file at `version` whose cells are "cell".
fn answer_table(window: &mut Window, columns: usize, cell: &str, version: &str) {
    let list = |values: Vec<Data>| Data::List(values);
    for call in std::mem::take(&mut window.world_mut().called) {
        let Data::Map(args) = &call.args else {
            panic!("{:?}", call.args)
        };
        let number = |name: &str| match args.get(name) {
            Some(Data::Integer(n)) => *n,
            other => panic!("{name} is {other:?}"),
        };
        let shown = (number("left") - 1) as usize..columns.min(number("right") as usize);
        let mut answer = vec![("version".to_owned(), Data::from(version))];
        if args.get("version") != Some(&Data::from(version)) {
            let rows = (number("first").max(1)..=number("last").min(TABLE_ROWS)).map(|r| {
                list(
                    shown
                        .clone()
                        .map(|c| {
                            Data::String(format!("{r}.{c}.{cell}").chars().take(120).collect())
                        })
                        .collect(),
                )
            });
            let longest = Data::Integer(10 + cell.len() as i64);
            answer.extend([
                ("count".to_owned(), Data::Integer(TABLE_ROWS)),
                ("columns".to_owned(), Data::Integer(columns as i64)),
                (
                    "header".to_owned(),
                    list(
                        shown
                            .clone()
                            .map(|c| Data::String(format!("column {c}")))
                            .collect(),
                    ),
                ),
                ("longest".to_owned(), list(vec![longest; shown.len()])),
                ("rows".to_owned(), list(rows.collect())),
            ]);
        }
        let answer = Data::Map(answer.into_iter().collect());
        window.update(|_| call.outcome.answered(answer));
    }
}

fn table_window(size: (f32, f32)) -> Window {
    Window::screens(&[("table", TABLE)], size, |world| {
        let subject = Data::Map([("path".to_owned(), Data::from("/tmp/wide.csv"))].into());
        world.subjects.insert("table".into(), subject);
        world.scripts.apply(vec![Change::put(
            path(&["attn", "programs", "table/table", "state"]),
            Data::from("started"),
        )]);
    })
}

#[test]
fn the_example_table_viewer_scrolls_long_text_and_many_columns_with_no_strike() {
    let long = "x".repeat(120);
    for (columns, height, cell) in [(30, 500.0, long.as_str()), (20, 1400.0, "x")] {
        let mut window = table_window((900.0, height));
        let scroll = |window: &mut Window, frames: usize| {
            for _ in 0..frames {
                window.update(|world| world.update_ms = 2.0);
                window.rt.wheel(450.0, height / 2.0, -2400.0);
                window.frames(1);
                answer_table(window, columns, cell, "1");
            }
            window.frames(3);
        };
        scroll(&mut window, 5);
        assert!(
            said(&window).contains(".0.x"),
            "{columns} columns at {height}"
        );
        focus_screen(&mut window, "table");
        window.rt.wheel(450.0, height / 2.0, -12_000.0);
        window.frames(1);
        window.rt.key(key_event(rune::Key::Right, false));
        for _ in 0..4 {
            answer_table(&mut window, columns, cell, "1");
            window.frames(1);
        }
        let turned = said(&window);
        let first = turned
            .split("columns ")
            .nth(1)
            .and_then(|rest| rest.split('–').next());
        let first: usize = first.and_then(|first| first.parse().ok()).unwrap();
        assert!(
            first > 1 && turned.contains(&format!(".{}.x", first - 1)),
            "rows asked for before Right leave room for the later columns' rows"
        );
        while !said(&window).contains(&format!("column {}", columns - 1)) {
            let before = said(&window);
            window.rt.key(key_event(rune::Key::Right, false));
            scroll(&mut window, 2);
            assert_ne!(said(&window), before, "Right shows later columns");
        }
        for _ in 0..150 {
            window.frames(1);
            answer_table(&mut window, columns, cell, "2");
        }
        window.frames(3);
        assert!(
            said(&window).contains(&format!("column {}", columns - 1)),
            "a file that changed still shows the columns turned to"
        );
        let stats = window.stats("table");
        assert!(
            stats.strikes == 0 && stats.stopped.is_none(),
            "{columns} columns at {height}: {stats:?}"
        );
    }
}

#[test]
fn a_part_says_what_it_needs_and_what_its_props_take() {
    for (part, says) in [
        (r#"ui.listRow({ title = "Ash" })"#, "needs key"),
        (r#"ui.listRow({ key = "r" })"#, "needs its title"),
        (
            r#"ui.listRow({ key = "r", title = "Ash", tint = "warning" })"#,
            "tint is error or accent, not warning",
        ),
        (
            r#"ui.listRow({ key = "r", title = "Ash", on = "roof" })"#,
            "on is panel or well, not roof",
        ),
        (
            r#"ui.listRow({ key = "r", title = "Ash", lead = { mark = "x" } })"#,
            "lead is { icon }, { mark }, { dot }, { caret } or { logo }",
        ),
        (
            r#"ui.listRow({ key = "r", title = "Ash", lead = { dot = "plaid" } })"#,
            "no colour \"plaid\"",
        ),
        (
            r#"ui.listRow({ key = "r", title = "Ash", controls = { { key = "go", icon = "bell", label = "Go" } } })"#,
            "controls need onControl",
        ),
        (r#"ui.head({ key = "h" })"#, "needs its name"),
        (
            r#"ui.head({ key = "h", name = "Runs", action = { key = "all", words = "all" } })"#,
            "action needs onAction",
        ),
        (r#"ui.gap("row")"#, "ui.gap(\"section\")"),
        (
            r#"ui.pill({ key = "p", label = "All", look = "quiet", tone = "warning" })"#,
            "takes a look or a tone",
        ),
        (
            r#"ui.field({ key = "f", look = "search", lines = 3 })"#,
            "has one line",
        ),
        (
            r#"ui.button({ key = "b", icon = "play", label = "Play", size = "small" })"#,
            "size is \"large\"",
        ),
        (
            r#"ui.button({ label = "Play", size = "large" })"#,
            "only a button with an icon takes size",
        ),
        (r#"ui.keyHints({ keys = {} })"#, "needs key"),
        (r#"ui.spinner({})"#, "needs key"),
        (r#"ui.dot({})"#, "needs its state"),
        (r#"ui.askMark({ count = -1 })"#, "count is a whole number"),
        (
            r#"ui.logo({ harness = "codex", on = "roof" })"#,
            "on is panel, well, elevated or selected, not roof",
        ),
        (
            r#"ui.agentRow({ key = "a", harness = "codex", state = "idle" })"#,
            "needs its name",
        ),
        (
            r#"ui.agentRow({ key = "a", name = "Ash", harness = "codex", state = "idle", settle = true })"#,
            "settle needs onSettle",
        ),
        (
            r#"ui.agentRow({ key = "a", name = "Ash", harness = "codex", state = "idle", chain = { label = "Chain", mark = { letter = "B" } } })"#,
            "chain needs onChain, or the agent's id for attn's own card to open",
        ),
        (
            r#"ui.agentRow({ key = "a", id = "a", name = "Ash", harness = "codex", state = "idle", onChainHover = function() end })"#,
            "onChainHover needs onChain",
        ),
        (
            r#"ui.listRow({ key = "r", title = "Ash", settling = {} })"#,
            "settling is { firesAt = a time } or { held = true }",
        ),
        (
            r#"ui.crewPill({ key = "p", kind = "asleep", name = "Ash" })"#,
            "kind is setup, active or resting, not asleep",
        ),
        (
            r#"ui.crewPill({ key = "p", kind = "resting", name = "Ash" })"#,
            "a resting pill needs onStart",
        ),
        (
            r#"ui.crewPill({ key = "p", kind = "setup", name = "Ash" })"#,
            "needs phase = unconfigured, configuring or starting",
        ),
        (
            r#"ui.desktopChip({ key = "d", name = "Work" })"#,
            "needs its slot",
        ),
        (
            r#"ui.waitingPill({ waiting = 1 })"#,
            "needs key = a name for it",
        ),
        (
            r#"ui.waitingPill({ key = "w", waiting = -1 })"#,
            "waiting is a whole number",
        ),
        (
            r#"ui.waitingPill({ key = "w", names = { 1 } })"#,
            "names is a list of texts",
        ),
        (
            r#"ui.runsChip({ key = "r", runs = 1.5 })"#,
            "runs is a whole number",
        ),
        (
            r#"ui.criticalNotice({ key = "c", count = "2" })"#,
            "count is a whole number",
        ),
        (
            r#"ui.desktopChip({ key = "d", name = "Work", slot = 1, drop = "lost" })"#,
            "drop is source, accepts or target, not lost",
        ),
        (
            r#"ui.snoozeMenu({ key = "z", anchor = "a", open = true, name = "Ash", onPick = print })"#,
            "needs onWait",
        ),
        (
            r#"ui.field({ key = "f", look = "search", failed = true })"#,
            "takes no failed",
        ),
        (
            r#"ui.popover({ anchor = "a", open = true, title = "Rename", w = 200 })"#,
            "takes no w, onHover or label",
        ),
        (
            r#"ui.popover({ anchor = "a", open = true, actions = { { key = "save", label = "Save" } } })"#,
            "a popover with actions needs its title",
        ),
        (
            r#"ui.popover({ anchor = "a", open = true, title = "Rename", actions = { { key = "save", label = "Save" } } })"#,
            "actions need onAction",
        ),
    ] {
        let problems = drawing(part);
        assert!(
            problems.iter().any(|p| p.contains(says)),
            "{part}: {problems:?}"
        );
    }
}

const PARTS: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local function tell(from)
	return function(event)
		attn.run("tell", { from = from, key = event.key, anchor = event.anchor })
	end
end
return {
	render = function()
		return ui.column({ key = "all", scroll = true }, {
			ui.listRow({
				key = "home", title = "Home", quiet = true, current = true, keys = "go home",
				description = "go home", value = "current", lead = { icon = "home" },
			}, { ui.words(3, { type = "mono", color = "error" }) }),
			ui.listRow({
				key = "ash", title = "Ash", detail = "attn", subtitle = "writes", lead = { dot = "working" },
				controls = { { key = "snooze", icon = "bell", label = "Snooze Ash" } },
				onControl = tell("control"), onPress = tell("row"),
			}),
			ui.head({ key = "more", name = "More", open = false, onPress = tell("head") }),
			ui.head({
				key = "runs", name = "Automations", section = true, label = "Automations, two",
				action = { key = "all", words = "all", label = "Open Automations" }, onAction = tell("action"),
			}, { ui.pill({ key = "owed", label = "2 waiting", tone = "warning", dot = true, text = "2 waiting", onPress = tell("pill") }) }),
			ui.pill({ key = "builders", label = "Builders 4", look = "current", icon = "role-code", onPress = tell("pill") }),
			ui.foldRow({ key = "finished", label = "2 finished runs", open = true, onPress = tell("fold") }),
			ui.gap("section"),
			ui.note("Nobody else.", { key = "empty" }),
		})
	end,
}
"##;

fn told(window: &mut Window) -> (String, Option<String>, Option<String>) {
    let call = the_one_call(window);
    let Data::Map(args) = call.args else {
        panic!("{:?} has no args", call.args)
    };
    let said = |name: &str| args.get(name).and_then(Data::as_str).map(str::to_owned);
    (said("from").expect("from"), said("key"), said("anchor"))
}

#[test]
fn a_press_on_a_part_of_a_row_or_a_head_hands_back_the_screens_own_keys() {
    let mut window = Window::screen("parts", PARTS);
    window.frames(3);
    assert_eq!(problems(&mut window), Vec::<String>::new());

    hover(&mut window, "parts", "ash");
    for (part, from, key, anchor) in [
        ("ash.snooze", "control", "snooze", Some("ash.snooze")),
        ("runs.all", "action", "all", Some("runs.all")),
        ("ash", "row", "ash", None),
        ("owed", "pill", "owed", None),
        ("builders", "pill", "builders", None),
        ("finished", "fold", "finished", None),
        ("more", "head", "more", None),
    ] {
        press(&mut window, "parts", part);
        let heard = (
            from.to_owned(),
            Some(key.to_owned()),
            anchor.map(str::to_owned),
        );
        assert_eq!(told(&mut window), heard, "{part}");
    }
    press(&mut window, "parts", "home");
    assert!(
        window.world_mut().called.is_empty(),
        "a row without onPress takes no press"
    );
}

#[test]
fn attns_parts_draw_in_attns_inks_and_say_what_they_are() {
    let mut window = Window::screen("parts", PARTS);
    window.frames(3);
    let ui = &attn_ui::colors::scheme_for(None).colors(true).ui;
    assert_eq!(
        inks_of(
            &window,
            &[
                "Home",
                "Ash",
                "3",
                "AUTOMATIONS",
                "2 finished runs",
                "Nobody else."
            ]
        ),
        [
            ui.text_primary,
            ui.text_primary,
            ui.error,
            ui.text_tertiary,
            ui.text_tertiary,
            ui.text_muted,
        ]
        .map(Some)
    );
    let tree = said(&window);
    for named in [
        "Automations, two",
        "Open Automations",
        "Builders 4",
        "\"selected\"",
        "\"current\"",
        "Snooze Ash",
    ] {
        assert!(tree.contains(named), "{named}: {tree}");
    }
}

const ROWS: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local items = store.of("t").list("items", {
	order = function(it)
		return { "shown", it.rank, it.id }
	end,
	row = function(it, read, at)
		return ui.listRow({ key = it.id, title = it.name, atCursor = at.selected })
	end,
})
return {
	render = function()
		return ui.list({ key = "items", from = items, onOpen = function(event)
			attn.run("open", { key = event.key })
		end })
	end,
}
"##;

#[test]
fn a_list_row_in_a_list_opens_its_item_and_leaves_the_keyboard_to_the_list() {
    let mut window = Window::screen("rows", ROWS);
    window.update(|world| {
        world.scripts.apply(
            (1..60)
                .map(|rank| item(&format!("n{rank}"), rank))
                .collect(),
        )
    });
    window.frames(3);
    assert_eq!(problems(&mut window), Vec::<String>::new());

    let elements = window.rt.elements();
    let title = (elements.iter())
        .find(|e| e.text.as_deref() == Some("n2"))
        .expect("the second row is drawn");
    let [x, y, w, h] = title.rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(2);
    let call = the_one_call(&mut window);
    assert_eq!(call.command, "open");
    assert_eq!(
        call.args,
        Data::Map([("key".to_owned(), Data::from("id-n2"))].into())
    );
    let row = |window: &Window, name: &str| {
        let elements = window.rt.elements();
        let title = (elements.iter())
            .position(|e| e.text.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("{name} is drawn"));
        (std::iter::successors(Some(title), |at| elements[*at].parent))
            .map(|at| elements[at].clone())
            .find(|e| e.role == "listitem")
            .unwrap_or_else(|| panic!("{name} is a list item"))
    };
    let focused = (window.rt.elements().into_iter()).find(|e| e.focused);
    assert_eq!(
        focused.and_then(|e| e.key),
        Some(part_key("rows", "items")),
        "the list keeps the keyboard"
    );
    assert!(!row(&window, "n2").focusable);
    down(&mut window, 1);
    let tree = window.tree();
    let first = find(&tree, &part_key("rows", "items/id-n1")).expect("the first row is drawn");
    assert_eq!(first["states"], serde_json::json!(["selected"]));
    assert!(
        elements
            .iter()
            .any(|e| e.key.as_deref().is_some_and(|k| k.ends_with("scroll-bar"))),
        "a list that scrolls draws attn's bar"
    );
}

const KEYED_LIST: &str = r##"
local ui = require("@rune/ui")
local store = require("@attn/store")
local items = store.of("t").list("items", {
	order = function(it)
		return { "shown", it.rank, it.id }
	end,
	row = function(it, read, at)
		return ui.listRow({ key = it.id, title = it.name, atCursor = at.selected })
	end,
})
local function listed()
	return ui.keys({ key = "keys", keys = { "x" }, onKey = function() end }, {
		ui.list({ key = "items", from = items }),
	})
end
return { render = function() return WHOLE end }
"##;

#[test]
fn a_list_alone_in_ui_keys_fills_the_room_left_and_scrolls_with_its_bar_at_the_edge() {
    let under_a_line = r#"ui.col({ w = "full", grow = 1, minH = 0 }, { ui.text("Top", { h = 40, shrink = false }), listed() })"#;
    for (whole, top) in [("listed()", 0.0), (under_a_line, 40.0)] {
        for count in [3, 200] {
            let source = KEYED_LIST.replace("WHOLE", whole);
            let mut window = Window::screens(&[("keyed", &source)], (400.0, 300.0), |_| {});
            window.update(|world| {
                world.scripts.apply(
                    (1..=count)
                        .map(|rank| item(&format!("n{rank}"), rank))
                        .collect(),
                )
            });
            window.frames(3);
            window.frames_until_placed();
            assert_eq!(problems(&mut window), Vec::<String>::new());
            let elements = window.rt.elements();
            let rect = |key: &str| {
                (elements.iter())
                    .find(|e| e.key.as_deref().is_some_and(|k| k.ends_with(key)))
                    .unwrap_or_else(|| panic!("{key} is drawn"))
                    .rect
            };
            assert_eq!(
                rect(&part_key("keyed", "items")),
                [0.0, top, 400.0, 300.0 - top],
                "{count} rows in {whole}"
            );
            if count == 200 {
                let bar = rect("scroll-bar");
                assert_eq!(bar[0] + bar[2], 400.0, "the bar's right edge");
                window.rt.wheel(200.0, 150.0, -100_000.0);
                window.frames(3);
                assert!(said(&window).contains("n200"), "the last row is in reach");
            }
        }
    }
}

#[test]
fn a_search_field_stands_as_tall_as_attns_own() {
    let source = r#"
local ui = require("@rune/ui")
return { render = function()
	return ui.col({}, { ui.field({ key = "find", look = "search", placeholder = "filter agents" }) })
end }
"#;
    let mut window = Window::screen("search", source);
    window.frames(2);
    assert_eq!(problems(&mut window), Vec::<String>::new());
    let elements = window.rt.elements();
    let field = (elements.iter())
        .find(|e| e.key.as_deref() == Some(&part_key("search", "find")))
        .expect("the field is drawn");
    assert_eq!(field.rect[3], attn_ui::system::Size::Compact.height());
}

const LOOKS: &str = r##"
local ui = require("@rune/ui")
local logo = { harness = "codex", state = "working" }
return { render = function()
	return ui.col({}, {
		ui.listRow({ key = "ring", title = "Ring", ring = true }),
		ui.listRow({ key = "accent", title = "Accent", tint = "accent" }),
		ui.listRow({ key = "view", title = "In view", inView = true, lead = { caret = true } }),
		ui.listRow({ key = "well", title = "In a well", on = "well", inView = true, lead = { logo = logo } }),
		ui.listRow({ key = "away", title = "Away", dimmed = true, lead = { dot = "idle", offline = true } }),
	})
end }
"##;

#[test]
fn a_list_row_wears_what_its_props_say() {
    let mut window = Window::screen("looks", LOOKS);
    window.update(|world| {
        world.scripts.set_logos(1, || attn_tile::screen::Logos {
            other: Some((&attn_ui::icon::AGENT).into()),
            ..Default::default()
        })
    });
    window.frames(2);
    let ui = &attn_ui::colors::scheme_for(None).colors(true).ui;
    let elements = window.rt.elements();
    let row = |key: &str| {
        (elements.iter())
            .find(|e| e.key.as_deref() == Some(&part_key("looks", key)))
            .unwrap_or_else(|| panic!("{key} is drawn"))
    };
    assert_eq!(row("ring").border_color, Some(ui.accent));
    assert_eq!(row("accent").fill.alpha(1.0), ui.accent);
    assert_eq!(row("view").fill, ui.bg_elevated);
    assert_eq!(row("well").fill, ui.bg_selected);
    assert_eq!(inks_of(&window, &["Away"]), [Some(ui.text_tertiary)]);
}

#[test]
fn a_disabled_part_takes_no_press() {
    for part in [
        r#"ui.pill({ key = "p", label = "All", text = "All", look = "quiet", disabled = true, onPress = go })"#,
        r#"ui.pill({ key = "p", label = "All", text = "All", tone = "warning", disabled = true, onPress = go })"#,
        r#"ui.foldRow({ key = "p", label = "2 more", disabled = true, onPress = go })"#,
        r#"ui.listRow({ key = "p", title = "Ash", disabled = true, onPress = go })"#,
        r#"ui.head({ key = "p", name = "Runs", disabled = true, onPress = go })"#,
    ] {
        let source = format!(
            r#"local ui = require("@rune/ui")
local attn = require("@attn/attn")
local function go() attn.run("go", {{}}) end
return {{ render = function() return ui.col({{}}, {{ {part} }}) end }}"#
        );
        let mut window = Window::screen("off", &source);
        window.frames(2);
        press(&mut window, "off", "p");
        assert!(window.world_mut().called.is_empty(), "{part}");
    }
}

const AGENTS: &str = r##"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local values = store.of("t").read
local function tell(from)
	return function(event)
		attn.run("tell", { from = from, anchor = event.anchor })
	end
end
return {
	render = function()
		local peeked = values.value("peeked") == true
		return ui.col({ w = 300 }, {
			ui.agentRow({
				key = "ash", name = "Ash", harness = "claude", state = "waiting_input", says = "Claude · waiting input",
				on = "well", priority = true, asks = 2, slot = "1", trailing = "5m", ring = peeked,
				chain = { label = "Ash's chain", mark = { letter = "P" } },
				settle = true, snooze = true, unsnooze = true,
				onSettle = tell("settle"), onSnooze = tell("snooze"), onUnsnooze = tell("unsnooze"), onActions = tell("actions"),
				onAsk = tell("ask"), onChain = tell("chain"), onPress = tell("row"),
				onChainHover = function(event)
					attn.run("hovered", { entered = event.entered })
				end,
			}),
			ui.agentRow({
				key = "elm", name = "Elm", harness = "claude", state = "waiting_input", asks = 1, slot = "2", help = "Claude Code",
				onSettle = tell("settle"), onSnooze = tell("snooze"), onUnsnooze = tell("unsnooze"),
			}),
			ui.agentRow({ key = "oak", name = "Oak", harness = "claude", state = "working", inView = true }),
			ui.agentRow({
				key = "fir", name = "Fir", harness = "claude", state = "working", tint = "error", offline = true,
				run = { definition = "Review main", number = 71, label = "Automation: Review main" },
				chain = { label = "Fir's chain", mark = { icon = "role-code" } }, onChain = tell("chain"),
			}),
			ui.agentRow({ key = "yew", id = "s-yew", name = "Yew", harness = "claude", state = "launching" }),
			ui.askMark({ key = "asks", count = 3, onPress = tell("asks") }),
			ui.askMark({ key = "none", count = 0, onPress = tell("none") }),
			ui.askMark({ key = "from_a_bot", count = 1, bot = true }),
			ui.dot({ state = "working" }),
			ui.col({ key = "reached" }, { ui.dot({ state = "working" }) }),
			ui.col({ key = "lost" }, { ui.dot({ state = "working", offline = true }) }),
			ui.logo({ key = "away", harness = "claude", state = "working", offline = true }),
			ui.logo({ key = "mark", harness = "claude", state = "working", label = "Claude" }),
		})
	end,
}
"##;

fn agents() -> Window {
    let mut window = Window::screen("agents", AGENTS);
    window.frames(3);
    assert_eq!(problems(&mut window), Vec::<String>::new());
    window
}

fn drawn(window: &Window, key: &str) -> rune::ElementInfo {
    (window.rt.elements().into_iter())
        .find(|e| e.key.as_deref() == Some(&part_key("agents", key)))
        .unwrap_or_else(|| panic!("{key} is drawn"))
}

#[test]
fn a_press_on_a_part_of_an_agents_row_runs_its_handler_with_what_a_menu_opens_beside() {
    let mut window = agents();
    hover(&mut window, "agents", "ash");
    let hovered = the_one_call(&mut window);
    assert_eq!(hovered.command, "hovered");
    assert_eq!(
        hovered.args,
        Data::Map([("entered".to_owned(), Data::Bool(true))].into())
    );
    for part in ["unsnooze", "snooze", "actions", "settle", "ask", "chain"] {
        press(&mut window, "agents", &format!("ash.{part}"));
        let heard = (part.to_owned(), None, Some(format!("ash.{part}")));
        assert_eq!(told(&mut window), heard, "{part}");
    }
    press(&mut window, "agents", "ash.identity");
    assert_eq!(told(&mut window).0, "row");
}

#[test]
fn an_agents_row_shows_a_button_only_when_the_script_asks_for_it() {
    let window = agents();
    let elements = window.rt.elements();
    let shown =
        |key: &str| (elements.iter()).any(|e| e.key.as_deref() == Some(&part_key("agents", key)));
    for part in ["settle", "snooze", "unsnooze"] {
        assert!(shown(&format!("ash.{part}")), "ash asks for {part}");
        assert!(!shown(&format!("elm.{part}")), "elm only has its handler");
    }
}

/// What the part `key` of the agents screen draws, in pixels.
fn picture(window: &mut Window, key: &str) -> Vec<u8> {
    let drawn = window.rt.capture_subtree_pixels(&part_key("agents", key));
    drawn.expect("the part is drawn").rgba().to_vec()
}

#[test]
fn an_agent_out_of_reach_wears_another_dot_than_one_in_reach() {
    let mut window = agents();
    let reached = picture(&mut window, "reached");
    assert_ne!(picture(&mut window, "lost"), reached, "ui.dot");
    let mark = picture(&mut window, "mark.state");
    assert_ne!(picture(&mut window, "away.state"), mark, "ui.logo");
    let row = picture(&mut window, "oak.state");
    assert_ne!(picture(&mut window, "fir.state"), row, "ui.agentRow");
}

#[test]
fn the_number_of_an_agents_desktop_stands_on_the_ground_its_row_is_drawn_on() {
    let window = agents();
    let ui = &attn_ui::colors::scheme_for(None).colors(true).ui;
    let elements = window.rt.elements();
    let ground = |key: &str, number: &str| {
        let slot = drawn(&window, &format!("{key}.slot"));
        assert_eq!(slot.text.as_deref(), Some(number));
        elements[slot.parent.expect("the badge around the number")].fill
    };
    assert_eq!(ground("elm", "2"), ui.bg_panel);
    assert_ne!(ground("ash", "1"), ui.bg_panel, "ash is in a well");
}

#[test]
fn a_chain_mark_draws_the_icon_or_the_letter_it_is_given() {
    let window = agents();
    let elements = window.rt.elements();
    let letters = |key: &str| -> Vec<String> {
        let mark = (elements.iter())
            .position(|e| e.key.as_deref() == Some(&part_key("agents", key)))
            .expect("the chain mark is drawn");
        (elements.iter().enumerate())
            .filter(|(at, _)| {
                std::iter::successors(Some(*at), |up| elements[*up].parent).any(|up| up == mark)
            })
            .filter_map(|(_, e)| e.text.clone())
            .collect()
    };
    assert_eq!(letters("ash.chain"), ["P"]);
    assert_eq!(letters("fir.chain"), Vec::<String>::new());
}

#[test]
fn an_agents_row_says_its_help_while_the_pointer_rests_on_it() {
    let mut window = agents();
    let tip = "\"role\":\"tooltip\"";
    assert!(!said(&window).contains(tip));
    hover(&mut window, "agents", "elm");
    window.frames(120);
    let tree = said(&window);
    assert!(tree.contains(tip) && tree.contains("Claude Code"), "{tree}");
}

#[test]
fn a_mark_of_asks_on_its_own_takes_a_press_and_draws_nothing_at_none() {
    let mut window = agents();
    press(&mut window, "agents", "asks");
    assert_eq!(told(&mut window).0, "asks");
    assert_eq!(drawn(&window, "none").rect[3], 0.0);
}

#[test]
fn an_agents_row_keeps_its_buttons_in_attns_order_with_the_marks_that_take_a_press_at_the_end() {
    let mut window = agents();
    let at_rest = ["ask", "chain"].map(|part| drawn(&window, &format!("ash.{part}")).rect);
    hover(&mut window, "agents", "ash");
    window.frames(30);
    let lefts = ["unsnooze", "snooze", "actions", "settle", "ask", "chain"]
        .map(|part| drawn(&window, &format!("ash.{part}")).rect[0]);
    assert!(lefts.windows(2).all(|w| w[0] < w[1]), "{lefts:?}");
    let hovered = ["ask", "chain"].map(|part| drawn(&window, &format!("ash.{part}")).rect);
    assert_eq!(at_rest, hovered, "a mark that takes a press stays in place");
}

#[test]
fn an_agents_row_says_and_wears_what_its_props_say() {
    let mut window = agents();
    let ui = &attn_ui::colors::scheme_for(None).colors(true).ui;
    assert_eq!(inks_of(&window, &["Ash"]), [Some(ui.text_primary)]);
    let weight = |window: &Window, name: &str| {
        (window.rt.elements().iter())
            .find(|e| e.text.as_deref() == Some(name))
            .and_then(|e| e.text_style.as_ref().map(|t| t.weight))
    };
    assert!(
        weight(&window, "Ash") > weight(&window, "Fir"),
        "a turn is bold"
    );
    assert_eq!(drawn(&window, "oak").fill, ui.bg_elevated);
    assert_eq!(drawn(&window, "fir").fill.alpha(1.0), ui.error);
    assert_eq!(drawn(&window, "asks").fill, ui.accent);
    assert_eq!(drawn(&window, "from_a_bot").fill, ui.state_waiting);
    let tree = said(&window);
    for named in [
        "Open Ash",
        "Claude · waiting input",
        "Priority",
        "2 open asks",
        "1 open ask",
        "3 open asks",
        "Ash's chain",
        "5m",
        "Automation: Review main",
        "Review main #71",
    ] {
        assert!(tree.contains(named), "{named}: {tree}");
    }
    assert!(!tree.contains("0 open"), "no asks draw no mark");
    assert_eq!(
        drawn(&window, "elm.ask").role,
        "img",
        "a mark without onAsk is no button"
    );
    window.update(|world| {
        world
            .scripts
            .apply(vec![Change::put(path(&["t", "peeked"]), Data::Bool(true))])
    });
    window.frames(3);
    assert_eq!(drawn(&window, "ash").border_color, Some(ui.accent));
}

#[test]
fn an_agents_row_and_marks_draw_again_in_the_scheme_its_host_changes_to() {
    let mut window = agents();
    let tokyo = std::rc::Rc::new(attn_ui::colors::scheme_for(Some("tokyo-night")).clone());
    window.update(|world| world.scripts.draw_in(&tokyo));
    window.frames(2);
    let ui = &tokyo.colors(true).ui;
    assert_eq!(inks_of(&window, &["Ash"]), [Some(ui.text_primary)]);
    assert_eq!(drawn(&window, "oak").fill, ui.bg_elevated);
    let dots = (window.rt.elements().iter())
        .filter(|e| e.fill == ui.state_working)
        .count();
    assert!(dots >= 2, "ui.dot and ui.logo take the scheme's ink");
}

#[test]
fn an_agents_mark_is_its_harnesss_logo_or_the_dot_of_its_state_where_attn_gives_none() {
    let mut window = agents();
    let working = attn_ui::colors::scheme_for(None)
        .colors(true)
        .ui
        .state_working;
    let dots = |window: &Window| {
        let elements = window.rt.elements();
        let mark = (elements.iter())
            .position(|e| e.key.as_deref() == Some(&part_key("agents", "mark.state")))
            .expect("the mark is drawn");
        (elements.iter().enumerate())
            .filter(|(_, e)| e.fill == working)
            .filter(|(at, _)| {
                std::iter::successors(Some(*at), |up| elements[*up].parent).any(|up| up == mark)
            })
            .count()
    };
    assert_eq!(dots(&window), 1);
    window.update(|world| {
        world.scripts.set_logos(1, || attn_tile::screen::Logos {
            other: Some((&attn_ui::icon::AGENT).into()),
            ..Default::default()
        })
    });
    window.frames(3);
    assert_eq!(dots(&window), 0);
    let face = drawn(&window, "yew.emoji").rect;
    assert!(face[2] > 0.0, "an agent that launches wears a face");
}

const SETTLES: &str = r##"
local ui = require("@rune/ui")
local store = require("@attn/store")
local values = store.of("t").read
local renders = 0
return {
	render = function()
		renders += 1
		local held = values.value("held") == true
		local settling = if held then { held = true } else { firesAt = values.value("fires") or "2026-08-30T12:00:01.500Z" }
		return ui.col({ w = 300 }, {
			ui.agentRow({ key = "ash", name = "Ash", harness = "claude", state = "waiting_input", settling = settling }),
			ui.listRow({ key = "elm", title = "Elm", settling = settling }),
			ui.text("renders " .. renders),
		})
	end,
}
"##;

/// How many points of the settling line of the row `key` are inked.
fn line_left(window: &mut Window, key: &str) -> usize {
    let line = part_key("settles", &format!("{key}.settling"));
    let pixels = window
        .rt
        .capture_subtree_pixels(&line)
        .expect("the line is drawn");
    let (rgba, (width, height)) = (pixels.rgba(), pixels.size());
    let row = (height as usize / 2) * width as usize * 4;
    (rgba[row..row + width as usize * 4].chunks(4))
        .filter(|p| p[3] > 127)
        .count()
}

#[test]
fn a_settling_line_shortens_until_its_agent_settles_and_then_draws_nothing_more() {
    let noon_ms = attn_tile::screen::epoch("2026-08-30T12:00:00Z") * 1000;
    let mut window = Window::screen("settles", SETTLES);
    window.update(|world| world.scripts.set_now_ms(noon_ms));
    window.frames(3);
    assert_eq!(problems(&mut window), Vec::<String>::new());
    assert!(said(&window).contains("\"Settling\""), "{}", said(&window));
    let drawn = renders(&window);
    for key in ["ash", "elm"] {
        assert!(line_left(&mut window, key) > 280, "{key} starts whole");
    }
    let mut seen = Vec::new();
    for _ in 0..14 {
        assert!(window.rt.frame(0.1), "the line moves until it fires");
        seen.push(line_left(&mut window, "ash"));
    }
    assert!(seen.windows(2).all(|w| w[0] > w[1]), "{seen:?}");
    window.rt.frame(0.2);
    assert_eq!(line_left(&mut window, "ash"), 0);
    assert!(!window.rt.frame(0.1), "nothing moves once it fired");
    assert_eq!(renders(&window), drawn, "the script draws nothing of it");
}

#[test]
fn a_settling_line_goes_on_through_a_new_drawing_and_starts_whole_for_a_new_time() {
    let noon_ms = attn_tile::screen::epoch("2026-08-30T12:00:00Z") * 1000;
    let fires = |window: &mut Window, at: &str| {
        let change = Change::put(path(&["t", "fires"]), Data::from(at));
        window.update(|world| world.scripts.apply(vec![change]));
        window.rt.frame(0.0);
        line_left(window, "ash")
    };
    let mut window = Window::screen("settles", SETTLES);
    window.update(|world| world.scripts.set_now_ms(noon_ms));
    window.frames(3);
    for _ in 0..5 {
        window.rt.frame(0.1);
    }
    let left = line_left(&mut window, "ash");
    let drawn = renders(&window);
    let again = fires(&mut window, "2026-08-30T12:00:01.500Z");
    assert!(renders(&window) > drawn, "the script drew the row again");
    assert!(again <= left && again > 0, "{again} after {left}");
    window.update(|world| world.scripts.set_now_ms(noon_ms + 500));
    let anew = fires(&mut window, "2026-08-30T12:00:09Z");
    assert!(anew > 280, "{anew} of a new countdown");
}

#[test]
fn a_held_settling_line_stands_whole_and_still() {
    let mut window = Window::screen("settles", SETTLES);
    window.update(|world| {
        world
            .scripts
            .apply(vec![Change::put(path(&["t", "held"]), Data::Bool(true))])
    });
    window.frames(3);
    assert!(said(&window).contains("Settling paused"));
    assert!(line_left(&mut window, "elm") > 290);
    assert!(!window.rt.frame(0.1));
}

const COUNTS_ITS_ROWS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local built = {}
local items = store.of("t").list("items", {
	order = function(it)
		return { "all", it.rank, it.id }
	end,
	row = function(it)
		built[it.name] = (built[it.name] or 0) + 1
		return ui.agentRow({ key = "row." .. it.id, id = it.id, name = it.name .. " built " .. built[it.name],
			harness = "codex", state = "idle", chain = { label = "Chain", mark = { icon = "role-chain" } } })
	end,
})
return {
	render = function()
		return ui.col({ grow = 1 }, { ui.list({ key = "items", from = items }) })
	end,
}
"#;

#[test]
fn rows_that_a_screen_keeps_between_renders_stay_drawn_and_take_the_marks_of_the_card_shown() {
    let source = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local built = {}
local function row(id)
	built[id] = (built[id] or 0) + 1
	return ui.agentRow({ key = "row." .. id, id = id, name = id .. " built " .. built[id],
		harness = "codex", state = "idle", chain = { label = "Chain", mark = { icon = "role-chain" } } })
end
return {
	render = function()
		return ui.col({ grow = 1 }, {
			ui.text(store.of("t").read.value("words") or ""),
			ui.col({}, ui.each({ { id = "each", at = 1 } }, "id", "at", function(it) return row(it.id) end)),
			ui.virtualList({ key = "long", count = 1, estimatedRowHeight = 32, grow = 1, minH = 0, version = 1,
				rowKey = function() return "long.1" end,
				renderRow = function() return row("virtual") end }),
		})
	end,
}
"#;
    let words = |text: &str| Change::put(path(&["t", "words"]), Data::from(text));
    let mut window = Window::screen("rows", source);
    window.update(|world| {
        (world.scripts).set_logos(1, attn_tile::screen::Logos::default);
        world.scripts.apply(vec![words("first")]);
    });
    window.frames(3);
    let drawn = |window: &Window| {
        ["each", "virtual"].map(|id| {
            let at = attn_tile::PartAt {
                key: attn_tile::part_key("rows", &format!("row.{id}")),
                opens: attn_tile::Opens::AgentCard(id.to_owned()),
            };
            window.world().scripts.draws_part(&"rows".to_owned(), &at)
        })
    };
    assert_eq!(drawn(&window), [true; 2]);
    window.update(|world| world.scripts.apply(vec![words("second")]));
    window.frames(3);
    assert!(said(&window).contains("second"));
    assert_eq!(drawn(&window), [true; 2], "after the screen renders again");

    let before = said(&window);
    window.update(|world| {
        world.scripts.show_card(attn_tile::CardShown {
            opened: Some("each".into()),
            picked: Some("virtual".into()),
        });
    });
    window.frames(3);
    assert_eq!(drawn(&window), [true; 2], "with the card open");
    for id in ["each", "virtual"] {
        let now = said(&window);
        let count = |said: &str| (1..20).rfind(|n| said.contains(&format!("{id} built {n}")));
        assert!(count(&now) > count(&before), "{id} takes its mark: {now}");
    }
}

#[test]
fn a_card_shown_builds_again_only_the_rows_it_marks() {
    let mut window = Window::screen("rows", COUNTS_ITS_ROWS);
    window.update(|world| {
        (world.scripts).set_logos(1, attn_tile::screen::Logos::default);
        world
            .scripts
            .apply(vec![item("Ash", 1), item("Birch", 2), item("Cedar", 3)]);
    });
    window.frames(3);
    let built = |window: &Window| {
        let said = said(window);
        ["Ash", "Birch", "Cedar"]
            .map(|name| (1..9).rfind(|n| said.contains(&format!("{name} built {n}"))))
    };
    assert_eq!(built(&window), [Some(1); 3]);
    let mut show = |opened: Option<&str>, picked: Option<&str>| {
        let shown = attn_tile::CardShown {
            opened: opened.map(str::to_owned),
            picked: picked.map(str::to_owned),
        };
        window.update(|world| world.scripts.show_card(shown));
        window.frames(3);
        built(&window)
    };
    assert_eq!(show(Some("id-Ash"), None), [Some(2), Some(1), Some(1)]);
    assert_eq!(
        show(Some("id-Ash"), Some("id-Birch")),
        [Some(2), Some(2), Some(1)]
    );
    assert_eq!(
        show(Some("id-Ash"), Some("id-Birch")),
        [Some(2), Some(2), Some(1)]
    );
    assert_eq!(show(None, None), [Some(3), Some(3), Some(1)]);
}
/// Works enough as it renders to take 20 ms of a clock that goes on by 10 µs a reading.
const TYPED_INTO: &str = r#"
local ui = require("@rune/ui")
return { render = function()
	local sum = 0
	for i = 1, 500000 do
		sum += i % 7
	end
	return ui.col({}, { ui.field({ key = "title", label = "Title" }) })
end }
"#;

#[test]
fn a_field_keeps_all_that_is_typed_when_one_render_is_slow() {
    let type_at = |window: &mut Window, text: &str, step: Duration| {
        rune_luau::clock::count_time(step);
        for c in text.chars() {
            (window.rt).key(key_event(rune::Key::Text(c.to_string()), false));
            window.frames(1);
        }
        rune_luau::clock::count_time(Duration::ZERO);
    };
    rune_luau::clock::count_time(Duration::ZERO);
    let mut window = Window::sized(&[("form", TYPED_INTO)], (300.0, 400.0));
    window.update(|world| {
        (world.scripts).keep_fields(|world: &mut World| world.scripts.fields_mut());
    });
    window.frames(3);
    let (x, y) = (window.rt.find(&part_key("form", "title.input"))).expect("the field is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(2);
    type_at(&mut window, "Call", Duration::ZERO);
    type_at(&mut window, " ", Duration::from_micros(10));
    type_at(&mut window, "the dentist", Duration::ZERO);
    window.frames(2);
    let drawn = said(&window);
    assert!(drawn.contains("Call the dentist"), "{drawn}");
    assert_eq!(window.stats("form").strikes, 1, "one render was slow");
}

const AGENTS_INPUT: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")

local function twice(from)
	attn.run("reply", { from = from })
	attn.run("reply", { from = from .. " after" })
end

return {
	render = function()
		return ui.keys({ key = "keys", keys = { { "j", "next" } }, onKey = function()
			attn.run("reply", { from = "key" })
		end }, { ui.col({ grow = 1 }, {
			ui.button({ key = "send", label = "Send", onPress = function()
				task.delay(0.05, function() attn.run("reply", { from = "timer" }) end)
				task.defer(function() attn.run("reply", { from = "deferred" }) end)
				twice("press")
			end }),
			ui.button({ key = "other", label = "Other", onPress = function() twice("other") end }),
			ui.drag({ key = "handle", onDrag = function(event)
				if event.phase ~= "down" then
					attn.run("reply", { from = event.phase })
				end
			end }, { ui.row({ w = 80, h = 40 }, { ui.text("handle", {}) }) }),
		}) })
	end,
}
"#;

/// Sends what `send` does with the pointer as input tagged `name`, as the app sends an agent's.
fn as_agent(window: &mut Window, name: &str, send: impl FnOnce(&mut rune::Tx)) {
    window.update_tx(|_, tx| {
        tx.set_input_tag(Some(name.into()));
        send(tx);
    });
    window.frames(1);
}

fn agent_presses(window: &mut Window, name: &str, key: &str) {
    let part = part_key("agents", key);
    let (x, y) = window.rt.find(&part).expect("the part is drawn");
    as_agent(window, name, |tx| tx.press_in(part, [x, y]));
}

/// The agent behind each command until the screen rests, by what the command says it is from. Each
/// is answered ok at once.
fn who_ran(window: &mut Window) -> BTreeMap<String, Option<String>> {
    let mut ran = BTreeMap::new();
    for _ in 0..12 {
        for call in std::mem::take(&mut window.world_mut().called) {
            let agent = call.agent.as_deref().map(str::to_owned);
            let was = ran.insert(from(&call).to_owned(), agent);
            assert_eq!(was, None, "{call:?} ran once");
            call.outcome.ok();
        }
        window.frames(1);
    }
    ran
}

fn by<const N: usize>(who: [(&str, Option<&str>); N]) -> BTreeMap<String, Option<String>> {
    who.map(|(from, agent)| (from.to_owned(), agent.map(str::to_owned)))
        .into()
}

fn sent_by(agent: Option<&str>) -> BTreeMap<String, Option<String>> {
    by(["press", "press after", "deferred", "timer"].map(|from| (from, agent)))
}

#[test]
fn all_that_an_agents_input_leads_to_is_the_agents_and_a_persons_press_after_it_is_theirs() {
    let mut window = Window::screen("agents", AGENTS_INPUT);
    window.frames(2);

    agent_presses(&mut window, "r1", "send");
    assert_eq!(who_ran(&mut window), sent_by(Some("r1")));

    press(&mut window, "agents", "send");
    assert_eq!(who_ran(&mut window), sent_by(None));

    let handle = part_key("agents", "handle");
    let (x, y) = window.rt.find(&handle).expect("the handle is drawn");
    as_agent(&mut window, "r2", |tx| {
        tx.drag_in(handle, [x, y], [x + 20.0, y]);
    });
    assert_eq!(
        who_ran(&mut window),
        by([("move", Some("r2")), ("up", Some("r2"))])
    );
    assert_eq!(problems(&mut window), Vec::<String>::new());
}

#[test]
fn a_handler_that_waits_keeps_whose_press_it_answers_while_another_presses() {
    for person_first in [false, true] {
        let mut window = Window::screen("agents", AGENTS_INPUT);
        window.frames(2);
        match person_first {
            true => press(&mut window, "agents", "other"),
            false => agent_presses(&mut window, "r1", "other"),
        }
        let waits = the_one_call(&mut window);
        match person_first {
            true => agent_presses(&mut window, "r2", "send"),
            false => press(&mut window, "agents", "send"),
        }
        waits.outcome.ok();
        let (first, second) = match person_first {
            true => (None, Some("r2")),
            false => (Some("r1"), None),
        };
        let mut want = sent_by(second);
        want.extend(by([("other after", first)]));
        assert_eq!(
            who_ran(&mut window),
            want,
            "the person first: {person_first}"
        );
    }
}

const PRESSES: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local canvas = attn.canvas("pad")

local function from(name)
	return function() attn.run("reply", { from = name }) end
end

task.delay(0.05, from("load"))

return {
	render = function()
		return ui.keys({ key = "keys", keys = { { "j", "next" } }, onKey = from("key"), onText = from("text") }, {
			ui.col({ grow = 1 }, {
				ui.button({ key = "send", label = "Send", onPress = function()
					task.spawn(from("spawned"))
					task.defer(from("deferred"))
					task.delay(0.05, from("timer"))
					task.spawn(function()
						task.wait(0.05)
						attn.run("reply", { from = "waited" })
					end)
					attn.run("reply", { from = "press" })
					attn.run("reply", { from = "press after" })
				end }),
				ui.field({ key = "say", label = "Say", onFocus = from("focus"), onChange = from("change"), onSubmit = from("submit") }),
				ui.box({ w = 80, h = 60 }, { ui.canvas({ key = "pad", grow = 1, onPointer = from("pointer") }) }),
			}),
		})
	end,
}
"#;

fn pressed(window: &mut Window) -> BTreeMap<String, bool> {
    let mut ran = BTreeMap::new();
    for _ in 0..12 {
        for call in std::mem::take(&mut window.world_mut().called) {
            ran.insert(from(&call).to_owned(), call.pressed);
            call.outcome.ok();
        }
        window.frames(1);
    }
    ran
}

fn ran<const N: usize>(from: [(&str, bool); N]) -> BTreeMap<String, bool> {
    from.map(|(from, pressed)| (from.to_owned(), pressed))
        .into()
}

fn after_send(by_press: bool) -> BTreeMap<String, bool> {
    ran([
        ("press", by_press),
        ("spawned", by_press),
        ("deferred", false),
        ("timer", false),
        ("waited", false),
        ("press after", false),
    ])
}

#[test]
fn only_the_persons_own_click_or_key_runs_a_command_as_their_press_until_the_script_waits() {
    let mut window = Window::screen("agents", PRESSES);
    window.update(|world| {
        (world.scripts).keep_fields(|world: &mut World| world.scripts.fields_mut());
    });
    window.frames(2);
    assert_eq!(pressed(&mut window), ran([("load", false)]));

    press(&mut window, "agents", "send");
    assert_eq!(pressed(&mut window), after_send(true));

    agent_presses(&mut window, "r1", "send");
    assert_eq!(pressed(&mut window), after_send(false), "an agent's click");

    let pad = part_key("agents", "pad");
    let (x, y) = window.rt.find(&pad).expect("the canvas is drawn");
    window.rt.pointer_move(x, y);
    window.frames(1);
    assert_eq!(pressed(&mut window), ran([("pointer", false)]));

    press(&mut window, "agents", "say.input");
    assert_eq!(pressed(&mut window), ran([("focus", false)]));
    for key in [rune::Key::Text("h".into()), rune::Key::Enter] {
        window.rt.key(rune::KeyEvent {
            key,
            mods: rune::Mods::default(),
        });
        window.frames(1);
    }
    assert_eq!(
        pressed(&mut window),
        ran([("change", false), ("submit", true)])
    );

    focus_screen(&mut window, "agents");
    pressed(&mut window);
    for key in ["j", "q"] {
        window.rt.key(rune::KeyEvent {
            key: rune::Key::Text(key.into()),
            mods: rune::Mods::default(),
        });
        window.frames(1);
    }
    assert_eq!(pressed(&mut window), ran([("key", true), ("text", false)]));
    assert_eq!(problems(&mut window), Vec::<String>::new());
}

const CONTROLS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local renders = 0
return {
	render = function()
		renders += 1
		local shows = if attn.screenIdle(3) then "hidden" else "shown"
		return ui.keys({ key = "keys", autofocus = true, keys = { { "j", "next" } }, onKey = function() end }, {
			ui.col({ grow = 1 }, {
				ui.slider({ key = "volume", label = "Volume", value = 0.5 }),
				ui.text(`controls {shows} renders {renders}`, {}),
			}),
		})
	end,
}
"#;

const REST_FRAMES: usize = (3.0 / world::FRAME) as usize + 2;

#[test]
fn a_screen_draws_as_the_person_rests_and_again_as_they_stir_and_never_for_the_pointer_between() {
    let mut window = Window::screen("controls", CONTROLS);
    window.frames(3);
    let drawn = renders(&window);
    for step in 0..2 * REST_FRAMES {
        window.rt.pointer_move(20.0 + (step % 200) as f32, 100.0);
        window.frames(1);
    }
    assert!(said(&window).contains("controls shown"));
    assert_eq!(renders(&window), drawn, "the pointer alone ran the script");

    window.frames(REST_FRAMES);
    assert!(said(&window).contains("controls hidden"));
    assert_eq!(renders(&window), drawn + 1);
    window.frames(REST_FRAMES);
    assert_eq!(renders(&window), drawn + 1);
    assert_eq!(
        window.rt.wake_deadline(),
        None,
        "a hidden row asks for no frame"
    );

    window.rt.pointer_move(30.0, 90.0);
    window.frames(2);
    assert!(said(&window).contains("controls shown"));
    assert_eq!(renders(&window), drawn + 2);
}

#[test]
fn a_key_in_the_screen_and_a_slider_held_still_count_as_the_person_there() {
    let mut window = Window::screen("controls", CONTROLS);
    window.frames(3);
    focus_screen(&mut window, "controls");
    window.frames(REST_FRAMES);
    assert!(said(&window).contains("controls hidden"));
    window.rt.key(rune::KeyEvent {
        key: rune::Key::Text("j".into()),
        mods: rune::Mods::default(),
    });
    window.frames(2);
    assert!(said(&window).contains("controls shown"));

    let (x, y) = (window.rt.find(&part_key("controls", "volume"))).expect("the slider is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_move(x + 20.0, y);
    window.frames(REST_FRAMES);
    assert!(said(&window).contains("controls shown"));
    window.rt.pointer_up(x + 20.0, y);
    window.frames(REST_FRAMES);
    assert!(said(&window).contains("controls hidden"));
}

const FILLER: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.col({}, {
			ui.button({ key = "fill", label = "Fill", onPress = function() attn.fillWindow(true) end }),
			ui.text(if attn.fillsWindow() then "fills" else "in place", {}),
		})
	end,
}
"#;

#[test]
fn a_screen_where_nothing_can_fill_the_window_goes_on_and_its_author_is_warned() {
    let mut window = Window::screen("filler", FILLER);
    window.frames(3);
    let (x, y) = (window.rt.find(&part_key("filler", "fill"))).expect("the button is drawn");
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(2);
    assert!(said(&window).contains("in place"), "{}", said(&window));
    let warnings: Vec<String> = (window.world_mut().scripts.reports().into_iter())
        .flat_map(|report| report.warnings)
        .collect();
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("attn.fillWindow: ignored here")),
        "{warnings:?}"
    );
}

const READ_ONLY: &str = r##"
local ui = require("@rune/ui")
local code = "def main():\n    return 3"
return {
	render = function()
		return ui.col({ gap = 8 }, {
			ui.editor({ key = "steps", readOnly = true, text = "# Lint\n\nRun **both** checks" }),
			ui.editor({ key = "py", readOnly = true, language = "py", text = code }),
			ui.editor({ key = "python", readOnly = true, language = "python", text = code }),
			ui.editor({ key = "unheard-of", readOnly = true, language = "unheard-of", text = code }),
			ui.editor({ key = "fence", readOnly = true, language = "md", text = "````\ninside" }),
			ui.editor({ key = "written", label = "Steps", placeholder = "Step by step" }),
		})
	end,
}
"##;

#[test]
fn an_editor_that_is_read_only_draws_markdown_formatted_and_code_in_its_languages_colours() {
    let mut window = Window::screen("reads", READ_ONLY);
    window.frames(3);
    assert_eq!(problems(&mut window), Vec::<String>::new());
    let elements = window.rt.elements();
    let words = |said: &str| elements.iter().any(|e| e.text.as_deref() == Some(said));
    assert!(words("Lint") && words("Run both checks"), "formatted");
    assert!(words("````\ninside"), "a fence in the code ends nothing");
    let mut pixels = |key: &str| {
        let drawn = (window.rt).capture_subtree_pixels(&part_key("reads", key));
        drawn.expect("the part is drawn").rgba().to_vec()
    };
    let py = pixels("py");
    assert!(py == pixels("python"), "an extension and a name are one");
    assert!(
        py != pixels("unheard-of"),
        "no colours for what attn does not know"
    );
}

#[test]
fn an_editor_says_which_of_text_and_read_only_it_misses_and_that_a_list_holds_none() {
    for (props, said) in [
        ("readOnly = true", "needs text"),
        ("text = \"Lint\"", "attn.setText"),
    ] {
        let part = format!("ui.editor({{ key = \"steps\", {props} }})");
        let problems = drawing(&part);
        assert!(problems.iter().any(|p| p.contains(said)), "{problems:?}");
    }
    let in_a_row = ITEMS.replace(
        r#"ui.text((if at.selected then "at " else "") .. "item " .. it.name, {})"#,
        r#"ui.editor({ key = "steps" })"#,
    );
    let mut window = Window::screen("items", &in_a_row);
    window.update(|world| world.scripts.apply(vec![item("ash", 1)]));
    window.frames(3);
    let problems = problems(&mut window);
    assert!(
        problems.iter().any(|p| p.contains("inside a list")),
        "{problems:?}"
    );
}
