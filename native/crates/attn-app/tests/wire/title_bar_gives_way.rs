//! What the title bar gives up as the window narrows: attn's own bar, the Sessions module's in its
//! place, and a module's own screens with the steps they list in `attn.giveWay`.

use std::collections::{BTreeMap, BTreeSet};

use attn_app::Action;
use attn_protocol::{
    AutomationProvenance, Desktop, InitialStateMessage, ModuleScreen, ModuleSourceEvent,
    NotificationsUpdatedMessage, OutpostInfo, ProfileID, Session, SettingsUpdatedMessage,
};
use attn_testkit::{Daemon, Target, World};

use super::queue::{queue, slotted, turn};
use super::sidebar::{chord, desktop, pane, session, state};

const HEIGHT: f32 = 900.0;
const WIDE: usize = 1600;
const NARROW: usize = 480;
/// attn's tools at the two ends and the waiting pill's number take 582 points: narrower than
/// that, no step makes room, for attn's own bar either.
const ENDS_FIT: usize = 584;

#[derive(Clone, Copy, Debug, PartialEq)]
enum At {
    Home,
    OneTile,
    /// A desktop of nine tiles with the active one in the middle, so tiles are off screen at both
    /// ends.
    NineTiles,
}

/// Four agents that wait, an automation's run and nine desktops, seven of them with a number.
pub(super) fn crowded() -> InitialStateMessage {
    let names = [
        "Invoice totals · Orchestrator",
        "Move the shop to one basket · Orchestrator",
        "Parcels show late · Orchestrator",
        "Empty shelves in the stock list · Builder",
    ];
    let mut sessions: Vec<Session> = (names.iter().enumerate())
        .map(|(i, name)| Session {
            label: (*name).into(),
            ..turn(&format!("t{i}"), 10 + 7 * i as i64)
        })
        .collect();
    sessions.push(Session {
        automations_queue: Some(true),
        automation: Some(AutomationProvenance {
            definition_id: 1,
            run_id: "run-x".into(),
            ..AutomationProvenance::default()
        }),
        ..turn("run", 5)
    });
    let desktops: Vec<Desktop> = (1..=9)
        .map(|n| {
            let id = format!("d{n}");
            let panes = (sessions.get(n - 1))
                .map(|s| pane(&id, &format!("p{n}"), s.id.as_str()))
                .into_iter()
                .collect();
            let desktop = desktop(&id, &n.to_string(), &format!("Desk {n}"), panes);
            match n {
                1..=7 => slotted(desktop, n as i64),
                _ => desktop,
            }
        })
        .collect();
    queue(state(sessions, desktops))
}

fn started(mut message: InitialStateMessage, module: Option<ModuleSourceEvent>, at: At) -> World {
    let settings = message.settings.get_or_insert_default();
    settings.insert("modules_enabled".into(), "true".into());
    if let Some(module) = &module {
        let sidebar = (module.screens.iter())
            .find(|screen| screen.place == attn_protocol::ModulePlace::Sidebar);
        if let Some(sidebar) = sidebar {
            let named = format!("{}/{}", module.module, sidebar.name);
            settings.insert("sidebar.screen".into(), named);
        }
    }
    let size = (WIDE as f32, HEIGHT);
    let mut world = World::start_sized(Daemon::scripted().state(message), size);
    if at != At::Home {
        world.gesture(|app| app.key(chord(Action::DesktopSelect1)));
    }
    if let Some(module) = module {
        world.daemon.emit(module);
    }
    world.daemon.emit(critical(1));
    world.settle();
    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    world
}

fn critical(count: i64) -> NotificationsUpdatedMessage {
    NotificationsUpdatedMessage {
        unread_critical_count: count,
        ..NotificationsUpdatedMessage::new()
    }
}

/// [`crowded`], with nine tiles on the first desktop when `at` shows them.
fn at_work(at: At) -> InitialStateMessage {
    let mut state = crowded();
    if at == At::NineTiles {
        let ids: Vec<String> = (1..=9).map(|n| format!("w{n}")).collect();
        let panes = ids.iter().map(|id| pane("d1", id, id)).collect();
        let nine = Desktop {
            active_pane_id: "w5".into(),
            ..slotted(desktop("d1", "1", "Desk 1", panes), 1)
        };
        state.desktops.as_mut().unwrap()[0] = nine;
        let working = ids.iter().map(|id| session(id, "working"));
        state.sessions.as_mut().unwrap().extend(working);
    }
    state
}

fn own(at: At) -> World {
    started(at_work(at), None, at)
}

fn sessions(at: At) -> World {
    started(at_work(at), Some(super::modules::the_sessions_module()), at)
}

pub(super) fn resize(world: &mut World, width: usize) {
    world.resize((width as f32, HEIGHT));
}

/// The rects of the title bar's parts, by the last part of each key.
type Parts = BTreeMap<String, [f32; 4]>;

fn parts(world: &World) -> Parts {
    let keyed = |key: &str| {
        let own = key.rsplit(':').next().unwrap_or(key);
        let part = own
            .strip_prefix("queue-bar.")
            .or_else(|| own.strip_prefix("sessions-bar."))?;
        let whole = part == "pill"
            || part == "runs"
            || part == "critical"
            || part == "desktop-extras"
            || (part.strip_prefix("desktop.")).is_some_and(|n| n.parse::<u8>().is_ok());
        whole.then(|| part.to_owned())
    };
    (world.runtime().elements().iter())
        .filter_map(|e| {
            let key = e.key.as_deref()?;
            let part = match key {
                "sidebar.critical" => "critical".to_owned(),
                "shelf.slot" => "shelf".to_owned(),
                "titlebar.left" | "titlebar.right" | "titlebar.profile.slot" => key.to_owned(),
                _ => keyed(key)?,
            };
            Some((part, e.rect))
        })
        .collect()
}

/// The parts that lie over another, those of the bar's two ends among them when `ends` says so.
fn overlapping(parts: &Parts, ends: bool) -> Vec<String> {
    let mut across: Vec<_> = (parts.iter())
        .filter(|(part, _)| *part != "titlebar.profile.slot")
        .filter(|(part, _)| ends || !part.starts_with("titlebar."))
        .collect();
    across.sort_by(|(_, a), (_, b)| a[0].total_cmp(&b[0]));
    (across.windows(2))
        .filter(|two| two[0].1[0] + two[0].1[2] > two[1].1[0] + 0.5)
        .map(|two| {
            format!(
                "{} {:?} over {} {:?}",
                two[0].0, two[0].1, two[1].0, two[1].1
            )
        })
        .collect()
}

/// What the bar shows, with the profile pill's name whole or cut.
fn shown(parts: &Parts, whole_name: f32) -> BTreeSet<String> {
    (parts.iter())
        .map(|(part, rect)| match part.as_str() {
            "titlebar.profile.slot" if rect[2] < whole_name => "profile cut".to_owned(),
            _ => part.clone(),
        })
        .collect()
}

#[test]
fn no_part_of_the_sessions_bar_lies_over_another_at_any_width() {
    for at in [At::Home, At::OneTile, At::NineTiles] {
        let mut world = sessions(at);
        for width in [1600, 1280, 1000, 900, 800, 720, 640, 584, 560, 480] {
            resize(&mut world, width);
            let parts = parts(&world);
            assert!(
                parts.contains_key("pill"),
                "at {width} on {at:?}: {parts:?}"
            );
            let over = overlapping(&parts, width >= ENDS_FIT);
            assert!(over.is_empty(), "at {width} on {at:?}: {over:?}");
        }
    }
}

#[test]
fn the_sessions_bar_gives_up_and_takes_back_what_attns_own_does_at_each_width() {
    for at in [At::Home, At::NineTiles] {
        let (mut own, mut module) = (own(at), sessions(at));
        let whole = parts(&own)["titlebar.profile.slot"][2];
        let widths: Vec<usize> = (NARROW..=WIDE).step_by(80).collect();
        let mut forms = BTreeSet::new();
        for width in widths.iter().rev().chain(&widths) {
            resize(&mut own, *width);
            resize(&mut module, *width);
            let form = shown(&parts(&own), whole);
            assert_eq!(shown(&parts(&module), whole), form, "at {width} on {at:?}");
            let stand = |world: &World| rect(world, "shelf.slot").map(|r| [r[0], r[2]]);
            assert_eq!(
                stand(&module),
                stand(&own),
                "the shelf at {width} on {at:?}"
            );
            forms.insert(form);
        }
        assert!(
            forms.len() >= 4,
            "the bar gives up its parts in turn: {forms:?}"
        );
    }
}

/// Says which of `STEPS` the bar has taken, and lists them all.
const TAKES: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local steps = STEPS
return {
	render = function()
		local at = {}
		for i, each in steps do
			at[i] = each[2]
		end
		local step = attn.giveWay({ holds = {}, at = at })
		local taken = {}
		for _, each in steps do
			if step >= each[2] then
				table.insert(taken, each[1])
			end
		end
		return ui.box({ w = if step >= OWN then 10 else 60, h = 10, shrink = false }, {
			ui.text("taken " .. table.concat(taken, ","), { key = "taken", wrap = false }),
		})
	end,
}
"#;

const NUMBERED: &str = r#"{ { "names", 10 }, { "critical", 20 }, { "runs", 30 }, { "own", 35 }, { "profile", 40 }, { "desktops", 50 }, { "shelf", 60 }, { "pill", 70 } }"#;
const NAMED: &str = r#"{ { "names", attn.barSteps.names }, { "critical", attn.barSteps.critical }, { "runs", attn.barSteps.runs }, { "own", attn.barSteps.runs + 5 }, { "profile", attn.barSteps.profileName }, { "desktops", attn.barSteps.desktops }, { "shelf", attn.barSteps.shelf }, { "pill", attn.barSteps.pillWord } }"#;

/// The module `name`, with one screen in the title bar at `at` that draws [`TAKES`].
fn taking(name: &str, at: &str, steps: &str, own: &str) -> ModuleSourceEvent {
    let script = TAKES.replace("STEPS", steps).replace("OWN", own);
    ModuleSourceEvent {
        module: name.into(),
        title: name.into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: [("bar.luau".to_owned(), script)].into(),
        screens: vec![ModuleScreen {
            name: "bar".into(),
            place: attn_protocol::ModulePlace::TitleBar,
            script: Some("bar.luau".into()),
            at: Some(attn_protocol::ModuleAt::from_wire(at)),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

#[test]
fn a_screen_that_names_attns_steps_and_one_that_numbers_them_give_way_together_with_attns_parts() {
    let mut world = sessions(At::NineTiles);
    world
        .daemon
        .emit(taking("numbered", "start", NUMBERED, "35"));
    (world.daemon).emit(taking("named", "end", NAMED, "attn.barSteps.runs + 5"));
    let taken = |world: &World, module: &str| {
        let key = format!("tile.titlebar.{module}:bar:taken");
        let node = world.screen().find(Target::key(key))?;
        (node.name?.strip_prefix("taken ")).map(str::to_owned)
    };
    world.settle_until("both screens draw", |world| {
        taken(world, "numbered").is_some() && taken(world, "named").is_some()
    });
    let whole = rect(&world, "titlebar.profile.slot").unwrap()[2];

    let widths: Vec<usize> = (NARROW..=WIDE).step_by(40).collect();
    let mut forms = [Vec::new(), Vec::new()];
    for (back, width) in
        (widths.iter().rev().map(|width| (0, *width))).chain(widths.iter().map(|width| (1, *width)))
    {
        resize(&mut world, width);
        let said = taken(&world, "named").unwrap();
        assert_eq!(
            taken(&world, "numbered").as_ref(),
            Some(&said),
            "at {width}"
        );
        let took = |step: &str| said.split(',').any(|taken| taken == step);

        let parts = parts(&world);
        let wide = |key: &str| rect(&world, key).map(|rect| rect[2]);
        let caret = wide("sessions-bar.pill.caret");
        let names = caret.is_some_and(|caret| wide("sessions-bar.pill.trail") > Some(caret + 1.0));
        let desktops = parts.keys().any(|part| part.starts_with("desktop"));
        let left = [
            ("names", names),
            ("critical", parts.contains_key("critical")),
            ("runs", parts.contains_key("runs")),
            ("profile", parts["titlebar.profile.slot"][2] >= whole),
            ("desktops", desktops),
            ("shelf", parts.contains_key("shelf")),
            ("pill", caret.is_some()),
        ];
        for (step, whole) in left {
            assert_eq!(took(step), !whole, "{step} at {width}: {said:?}");
        }
        if forms[back].last() != Some(&said) {
            forms[back].push(said);
        }
    }
    let [narrowing, mut widening] = forms;
    widening.reverse();
    assert_eq!(widening, narrowing, "each comes back in reverse");
    assert!(
        narrowing.iter().any(|taken| taken.ends_with("own")),
        "a step of its own comes between two of attn's: {narrowing:?}"
    );
    assert!(narrowing.last().unwrap().ends_with("pill"), "{narrowing:?}");
}

/// [`crowded`], with twenty more agents that wait on a machine attn can't reach.
fn far_away() -> InitialStateMessage {
    let mut state = crowded();
    let away = (0..20).map(|n| Session {
        host: Some("studio".into()),
        ..turn(&format!("away{n}"), 60 + n)
    });
    state.sessions.as_mut().unwrap().extend(away);
    let panes = (0..20).map(|n| pane("d9", &format!("far{n}"), &format!("away{n}")));
    state.desktops.as_mut().unwrap()[8] = desktop("d9", "9", "Desk 9", panes.collect());
    state.outposts = Some(vec![OutpostInfo {
        id: "studio".into(),
        name: "studio".into(),
        state: attn_protocol::OutpostState::Lost,
        reach: attn_protocol::OutpostReach::Unreachable,
        ..OutpostInfo::default()
    }]);
    state
}

#[test]
fn the_pill_holds_a_long_count_whole_beside_the_notice_at_every_width() {
    for module in [None, Some(super::modules::the_sessions_module())] {
        let mut world = started(far_away(), module, At::OneTile);
        let buttons = world.screen().all(Target::role("button"));
        assert!(
            (buttons.iter().filter_map(|button| button.name.as_deref()))
                .any(|name| name.starts_with("4 waiting · 20 unreachable"))
        );
        let mut beside_notice = 0;
        for width in (1000..=1400).rev().step_by(40) {
            resize(&mut world, width);
            let parts = parts(&world);
            let [x, w] = [parts["pill"][0], parts["pill"][2]];
            let elements = world.runtime().elements();
            let caret = (elements.iter())
                .find(|e| (e.key.as_deref()).is_some_and(|key| key.ends_with("bar.pill.caret")))
                .expect("the caret after the count");
            let end = caret.rect[0] + caret.rect[2];
            assert!(
                end <= x + w,
                "the caret ends at {end} in {x} + {w}, at {width}"
            );
            beside_notice += usize::from(parts.contains_key("critical"));
            assert_eq!(overlapping(&parts, true), [""; 0], "at {width}");
            assert!(world.runtime_rests_for(std::time::Duration::from_secs(1)));
        }
        assert!(beside_notice > 0);
    }
}

#[test]
fn a_sudden_resize_paints_the_final_form_in_its_first_frame() {
    for mut world in [own(At::Home), sessions(At::Home)] {
        for width in (NARROW..WIDE).step_by(160) {
            resize(&mut world, WIDE);
            world.resize_one_frame((width as f32, HEIGHT));
            let first = parts(&world);
            world.settle();
            assert_eq!(first, parts(&world), "at {width}");
            assert!(
                world.runtime_rests_for(std::time::Duration::from_secs(1)),
                "at {width}"
            );
        }
    }
}

const MIDDLE: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local read = require("@attn/store").of("attn").read
return {
	render = function()
		local wide = tonumber(read.value("settings", "bar.wide")) or 200
		local step = attn.giveWay({
			holds = { read.value("settings", "bar.holds") },
			at = { 15, { at = 40, hides = { "mid.extra" } }, 45 },
		})
		local parts = {
			ui.waitingPill({ key = "mid.pill", waiting = 2, names = { "Move the shop to one basket", "Parcels show late" } }),
			ui.criticalNotice({ key = "mid.critical", count = 1, title = "The build machine is out of disk" }),
			ui.runsChip({ key = "mid.runs", automations = 1, runs = 2 }),
			ui.box({ key = "mid.wide", w = if step >= 45 then 20 elseif step >= 15 then wide / 2 else wide, h = 10, shrink = false }),
		}
		if step < 40 then
			table.insert(parts, ui.box({ key = "mid.extra", w = 60, h = 10, shrink = false }))
		end
		table.insert(parts, ui.text("step " .. step, { key = "mid.step", wrap = false }))
		return ui.row({ key = "mid", grow = 1, gap = 4, align = "center" }, parts)
	end,
}
"#;

const START: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		local step = attn.giveWay({ holds = {}, at = { 12 } })
		return ui.row({ gap = 4, align = "center" }, {
			ui.text("step " .. step, { key = "start.step", wrap = false }),
			ui.box({ key = "start.wide", w = if step >= 12 then 10 else 90, h = 10 }),
		})
	end,
}
"#;

const END: &str = r#"
local ui = require("@rune/ui")
local read = require("@attn/store").of("attn").read
return {
	render = function()
		return ui.box({ key = "end.wide", w = tonumber(read.value("settings", "bar.end")) or 20, h = 10 })
	end,
}
"#;

/// A row of commands with `bar.scopes` shortcut scopes around it.
const COMMANDS: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local read = require("@attn/store").of("attn").read
local inner, outer = 0, 0
return {
	render = function()
		local scopes = tonumber(read.value("settings", "bar.scopes")) or 0
		local step = attn.giveWay({ holds = {}, at = { 15, { at = 40, hides = { "mid.extra" } }, 45 } })
		local parts = {
			ui.text("step " .. step, { key = "mid.step", wrap = false }),
			ui.box({ key = "mid.wide", w = if step >= 45 then 20 elseif step >= 15 then 300 else 600, h = 10, shrink = false }),
		}
		if step < 40 then
			table.insert(parts, ui.box({ key = "mid.extra", w = 60, h = 10, shrink = false }))
		end
		table.insert(parts, ui.text("inner " .. inner .. " outer " .. outer, { key = "mid.heard", wrap = false }))
		table.insert(parts, ui.button({ key = "mid.last", label = "Last command", onPress = function() end }))
		local drawn = ui.row({ key = "mid", grow = 1, gap = 4, align = "center" }, parts)
		if scopes >= 1 then
			drawn = ui.keys({ key = "mid.inner", keys = { { "j", "next" } }, onKey = function()
				inner += 1
			end }, { drawn })
		end
		if scopes >= 2 then
			drawn = ui.keys({ key = "mid.outer", keys = { { "j", "next" }, { "k", "previous" } }, onKey = function()
				outer += 1
			end }, { drawn })
		end
		return drawn
	end,
}
"#;

const LIST: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		return ui.col({}, { ui.text("step " .. attn.giveWay({ holds = {}, at = { 5 } }), { key = "list.step" }) })
	end,
}
"#;

/// Lists no step, and draws less from one of attn's own on.
const STEPLESS_START: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	render = function()
		local step = attn.giveWay({ holds = {}, at = {} })
		return ui.row({ gap = 4, align = "center" }, {
			ui.text("step " .. step, { key = "start.step", wrap = false }),
			ui.box({ key = "start.wide", w = if step >= 10 then 10 else 90, h = 10 }),
		})
	end,
}
"#;

fn listing(start: &str) -> ModuleSourceEvent {
    let screen = |name: &str, place: &str, at: Option<&str>| ModuleScreen {
        opens: None,
        title: None,
        name: name.into(),
        place: attn_protocol::ModulePlace::from_wire(place),
        script: Some(format!("{name}.luau")),
        surface: None,
        at: at.map(attn_protocol::ModuleAt::from_wire),
        ..ModuleScreen::default()
    };
    ModuleSourceEvent {
        module: "bar".into(),
        title: "Bar".into(),
        profile_id: ProfileID::new("work"),
        version: 1,
        files: [
            ("mid", MIDDLE),
            ("start", start),
            ("end", END),
            ("list", LIST),
        ]
        .map(|(name, text)| (format!("{name}.luau"), text.to_owned()))
        .into(),
        screens: vec![
            screen("list", "sidebar", None),
            screen("start", "title-bar", Some("start")),
            screen("mid", "title-bar", Some("middle")),
            screen("end", "title-bar", Some("end")),
        ],
        ..ModuleSourceEvent::new()
    }
}

fn listed() -> World {
    listed_with(START)
}

fn listed_with(start: &str) -> World {
    drawn(listing(start))
}

fn drawn(bar: ModuleSourceEvent) -> World {
    let mut world = started(crowded(), Some(bar), At::Home);
    world.settle_until("the module's screens draw in the title bar", |world| {
        rect(world, "mid.step").is_some() && rect(world, "start.step").is_some()
    });
    world
}

pub(super) fn rect(world: &World, key: &str) -> Option<[f32; 4]> {
    let of_screen = format!(":{key}");
    (world.runtime().elements().iter())
        .find(|e| (e.key.as_deref()).is_some_and(|k| k == key || k.ends_with(&of_screen)))
        .map(|e| e.rect)
}

fn step_of(world: &World, screen: &str) -> u32 {
    let text = (world.screen())
        .find(Target::key(format!("{screen}.step")))
        .and_then(|node| node.name.or(node.value))
        .unwrap_or_default();
    (text.rsplit(' ').next())
        .and_then(|step| step.parse().ok())
        .unwrap_or_else(|| panic!("{screen} says its step: {text:?}\n{}", world.screen()))
}

/// Has the home hold `bar` among its settings, in place of what an earlier call set.
fn set(world: &mut World, bar: &[(&str, &str)]) {
    let on = [
        ("modules_enabled", "true"),
        ("queue_mode_enabled", "true"),
        ("sidebar.screen", "bar/list"),
    ];
    let settings = (on.iter().chain(bar))
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect();
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

/// Narrows the window until the bar takes a step from `at` on, and returns its width.
fn narrowed_to(world: &mut World, at: u32) -> usize {
    (NARROW..=WIDE)
        .rev()
        .step_by(20)
        .find(|width| {
            resize(world, *width);
            step_of(world, "mid") >= at
        })
        .unwrap_or_else(|| panic!("the bar takes step {at}"))
}

#[test]
fn the_parts_of_every_screen_and_attns_give_way_in_one_order_and_come_back_in_reverse() {
    let mut world = listed();
    let whole = rect(&world, "titlebar.profile.slot").unwrap()[2];
    let widths: Vec<usize> = (NARROW..=WIDE).step_by(40).collect();
    let mut taken = vec![0];
    let mut given_back = Vec::new();
    for (narrowing, width) in
        (widths.iter().rev().map(|w| (true, *w))).chain(widths.iter().map(|w| (false, *w)))
    {
        resize(&mut world, width);
        let step = step_of(&world, "mid");
        assert_eq!(
            step_of(&world, "start"),
            step,
            "one step for the bar at {width}"
        );
        let cut = rect(&world, "titlebar.profile.slot").unwrap()[2] < whole;
        let drawn = |key: &str| rect(&world, key).is_some();
        assert_eq!(
            (
                cut,
                drawn("mid.extra"),
                drawn("mid.critical"),
                drawn("mid.runs")
            ),
            (step >= 40, step < 40, step < 20, step < 30),
            "at step {step}, {width} wide"
        );
        let steps = if narrowing {
            &mut taken
        } else {
            &mut given_back
        };
        if steps.last() != Some(&step) {
            steps.push(step);
        }
    }
    assert!(taken.is_sorted(), "the lowest first: {taken:?}");
    assert!(taken.len() >= 6, "each in its turn: {taken:?}");
    given_back.reverse();
    assert_eq!(given_back, taken, "the last one taken comes back first");
}

#[test]
fn a_row_in_shortcut_scopes_gives_way_as_the_bare_row_does_and_its_keys_run_once() {
    let widths: Vec<usize> = (ENDS_FIT..=WIDE).step_by(40).collect();
    let mut bare = Vec::new();
    for (scopes, heard) in [
        ("0", "inner 0 outer 0"),
        ("1", "inner 1 outer 0"),
        ("2", "inner 1 outer 1"),
    ] {
        let mut bar = listing(START);
        bar.files.insert("mid.luau".into(), COMMANDS.into());
        let mut world = drawn(bar);
        set(&mut world, &[("bar.scopes", scopes)]);
        let mut forms = Vec::new();
        for width in widths.iter().rev().chain(&widths) {
            resize(&mut world, *width);
            assert!(
                world.runtime_rests_for(std::time::Duration::from_secs(1)),
                "{scopes} scopes at {width}"
            );
            let last = rect(&world, "mid.last").expect("the last command is drawn");
            forms.push((*width, step_of(&world, "mid"), last.map(f32::round)));
        }
        if scopes == "0" {
            let steps: BTreeSet<u32> = forms.iter().map(|(_, step, _)| *step).collect();
            assert!(steps.len() >= 5, "the bar gives way in turn: {steps:?}");
            bare = forms;
        } else {
            assert_eq!(forms, bare, "{scopes} scopes");
        }

        resize(&mut world, 1000);
        world.gesture(|app| app.click(Target::key("mid.last")));
        world.gesture(|app| app.press("j"));
        world.gesture(|app| app.press("k"));
        world.settle();
        let says = world.screen().find(Target::key("mid.heard"));
        let says = says.and_then(|node| node.name.or(node.value));
        assert_eq!(says.as_deref(), Some(heard), "{scopes} scopes");
    }
}

#[test]
fn a_part_of_attns_that_goes_leaves_no_gap_in_a_modules_row() {
    let mut world = listed();
    let gap = |world: &World, a: &str, b: &str| {
        let (a, b) = (rect(world, a).unwrap(), rect(world, b).unwrap());
        b[0] - (a[0] + a[2])
    };
    let before = gap(&world, "mid.pill", "mid.critical");
    narrowed_to(&mut world, 20);
    assert!((gap(&world, "mid.pill", "mid.runs") - before).abs() < 1.0);
    narrowed_to(&mut world, 30);
    assert!((gap(&world, "mid.pill", "mid.wide") - before).abs() < 1.0);
}

#[test]
fn a_step_stays_until_the_bar_is_as_wide_as_it_needed_or_what_the_screens_hold_changes() {
    let mut world = listed();
    let width = narrowed_to(&mut world, 30);
    let step = step_of(&world, "mid");

    world.gesture(|app| app.move_to((width as f32 / 2.0, 20.0)));
    set(&mut world, &[("bar.wide", "20")]);
    assert_eq!(
        step_of(&world, "mid"),
        step,
        "no screen said it needs less room"
    );

    let less = [("bar.wide", "20"), ("bar.holds", "less")];
    set(&mut world, &less);
    let fewer = step_of(&world, "mid");
    assert!(fewer < step, "the screen holds less, at step {fewer}");

    set(&mut world, &[less[0], less[1], ("bar.end", "400")]);
    assert!(
        step_of(&world, "mid") > fewer,
        "a screen with no steps grew"
    );
    set(&mut world, &less);
    assert_eq!(step_of(&world, "mid"), fewer, "and shrank");
}

#[test]
fn a_bar_rests_when_a_screen_that_lists_no_step_draws_less_from_one_of_attns_on() {
    let mut world = listed_with(STEPLESS_START);
    let mut gave_way = 0;
    for width in (ENDS_FIT..=WIDE).rev().step_by(40) {
        world.resize_one_frame((width as f32, HEIGHT));
        let steps: Vec<u32> = (0..6)
            .map(|_| {
                world.next_frame();
                step_of(&world, "start")
            })
            .collect();
        let step = steps[5];
        assert_eq!(steps[3..], [step; 3], "at {width}: {steps:?}");
        world.settle();
        assert!(
            world.runtime_rests_for(std::time::Duration::from_secs(1)),
            "at {width}"
        );
        let wide = if step >= 10 { 10.0 } else { 90.0 };
        assert_eq!(rect(&world, "start.wide").unwrap()[2], wide, "at {width}");
        gave_way += usize::from(step >= 10);
    }
    assert!(gave_way > 0, "the bar gives way at some width");
}

#[test]
fn a_screen_elsewhere_gets_0_and_its_module_shows_why() {
    let mut world = listed();
    world.gesture(|app| app.key(chord(Action::SessionToggleSidebar)));
    resize(&mut world, 800);
    assert_eq!(step_of(&world, "list"), 0);
    let warned: BTreeSet<String> = (world.daemon.sent_of("module_screen_report").iter())
        .filter(|report| report["warnings"].to_string().contains("attn.giveWay"))
        .map(|report| report["screen"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        warned,
        BTreeSet::from(["list".to_owned()]),
        "the home hears why"
    );
}
