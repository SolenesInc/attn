use std::collections::BTreeMap;

use attn_app::Action;
use attn_protocol::{
    ModuleDataChange, ModuleDataChangedEvent, ModuleProgramSetResultEvent, ModuleProgramsEvent,
    ModuleScreen, ModuleScreenProgram, ModuleSourceEvent, Profile,
    ProfileArrangementChangedMessage, TilePoint, TileRequestMessage,
};
use attn_testkit::tree::{below, pane, row};
use attn_testkit::{Target, World, message};
use base64::Engine as _;
use serde_json::{Value, json};

use super::module_screens::{in_a_tile_beside_an_agent_with, in_a_window_beside_an_agent, says};
use super::queue::one_desktop;
use super::sidebar::{chord, session};

const PRESSES: &str = r#"
local ui = require("@rune/ui")
local pressed = 0
return {
	render = function()
		return ui.col({}, {
			ui.button({ label = "Add", onPress = function() pressed += 1 end }),
			ui.text(`{pressed} presses`, { key = "presses.said" }),
		})
	end,
}
"#;

const BODY: &str = "module.module-tile.body";
const NOTICE: &str = "tile.module-tile.module.programs";

#[derive(Clone, Copy, Debug)]
enum DrawnBy {
    Script,
    Surface,
}

fn the_module(drawn_by: DrawnBy) -> ModuleSourceEvent {
    let screen = ModuleScreen {
        name: "board".into(),
        place: "tile".into(),
        ..ModuleScreen::default()
    };
    ModuleSourceEvent {
        module: "board".into(),
        title: "Board".into(),
        profile_id: "work".into(),
        files: BTreeMap::from([("presses.luau".to_owned(), PRESSES.to_owned())]),
        screens: vec![match drawn_by {
            DrawnBy::Script => ModuleScreen {
                script: Some("presses.luau".into()),
                ..screen
            },
            DrawnBy::Surface => ModuleScreen {
                surface: Some("board".into()),
                ..screen
            },
        }],
        ..ModuleSourceEvent::new()
    }
}

fn a_board() -> ModuleDataChangedEvent {
    let nodes = json!({
        "title": {"k": "text", "parent": "", "at": "a0", "p": {"text": "Write the changelog"}},
    });
    ModuleDataChangedEvent {
        module: "board".into(),
        profile_id: "work".into(),
        changes: vec![ModuleDataChange {
            path: vec!["board".into()],
            value: Some(json!({ "nodes": nodes })),
        }],
        ..ModuleDataChangedEvent::new()
    }
}

/// A module's screen in a tile beside an agent, under the notice of a crashed program.
fn crashed_beside_an_agent(drawn_by: DrawnBy, theme: &str) -> World {
    let mut world = in_a_tile_beside_an_agent_with(
        the_module(drawn_by),
        &[("surfaces_enabled", "true"), ("theme", theme)],
    );
    world.daemon.on("module_program_set", |_| {
        message(ModuleProgramSetResultEvent {
            success: true,
            ..ModuleProgramSetResultEvent::new()
        })
    });
    if let DrawnBy::Surface = drawn_by {
        world.daemon.emit(a_board());
    }
    world.daemon.emit(ModuleProgramsEvent {
        module: "board".into(),
        profile_id: "work".into(),
        programs: vec![ModuleScreenProgram {
            program: "feed".into(),
            state: "crashed".into(),
        }],
        ..ModuleProgramsEvent::new()
    });
    world.settle_until("the notice shows above the screen", |world| {
        world.screen().find(Target::key(NOTICE)).is_some()
    });
    world
}

fn ask(world: &mut World, id: &str, request: TileRequestMessage) -> Value {
    let answer = world.agent_asks(TileRequestMessage {
        request_id: id.into(),
        desktop_id: "d1".into(),
        tile_id: "module-tile".into(),
        ..request
    });
    answer.unwrap_or_else(|| panic!("the window never answered {id}"))
}

fn shot(world: &mut World) -> image::RgbaImage {
    let answer = ask(
        world,
        "shot",
        TileRequestMessage {
            action: "shot".into(),
            ..TileRequestMessage::new()
        },
    );
    let png = (base64::engine::general_purpose::STANDARD)
        .decode((answer["png"].as_str()).unwrap_or_else(|| panic!("no picture in {answer}")))
        .unwrap();
    image::load_from_memory(&png).unwrap().to_rgba8()
}

/// Where the element the window keys `key` sits, from the module tile's top left.
fn in_tile(world: &World, target: Target) -> [f32; 4] {
    let screen = world.screen();
    let [x, y, w, h] = screen.bounds(target).expect("the element shows");
    let [left, top, ..] = screen.bounds(Target::key(BODY)).unwrap();
    [x - left, y - top, w, h]
}

fn press_at(world: &mut World, id: &str, target: Target) {
    let [x, y, w, h] = in_tile(world, target);
    let answer = ask(
        world,
        id,
        TileRequestMessage {
            action: "press".into(),
            at: Some(TilePoint {
                x: f64::from(x + w / 2.0),
                y: f64::from(y + h / 2.0),
            }),
            ..TileRequestMessage::new()
        },
    );
    assert_eq!(answer["success"], true, "{answer}");
}

fn assert_shot_is_opaque_and_holds_the_notice(drawn_by: DrawnBy) {
    for (theme, dark) in [("dark", true), ("light", false)] {
        let mut world = crashed_beside_an_agent(drawn_by, theme);
        let [_, _, width, height] = in_tile(&world, Target::key(BODY));
        let [_, notice_top, _, notice_height] = in_tile(&world, Target::key(NOTICE));
        let picture = shot(&mut world);
        let case = format!("{drawn_by:?}, {theme}");

        assert_eq!(
            picture.dimensions(),
            (width.round() as u32, height.round() as u32),
            "{case}: the picture is the whole tile body"
        );
        assert!(
            picture.pixels().all(|p| p.0[3] == 255),
            "{case}: the picture lets what is behind it through"
        );
        let ground = picture.get_pixel(1, picture.height() - 2).0;
        let brightness: u32 = ground[..3].iter().map(|c| u32::from(*c)).sum();
        assert_eq!(brightness < 384, dark, "{case}: the ground is {ground:?}");
        let notice_rows = notice_top as u32..(notice_top + notice_height) as u32;
        assert!(
            notice_rows
                .into_iter()
                .any(|y| (0..picture.width()).any(|x| {
                    let [r, g, b, _] = picture.get_pixel(x, y).0.map(i32::from);
                    r - b >= 90 && g - b < 40
                })),
            "{case}: the picture holds no red of the crashed notice"
        );
    }
}

#[test]
fn a_shot_of_a_script_screen_is_opaque_in_both_themes_and_holds_the_notice_above_it() {
    assert_shot_is_opaque_and_holds_the_notice(DrawnBy::Script);
}

#[test]
fn a_shot_of_a_surface_screen_is_opaque_in_both_themes_and_holds_the_notice_above_it() {
    assert_shot_is_opaque_and_holds_the_notice(DrawnBy::Surface);
}

#[test]
fn a_point_of_the_picture_presses_what_it_shows_there_under_the_notice() {
    let mut world = crashed_beside_an_agent(DrawnBy::Script, "dark");

    press_at(&mut world, "add", Target::role("button").name("Add"));
    assert_eq!(says(&world, "presses.said").as_deref(), Some("1 presses"));

    press_at(&mut world, "start", Target::key(format!("{NOTICE}.start")));
    assert_eq!(world.daemon.sent_of("module_program_set").len(), 1);
}

/// A window that fits one tile.
pub(super) const ONE_TILE: (f32, f32) = (900.0, 800.0);

const FAR: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local pressed = 0
local typed = "no key"
attn.focus("far.note")
return {
	render = function()
		local size = attn.size()
		return ui.keys({ key = "far.keys", keys = { { "Down", "next" } }, onKey = function(e)
			typed = e.name
			attn.focus("far.note")
		end }, { ui.col({ grow = 1, minH = 0 }, {
			ui.text(`{size.w} by {size.h}`),
			ui.button({ label = "Add", onPress = function()
				pressed += 1
				attn.focus("far.note")
			end }),
			ui.text(`{pressed} presses, {typed}`, { key = "far.said" }),
			ui.field({ key = "far.note", label = "Note" }),
		}) })
	end,
}
"#;

/// One button as large as its tile, which holds a picture the home has not sent yet.
const WAITS: &str = r#"
local ui = require("@rune/ui")
local pressed = 0
return {
	render = function()
		return ui.col({ key = "waits.all", grow = 1, minH = 0, role = "button", label = "All of it", onPress = function() pressed += 1 end }, {
			ui.text(`{pressed} presses`, { key = "waits.said" }),
			ui.field({ key = "waits.note", label = "Note" }),
			ui.image({ src = "late.png", w = 40, h = 30, alt = "Late" }),
		})
	end,
}
"#;

fn drawn_with(script: &str, size: (f32, f32)) -> World {
    let mut module = the_module(DrawnBy::Script);
    module.files = BTreeMap::from([("presses.luau".to_owned(), script.to_owned())]);
    let openers = json!({"csv": {"opener": "board/board", "default": "board/board",
        "options": ["board/board"]}});
    in_a_window_beside_an_agent(
        module,
        &[
            ("surfaces_enabled", "true"),
            ("tile_calls_enabled", "true"),
            ("file_openers.effective", &openers.to_string()),
        ],
        size,
    )
}

fn a_surface_with(size: (f32, f32)) -> World {
    let mut world = in_a_window_beside_an_agent(
        the_module(DrawnBy::Surface),
        &[("surfaces_enabled", "true")],
        size,
    );
    world.daemon.emit(a_board());
    world.settle();
    world
}

/// The agent's terminal above the module's tile in a stack that folds the tile it is not on.
fn folded() -> Value {
    let mut stack = below(pane("p0"), the_tile());
    stack["children"][0]["accordion"] = true.into();
    stack
}

fn the_tile() -> Value {
    json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
        "tile_params": r#"{"module":"board","screen":"board"}"#})
}

pub(super) fn arrange(world: &mut World, tree: &Value, active: &str) {
    let mut desktop = (one_desktop(vec![session("a1", "working")]).desktops)
        .and_then(|mut d| d.pop())
        .expect("one desktop");
    desktop.tree_json = tree.to_string();
    desktop.active_pane_id = active.into();
    desktop.revision += 1;
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: desktop.id.clone(),
            ..Profile::default()
        },
        desktops: vec![desktop],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

/// The person goes to the module's tile.
fn go_to_it(world: &mut World, tree: &Value) {
    arrange(world, tree, "module-tile");
    assert!(world.screen().find(Target::key(BODY)).is_some());
}

/// Runs `act`, an agent's work in a tile out of view, and holds that the person met none of it:
/// the window shows the same, and the focus never left where it was.
pub(super) fn unnoticed<T>(world: &mut World, act: impl FnOnce(&mut World) -> T) -> T {
    let shows = |world: &World| world.screen().to_string();
    let before = shows(world);
    let focus = world.screen().focused().and_then(|node| node.key);
    assert!(focus.is_some(), "the person's keyboard is somewhere");
    world.trail_focus();
    let done = act(world);
    assert_eq!(shows(world), before);
    let trail = world.focus_trail();
    assert!(trail.iter().all(|at| *at == focus), "{focus:?}: {trail:?}");
    done
}

fn press_keys(world: &mut World, id: &str, keys: &[&str]) {
    let answer = ask(
        world,
        id,
        TileRequestMessage {
            action: "press".into(),
            keys: Some(keys.iter().map(|&key| key.to_owned()).collect()),
            ..TileRequestMessage::new()
        },
    );
    assert_eq!(answer["success"], true, "{answer}");
    assert_eq!(answer["missed"], json!([]), "{answer}");
}

fn side_by_side() -> Value {
    row([pane("p0"), the_tile()])
}

/// Holds that a shot of the module's tile, which the person does not see, is the picture they get
/// once they `go` to it, and that attn stops drawing the tile once it has answered.
fn assert_pictured_as_it_is_there(mut world: World, go: impl FnOnce(&mut World)) {
    world.gesture(|app| app.press("tab"));
    assert!(world.screen().find(Target::key(BODY)).is_none());

    let unseen = unnoticed(&mut world, shot);
    assert!(world.runtime().element(BODY).is_none(), "still there");
    let views = world.runtime().stats.commits;
    world.advance(std::time::Duration::from_secs(60));
    assert_eq!(
        world.runtime().stats.commits,
        views,
        "nothing is drawn once it is answered"
    );
    assert!(world.runtime_is_at_rest());

    go(&mut world);
    let there = shot(&mut world);
    assert_eq!(unseen.dimensions(), there.dimensions());
    assert!(unseen == there, "the picture differs from the tile in view");
}

#[test]
fn a_tile_beyond_the_windows_edge_is_pictured_as_it_is_once_they_go_there() {
    assert_pictured_as_it_is_there(drawn_with(FAR, ONE_TILE), |world| {
        go_to_it(world, &side_by_side());
    });
}

#[test]
fn a_surface_beyond_the_windows_edge_is_pictured_as_it_is_once_they_go_there() {
    assert_pictured_as_it_is_there(a_surface_with(ONE_TILE), |world| {
        go_to_it(world, &side_by_side());
    });
}

#[test]
fn a_folded_tile_is_pictured_as_it_is_once_they_go_there() {
    let mut world = drawn_with(FAR, (1600.0, 1000.0));
    arrange(&mut world, &folded(), "p0");
    assert_pictured_as_it_is_there(world, |world| go_to_it(world, &folded()));
}

fn toggle_maximize(world: &mut World) {
    world.gesture(|app| app.key(chord(Action::TerminalToggleMaximize)));
}

#[test]
fn a_tile_behind_a_maximized_one_is_pictured_as_it_is_once_they_go_there() {
    let mut world = drawn_with(FAR, (1600.0, 1000.0));
    toggle_maximize(&mut world);
    assert_pictured_as_it_is_there(world, |world| {
        toggle_maximize(world);
        go_to_it(world, &side_by_side());
    });
}

#[test]
fn a_press_beyond_the_windows_edge_runs_the_handler_and_takes_no_keyboard() {
    let add = {
        let mut there = drawn_with(FAR, ONE_TILE);
        go_to_it(&mut there, &side_by_side());
        let [x, y, w, h] = in_tile(&there, Target::role("button").name("Add"));
        TilePoint {
            x: f64::from(x + w / 2.0),
            y: f64::from(y + h / 2.0),
        }
    };
    let quiet_at_first = FAR.replace("attn.focus(\"far.note\")\nreturn", "return");
    let mut world = drawn_with(&quiet_at_first, ONE_TILE);
    world.gesture(|app| app.press("tab"));

    unnoticed(&mut world, |world| {
        let answer = ask(
            world,
            "add",
            TileRequestMessage {
                action: "press".into(),
                at: Some(add),
                ..TileRequestMessage::new()
            },
        );
        assert_eq!(answer["success"], true, "{answer}");
        press_keys(world, "down", &["Down"]);
        let answer = ask(
            world,
            "nothing",
            TileRequestMessage {
                action: "press".into(),
                at: Some(TilePoint { x: 600.0, y: 700.0 }),
                ..TileRequestMessage::new()
            },
        );
        assert_eq!(answer["success"], true, "{answer}");
    });

    let focus = |world: &World| world.screen().focused().and_then(|node| node.key);
    let before = focus(&world);
    arrange(&mut world, &below(pane("p0"), the_tile()), "p0");
    assert_eq!(says(&world, "far.said").as_deref(), Some("1 presses, Down"));
    assert_eq!(focus(&world), before, "the press left the keyboard alone");
}

#[test]
fn keys_pressed_behind_a_maximized_tile_reach_the_screen() {
    let mut world = drawn_with(FAR, (1600.0, 1000.0));
    toggle_maximize(&mut world);
    world.gesture(|app| app.press("tab"));
    assert!(world.screen().find(Target::key(BODY)).is_none());

    unnoticed(&mut world, |world| press_keys(world, "down", &["Down"]));
    toggle_maximize(&mut world);
    go_to_it(&mut world, &side_by_side());
    assert_eq!(says(&world, "far.said").as_deref(), Some("0 presses, Down"));
}

fn in_its_own_window() -> Value {
    let mut tile = the_tile();
    tile["window"] = json!({"x": 60.0, "y": 60.0, "width": 900.0, "height": 700.0});
    tile
}

#[test]
fn a_tile_in_its_own_window_is_pictured_and_pressed_while_nobody_is_there() {
    let mut world = drawn_with(FAR, ONE_TILE);
    arrange(&mut world, &row([pane("p0"), in_its_own_window()]), "p0");
    let window = world.tile_windows()[0].key.clone();

    let picture = shot(&mut world);
    assert!(picture.pixels().all(|pixel| pixel.0[3] == 255));
    let screen = world.tile_screen(&window);
    let [x, y, w, h] = screen
        .bounds(Target::role("button").name("Add"))
        .expect("the window shows the button");
    let [left, top, ..] = screen.bounds(Target::key(BODY)).unwrap();
    let answer = ask(
        &mut world,
        "add",
        TileRequestMessage {
            action: "press".into(),
            at: Some(TilePoint {
                x: f64::from(x - left + w / 2.0),
                y: f64::from(y - top + h / 2.0),
            }),
            ..TileRequestMessage::new()
        },
    );
    assert_eq!(answer["success"], true, "{answer}");
    press_keys(&mut world, "down", &["Down"]);
    world.settle();
    let said = (world.tile_screen(&window)).find(Target::key("far.said"));
    assert_eq!(
        said.and_then(|node| node.value.or(node.name)).as_deref(),
        Some("1 presses, Down")
    );
}

#[test]
fn a_press_out_of_view_is_answered_once_whenever_the_person_covers_the_desktop() {
    let mut went = Vec::new();
    for frames in 0.. {
        let mut world = drawn_with(FAR, ONE_TILE);
        world.daemon.emit(TileRequestMessage {
            action: "press".into(),
            request_id: "add".into(),
            desktop_id: "d1".into(),
            tile_id: "module-tile".into(),
            at: Some(TilePoint { x: 100.0, y: 100.0 }),
            ..TileRequestMessage::new()
        });
        for _ in 0..frames {
            world.next_frame();
        }
        if !world.daemon.sent_of("tile_result").is_empty() {
            break;
        }
        world.gesture(|app| app.key(chord(Action::UiOpenSettings)));
        let settings = Target::key("settings.nav.general");
        assert!(world.screen().find(settings).is_some(), "{frames} frames");
        let answers = world.daemon.sent_of("tile_result");
        assert_eq!(answers.len(), 1, "{frames} frames: {answers:?}");
        let pressed = answers[0]["success"] == true;
        assert_eq!(answers[0]["refused"] == "covered", !pressed, "{answers:?}");
        went.push(pressed);
    }
    assert!(went.contains(&true) && went.contains(&false), "{went:?}");
}

#[test]
fn a_shot_still_waiting_when_its_tile_moves_to_its_own_window_is_refused() {
    let mut world = drawn_with(WAITS, ONE_TILE);
    world.daemon.on("file_open", |_| Vec::<Value>::new());
    let waiting = world.agent_asks(TileRequestMessage {
        action: "shot".into(),
        request_id: "late".into(),
        desktop_id: "d1".into(),
        tile_id: "module-tile".into(),
        ..TileRequestMessage::new()
    });
    assert_eq!(waiting, None);

    arrange(&mut world, &row([pane("p0"), in_its_own_window()]), "p0");
    let answers = world.daemon.sent_of("tile_result");
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert_eq!(answers[0]["refused"], "not_shown");
}

#[test]
fn a_tile_drawn_for_an_agent_shows_nothing_and_takes_no_click_drop_or_tab_of_the_persons() {
    let mut world = drawn_with(WAITS, (1600.0, 1000.0));
    world.daemon.on("file_open", |_| Vec::<Value>::new());
    let mut islands = rune::prefs::Prefs::memory();
    (islands.set("attn.workspace.tileLook", &"islands".to_owned())).unwrap();
    attn_app::use_prefs(islands);
    arrange(&mut world, &folded(), "p0");
    let screen = world.screen();
    let [x, y, w, h] = screen.bounds(Target::key("tile.p0")).unwrap();
    let [_, header, ..] = screen.bounds(Target::key("tile.module-tile")).unwrap();
    assert!(header - (y + h) > 1.0, "a gap shows between the tiles");
    let gap = (x + w / 2.0, (y + h + header) / 2.0);
    let window = |world: &mut World| {
        let drawn = world.pixels_when("window", |_| true);
        drawn.to_rgba().expect("the window draws")
    };
    let before = window(&mut world);

    world.daemon.emit(TileRequestMessage {
        action: "shot".into(),
        request_id: "late".into(),
        desktop_id: "d1".into(),
        tile_id: "module-tile".into(),
        ..TileRequestMessage::new()
    });
    world.settle();
    assert!(
        !world.daemon.sent_of("file_open").is_empty(),
        "the screen draws"
    );
    assert!(world.daemon.sent_of("tile_result").is_empty());
    assert!(window(&mut world) == before, "the person's window changed");
    assert!(world.screen().find(Target::key("waits.said")).is_none());

    world.trail_focus();
    for _ in 0..40 {
        world.gesture(|app| app.press("tab"));
    }
    let trail = world.focus_trail();
    let stops: std::collections::BTreeSet<_> = trail.iter().flatten().collect();
    assert!(stops.len() > 1, "Tab moves the focus: {stops:?}");
    assert!(stops.iter().all(|at| !at.contains("waits.")), "{stops:?}");

    let csv = || vec![std::path::PathBuf::from("/tmp/cities.csv")];
    let lit = |world: &World| world.runtime().element("module.module-tile.drop").is_some();
    world.gesture(|app| app.runtime.drag_files(csv(), Some(gap)));
    assert!(!lit(&world));
    world.gesture(|app| app.runtime.drag_files_leave());
    world.gesture(|app| app.click_at(gap));

    world.advance(std::time::Duration::from_secs(5));
    let answer = world.daemon.sent_of("tile_result").remove(0);
    assert!(answer["png"].is_string(), "{answer}");
    go_to_it(&mut world, &folded());
    assert_eq!(says(&world, "waits.said").as_deref(), Some("0 presses"));
    world.gesture(|app| app.runtime.drag_files(csv(), Some(gap)));
    assert!(
        lit(&world),
        "the tile takes the file once the person is there"
    );
}
