use attn_protocol::{MachineReading, MachinesReadResultMessage, TilePoint, TileRequestMessage};
use attn_testkit::tree::{pane, row, tile};
use attn_testkit::{Daemon, Target, World, message};
use base64::Engine as _;
use serde_json::Value;

use super::queue::one_desktop;
use super::sidebar::session;

/// An agent's terminal beside a Machines tile, which attn draws itself.
fn a_terminal_beside_the_machines() -> World {
    a_terminal_beside_the_machines_in((1600.0, 1000.0), "p0")
}

fn a_terminal_beside_the_machines_in(size: (f32, f32), active: &str) -> World {
    let mut home = one_desktop(vec![session("a1", "working")]);
    let desktop = (home.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    desktop.tree_json = row([pane("p0"), tile("m1", "machines")]).to_string();
    desktop.active_pane_id = active.into();
    let daemon = Daemon::scripted().state(home);
    daemon.on("machines_read", |_| {
        message(MachinesReadResultMessage {
            success: true,
            machines: vec![MachineReading {
                id: "home-id".into(),
                name: "home".into(),
                reach: attn_protocol::MachineReach::Here,
                health: attn_protocol::MachineHealth::Ok,
                ..MachineReading::default()
            }],
            ..MachinesReadResultMessage::new()
        })
    });
    let mut world = World::start_sized(daemon, size);
    world.settle();
    world.open_desktop();
    world
}

fn ask(world: &mut World, tile: &str, request: TileRequestMessage) -> Value {
    let desktop_id = if request.desktop_id.is_empty() {
        "d1".into()
    } else {
        request.desktop_id.clone()
    };
    let id = format!("ask-{}", world.daemon.sent_of("tile_result").len());
    let answer = world.agent_asks(TileRequestMessage {
        request_id: id.clone(),
        desktop_id,
        tile_id: tile.into(),
        ..request
    });
    answer.unwrap_or_else(|| panic!("the window never answered about {tile}"))
}

#[test]
fn a_shot_of_a_terminal_and_of_a_tile_attn_draws_is_the_whole_tile() {
    let mut world = a_terminal_beside_the_machines();
    for tile in ["p0", "m1"] {
        world.agent_asks(TileRequestMessage {
            action: attn_protocol::TileAction::Shot,
            request_id: tile.into(),
            desktop_id: "d1".into(),
            tile_id: tile.into(),
            ..TileRequestMessage::new()
        });
        world.present();
        let answer = (world.daemon.sent_of("tile_result").into_iter())
            .find(|r| r["request_id"] == tile)
            .unwrap_or_else(|| panic!("the window never answered about {tile}"));
        let png = (base64::engine::general_purpose::STANDARD)
            .decode((answer["png"].as_str()).unwrap_or_else(|| panic!("{tile}: {answer}")))
            .unwrap();
        let picture = image::load_from_memory(&png).unwrap().to_rgba8();
        let [_, _, width, height] = (world.screen())
            .bounds(Target::key(format!("tile.{tile}")))
            .expect("the tile shows");
        assert_eq!(
            picture.dimensions(),
            (width.round() as u32, height.round() as u32),
            "{tile}"
        );
        let middle = picture.get_pixel(picture.width() / 2, picture.height() / 2);
        assert_eq!(
            middle.0[3], 255,
            "{tile}: the picture lets what is behind it through"
        );
    }
}

#[test]
fn a_press_in_a_tile_attn_draws_is_refused_and_presses_nothing() {
    let mut world = a_terminal_beside_the_machines();
    let screen = world.screen();
    let [left, top, ..] = screen.bounds(Target::key("tile.m1")).unwrap();
    let [x, y, w, h] = screen
        .bounds(Target::key("tile.m1.close"))
        .expect("the header's close button");
    let on_close = TilePoint {
        x: f64::from(x - left + w / 2.0),
        y: f64::from(y - top + h / 2.0),
    };
    for request in [
        TileRequestMessage {
            at: Some(on_close),
            ..TileRequestMessage::new()
        },
        TileRequestMessage {
            keys: Some(vec!["Enter".into()]),
            ..TileRequestMessage::new()
        },
    ] {
        let answer = ask(
            &mut world,
            "m1",
            TileRequestMessage {
                action: attn_protocol::TileAction::Press,
                ..request
            },
        );
        assert_ne!(answer["success"], true, "{answer}");
        assert!(
            (answer["error"].as_str()).is_some_and(|why| why.contains("the user's own")),
            "{answer}"
        );
    }
    assert!(world.daemon.sent_of("desktop_remove_leaf").is_empty());
}

#[test]
fn a_tile_attn_draws_that_is_out_of_view_is_pictured_whole() {
    let mut world = a_terminal_beside_the_machines_in((900.0, 800.0), "p0");
    assert!(world.screen().find(Target::key("tile.m1")).is_none());
    let picture = shot(&mut world, "d1", "m1");
    let png = (base64::engine::general_purpose::STANDARD)
        .decode((picture["png"].as_str()).unwrap_or_else(|| panic!("{picture}")))
        .unwrap();
    let picture = image::load_from_memory(&png).unwrap().to_rgba8();

    let there = a_terminal_beside_the_machines_in((900.0, 800.0), "m1");
    let [_, _, width, height] = (there.screen()).bounds(Target::key("tile.m1")).unwrap();
    assert_eq!(
        picture.dimensions(),
        (width.round() as u32, height.round() as u32)
    );
    assert!(picture.pixels().all(|pixel| pixel.0[3] == 255));
    assert!(
        picture.pixels().any(|pixel| pixel.0[0] > 100),
        "the tile's words are not in the picture"
    );
}

fn shot(world: &mut World, desktop: &str, tile: &str) -> Value {
    ask(
        world,
        tile,
        TileRequestMessage {
            action: attn_protocol::TileAction::Shot,
            desktop_id: desktop.into(),
            ..TileRequestMessage::new()
        },
    )
}

#[test]
fn a_tile_that_cannot_be_drawn_is_refused_with_the_reason() {
    let mut world = a_terminal_beside_the_machines();
    assert_eq!(shot(&mut world, "d2", "m1")["refused"], "other_desktop");
    assert_eq!(shot(&mut world, "d1", "gone")["refused"], "not_shown");

    world.cover(true);
    assert_eq!(shot(&mut world, "d1", "m1")["refused"], "window_hidden");
    assert_eq!(shot(&mut world, "d2", "m1")["refused"], "other_desktop");
    world.cover(false);

    world
        .automate("run", serde_json::json!({"name": "ui.commandPalette"}))
        .unwrap();
    assert_eq!(shot(&mut world, "d1", "p0")["refused"], "covered");
}

#[test]
fn a_tile_out_of_view_that_cannot_be_drawn_is_refused_with_the_reason() {
    let mut narrow = a_terminal_beside_the_machines_in((900.0, 800.0), "m1");
    assert_eq!(shot(&mut narrow, "d1", "p0")["refused"], "terminal");
    narrow
        .automate("run", serde_json::json!({"name": "ui.openSettings"}))
        .unwrap();
    assert_eq!(shot(&mut narrow, "d1", "p0")["refused"], "covered");

    narrow.gesture(|app| app.press("escape"));
    assert_eq!(shot(&mut narrow, "d1", "p0")["refused"], "terminal");
    narrow.gesture(|app| app.click(attn_testkit::Target::key("sidebar.home")));
    assert_eq!(shot(&mut narrow, "d1", "p0")["refused"], "covered");
    assert_eq!(shot(&mut narrow, "d2", "m1")["refused"], "other_desktop");
}
