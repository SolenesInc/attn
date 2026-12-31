//! attn's own title-bar parts in a module's screen at the start of the title bar, which open attn's
//! lists, its agent search and its notifications, pointed at and pressed as the person does.

use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    AutomationProvenance, HarnessCatalogMessage, ModuleScreen, ModuleSourceEvent,
    NotificationsUpdatedMessage, ProfileID, Session, SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Node, Target, World, built_in_harnesses};
use rune::Key;
use serde_json::json;

use super::desktops::{TWO_FIT, initial, sent, two_desktops};
use super::module_unseen::a_pull_request;
use super::palette::press;
use super::queue::{sent_ids, turn};
use super::sidebar::chord;

const PARTS: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store").of("attn")
local said, over = "nothing", "nothing"
local function says(what)
	return function()
		said = what
	end
end
return {
	render = function()
		local read = store.read
		local mode = read.value("settings", "top.mode")
		local parts = {
			ui.waitingPill({ key = "top.pill", waiting = 1, names = { "a" }, more = 0 }),
			ui.runsChip({ key = "top.runs", automations = 1, runs = 2, needing = 1 }),
			ui.runsChip({ key = "top.no-runs", automations = 0, runs = 0, needing = 0 }),
			ui.criticalNotice({ key = "top.critical", count = read.value("notifications", "critical") }),
			ui.waitingPill({ key = "top.own", waiting = 2, words = false, onPress = says("own press"), onHover = function(event)
				over = if event.entered then "over" else "left"
			end }),
			ui.waitingPill({ key = "top.own-press", waiting = 3, onPress = says("own press alone") }),
			ui.text(said .. ", " .. over, { key = "top.said" }),
			ui.popover({ key = "top.popover", anchor = "top.said", open = mode == "popover" }, { ui.text("Open") }),
		}
		if mode == "gone" then
			table.remove(parts, 1)
		end
		for id, d in read.value("desktops") do
			table.insert(parts, ui.desktopChip({ key = "top.desktop." .. d.slot, id = id, name = d.name, slot = d.slot, waiting = d.slot, bar = true }))
		end
		return ui.row({ gap = 4, align = "center" }, parts)
	end,
}
"#;

/// A screen whose root is the part that `top.mode` names, or a row that opens what it names beside
/// itself.
const A_ROOT: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store").of("attn")
local function nothing() end
local function choose()
	attn.run("pr.chooseHarness", { id = "pr-1", anchor = "top.root" })
end
return {
	render = function()
		local mode = store.read.value("settings", "top.mode")
		if mode == "pill" then
			return ui.waitingPill({ key = "top.root", waiting = 1, names = { "a" }, more = 0 })
		elseif mode == "runs" then
			return ui.runsChip({ key = "top.root", automations = 1, runs = 2, needing = 1 })
		elseif mode == "agent" then
			return ui.agentRow({ key = "top.root", id = "s-a", name = "Ash", harness = "claude", state = "working",
				chain = { label = "Chain", mark = { icon = "role-chain" } } })
		elseif mode == "chip" then
			return ui.desktopChip({ key = "top.root", id = "work/desktop_2", name = "Two", slot = 2, bar = true })
		end
		return ui.row({ key = "top.root", label = "Root", role = "button", w = 120, h = 20, onPress = choose }, {
			ui.popover({ key = "top.popover", anchor = "top.root", open = mode == "popover", label = "Opened" }, { ui.text("Open") }),
			ui.popover({ key = "top.form", anchor = "top.root", open = mode == "form", title = "Opened" }, { ui.text("Open") }),
			ui.menu({ key = "top.menu", anchor = "top.root", open = mode == "menu", align = "start", items = { { key = "one", label = "One" } }, onPick = nothing }),
			ui.snoozeMenu({ key = "top.snooze", anchor = "top.root", open = mode == "snooze", name = "Ash", onPick = nothing, onWait = nothing }),
		})
	end,
}
"#;

const WAITING: &str = "queue-bar.peek";
const RUNS: &str = "queue-bar.runs-peek";
/// What the title bar draws the module's screen in, as wide as the screen's root.
const SCREEN: &str = "module.title-bar.top/top";

fn settings(mode: &str) -> BTreeMap<String, String> {
    [
        ("modules_enabled", "true"),
        ("queue_mode_enabled", "true"),
        ("top.mode", mode),
    ]
    .map(|(name, value)| (name.to_owned(), value.to_owned()))
    .into()
}

fn started() -> World {
    let world = drawn(PARTS, "plain");
    assert!(find(&world, "top.pill").is_some());
    world
}

/// The app with `script` at the start of its title bar.
fn drawn(script: &str, mode: &str) -> World {
    let mut message = initial(two_desktops());
    for agent in message.sessions.iter_mut().flatten() {
        if agent.id.as_str() == "s-a" {
            *agent = turn("s-a", 5);
        }
        if agent.id.as_str() == "s-b" {
            agent.dispatcher_session_id = Some(attn_protocol::SessionID::new("s-a"));
        }
        if agent.id.as_str() == "s-x" {
            *agent = Session {
                automations_queue: Some(true),
                automation: Some(AutomationProvenance {
                    definition_id: 1,
                    run_id: "run-x".into(),
                    ..AutomationProvenance::default()
                }),
                ..turn("s-x", 5)
            };
        }
    }
    message.settings = Some(settings(mode));
    let mut world = World::start_sized(Daemon::scripted().state(message), TWO_FIT);
    world.daemon.emit(ModuleSourceEvent {
        module: "top".into(),
        title: "Top".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: BTreeMap::from([("top.luau".to_owned(), script.to_owned())]),
        screens: vec![ModuleScreen {
            opens: None,
            title: None,
            name: "top".into(),
            place: attn_protocol::ModulePlace::TitleBar,
            script: Some("top.luau".into()),
            surface: None,
            at: Some(attn_protocol::ModuleAt::Start),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    });
    world.gesture(|app| app.key(chord(Action::DesktopSelect1)));
    world.settle_until("the title bar draws the module's screen", |world| {
        world.runtime().presented(SCREEN).is_some()
    });
    world
}

fn find(world: &World, key: &str) -> Option<Node> {
    world.screen().find(Target::key(key.to_owned()))
}

fn said(world: &World) -> String {
    (find(world, "top.said").and_then(|n| n.name.or(n.value))).unwrap_or_default()
}

fn bounds(world: &World, key: &str) -> [f32; 4] {
    (world.screen().bounds(Target::key(key.to_owned()))).unwrap_or_else(|| panic!("{key} is drawn"))
}

fn middle(world: &World, key: &str) -> (f32, f32) {
    let [x, y, w, h] = bounds(world, key);
    (x + w / 2.0, y + h / 2.0)
}

fn point_at(world: &mut World, key: &str) {
    let at = middle(world, key);
    world.gesture(|app| app.move_to(at));
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key.to_owned())));
}

fn set_mode(world: &mut World, mode: &str) {
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings(mode)),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

#[test]
fn a_modules_parts_open_attns_lists_below_them_anywhere_in_the_title_bar() {
    let mut world = started();
    point_at(&mut world, "top.pill");
    assert!(find(&world, WAITING).is_some(), "beside attn's sidebar too");
    let (pill, list) = (bounds(&world, "top.pill"), bounds(&world, WAITING));
    assert!(list[1] >= pill[1] + pill[3], "{list:?} below {pill:?}");
    assert!((list[0] - pill[0]).abs() < 1.0, "{list:?} from {pill:?}");

    point_at(&mut world, "top.runs");
    assert!(find(&world, RUNS).is_some());
    assert!(find(&world, WAITING).is_none(), "one list at a time");

    world.gesture(|app| app.move_to((700.0, 700.0)));
    assert!(find(&world, RUNS).is_none());
    world.advance(Duration::from_secs(1));
    assert!(!world.runtime().animating);
}

#[test]
fn a_list_closes_when_its_part_goes_or_a_popover_opens_while_the_pointer_stays() {
    for mode in ["gone", "popover"] {
        let mut world = started();
        point_at(&mut world, "top.pill");
        assert!(find(&world, WAITING).is_some());
        set_mode(&mut world, mode);
        assert!(find(&world, "top.said").is_some(), "the screen stays");
        assert!(find(&world, WAITING).is_none(), "closes on {mode}");
        world.gesture(|app| app.move_to((700.0, 700.0)));
        set_mode(&mut world, "plain");
        assert!(
            find(&world, WAITING).is_none(),
            "and does not open for a pointer that left meanwhile, after {mode}"
        );
    }
}

#[test]
fn a_press_on_a_modules_pill_opens_the_agent_search_and_on_its_runs_chip_the_oldest_run_waiting() {
    let mut world = started();
    assert!(find(&world, "top.no-runs").is_none());
    click(&mut world, "top.pill");
    assert!(find(&world, "palette.dialog").is_some());
    press(&mut world, Key::Escape);

    click(&mut world, "top.runs");
    assert_eq!(sent_ids(&world, "desktop_show_session"), ["s-x"]);
}

#[test]
fn a_parts_press_is_attns_unless_the_screen_handles_it() {
    let mut world = started();
    point_at(&mut world, "top.own");
    assert!(find(&world, WAITING).is_none(), "the screen has the hover");
    assert_eq!(said(&world), "nothing, over");
    click(&mut world, "top.own");
    assert_eq!(said(&world), "own press, over");

    point_at(&mut world, "top.own-press");
    assert!(find(&world, WAITING).is_some());
    click(&mut world, "top.own-press");
    assert_eq!(said(&world), "own press alone, left");
    assert!(find(&world, WAITING).is_none(), "the press closes the list");
    assert!(
        find(&world, "palette").is_none(),
        "and opens nothing of attn's"
    );

    assert!(find(&world, "top.critical").is_none());
    world.daemon.emit(NotificationsUpdatedMessage {
        unread_critical_count: 1,
        ..NotificationsUpdatedMessage::new()
    });
    world.settle();
    let notice = find(&world, "top.critical").expect("the notice shows");
    assert_eq!(
        notice.name.as_deref(),
        Some("1 unread critical notification: Critical notification. Open notifications.")
    );
    let [_, _, w, _] = bounds(&world, "top.critical");
    assert!((96.0..=260.0).contains(&w), "{w} wide");
    click(&mut world, "top.critical");
    assert!(find(&world, "notifications.sheet").is_some());
}

#[test]
fn a_tile_dropped_on_a_title_bar_screens_chip_moves_to_its_desktop() {
    let mut world = started();
    let chip = middle(&world, "top.desktop.2");
    let named = find(&world, "top.desktop.2").and_then(|n| n.name);
    assert!(named.is_some_and(|n| n.ends_with(", 2 turns waiting")));
    world.gesture(|app| app.drag_over(Target::key("tile.a.header"), chip));
    world.gesture(|app| app.release(chip));
    assert_eq!(
        sent(&world, "desktop_move_leaf")[0]["target_desktop_id"],
        json!("work/desktop_2")
    );
}

#[test]
fn a_tile_dropped_on_a_chip_that_is_the_whole_screen_moves_to_its_desktop() {
    let mut world = drawn(A_ROOT, "chip");
    let chip = middle_of_the_screen(&world);
    world.gesture(|app| app.drag_over(Target::key("tile.a.header"), chip));
    world.gesture(|app| app.release(chip));
    assert_eq!(
        sent(&world, "desktop_move_leaf")[0]["target_desktop_id"],
        json!("work/desktop_2")
    );
}

#[test]
fn the_count_on_a_modules_last_chip_shows_whole() {
    let world = started();
    let counts: Vec<_> = (world.runtime().elements().into_iter())
        .filter(|e| {
            let key = e.key.as_deref().unwrap_or_default();
            key.contains(":top.desktop.") && key.ends_with(".waiting")
        })
        .collect();
    assert_eq!(counts.len(), 2);
    for count in counts {
        let cut = count.rect[2] - count.visible[2];
        assert!(cut < 0.5, "{:?} is cut by {cut}", count.key);
    }
}

fn middle_of_the_screen(world: &World) -> (f32, f32) {
    let ([x, y, w, h], _) = world.runtime().presented(SCREEN).expect("the screen");
    (x + w / 2.0, y + h / 2.0)
}

/// Checks that `layer` is drawn right below the screen's root, from its left or to its right edge.
fn hangs_below_the_root(world: &World, layer: &str) {
    let ([x, y, w, h], _) = world.runtime().presented(SCREEN).expect("the screen");
    let [left, top, width, height] = (world.screen().bounds(Target::key(layer.to_owned())))
        .unwrap_or_else(|| panic!("{layer} opens"));
    assert!(width > 0.0 && height > 0.0, "{layer} shows");
    assert!(
        (y + h / 2.0..=y + h + 8.0).contains(&top),
        "{layer} at {top}"
    );
    let from_an_edge = (left - x).abs() < 1.0 || (left + width - x - w).abs() < 1.0;
    assert!(from_an_edge, "{layer} from {left} to {}", left + width);
}

#[test]
fn a_part_that_is_the_whole_screen_opens_attns_list_or_card_below_it() {
    for (mode, layer) in [
        ("pill", WAITING),
        ("runs", RUNS),
        ("agent", "top.root.chain.popover"),
    ] {
        let mut world = drawn(A_ROOT, mode);
        let at = middle_of_the_screen(&world);
        world.gesture(|app| app.move_to(at));
        world.advance(Duration::from_secs(1));
        hangs_below_the_root(&world, layer);
    }
}

#[test]
fn a_popover_or_menu_anchored_to_the_whole_screen_opens_below_it_from_the_first_draw() {
    for (mode, layer) in [
        ("popover", "top.popover"),
        ("form", "top.form"),
        ("menu", "top.menu-menu"),
        ("snooze", "top.snooze.snooze-menu"),
    ] {
        hangs_below_the_root(&drawn(A_ROOT, mode), layer);
    }
}

#[test]
fn a_menu_of_attns_own_anchored_to_the_whole_screen_opens_below_it() {
    let mut world = drawn(A_ROOT, "plain");
    world.daemon.emit(HarnessCatalogMessage {
        harnesses: built_in_harnesses(),
        ..HarnessCatalogMessage::new()
    });
    world.daemon.emit(a_pull_request());
    world.settle();
    let at = middle_of_the_screen(&world);
    world.gesture(|app| app.click_at(at));
    hangs_below_the_root(&world, "harness-menu-menu");
}
