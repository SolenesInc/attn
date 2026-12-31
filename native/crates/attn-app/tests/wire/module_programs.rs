use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    ModuleDataChange, ModuleDataChangedEvent, ModuleProgramSetResultEvent, ModuleProgramsEvent,
    ModuleScreen, ModuleScreenProgram, ModuleSourceEvent, OutpostInfo, OutpostsUpdatedMessage,
    ProfileID,
};
use attn_testkit::{Daemon, Node, Target, World, message};

use super::browser::press;
use super::module_screens::{
    in_a_tile_beside_an_agent, in_a_tile_beside_an_agent_with, in_a_tile_for, says,
};
use super::queue::one_desktop;
use super::remote_shell::{is_dimmed, strip_fill};
use super::sidebar::session;

const WATCH: &str = r#"
local ui = require("@rune/ui")
local store = require("@attn/store")
local heard = 0
local agents = store.of("attn").list("sessions", {
	order = function(s, read)
		return { "all", s.id }
	end,
	row = function(s, read, at)
		return ui.row({ key = s.id, h = 28, role = "listitem", label = "Agent " .. s.id }, { ui.text(s.id) })
	end,
})
return {
	render = function()
		return ui.keys({ key = "watch.keys", keys = { { "r", "refresh" } }, onKey = function()
			heard += 1
		end }, { ui.col({ grow = 1, minH = 0 }, {
			ui.text(`heard {heard}`, { key = "watch.heard" }),
			ui.list({ key = "watch.agents", from = agents }),
			ui.field({ key = "watch.field", label = "Note" }),
		}) })
	end,
}
"#;

const NOTICE: &str = "tile.module-tile.module.programs";
const START: &str = "tile.module-tile.module.programs.start";

fn the_watch_module(place: &str) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "watch".into(),
        title: "Watch".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("watch.luau".to_owned(), WATCH.to_owned())]),
        screens: vec![ModuleScreen {
            name: "watch".into(),
            place: attn_protocol::ModulePlace::from_wire(place),
            script: Some("watch.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn programs(states: &[(&str, &str)]) -> ModuleProgramsEvent {
    programs_of("watch", states)
}

fn programs_of(module: &str, states: &[(&str, &str)]) -> ModuleProgramsEvent {
    ModuleProgramsEvent {
        module: module.into(),
        profile_id: ProfileID::new("work"),
        programs: (states.iter())
            .map(|(program, state)| ModuleScreenProgram {
                program: (*program).into(),
                state: attn_protocol::ModuleProgramStatus::from_wire(*state),
            })
            .collect(),
        ..ModuleProgramsEvent::new()
    }
}

fn starts_answering(world: &World, refusal: Option<&'static str>) {
    world.daemon.on("module_program_set", move |_| {
        message(ModuleProgramSetResultEvent {
            success: refusal.is_none(),
            error: refusal.map(str::to_owned),
            ..ModuleProgramSetResultEvent::new()
        })
    });
}

fn watching() -> World {
    let mut world = in_a_tile_beside_an_agent(the_watch_module("tile"));
    starts_answering(&world, None);
    world.settle_until("the watch screen draws in its tile", |world| {
        says(world, "watch.heard").as_deref() == Some("heard 0")
    });
    world
}

fn starts(world: &World) -> Vec<(String, String, bool)> {
    (world.daemon.sent_of("module_program_set").iter())
        .map(|sent| {
            (
                sent["module"].as_str().unwrap_or("?").to_owned(),
                sent["program"].as_str().unwrap_or("?").to_owned(),
                sent["running"].as_bool().unwrap_or(false),
            )
        })
        .collect()
}

fn hue_counts(pixels: &rune::Pixels) -> (usize, usize) {
    let mut red = 0;
    let mut amber = 0;
    for [r, g, b, a] in pixels
        .rgba()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| p.map(i32::from))
    {
        if a < 200 || r - b < 90 {
            continue;
        }
        if g - b < 40 {
            red += 1;
        } else if g - b > 60 && r - g < 90 {
            amber += 1;
        }
    }
    (red, amber)
}

#[test]
fn the_notice_s_tone_is_its_strongest_state_and_the_sidebar_and_title_bar_show_none() {
    let mut world = watching();
    let mut seen = Vec::new();
    for (states, said) in [
        (
            vec![
                ("telegram", "crashed"),
                ("actions", "changed"),
                ("mac", "stopped"),
                ("feed", "started"),
            ],
            "telegram crashed · actions changed · mac stopped",
        ),
        (
            vec![
                ("telegram", "started"),
                ("actions", "changed"),
                ("mac", "stopped"),
                ("feed", "changed"),
            ],
            "actions, feed changed · mac stopped",
        ),
        (
            vec![
                ("telegram", "started"),
                ("actions", "started"),
                ("mac", "stopped"),
                ("feed", "started"),
            ],
            "mac stopped",
        ),
    ] {
        world.daemon.emit(programs(&states));
        world.settle_until(said, |world| notice(world).as_deref() == Some(said));
        let role = world
            .screen()
            .find(Target::key(NOTICE))
            .map(|node| node.role);
        let pixels = world.pixels_when(NOTICE, |_| true);
        seen.push((said, role, hue_counts(&pixels)));
    }
    let tones: Vec<_> = (seen.iter())
        .map(|(_, role, (red, amber))| (role.as_deref(), *red > 0, *amber > 0))
        .collect();
    assert_eq!(
        tones,
        [
            (Some("alert"), true, false),
            (Some("alert"), false, true),
            (Some("status"), false, false),
        ],
        "error for crashed, warn for changed, info for stopped, the strongest when mixed: {seen:?}"
    );
}

#[test]
fn a_module_s_sidebar_and_title_bar_screens_show_no_notice() {
    let mut state = one_desktop(vec![session("a1", "working")]);
    let settings = state.settings.get_or_insert_with(BTreeMap::new);
    settings.insert("modules_enabled".into(), "true".into());
    settings.insert("queue_mode_enabled".into(), "true".into());
    settings.insert("sidebar.screen".into(), "watch/watch".into());
    let mut world = World::start(Daemon::scripted().state(state));
    let mut module = the_watch_module("sidebar");
    module.screens.push(ModuleScreen {
        name: "bar".into(),
        place: attn_protocol::ModulePlace::TitleBar,
        script: Some("bar.luau".into()),
        ..ModuleScreen::default()
    });
    module.files.insert(
        "bar.luau".to_owned(),
        r#"local ui = require("@rune/ui")
return { render = function() return ui.text("bar", { key = "watch.bar" }) end }"#
            .to_owned(),
    );
    world.daemon.emit(module);
    world.daemon.emit(programs(&[("feed", "crashed")]));
    world.settle_until("the sidebar and title-bar screens draw", |world| {
        says(world, "watch.heard").is_some()
            && (world.screen())
                .find(Target::key("module.title-bar.watch/bar"))
                .is_some()
    });
    let notices: Vec<_> = (world
        .screen()
        .descendants(Target::key("window"))
        .into_iter())
    .filter_map(|node| node.key)
    .filter(|key| key.ends_with(".module.programs"))
    .collect();
    assert!(notices.is_empty(), "{notices:?}");
    assert!(
        (world
            .screen()
            .descendants(Target::key("window"))
            .into_iter())
        .all(|node| node.name.as_deref() != Some("feed crashed")),
        "nothing names the crashed program"
    );
}

fn link(world: &World, state: &str, reach: &str) {
    world.daemon.emit(OutpostsUpdatedMessage {
        outposts: vec![OutpostInfo {
            id: "studio-id".into(),
            name: "studio".into(),
            state: attn_protocol::OutpostState::from_wire(state),
            reach: attn_protocol::OutpostReach::from_wire(reach),
            ..OutpostInfo::default()
        }],
        ..OutpostsUpdatedMessage::new()
    });
}

#[test]
fn a_tile_whose_program_runs_on_an_outpost_names_it_and_dims_while_nothing_arrives_there() {
    let subject =
        serde_json::json!({"attn": "file", "machine": "studio-id", "path": "/data/a.csv"});
    let mut world = in_a_tile_for(the_watch_module("tile"), &subject);
    let said = |world: &World| says(world, "tile.module-tile.status");
    link(&world, "stalled", "reachable");
    world.settle_until("the screen draws", |world| {
        says(world, "watch.heard").is_some()
    });
    assert_eq!(
        said(&world),
        None,
        "a module without a program waits for no machine"
    );

    world.daemon.emit(programs(&[("feed", "started")]));
    let mut quiet = None;
    for (state, reach, words, dimmed) in [
        ("stalled", "reachable", Some("studio not responding"), false),
        ("connected", "reachable", None, false),
        ("lost", "unreachable", Some("studio unreachable"), true),
        (
            "connecting",
            "connecting",
            Some("Connecting to studio"),
            true,
        ),
        ("refused", "unreachable", Some("studio unreachable"), true),
        ("connected", "reachable", None, false),
    ] {
        link(&world, state, reach);
        world.settle_until(state, |world| said(world).as_deref() == words);
        assert!(
            says(&world, "watch.heard").is_some(),
            "the screen stays while {state}"
        );
        assert_eq!(is_dimmed(&world, "module-tile"), dimmed, "{state}");
        let fill = strip_fill(&world, "module-tile");
        let quiet = *quiet.get_or_insert(fill);
        assert_eq!(fill.is_some() && fill != quiet, dimmed, "{state}");
        assert!(world.runtime_is_at_rest(), "{state}");
    }
}

#[test]
fn a_tile_whose_program_runs_at_the_home_shows_no_notice_of_an_outpost() {
    let mut world = watching();
    world.daemon.emit(programs(&[("feed", "stopped")]));
    link(&world, "lost", "unreachable");
    world.settle_until("the notice of the program shows", |world| {
        notice(world).as_deref() == Some("feed stopped")
    });
    assert_eq!(says(&world, "tile.module-tile.status"), None);
}

#[test]
fn link_notice_ignores_untagged_subjects_and_home_files_and_fires_for_tagged_outpost_folders() {
    let untagged = serde_json::json!({"machine": "studio-id", "path": "/api"});
    let mut world = in_a_tile_for(the_watch_module("tile"), &untagged);
    world.daemon.emit(programs(&[("feed", "started")]));
    link(&world, "lost", "unreachable");
    world.settle_until("the screen draws", |world| {
        says(world, "watch.heard").is_some()
    });
    assert_eq!(
        says(&world, "tile.module-tile.status"),
        None,
        "untagged path/machine must not trigger outpost link notice"
    );

    let home_file = serde_json::json!({
        "attn": "file",
        "machine": attn_testkit::HOME_MACHINE_ID,
        "path": "/data/a.csv"
    });
    let mut world = in_a_tile_for(the_watch_module("tile"), &home_file);
    world.daemon.emit(programs(&[("feed", "started")]));
    link(&world, "lost", "unreachable");
    world.settle_until("the screen draws", |world| {
        says(world, "watch.heard").is_some()
    });
    assert_eq!(
        says(&world, "tile.module-tile.status"),
        None,
        "home file carrying home_machine_id must not trigger outpost link notice"
    );

    let folder = serde_json::json!({"attn": "folder", "machine": "studio-id", "path": "/data"});
    let mut world = in_a_tile_for(the_watch_module("tile"), &folder);
    world.daemon.emit(programs(&[("feed", "started")]));
    link(&world, "lost", "unreachable");
    world.settle_until("outpost folder notice", |world| {
        says(world, "tile.module-tile.status").as_deref() == Some("studio unreachable")
    });

    let mixed = serde_json::json!({
        "left": {"attn": "file", "machine": attn_testkit::HOME_MACHINE_ID, "path": "/data/a.csv"},
        "right": {"attn": "file", "machine": "studio-id", "path": "/data/b.csv"},
    });
    let mut world = in_a_tile_for(the_watch_module("tile"), &mixed);
    world.daemon.emit(programs(&[("feed", "started")]));
    link(&world, "lost", "unreachable");
    world.settle_until("mixed subject draws", |world| {
        says(world, "watch.heard").is_some()
    });
    assert_eq!(
        says(&world, "tile.module-tile.status"),
        None,
        "a subject holding two machines runs at home and shows no outpost notice"
    );
}

fn every_program() -> (String, String, bool) {
    ("watch".to_owned(), String::new(), true)
}

fn notice(world: &World) -> Option<String> {
    says(world, NOTICE)
}

fn text_input(world: &World, key: &str) -> Option<Node> {
    let screen = world.screen();
    screen.find(Target::key(key))?;
    (screen.descendants(Target::key(key)).into_iter()).find(|node| node.role == "text-input")
}

const LONG: &str = r#"
local ui = require("@rune/ui")
return { render = function()
	local rows = {}
	for i = 1, 200 do
		table.insert(rows, ui.row({ key = "row" .. i, h = 28 }, { ui.text("Row " .. i) }))
	end
	return ui.col({ key = "rows", grow = 1, minH = 0, scrollY = true }, rows)
end }
"#;

#[test]
fn a_notice_that_comes_and_goes_above_a_scrolled_screen_leaves_it_where_it_was() {
    let mut world = in_a_tile_beside_an_agent(ModuleSourceEvent {
        files: BTreeMap::from([("watch.luau".to_owned(), LONG.to_owned())]),
        ..the_watch_module("tile")
    });
    let place = |world: &World| world.screen().bounds(Target::key("row20"));
    world.settle_until("the rows draw", |world| place(world).is_some());
    let unscrolled = place(&world);
    let [x, y, ..] = unscrolled.expect("row 20");
    world.gesture(|app| app.runtime.wheel(x + 8.0, y + 8.0, -300.0));
    world.settle();
    world.advance(Duration::from_secs(2));
    let scrolled = place(&world);
    assert_ne!(scrolled, unscrolled, "the wheel scrolls the rows");

    for state in ["changed", "started"] {
        world.daemon.emit(programs(&[("feed", state)]));
        world.settle_until(state, |world| {
            notice(world).is_some() == (state == "changed")
        });
        world.advance(Duration::from_secs(2));
    }
    assert_eq!(place(&world), scrolled);
}

#[test]
fn a_changed_program_s_notice_starts_every_program_on_its_press_and_shows_the_home_s_refusal() {
    let mut world = watching();
    world
        .daemon
        .emit(programs(&[("feed", "changed"), ("actions", "started")]));
    world.settle_until("the notice names the changed program", |world| {
        notice(world).as_deref() == Some("feed changed")
    });

    world.gesture(|app| app.click(Target::key(START)));
    world.settle();
    assert_eq!(
        starts(&world),
        [every_program()],
        "one start, naming no program"
    );
    world
        .daemon
        .emit(programs(&[("feed", "started"), ("actions", "started")]));
    world.settle_until("the notice goes once every program is started", |world| {
        notice(world).is_none()
    });

    starts_answering(
        &world,
        Some("the running version of watch declares no program"),
    );
    world
        .daemon
        .emit(programs(&[("feed", "crashed"), ("actions", "started")]));
    world.settle_until("the notice names the crashed program", |world| {
        notice(world).as_deref() == Some("feed crashed")
    });
    world.gesture(|app| app.click(Target::key(START)));
    world.settle_until("the notice shows the home's reason", |world| {
        notice(world).as_deref() == Some("the running version of watch declares no program")
    });
    assert_eq!(starts(&world).len(), 2);

    world
        .daemon
        .emit(programs(&[("feed", "stopped"), ("actions", "started")]));
    world.settle_until("a change of state replaces the reason", |world| {
        notice(world).as_deref() == Some("feed stopped")
    });
    world
        .daemon
        .emit(programs(&[("feed", "crashed"), ("actions", "started")]));
    world.settle_until(
        "the states the start was refused at, back again, do not bring the reason back",
        |world| notice(world).as_deref() == Some("feed crashed"),
    );
}

#[test]
fn r_starts_the_programs_from_the_screen_s_list_and_the_tile_but_not_from_its_field() {
    let mut world = watching();
    world.daemon.emit(programs(&[("feed", "changed")]));
    world.settle_until("the notice shows", |world| notice(world).is_some());
    press(&mut world, Action::TerminalFocusRight);
    world.settle();
    world.gesture(|app| app.click(Target::key("watch.agents/a1")));
    world.settle();
    let focused = world.screen().focused().and_then(|node| node.key);
    assert_eq!(
        focused,
        Some(attn_tile::part_key("module-tile", "watch.agents")),
        "the screen's list holds the keyboard"
    );

    world.gesture(|app| app.press("r"));
    world.settle();
    assert_eq!(
        starts(&world),
        [every_program()],
        "r on the list starts the programs"
    );
    assert_eq!(
        says(&world, "watch.heard").as_deref(),
        Some("heard 0"),
        "the screen's own r does not run while the notice shows"
    );

    world.gesture(|app| app.click(Target::key("watch.field")));
    world.gesture(|app| app.type_text("r"));
    world.settle();
    assert_eq!(
        text_input(&world, "watch.field").and_then(|field| field.value),
        Some("r".to_owned()),
        "r typed in the field goes into the field"
    );
    assert_eq!(starts(&world).len(), 1, "and starts nothing");

    world.daemon.emit(programs(&[("feed", "started")]));
    world.settle_until("the notice goes", |world| notice(world).is_none());
    world.gesture(|app| app.press("escape"));
    world.settle();
    world.gesture(|app| app.press("r"));
    world.settle();
    assert_eq!(
        says(&world, "watch.heard").as_deref(),
        Some("heard 1"),
        "the screen's own r runs once the notice is gone"
    );
    assert_eq!(starts(&world).len(), 1);

    world.gesture(|app| app.press("escape"));
    world.settle();
    assert!(world.screen().focused().is_none(), "Escape left the tile");
    world.daemon.emit(programs(&[("feed", "crashed")]));
    world.settle_until("the notice shows again", |world| notice(world).is_some());
    world.gesture(|app| app.press("r"));
    world.settle();
    assert_eq!(
        starts(&world).len(),
        2,
        "r on the tile holding attn's keyboard, nothing in it focused, starts them"
    );
}

const NOTE: &str = r#"
local ui = require("@rune/ui")
local heard = 0
return {
	render = function()
		return ui.keys({ key = "note.keys", keys = { { "j", "next" } }, onKey = function()
			heard += 1
		end }, { ui.col({ grow = 1, minH = 0 }, {
			ui.text(`heard {heard}`, { key = "note.heard" }),
			ui.surface({ from = "note" }),
		}) })
	end,
}
"#;

fn the_note_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "note".into(),
        title: "Note".into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("note.luau".to_owned(), NOTE.to_owned())]),
        screens: vec![ModuleScreen {
            name: "note".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("note.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn a_note_field() -> ModuleDataChangedEvent {
    ModuleDataChangedEvent {
        module: "note".into(),
        profile_id: ProfileID::new("work"),
        changes: vec![ModuleDataChange {
            path: vec!["note".into()],
            value: Some(serde_json::json!({"nodes": {
                "line": {"k": "field", "parent": "", "at": "a0", "p": {"placeholder": "Note"}},
            }})),
        }],
        ..ModuleDataChangedEvent::new()
    }
}

const LINE: &str = "module-tile/note.note/line";

#[test]
fn r_typed_in_a_surface_field_goes_into_the_field_and_escape_lets_go_of_it_in_the_tile() {
    let mut world = in_a_tile_beside_an_agent_with(the_note_module(), &[]);
    starts_answering(&world, None);
    world.daemon.emit(a_note_field());
    world
        .daemon
        .emit(programs_of("note", &[("feed", "changed")]));
    world.settle_until("the surface's field and the notice show", |world| {
        text_input(world, LINE).is_some() && notice(world).is_some()
    });

    world.gesture(|app| app.click(Target::key(LINE)));
    world.gesture(|app| app.type_text("xr"));
    world.settle();
    assert_eq!(
        text_input(&world, LINE).and_then(|field| field.value),
        Some("xr".to_owned()),
        "r typed in a surface's field goes into the field"
    );
    assert!(starts(&world).is_empty(), "and starts nothing");

    world.gesture(|app| app.press("escape"));
    world.settle();
    world.gesture(|app| app.press("j"));
    world.settle();
    assert_eq!(
        says(&world, "note.heard").as_deref(),
        Some("heard 1"),
        "Escape let go of the field, as a ui.field does, and the screen's keys around it have the keyboard"
    );
    assert_eq!(
        text_input(&world, LINE).and_then(|field| field.value),
        Some("xr".to_owned()),
        "the field keeps its text"
    );
    world.gesture(|app| app.press("r"));
    world.settle();
    assert_eq!(
        starts(&world),
        [("note".to_owned(), String::new(), true)],
        "outside the field, r starts the programs"
    );
}
