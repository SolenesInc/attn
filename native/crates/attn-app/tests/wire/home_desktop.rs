use attn_app::{Action, Binding, Keymap};
use attn_protocol::{Desktop, InitialStateMessage, Profile, ProfileID};
use attn_testkit::tree::{below, pane, row, tile};
use attn_testkit::{Request, Target, World, key_event};
use rune::{Key, KeyEvent, Mods};
use serde_json::{Value, json};
use std::time::Duration;

pub(super) const HOME: &str = "work/home";

const ATTN: &str = "tile-module-about-attn";
const SESSIONS: &str = "tile-module-sessions-home";
const PULL_REQUESTS: &str = "tile-module-pull-requests-pull-requests";

fn screen(tile_id: &str, module: &str, screen: &str) -> Value {
    let mut tile = tile(tile_id, "module");
    tile["tile_params"] = json!({ "module": module, "screen": screen })
        .to_string()
        .into();
    tile
}

fn desktops() -> Vec<Desktop> {
    vec![
        Desktop {
            id: HOME.into(),
            profile_id: ProfileID::new("work"),
            kind: attn_protocol::DesktopKind::Home,
            order_key: "a".into(),
            tree_json: row([
                below(
                    screen(ATTN, "about", "attn"),
                    screen(SESSIONS, "sessions", "home"),
                ),
                screen(PULL_REQUESTS, "pull-requests", "pull-requests"),
            ])
            .to_string(),
            active_pane_id: ATTN.into(),
            revision: 1,
            ..Desktop::default()
        },
        Desktop {
            id: "one".into(),
            profile_id: ProfileID::new("work"),
            kind: attn_protocol::DesktopKind::Desktop,
            shortcut_slot: Some(1),
            order_key: "b".into(),
            tree_json: row([pane("a"), pane("b")]).to_string(),
            active_pane_id: "a".into(),
            revision: 1,
            ..Desktop::default()
        },
    ]
}

pub(super) fn start(current: &str, queue: bool) -> World {
    start_with_desktops(current, queue, desktops())
}

fn start_with_desktops(current: &str, queue: bool, desktops: Vec<Desktop>) -> World {
    let daemon = super::palette::daemon(
        InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: current.into(),
                ..Profile::default()
            }]),
            desktops: Some(desktops),
            settings: Some(
                [
                    ("modules_enabled".to_owned(), "true".to_owned()),
                    ("queue_mode_enabled".to_owned(), queue.to_string()),
                ]
                .into_iter()
                .collect(),
            ),
            ..InitialStateMessage::new()
        },
        vec![],
    );
    let mut world = World::start_sized(daemon, (1600.0, 900.0));
    world
        .daemon
        .emit(super::module_kept_data::every_module(vec![
            super::module_about::about_module(),
            super::module_sessions_home::the_home_screen(),
            super::module_pull_requests::pull_requests_module(),
        ]));
    world.settle();
    world.daemon.on("desktop_reset_home", |r: &Request| {
        json!({
            "event": "profile_action_result",
            "request_id": r["request_id"],
            "action": "desktop_reset_home",
            "success": true,
        })
    });
    world
}

fn press(world: &mut World, action: &Action) {
    let ev = match Keymap::from_setting(None, attn_testkit::platform()).binding(action) {
        Some(Binding::Chord(chord)) => key_event(&chord),
        other => panic!("{action:?} has no single chord: {other:?}"),
    };
    world.gesture(|app| app.key(ev));
    world.settle();
}

fn has(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

#[test]
fn the_app_opens_on_home_and_lists_it_with_the_desktops_in_place_of_the_desktop_sidebars_home_row()
{
    for queue in [false, true] {
        let world = start(HOME, queue);
        for tile in [ATTN, SESSIONS, PULL_REQUESTS] {
            assert!(
                has(&world, &format!("tile.{tile}")),
                "queue={queue}: Home's {tile} is not drawn"
            );
        }
        assert_eq!(
            has(&world, "sidebar.home"),
            queue,
            "queue={queue}: only the queue sidebar, which lists no desktops, keeps its Home row"
        );
    }
    let world = start(HOME, false);
    let line = world
        .screen()
        .get(Target::key(format!("sidebar.desktop.{HOME}")));
    assert_eq!(line.name.as_deref(), Some("Open Home"));
    assert!(!has(&world, &format!("sidebar.desktop.{HOME}.close")));
    assert!(!has(&world, &format!("sidebar.desktop.{HOME}.rename")));
}

#[test]
fn the_palette_puts_home_back_to_its_default_and_offers_no_close_on_home() {
    let mut world = start(HOME, false);
    press(&mut world, &Action::UiCommandPalette);
    world.gesture(|app| app.type_text("desktop"));
    world.settle();
    assert!(
        has(&world, "palette.row.command:put-home-back")
            && !has(&world, "palette.row.command:close-desktop"),
        "the palette offers {:?} on Home",
        super::palette::titles(&world)
    );
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Escape,
            mods: Mods::default(),
        })
    });
    press(&mut world, &Action::UiCommandPalette);
    world.gesture(|app| app.type_text("Put Home back"));
    world.gesture(|app| {
        app.key(KeyEvent {
            key: Key::Enter,
            mods: Mods::default(),
        })
    });
    world.settle();
    let sent: Vec<Value> = world
        .daemon
        .sent_of("desktop_reset_home")
        .into_iter()
        .map(|r| r["profile_id"].clone())
        .collect();
    assert_eq!(sent, vec![json!("work")]);
}

#[test]
fn home_draws_nothing_while_nothing_changes() {
    let mut world = start(HOME, false);
    world.advance(Duration::from_secs(5));
    let (commits, paints) = (world.runtime().stats.commits, world.runtime().paint_count());
    for _ in 0..60 {
        world.advance(Duration::from_secs(1));
    }
    assert_eq!(
        (world.runtime().stats.commits, world.runtime().paint_count()),
        (commits, paints),
        "Home drew frames in a minute with nothing changing"
    );
}

#[test]
fn a_tile_dragged_by_its_header_into_the_lower_band_of_sessions_stacks_under_it() {
    let mut world = start(HOME, false);
    let [x, y, w, h] = world
        .runtime()
        .presented(&format!("tile.{SESSIONS}"))
        .expect("Home draws its Sessions tile")
        .0;
    let to = (x + w * 0.5, y + h * 0.9);
    world.gesture(|app| app.drag_over(Target::key(format!("tile.{PULL_REQUESTS}.header")), to));
    assert!(
        has(&world, "drag.ghost") && has(&world, "drag.target"),
        "a drag by an island tile's header shows its ghost and where it lands"
    );
    world.gesture(|app| app.release(to));

    let moves: Vec<Value> = world
        .daemon
        .sent_of("desktop_move_leaf")
        .into_iter()
        .map(|r| {
            json!({
                "leaf_id": r["leaf_id"],
                "anchor_id": r["anchor_id"],
                "edge": r["edge"],
                "target_desktop_id": r["target_desktop_id"],
            })
        })
        .collect();
    assert_eq!(
        moves,
        [json!({
            "leaf_id": PULL_REQUESTS,
            "anchor_id": SESSIONS,
            "edge": "bottom",
            "target_desktop_id": HOME,
        })]
    );
}
