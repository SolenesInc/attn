use std::collections::BTreeMap;

use attn_protocol::{
    ModuleDataChange, ModuleDataChangedEvent, ModuleProgramSetResultEvent, ModuleProgramsEvent,
    ModuleScreen, ModuleScreenProgram, ModuleSourceEvent, ViewTilePoint, ViewTileRequestMessage,
};
use attn_testkit::{Target, World, message};
use base64::Engine as _;
use serde_json::{Value, json};

use super::module_screens::{in_a_tile_beside_an_agent_with, says};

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

fn ask(world: &mut World, id: &str, request: ViewTileRequestMessage) -> Value {
    world.daemon.emit(ViewTileRequestMessage {
        request_id: id.into(),
        desktop_id: "d1".into(),
        tile_id: "module-tile".into(),
        ..request
    });
    world.settle();
    world.settle();
    (world.daemon.sent_of("view_tile_result").into_iter())
        .find(|r| r["request_id"] == id)
        .unwrap_or_else(|| panic!("the window never answered {id}"))
}

fn shot(world: &mut World) -> image::RgbaImage {
    let answer = ask(
        world,
        "shot",
        ViewTileRequestMessage {
            action: "shot".into(),
            ..ViewTileRequestMessage::new()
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
        ViewTileRequestMessage {
            action: "press".into(),
            at: Some(ViewTilePoint {
                x: f64::from(x + w / 2.0),
                y: f64::from(y + h / 2.0),
            }),
            ..ViewTileRequestMessage::new()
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
