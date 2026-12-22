use attn_protocol::{ViewTilePoint, ViewTileRequestMessage};
use attn_testkit::tree::{pane, row, tile};
use attn_testkit::{Daemon, Target, World};
use base64::Engine as _;
use serde_json::Value;

use super::queue::one_desktop;
use super::sidebar::session;

/// An agent's terminal beside a Machines tile, which attn draws itself.
fn a_terminal_beside_the_machines() -> World {
    let mut message = one_desktop(vec![session("a1", "working")]);
    let desktop = (message.desktops.as_mut().and_then(|d| d.first_mut())).expect("one desktop");
    desktop.tree_json = row([pane("p0"), tile("m1", "machines")]).to_string();
    desktop.active_pane_id = "p0".into();
    let mut world = World::start_sized(Daemon::scripted().state(message), (1600.0, 1000.0));
    world.settle();
    world.open_desktop();
    world
}

fn ask(world: &mut World, tile: &str, request: ViewTileRequestMessage) -> Value {
    let id = format!("ask-{}", world.daemon.sent_of("view_tile_result").len());
    world.daemon.emit(ViewTileRequestMessage {
        request_id: id.clone(),
        desktop_id: "d1".into(),
        tile_id: tile.into(),
        ..request
    });
    world.settle();
    world.present();
    (world.daemon.sent_of("view_tile_result").into_iter())
        .find(|r| r["request_id"] == id.as_str())
        .unwrap_or_else(|| panic!("the window never answered about {tile}"))
}

#[test]
fn a_shot_of_a_terminal_and_of_a_tile_attn_draws_is_the_whole_tile() {
    let mut world = a_terminal_beside_the_machines();
    for tile in ["p0", "m1"] {
        let answer = ask(
            &mut world,
            tile,
            ViewTileRequestMessage {
                action: "shot".into(),
                ..ViewTileRequestMessage::new()
            },
        );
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
    let on_close = ViewTilePoint {
        x: f64::from(x - left + w / 2.0),
        y: f64::from(y - top + h / 2.0),
    };
    for request in [
        ViewTileRequestMessage {
            at: Some(on_close),
            ..ViewTileRequestMessage::new()
        },
        ViewTileRequestMessage {
            keys: Some(vec!["Enter".into()]),
            ..ViewTileRequestMessage::new()
        },
    ] {
        let answer = ask(
            &mut world,
            "m1",
            ViewTileRequestMessage {
                action: "press".into(),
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
fn a_tile_under_a_dialog_is_refused_as_not_shown() {
    let mut world = a_terminal_beside_the_machines();
    world
        .automate("run", serde_json::json!({"name": "ui.commandPalette"}))
        .unwrap();
    assert!(
        world
            .screen()
            .bounds(Target::key("palette.field"))
            .is_some()
    );
    let answer = ask(
        &mut world,
        "p0",
        ViewTileRequestMessage {
            action: "shot".into(),
            ..ViewTileRequestMessage::new()
        },
    );
    assert_eq!(answer["refused"], "not_shown", "{answer}");
}

#[test]
fn a_tile_out_of_view_is_refused_as_not_shown() {
    let mut world = a_terminal_beside_the_machines();
    let answer = ask(
        &mut world,
        "elsewhere",
        ViewTileRequestMessage {
            action: "shot".into(),
            ..ViewTileRequestMessage::new()
        },
    );
    assert_eq!(answer["refused"], "not_shown", "{answer}");
}
