use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{
    ModuleProgramSetResultEvent, ModuleProgramsEvent, ModuleScreen, ModuleScreenProgram,
    ModuleSourceEvent,
};
use attn_testkit::{Daemon, Node, Target, World, message};

use super::browser::press;
use super::module_screens::{in_a_tile_beside_an_agent, says};
use super::queue::one_desktop;
use super::sidebar::session;

const WATCH: &str = r#"
local ui = require("@rune/ui")
local kept = require("@attn/kept")
local heard = 0
local agents = kept.list("attn.sessions", {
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
        profile_id: "work".into(),
        files: BTreeMap::from([("watch.luau".to_owned(), WATCH.to_owned())]),
        screens: vec![ModuleScreen {
            name: "watch".into(),
            place: place.into(),
            script: Some("watch.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn programs(states: &[(&str, &str)]) -> ModuleProgramsEvent {
    ModuleProgramsEvent {
        module: "watch".into(),
        profile_id: "work".into(),
        programs: (states.iter())
            .map(|(program, state)| ModuleScreenProgram {
                program: (*program).into(),
                state: (*state).into(),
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
        place: "title-bar".into(),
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
    world.gesture(|app| app.click(Target::key("a1")));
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
