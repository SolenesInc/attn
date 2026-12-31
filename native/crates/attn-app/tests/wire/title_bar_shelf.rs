//! The title bar's shelf as a place: attn's own shelf in a module's bar, and a module's screen in
//! its place in either bar.

use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    InitialStateMessage, ModuleRemovedEvent, ModuleScreen, ModuleSourceEvent, ProfileID, Session,
    SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World};

use super::module_screens::says;
use super::shelf_drags::{
    arrange, at, drag, drop_on, four, moved, moves, panes, profile, screen, session, tiles,
};
use super::sidebar::chord;
use super::title_bar_gives_way::{crowded, rect, resize};

/// Two of the four tiles fit, so the shelf has entries off screen.
const SIZE: (f32, f32) = (1348.0, 900.0);

const MID: &str = r#"
local ui = require("@rune/ui")
local read = require("@attn/store").of("attn").read
local heard = 0
return {
	render = function()
		local mode = read.value("settings", "bar.mode")
		local shelf = function()
			return ui.screen({ key = "shelf", place = if mode == "elsewhere" then "tile" else "shelf" })
		end
		return ui.keys({ key = "mid.keys", grow = 1, keys = { { "Escape", "back" }, { "Enter", "again" } }, onKey = function()
			heard += 1
		end }, { ui.row({ key = "mid", grow = 1, gap = 4, align = "center" }, {
			ui.box({ key = "mid.before", w = 40, h = 10 }),
			if mode == "none" then ui.spacer() else shelf(),
			if mode == "twice" then shelf() else ui.box({ key = "mid.after", w = 40, h = 10 }),
			ui.text("outer " .. heard, { key = "same" }),
		}) })
	end,
}
"#;

const ROW: &str = r#"
local ui = require("@rune/ui")
return {
	render = function()
		return ui.row({ key = "row", grow = 1, align = "center" }, {
			ui.box({ key = "row.wide", w = 560, h = 10, shrink = false }),
			ui.screen({ key = "shelf", place = "shelf" }),
		})
	end,
}
"#;

/// A shelf with a part of each kind that has to stay its own: data, a field, keys, a popover, a
/// command and a step.
const PICKED: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local read = require("@attn/store").of("attn").read
local said, open = "nothing", false
return {
	render = function()
		local mode = read.value("settings", "shelf.mode")
		if mode == "nil" then
			return nil
		end
		if mode == "inside" then
			return ui.screen({ key = "shelf", place = "shelf" })
		end
		local step = attn.giveWay({ holds = {}, at = { 35 } })
		return ui.keys({ key = "pick.keys", keys = { { "Escape", "back" }, { "Enter", "opens" } }, onKey = function(e)
			said, open = "heard " .. e.name, e.name == "Enter"
		end }, { ui.row({ key = "pick", gap = 4, align = "center" }, {
			ui.text(said, { key = "same" }),
			ui.text("step " .. step, { key = "pick.step", wrap = false }),
			ui.text(read.value("settings", "shelf.word") or "no word", { key = "pick.word", wrap = false }),
			ui.box({ key = "pick.wide", w = if step >= 35 then 20 else 140, h = 10, shrink = false }),
			ui.row({ key = "pick.sidebar", label = "Sidebar", role = "button", w = 20, h = 20, onPress = function()
				attn.run("session.toggleSidebar")
			end }),
			ui.popover({ key = "pick.popover", anchor = "same", open = open, label = "Opened", onDismiss = function()
				open = false
			end }, { ui.text("Open", { key = "pick.opened" }) }),
		}) })
	end,
}
"#;

/// A shelf that lists no step and draws less from one of attn's own on.
const STEPLESS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		local step = attn.giveWay({ holds = {}, at = {} })
		return ui.row({ key = "pick", gap = 4, align = "center" }, {
			ui.text("step " .. step, { key = "pick.step", wrap = false }),
			ui.box({ key = "pick.wide", w = if step >= 10 then 10 else 200, h = 10, shrink = false }),
		})
	end,
}
"#;

const LIST: &str = r#"
local ui = require("@rune/ui")
return { render = function() return ui.col({}, {}) end }
"#;

fn a_module(name: &str, screens: &[(&str, &str, Option<&str>, &str)]) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: name.into(),
        title: name.into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: (screens.iter())
            .map(|(screen, _, _, script)| (format!("{screen}.luau"), (*script).to_owned()))
            .collect(),
        screens: (screens.iter())
            .map(|(screen, place, at, _)| ModuleScreen {
                name: (*screen).into(),
                place: attn_protocol::ModulePlace::from_wire(*place),
                script: Some(format!("{screen}.luau")),
                at: at.map(attn_protocol::ModuleAt::from_wire),
                ..ModuleScreen::default()
            })
            .collect(),
        ..ModuleSourceEvent::new()
    }
}

fn a_bar() -> ModuleSourceEvent {
    a_bar_of(MID)
}

fn a_bar_of(middle: &str) -> ModuleSourceEvent {
    a_module(
        "bar",
        &[
            ("list", "sidebar", None, LIST),
            ("mid", "title-bar", Some("middle"), middle),
        ],
    )
}

/// The title bar of the queue flow with the sidebar hidden, over four tiles: attn's own, or
/// the one of `bar`, whose module fills the sidebar.
fn started(bar: Option<ModuleSourceEvent>, set: &[(&str, &str)]) -> World {
    started_from(four_tiles(), bar.into_iter().collect(), set)
}

fn four_tiles() -> InitialStateMessage {
    let desktop = four("a");
    InitialStateMessage {
        selected_profile_id: Some(ProfileID::new("work")),
        profiles: Some(vec![profile(&desktop.id)]),
        desktops: Some(vec![desktop]),
        sessions: Some(["a", "b", "c", "d"].map(session).to_vec()),
        ..InitialStateMessage::new()
    }
}

fn started_from(
    mut state: InitialStateMessage,
    modules: Vec<ModuleSourceEvent>,
    set: &[(&str, &str)],
) -> World {
    let sidebar = modules.iter().find_map(|module| {
        let screen = (module.screens.iter())
            .find(|screen| screen.place == attn_protocol::ModulePlace::Sidebar)?;
        Some(format!("{}/{}", module.module, screen.name))
    });
    let settings = state.settings.get_or_insert_default();
    settings.extend(settings_with(set));
    settings.extend(sidebar.map(|named| ("sidebar.screen".to_owned(), named)));
    let mut world = World::start_sized(Daemon::scripted().state(state), SIZE);
    for module in modules {
        world.daemon.emit(module);
    }
    world.gesture(|app| app.key(chord(Action::DesktopSelect1)));
    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    world.settle();
    world
}

fn settings_with(set: &[(&str, &str)]) -> BTreeMap<String, String> {
    [("modules_enabled", "true"), ("queue_mode_enabled", "true")]
        .iter()
        .chain(set)
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

/// Has the home hold `changed` among its settings, in place of what an earlier call set.
fn set(world: &mut World, changed: &[(&str, &str)]) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings_with(changed)),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

fn a_shelf(script: &str) -> ModuleSourceEvent {
    a_module("pick", &[("shelf", "shelf", None, script)])
}

const PICK: (&str, &str) = ("shelf.screen", "pick/shelf");
const BAR: (&str, &str) = ("sidebar.screen", "bar/list");

/// The app with `script` picked as the shelf, in attn's own bar or in the one of `bar`.
fn picked(bar: Option<ModuleSourceEvent>, script: &str) -> World {
    let mut world = started(bar, &[PICK]);
    world.daemon.emit(a_shelf(script));
    world.settle();
    world
}

/// Each part of attn's own shelf and where it stands.
fn shelf(world: &World) -> Vec<(String, [f32; 4])> {
    let mut parts: Vec<_> = (world.runtime().elements().iter())
        .filter_map(|e| {
            let key = e.key.clone()?;
            (key == "shelf" || key.starts_with("shelf.")).then_some((key, e.rect))
        })
        .collect();
    parts.sort_by(|a, b| a.0.cmp(&b.0));
    parts
}

fn entries_off_screen(world: &World) -> Vec<String> {
    let on_screen = screen(world);
    ["a", "b", "c", "d"]
        .into_iter()
        .filter(|leaf| !on_screen.iter().any(|shown| shown == leaf))
        .map(|leaf| format!("shelf.entry.{leaf}"))
        .collect()
}

#[test]
fn attns_own_shelf_in_a_modules_bar_stands_as_high_as_in_attns_and_reorders_the_tile_dragged() {
    for bar in [
        None,
        Some(super::modules::the_sessions_module()),
        Some(a_bar()),
    ] {
        let named = bar
            .as_ref()
            .map_or("attn's own", |bar| &bar.module)
            .to_owned();
        let mut world = started(bar, &[]);
        let parts = shelf(&world);
        let rect = |key: &str| parts.iter().find(|(part, _)| part == key).unwrap().1;
        for part in ["shelf", "shelf.slot"] {
            let [_, top, _, high] = rect(part);
            assert_eq!((top, high), (0.0, 40.0), "{part} in {named}: {parts:?}");
        }
        assert!(
            rect("shelf.slot")[2] > 400.0,
            "it grows in {named}: {parts:?}"
        );
        assert_eq!(
            entries_off_screen(&world),
            ["shelf.entry.c", "shelf.entry.d"],
            "in {named}"
        );

        let first = at(&world, "shelf.entry.c", 0.1, 0.5);
        drag(&mut world, "shelf.entry.d", first);
        assert_eq!(moves(&world), [moved("d", "c", "left", true)], "in {named}");
    }
}

/// Each bar the title bar can show, by name: attn's own, the Sessions module's and a test module's.
fn bars() -> [(&'static str, Option<ModuleSourceEvent>); 3] {
    [
        ("attn's own", None),
        ("sessions", Some(super::modules::the_sessions_module())),
        ("bar", Some(a_bar())),
    ]
}

#[test]
fn a_tile_header_dropped_on_the_shelf_of_any_bar_hides_that_tile_and_hovers_open_what_attns_does() {
    for (named, bar) in bars() {
        let mut world = started(bar, &[]);
        let over = at(&world, "shelf.frame", 0.3, 0.5);
        world.gesture(|app| app.move_to((over.0 - 3.0, over.1)));
        world.gesture(|app| app.move_to(over));
        assert!(
            rect(&world, "shelf.width").is_some(),
            "the width control in {named}"
        );

        let entry = at(&world, "shelf.entry.c", 0.5, 0.5);
        world.gesture(|app| app.move_to(entry));
        world.advance(Duration::from_millis(200));
        assert!(rect(&world, "shelf.peek").is_some(), "the peek in {named}");
        world.gesture(|app| app.move_to((700.0, 500.0)));
        world.advance(Duration::from_secs(1));

        drop_on(&mut world, "b", "shelf.entry.d", 0.9);
        assert_eq!(
            moves(&world),
            [moved("b", "d", "right", false)],
            "in {named}"
        );
    }
}

#[test]
fn a_drop_lands_on_the_shelf_a_bar_took_over_and_on_none_once_the_shelf_has_gone() {
    let mut world = started(Some(a_bar()), &[]);
    let there = at(&world, "shelf.entry.d", 0.9, 0.5);
    set(&mut world, &[BAR, ("bar.mode", "none")]);
    assert!(rect(&world, "shelf").is_none());
    drag(&mut world, "tile.b.header", there);
    assert!(moves(&world).is_empty(), "no shelf stands there");

    for (bar, part) in [(&[][..], "queue-bar"), (&[BAR], "mid.before")] {
        set(&mut world, bar);
        assert!(rect(&world, part).is_some(), "{part} shows");
        drop_on(&mut world, "b", "shelf.entry.d", 0.9);
        assert_eq!(
            moves(&world).pop(),
            Some(moved("b", "d", "right", false)),
            "{part}"
        );
        assert_eq!(moves(&world).len(), if part == "queue-bar" { 1 } else { 2 });
    }
}

#[test]
fn a_modules_bar_draws_attns_shelf_again_when_the_shelf_changes() {
    let mut world = started(Some(a_bar()), &[]);
    let label = |world: &World| {
        (world.screen())
            .get(Target::key("shelf.entry.d"))
            .name
            .unwrap_or_default()
    };
    assert_eq!(label(&world), "Agent d");
    let renamed = Session {
        label: "Parcels show late".into(),
        state: attn_protocol::SessionState::WaitingInput,
        ..session("d")
    };
    world
        .daemon
        .emit(attn_protocol::SessionStateChangedMessage {
            session: renamed,
            ..attn_protocol::SessionStateChangedMessage::new()
        });
    world.settle();
    assert_eq!(label(&world), "Parcels show late");
    let said = world.screen().get(Target::key("shelf.entry.d")).value;
    assert_eq!(said.as_deref(), Some("needs you"));
    assert!(world.runtime_rests_for(Duration::from_secs(60)));
}

#[test]
fn a_picked_screen_draws_apart_from_the_bar_it_is_in() {
    for (named, bar) in bars() {
        let test_bar = named == "bar";
        let mut world = picked(bar, PICKED);
        assert!(
            rect(&world, "shelf").is_none(),
            "attn's own shelf is out in {named}"
        );
        let said = |world: &World| says(world, "tile.shelf.pick:shelf:same");
        assert_eq!(said(&world).as_deref(), Some("nothing"), "in {named}");
        let [_, top, wide, high] = rect(&world, "shelf.slot").unwrap();
        assert_eq!((top, high), (0.0, 40.0), "in {named}");
        assert!(wide > 400.0, "it grows in {named}");

        let sidebar = match named {
            "bar" => "bar/list",
            "sessions" => "sessions/sessions",
            _ => "",
        };
        let keep = ("sidebar.screen", sidebar);
        set(&mut world, &[PICK, keep, ("shelf.word", "a word")]);
        assert_eq!(
            says(&world, "tile.shelf.pick:shelf:pick.word").as_deref(),
            Some("a word")
        );

        world.gesture(|app| app.click(Target::key("tile.shelf.pick/shelf.render")));
        world.gesture(|app| app.press("enter"));
        world.settle();
        assert!(
            rect(&world, "pick.opened").is_some(),
            "its popover opens in {named}"
        );
        world.gesture(|app| app.press("escape"));
        world.settle();
        assert_eq!(said(&world).as_deref(), Some("heard Enter"), "in {named}");
        assert!(
            rect(&world, "pick.opened").is_none(),
            "Escape closes it in {named}"
        );
        world.gesture(|app| app.press("escape"));
        world.settle();
        assert_eq!(said(&world).as_deref(), Some("heard Escape"), "in {named}");
        if test_bar {
            let outer = says(&world, "tile.titlebar.bar:mid:same");
            assert_eq!(
                outer.as_deref(),
                Some("outer 0"),
                "the bar heard none of its keys"
            );
        }

        let hidden_sidebars = match named {
            "bar" => "mid.before",
            "sessions" => "sessions-bar.pill",
            _ => "queue-bar.pill",
        };
        assert!(rect(&world, hidden_sidebars).is_some(), "in {named}");
        world.gesture(|app| app.click(Target::key("tile.shelf.pick:shelf:pick.sidebar")));
        world.settle();
        assert!(
            rect(&world, hidden_sidebars).is_none(),
            "its command shows the sidebar in {named}"
        );
        assert!(
            rect(&world, "pick.wide").is_some(),
            "and attn's bar beside it keeps the shelf"
        );
    }
}

/// Why the title bar draws a problem in place of a module's screen.
fn stopped(world: &World) -> Vec<String> {
    (world.screen().all(Target::role("label")).into_iter())
        .filter_map(|node| node.name)
        .filter_map(|name| Some(name.split_once("ui.screen: ")?.1.to_owned()))
        .collect()
}

#[test]
fn one_middle_screen_of_the_title_bar_draws_the_shelf_once_and_any_other_ask_says_why_not() {
    const NOT_HERE: &str = "only a title-bar screen with at = \"middle\" can draw the shelf";
    let says_why = |modules: Vec<ModuleSourceEvent>, set: &[(&str, &str)], why: &str, shelves| {
        let state = four_tiles();
        let world = started_from(state, modules, set);
        assert_eq!(stopped(&world), [why]);
        let drawn = (world.runtime().elements().iter())
            .filter(|e| e.key.as_deref() == Some("shelf.slot"))
            .count();
        assert_eq!(drawn, shelves, "the shelves drawn beside: {why}");
    };
    let second = "a window draws one shelf, and this is the screen's second";
    says_why(vec![a_bar()], &[("bar.mode", "twice")], second, 0);
    let tile = "the place it draws is \"shelf\", not \"tile\"";
    says_why(vec![a_bar()], &[("bar.mode", "elsewhere")], tile, 0);

    let inside = [PICK, ("shelf.mode", "inside")];
    says_why(vec![a_bar(), a_shelf(PICKED)], &inside, NOT_HERE, 1);
    let at_the_start = a_module("early", &[("top", "title-bar", Some("start"), MID)]);
    says_why(vec![a_bar(), at_the_start], &[], NOT_HERE, 1);
    let mut both = a_bar();
    let mid = both.screens[1].clone();
    both.screens.push(ModuleScreen {
        name: "next".into(),
        ..mid
    });
    let first = "a window draws one shelf, and bar/mid draws it in this one";
    says_why(vec![both], &[], first, 1);
}

#[test]
fn a_picked_screen_that_draws_nothing_takes_no_room_and_no_gap_in_a_modules_bar() {
    let ends = |world: &World| {
        let [before, after] = ["mid.before", "mid.after"].map(|key| rect(world, key).unwrap());
        after[0] - (before[0] + before[2])
    };
    let mut world = started_from(four_tiles(), vec![a_bar(), a_shelf(PICKED)], &[PICK]);
    assert!(ends(&world) > 400.0);
    set(&mut world, &[PICK, BAR, ("shelf.mode", "nil")]);
    assert_eq!(ends(&world), 4.0, "one gap stands between the two");
    assert!(
        rect(&world, "shelf").is_none(),
        "attn's own shelf stays out"
    );
    set(&mut world, &[PICK, BAR]);
    assert!(ends(&world) > 400.0, "the shelf comes back");
}

/// The palette's commands about the shelf.
fn offered(world: &mut World) -> Vec<String> {
    world
        .daemon
        .on("get_command_usage", |r| super::palette::history(r, vec![]));
    world.gesture(|app| app.key(chord(Action::UiCommandPalette)));
    world.gesture(|app| app.type_text("shelf"));
    let mut titles = super::palette::titles(world);
    titles.retain(|title| title.starts_with("Show ") && title.contains("shelf"));
    world.gesture(|app| app.press("escape"));
    titles.sort();
    titles
}

#[test]
fn the_palette_picks_a_shelf_in_either_flow_and_takes_it_back_once_its_module_is_gone() {
    const OWN: &str = "Show attn's own shelf";
    let mut world = started_from(four_tiles(), vec![a_shelf(PICKED)], &[]);
    for flow in ["true", "false"] {
        let flow = ("queue_mode_enabled", flow);
        set(&mut world, &[flow]);
        assert_eq!(offered(&mut world), ["Show pick: Shelf as the shelf"]);
        set(&mut world, &[flow, PICK]);
        assert_eq!(offered(&mut world), [OWN]);
        assert!(rect(&world, "pick.wide").is_some(), "{flow:?}");
        assert!(rect(&world, "shelf").is_none(), "{flow:?}");
    }
    world.daemon.emit(ModuleRemovedEvent {
        module: "pick".into(),
        profile_id: ProfileID::new("work"),
        ..ModuleRemovedEvent::new()
    });
    world.settle();
    assert!(
        rect(&world, "shelf").is_some(),
        "attn's own shelf stands in"
    );
    assert_eq!(offered(&mut world), [OWN]);

    world.gesture(|app| app.key(chord(Action::UiCommandPalette)));
    world.gesture(|app| app.type_text(OWN));
    world.gesture(|app| app.press("enter"));
    let sent = world.daemon.sent_of("set_setting").pop().unwrap();
    assert_eq!(
        (&sent["key"], &sent["value"]),
        (&"shelf.screen".into(), &"".into())
    );
}

/// The steps of the bar the picked shelf drew from as the window went through `widths`.
fn steps_through(world: &mut World, widths: impl Iterator<Item = usize>, named: &str) -> Vec<u32> {
    let mut steps: Vec<u32> = widths
        .map(|width| {
            resize(world, width);
            let rests = world.runtime_rests_for(Duration::from_secs(1));
            assert!(rests, "the bar rests in {named} at {width}");
            let shown = says(world, "tile.shelf.pick:shelf:pick.step");
            shown.map_or(60, |said| said["step ".len()..].parse().unwrap())
        })
        .collect();
    steps.dedup();
    steps
}

#[test]
fn a_bar_takes_back_what_fits_once_another_shelf_is_picked_or_the_desktop_has_one_column() {
    let fixed = |wide: u32| {
        format!(
            r#"
local ui = require("@rune/ui")
return {{ render = function()
	return ui.row({{ key = "pick" }}, {{ ui.box({{ key = "pick.{wide}", w = {wide}, h = 10, shrink = false }}) }})
end }}
"#
        )
    };
    let (wide, thin) = (fixed(700), fixed(20));
    let shelves = [
        ("wide", "shelf", None, wide.as_str()),
        ("thin", "shelf", None, thin.as_str()),
    ];
    let mut world = started_from(
        four_tiles(),
        vec![a_module("pick", &shelves)],
        &[("shelf.screen", "pick/wide")],
    );
    resize(&mut world, 1800);
    assert!(rect(&world, "pick.700").is_some());
    resize(&mut world, 1000);
    assert!(rect(&world, "pick.700").is_none(), "no room for it");
    set(&mut world, &[("shelf.screen", "pick/thin")]);
    assert!(rect(&world, "pick.20").is_some());

    let mut world = started(Some(a_bar_of(ROW)), &[]);
    let name = |world: &World| rect(world, "titlebar.profile.slot").unwrap()[2];
    let whole = name(&world);
    (900..SIZE.0 as usize)
        .rev()
        .step_by(20)
        .find(|width| {
            resize(&mut world, *width);
            rect(&world, "shelf").is_none()
        })
        .expect("the shelf gives way");
    assert!(name(&world) < whole);
    let one = tiles("a", panes(["a"]));
    arrange(&mut world, &one.id.clone(), vec![one]);
    assert_eq!(name(&world), whole, "the profile's name fits again");
}

#[test]
fn a_picked_shelfs_steps_join_the_bars_one_order_and_the_bar_rests_at_every_width() {
    for (named, bar) in &bars()[..2] {
        let scripts = match *named {
            "sessions" => &[PICKED, STEPLESS][..],
            _ => &[PICKED],
        };
        for &script in scripts {
            let modules = bar.iter().cloned().chain([a_shelf(script)]).collect();
            let mut world = started_from(crowded(), modules, &[PICK]);
            let narrowing = steps_through(&mut world, (480..=1400).rev().step_by(20), named);
            assert!(
                narrowing.is_sorted_by(|a, b| a < b),
                "in {named}: {narrowing:?}"
            );
            assert_eq!(
                (narrowing[0], narrowing.contains(&35), narrowing.last()),
                (0, script == PICKED, Some(&60)),
                "in {named}: {narrowing:?}"
            );
            let widening = steps_through(&mut world, (480..=1400).step_by(20), named);
            assert!(
                widening.is_sorted_by(|a, b| a > b),
                "in {named}: {widening:?}"
            );
            assert_eq!(widening.last(), Some(&0), "in {named}");
        }
    }
}
