//! The crew pills, desktop chips, snooze menu and small form that a module's screen draws with
//! attn's own parts, pressed as the person presses them.

use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::{Action, HourCycle};
use attn_protocol::{
    ModuleCommandRunResult, ModuleScreen, ModuleSourceEvent, ProfileID, RunModuleCommandResultEvent,
};
use attn_testkit::{Daemon, Node, Target, World};
use serde_json::json;

use super::desktops::{TWO_FIT, initial, sent, two_desktops};
use super::sidebar::chord;

type Act = fn(&mut World);

const PARTS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store").of("attn")
local said, open, typed, refused, saving = "nothing", nil, "", nil, false
local function start(name)
	return function()
		said = "started " .. name
	end
end
local function opens(what)
	return ui.button({ key = "parts." .. what, label = what, onPress = function()
		open = what
	end })
end
local function shut()
	open = nil
end
local function save()
	saving = true
	local result = attn.run("save", { text = typed })
	saving, refused = false, result.reason
end
return {
	render = function()
		local read = store.read
		local from, to = read.value("drag", "from"), read.value("drag", "to")
		local chips = {}
		for id, d in read.value("desktops") do
			local drop = if from == nil then nil elseif from == id then "source" elseif to == id then "target" else "accepts"
			table.insert(chips, ui.desktopChip({
				key = "parts.desktop." .. d.slot, id = id, name = d.name, slot = d.slot, current = d.current, empty = d.empty,
				waiting = d.slot, drop = drop, onPress = start("a desktop"),
			}))
		end
		table.insert(chips, ui.desktopChip({ key = "parts.more", more = 3, waiting = 0 }))
		return ui.col({ key = "parts", gap = 8 }, {
			ui.text(said, { key = "parts.said" }),
			ui.pillStrip({ key = "parts.crew", label = "Crew" }, {
				ui.crewPill({ key = "parts.ash", kind = "resting", name = "Ash", onStart = start("ash") }),
				ui.crewPill({ key = "parts.elm", kind = "resting", name = "Elm", onStart = start("elm") }),
				ui.crewPill({ key = "parts.chief", kind = "resting", name = "Chief", chief = true, onStart = start("chief") }),
			}),
			ui.button({ key = "parts.other", label = "Other", onPress = start("other") }),
			ui.row({ gap = 4 }, { opens("menu"), opens("snooze"), opens("form") }),
			ui.menu({
				key = "parts.rows", anchor = "parts.menu", open = open == "menu", title = "Launch Desk",
				items = { { key = "one", label = "One" } }, onPick = shut, onDismiss = shut,
			}),
			ui.snoozeMenu({
				key = "parts.times", anchor = "parts.snooze", open = open == "snooze" or open == "wait", wait = open == "wait", name = "Ash",
				onPick = function(event)
					said = open .. " " .. event.key .. " " .. event["until"]
					open = nil
				end,
				onWait = function()
					open = "wait"
				end,
				onDismiss = shut,
			}),
			ui.popover({
				key = "parts.rename", anchor = "parts.form", open = open == "form", title = "Rename Ash", returnFocus = true,
				actions = { { key = "cancel", label = "Cancel", disabled = saving }, { key = "save", label = "Save", look = "primary", disabled = saving } },
				onAction = function(event)
					if event.key == "save" then
						return save()
					end
					shut()
				end,
				onDismiss = shut,
			}, {
				ui.field({ key = "parts.name", label = "Name", failed = refused ~= nil, onChange = function(event)
					typed = event.text
				end }),
				refused and ui.refusal(refused, { key = "parts.why" }) or nil,
			}),
			ui.chipStrip({ key = "parts.strip", name = "Desktop 1", label = "Desktops" }, chips),
		})
	end,
}
"#;

fn started(cycle: HourCycle) -> World {
    let mut state = initial(two_desktops());
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("sidebar.screen".into(), "parts/parts".into());
    settings.insert("queue_mode_enabled".into(), "true".into());
    let mut world = World::start_sized(Daemon::scripted().state(state), TWO_FIT);
    world.use_hour_cycle(cycle);
    world.daemon.emit(ModuleSourceEvent {
        module: "parts".into(),
        title: "Parts".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([("parts.luau".to_owned(), PARTS.to_owned())]),
        screens: vec![ModuleScreen {
            name: "parts".into(),
            place: attn_protocol::ModulePlace::Sidebar,
            script: Some("parts.luau".into()),
            surface: None,
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.gesture(|app| app.key(chord(Action::DesktopSelect1)));
    world.settle_until("the screen draws its parts", |world| {
        said(world) == "nothing" && find(world, "parts.desktop.2").is_some()
    });
    world
}

fn find(world: &World, key: &str) -> Option<Node> {
    world.screen().find(Target::key(key.to_owned()))
}

fn said(world: &World) -> String {
    (find(world, "parts.said").and_then(|n| n.name.or(n.value))).unwrap_or_default()
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key.to_owned())));
}

fn armed(world: &World, key: &str) -> bool {
    find(world, key).and_then(|n| n.value).as_deref() == Some("armed")
}

fn keyboard_on(world: &World, key: &str) -> bool {
    let focused = world.screen().focused().and_then(|node| node.key);
    focused == Some(attn_tile::part_key("sidebar", key))
}

fn shows(world: &World, words: &str) -> bool {
    (world.runtime().elements().into_iter()).any(|e| e.text.as_deref() == Some(words))
}

#[test]
fn a_resting_member_starts_on_the_second_press_and_the_chief_on_the_first() {
    let mut world = started(HourCycle::TwentyFour);
    click(&mut world, "parts.ash");
    assert!(armed(&world, "parts.ash"));
    assert_eq!(said(&world), "nothing");
    click(&mut world, "parts.elm");
    assert!(armed(&world, "parts.elm") && !armed(&world, "parts.ash"));
    assert_eq!(said(&world), "nothing");
    click(&mut world, "parts.elm");
    assert_eq!(said(&world), "started elm");
    click(&mut world, "parts.chief");
    assert_eq!(said(&world), "started chief");
    world.advance(Duration::from_secs(5));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn an_armed_member_lets_go_on_escape_a_press_elsewhere_the_keyboard_leaving_and_its_time_running_out()
 {
    let mut world = started(HourCycle::TwentyFour);
    let click_ash: Act = |world| click(world, "parts.ash");
    let keyboard_on_ash: Act = |world| {
        let start = attn_tile::part_key("sidebar", "parts.ash.start");
        world.gesture(|app| app.update(|_, tx| tx.focus(start, true)));
        world.gesture(|app| app.press("space"));
    };
    let lets_go: [(&str, Act, Act); 5] = [
        ("Escape in the pill", keyboard_on_ash, |world| {
            world.gesture(|app| app.press("escape"));
            assert!(keyboard_on(world, "parts.ash.start"));
        }),
        ("Escape in the window", click_ash, |world| {
            world.gesture(|app| app.press("escape"));
        }),
        ("a press elsewhere", click_ash, |world| {
            click(world, "parts.other");
        }),
        ("the keyboard leaving", keyboard_on_ash, |world| {
            world.gesture(|app| app.press("shift+tab"));
        }),
        ("4 seconds", click_ash, |world| {
            world.advance(Duration::from_secs(4));
        }),
    ];
    for (what, arm, let_go) in lets_go {
        arm(&mut world);
        assert!(armed(&world, "parts.ash"), "{what}");
        let_go(&mut world);
        assert!(!armed(&world, "parts.ash"), "{what} lets go");
        world.advance(Duration::from_secs(4));
        assert!(world.runtime_is_at_rest(), "nothing moves after {what}");
    }
    assert_eq!(
        said(&world),
        "started other",
        "the press elsewhere reached its button, and no pill started"
    );
}

#[test]
fn a_menus_title_shows_as_the_screen_writes_it() {
    let mut world = started(HourCycle::TwentyFour);
    click(&mut world, "parts.menu");
    assert!(shows(&world, "Launch Desk"));
}

#[test]
fn the_snooze_menu_shows_times_in_the_persons_hour_cycle_and_hands_back_the_time_it_showed() {
    for (cycle, monday) in [
        (HourCycle::TwentyFour, "Mon 9:00"),
        (HourCycle::Twelve, "Mon 9:00 AM"),
    ] {
        let mut world = started(cycle);
        click(&mut world, "parts.snooze");
        assert!(shows(&world, monday), "{monday}");
        assert!(keyboard_on(&world, "parts.times.snooze.30m"));
        world.advance(Duration::from_secs(90));
        world.gesture(|app| app.click(Target::role("menu-item").name("Wait until…")));
        assert!(
            keyboard_on(&world, "parts.times.wait.30m"),
            "the wait menu takes the keyboard"
        );
        world.gesture(|app| app.click(Target::role("menu-item").name("For an hour")));
        assert_eq!(
            said(&world),
            "wait 1h 2026-11-12T10:00:00.000Z",
            "an hour from when the menu opened"
        );
        assert!(find(&world, "parts.times.wait-menu").is_none());
    }
}

#[test]
fn a_small_form_marks_a_refused_field_waits_for_its_answer_and_gives_the_keyboard_back() {
    let mut world = started(HourCycle::TwentyFour);
    click(&mut world, "parts.form");
    world.gesture(|app| app.click(Target::key("parts.name")));
    world.gesture(|app| app.type_text("Birch"));
    click(&mut world, "parts.rename.save");
    let disabled = |world: &World, key: &str| find(world, key).is_some_and(|n| n.is("disabled"));
    assert!(disabled(&world, "parts.rename.save") && disabled(&world, "parts.rename.cancel"));
    let run = world.daemon.sent_of("run_module_command")[0].clone();
    world.daemon.emit(RunModuleCommandResultEvent {
        request_id: run["request_id"].as_str().map(str::to_owned),
        success: true,
        result: Some(ModuleCommandRunResult {
            command: "save".into(),
            module: "parts".into(),
            outcome: attn_protocol::ModuleCommandOutcome::from_wire("failed"),
            reason: Some("That name is taken".into()),
            run_id: run["run_id"].as_str().unwrap_or_default().into(),
            ..ModuleCommandRunResult::default()
        }),
        ..RunModuleCommandResultEvent::default()
    });
    world.settle_until("the form shows why it was refused", |world| {
        find(world, "parts.why").is_some()
    });
    assert!(!disabled(&world, "parts.rename.save") && !disabled(&world, "parts.rename.cancel"));
    assert!(find(&world, "parts.name.input").is_some_and(|n| n.is("invalid")));
    world.gesture(|app| app.press("escape"));
    assert!(find(&world, "parts.rename").is_none());
    assert!(keyboard_on(&world, "parts.form"));
}

#[test]
fn a_tile_dropped_on_a_desktop_chip_moves_to_its_desktop() {
    let mut world = started(HourCycle::TwentyFour);
    let [x, y, w, h] = (world.screen())
        .bounds(Target::key("parts.desktop.2"))
        .expect("the chip is on screen");
    world.gesture(|app| app.drag(Target::key("tile.a.header"), (x + w / 2.0, y + h / 2.0)));
    let moved = sent(&world, "desktop_move_leaf");
    assert_eq!(moved.len(), 1, "one move for one drop: {moved:?}");
    assert_eq!(
        (&moved[0]["leaf_id"], &moved[0]["target_desktop_id"]),
        (&json!("a"), &json!("work/desktop_2"))
    );
}
