use std::collections::BTreeMap;

use attn_protocol::{ModuleScreen, ModuleSourceEvent, ProfileID, SettingsUpdatedMessage};
use attn_testkit::{HOME_MACHINE_ID, Target, World};
use serde_json::{Value, json};

use super::file_links::{Shown, follow, linking};
use crate::wire::mac;

const PLAYER_LUAU: &str = include_str!("../../../../../internal/modules/builtin/video/player.luau");

/// Where the ask's panel holds the module's screen, and where it fills the window.
const PANEL: &str = "asks.panel.script";
#[cfg(target_os = "macos")]
const FILLING: &str = "module.fill";

/// Where `part`, a key of the module's script, shows in the window.
#[cfg(target_os = "macos")]
fn rect_of(world: &mut World, part: &str) -> [f64; 4] {
    let time = world.screen().get(Target::key("time")).key.unwrap();
    let drawn = format!("{}{part}", time.strip_suffix("time").unwrap());
    world.rect(&drawn)
}

/// The app with Modules on, showing a link to each of `files`.
fn linked(shown: Shown, files: &[&str]) -> World {
    let mut world = linking(shown, files);
    turn_on(&mut world);
    world
}

/// What the daemon says of its settings while Modules is on.
pub(super) fn modules_on() -> BTreeMap<String, String> {
    let opener = json!({"opener": "video/player", "default": "video/player", "options": ["video/player", "system"]});
    let openers = json!({"mp4": opener, "mov": opener, "m4v": opener});
    BTreeMap::from([
        ("modules_enabled".into(), "true".into()),
        ("file_openers.effective".into(), openers.to_string()),
    ])
}

/// Has the daemon turn Modules on for an app that shows the profile.
fn turn_on(world: &mut World) {
    let settings = modules_on();
    world.daemon.keep_settings(settings.clone());
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings),
        ..SettingsUpdatedMessage::new()
    });
    world.daemon.emit(video_module());
    world.settle();
}

fn params(host: Option<&str>, path: &str) -> Value {
    let machine = host.unwrap_or(HOME_MACHINE_ID);
    let file = json!({"attn": "file", "machine": machine, "path": path});
    json!({"module": "video", "screen": "player", "subject": file})
}

pub(super) fn video_module() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "video".into(),
        title: "Video".into(),
        profile_id: ProfileID::new("work"),
        version: 0,
        built_in: Some(true),
        files: BTreeMap::from([("player.luau".to_owned(), PLAYER_LUAU.to_owned())]),
        screens: vec![ModuleScreen {
            name: "player".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("player.luau".into()),
            opens: Some(vec!["mp4".into(), "mov".into(), "m4v".into()]),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

fn said(world: &World, key: &str) -> Option<String> {
    world.screen().find(Target::key(key))?.name
}

/// Keeps what the app asks from now on for the test to answer.
pub(super) fn hold_file_opens(world: &World) {
    world
        .daemon
        .on("file_open", |_| Vec::<serde_json::Value>::new());
}

/// The answer with the first file that the daemon served.
pub(super) fn the_first_file() -> serde_json::Value {
    json!({
        "event": "file_open_result", "success": true,
        "file": {
            "ticket": "ticket-0", "name": "clip.mp4", "media_type": "video/mp4",
            "version": "1", "bytes": 1, "text": false, "place": {"path": "/far/clip.mp4"},
        },
    })
}

pub(super) fn no_file() -> serde_json::Value {
    json!({"event": "file_open_result", "success": false, "error": "box is away"})
}

#[test]
fn a_recording_opens_beside_the_ask_and_one_that_cannot_play_says_why_and_is_tried_again() {
    let mut world = linked(Shown::Ask, &["clip.mp4"]);
    world.daemon.on_file_open(|_| Ok(b"not a video".to_vec()));
    follow(&mut world, Shown::Ask, "clip.mp4", 0);
    if !mac() {
        assert_eq!(world.opened_links(), ["file:///far/clip.mp4"]);
        assert!(world.screen().find(Target::key(PANEL)).is_none());
        return;
    }

    assert!(world.screen().find(Target::key(PANEL)).is_some());
    assert!(world.opened_links().is_empty());
    world.settle_until("the player says it could not play", |world| {
        said(world, "clip.failed")
            .is_some_and(|said| said.starts_with("Could not play this video: "))
    });

    let asked = world.daemon.sent_of("file_open").len();
    world.gesture(|app| app.click(Target::key("clip.retry")));
    world.settle();
    let opened = world.daemon.sent_of("file_open");
    assert_eq!(opened.len(), asked + 1);
    assert_eq!(
        opened[asked]["address"],
        json!({"path": {"path": "/far/clip.mp4"}})
    );
}

#[test]
fn a_recording_linked_outside_an_ask_docks_a_tile_beside_the_link() {
    for shown in [Shown::Chat, Shown::Document, Shown::Terminal] {
        let mut world = linked(shown, &["clip.mov"]);
        world.daemon.on("desktop_dock_tile", |asked| {
            json!({"event": "profile_action_result", "request_id": asked["request_id"], "success": true})
        });
        follow(&mut world, shown, "clip.mov", 0);
        if !mac() {
            assert_eq!(
                world.opened_links(),
                ["file:///brought/clip.mov"],
                "{shown:?}"
            );
            assert!(world.daemon.sent_of("desktop_dock_tile").is_empty());
            continue;
        }

        let docked = world.daemon.sent_of("desktop_dock_tile").remove(0);
        assert_eq!(docked["tile_kind"], "module", "{shown:?}");
        assert!(
            shown == Shown::Chat || docked["anchor_id"].is_string(),
            "{shown:?}: {docked}"
        );
        let shows: Value = serde_json::from_str(docked["tile_params"].as_str().unwrap()).unwrap();
        assert_eq!(shows, params(Some("box"), "/far/clip.mov"));
        assert!(world.opened_links().is_empty(), "{shown:?}");
    }
}

#[test]
fn webm_opens_in_the_systems_app_though_attn_plays_other_recordings() {
    let mut world = linked(Shown::Ask, &["clip.webm"]);
    follow(&mut world, Shown::Ask, "clip.webm", 0);
    assert_eq!(world.opened_links(), ["file:///far/clip.webm"]);
    assert!(world.screen().find(Target::key(PANEL)).is_none());
}

#[test]
fn a_second_recording_docks_a_tile_of_its_own_and_the_same_one_goes_to_its_tile() {
    if !mac() {
        return;
    }
    let mut world = linked(Shown::Chat, &["a.mp4", "b.mp4"]);
    world.daemon.on("desktop_dock_tile", |asked| {
        json!({"event": "profile_action_result", "request_id": asked["request_id"], "success": true})
    });
    for file in ["a.mp4", "b.mp4", "a.mp4"] {
        follow(&mut world, Shown::Chat, file, 0);
    }
    let docked: Vec<Value> = (world.daemon.sent_of("desktop_dock_tile").into_iter())
        .map(|docked| docked["tile_id"].clone())
        .collect();
    assert_ne!(docked[0], docked[1]);
    assert_eq!(docked[0], docked[2]);
}

#[cfg(target_os = "macos")]
pub(super) mod on_the_mac {
    use std::time::Duration;

    use attn_app::Action;
    use attn_protocol::{
        Desktop, InitialStateMessage, LeafMoved, OutpostInfo, OutpostState, OutpostsUpdatedMessage,
        Profile, ProfileArrangementChangedMessage, TileRequestMessage,
    };
    use attn_testkit::tree::{pane, row};

    use super::super::browser::chord_of;
    use super::super::module_shots::{toggle_maximize, unnoticed};
    use super::*;
    use crate::wire::markdown;

    const THUMB: f64 = 12.0;
    const A_JUMP: Duration = Duration::from_millis(100);
    const UNTIL_NEXT_SECOND: Duration = Duration::from_secs(1);
    const QUIET: Duration = Duration::from_secs(10);

    fn press(world: &mut World, chord: &str) {
        world.gesture(|app| app.press(chord));
        world.advance(A_JUMP);
    }

    fn play_for(world: &mut World, seconds: u64) {
        for _ in 0..seconds {
            world.advance(Duration::from_secs(1));
            world.settle();
        }
    }

    fn watching(link: &str) -> World {
        let mut world = linked(Shown::Ask, &[link]);
        world
            .daemon
            .on_file_open(|_| Ok(include_bytes!("../fixtures/twenty-seconds.mp4").to_vec()));
        follow(&mut world, Shown::Ask, link, 0);
        world.gesture(|app| app.move_to((800.0, 300.0)));
        world.settle();
        world
    }

    /// An agent's picture of a tile out of view, which waits for no more than the tile's video to
    /// load and which the person does not notice.
    pub(in crate::wire) fn picture_its_video(world: &mut World, desktop: &str, tile: &str) {
        let answer = unnoticed(world, |world| {
            world.daemon.emit(TileRequestMessage {
                request_id: "shot".into(),
                action: attn_protocol::TileAction::Shot,
                desktop_id: desktop.into(),
                tile_id: tile.into(),
                ..TileRequestMessage::new()
            });
            world.settle_until("the window answers with the picture", |world| {
                !world.daemon.sent_of("tile_result").is_empty()
            });
            world.daemon.sent_of("tile_result").remove(0)
        });
        assert!(answer["png"].is_string(), "{answer}");
    }

    fn tile() -> Value {
        json!({
            "type": "tile", "tile_id": "m", "tile_kind": "module",
            "tile_params": params(None, "/far/clip.mp4").to_string(),
        })
    }

    /// The app started on a desktop that holds a video tile, `m`, before its player is on.
    fn unplayed() -> World {
        let world =
            markdown::start_with_state(row(vec![pane("a"), tile()]), InitialStateMessage::new());
        world
            .daemon
            .on_file_open(|_| Ok(include_bytes!("../fixtures/twenty-seconds.mp4").to_vec()));
        world
    }

    fn tiled() -> World {
        let mut world = unplayed();
        turn_on(&mut world);
        world
    }

    fn arrange(world: &mut World, desktops: Vec<Desktop>, moved: Vec<LeafMoved>) {
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: desktops[0].id.clone(),
                ..Profile::default()
            },
            desktops,
            moved_leaves: Some(moved),
            ..ProfileArrangementChangedMessage::new()
        });
        world.settle();
    }

    fn move_to_another_desktop(world: &mut World) {
        let left = markdown::desktop(pane("a"), 2);
        let mut second = left.clone();
        second.id = "work/desktop_2".into();
        second.name = "Desktop 2".into();
        second.shortcut_slot = Some(2);
        second.order_key = "2".into();
        second.tree_json = tile().to_string();
        second.active_pane_id = "m".into();
        second.panes = vec![];
        let moved = LeafMoved {
            from_desktop_id: left.id.clone(),
            from_leaf_id: "m".into(),
            to_desktop_id: second.id.clone(),
            to_leaf_id: "m".into(),
        };
        arrange(world, vec![second, left], vec![moved]);
    }

    fn show_other_profile(world: &mut World) {
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: Profile {
                id: ProfileID::new("other"),
                name: "Other".into(),
                current_desktop_id: "other/desktop_1".into(),
                ..Profile::default()
            },
            desktops: vec![Desktop {
                id: "other/desktop_1".into(),
                profile_id: ProfileID::new("other"),
                ..markdown::desktop(serde_json::Value::Null, 1)
            }],
            ..ProfileArrangementChangedMessage::new()
        });
        world.settle();
    }

    #[test]
    fn a_recording_keeps_its_place_and_plays_on_after_the_daemon_restarts() {
        let mut world = watching("clip.mp4#t=12");
        press(&mut world, "space");
        let asked = world.daemon.sent_of("file_open").len();
        world.reconnect();
        turn_on(&mut world);
        assert_eq!(world.daemon.sent_of("file_open").len(), asked + 1);
        assert_eq!(said(&world, "time").as_deref(), Some("0:12 / 0:20"));
        assert_eq!(said(&world, "play").as_deref(), Some("Play"));
        world.gesture(|app| app.click(Target::key("play")));
        play_for(&mut world, 3);
        assert_eq!(said(&world, "time").as_deref(), Some("0:15 / 0:20"));

        world.reconnect();
        turn_on(&mut world);
        play_for(&mut world, 2);
        assert_eq!(said(&world, "time").as_deref(), Some("0:17 / 0:20"));
    }

    #[test]
    fn a_tile_whose_machine_is_away_says_so_and_loads_once_the_machine_is_back() {
        let machine = |state: OutpostState| OutpostInfo {
            id: "box".into(),
            name: "box".into(),
            state,
            ..OutpostInfo::default()
        };
        let mut far = tile();
        far["tile_params"] = params(Some("box"), "/far/clip.mp4").to_string().into();
        let mut world = markdown::start_with_state(
            row(vec![pane("a"), far]),
            InitialStateMessage {
                outposts: Some(vec![machine(OutpostState::Connecting)]),
                ..InitialStateMessage::new()
            },
        );
        world.daemon.on_file_open(|_| Err("box is away".into()));
        turn_on(&mut world);
        let why = said(&world, "clip.failed").unwrap();
        assert!(why.contains("box is away"), "{why}");

        world
            .daemon
            .on_file_open(|_| Ok(include_bytes!("../fixtures/twenty-seconds.mp4").to_vec()));
        world.daemon.emit(OutpostsUpdatedMessage {
            outposts: vec![machine(OutpostState::Connected)],
            ..OutpostsUpdatedMessage::new()
        });
        world.settle();
        assert_eq!(said(&world, "time").as_deref(), Some("0:00 / 0:20"));
    }

    #[test]
    fn a_tile_plays_on_in_its_own_window_without_asking_for_its_file_again() {
        let mut world = tiled();
        world.gesture(|app| app.click(Target::key("play")));
        play_for(&mut world, 3);
        let asked = world.daemon.sent_of("file_open").len();

        let mut apart = tile();
        apart["window"] = json!({"x": 100, "y": 80, "width": 640, "height": 480});
        let popped = markdown::desktop(row(vec![pane("a"), apart]), 2);
        arrange(&mut world, vec![popped], vec![]);
        let window = world.tile_windows()[0].key.clone();
        let there = |world: &World, key: &str| world.tile_screen(&window).find(Target::key(key));
        assert_eq!(said(&world, "time"), None);
        assert!(there(&world, "time").is_some());
        assert!(there(&world, "play").is_none());
        world.tile_gesture(&window, |app| app.press("space"));
        world.settle();
        assert_eq!(there(&world, "play").unwrap().name.as_deref(), Some("Play"));

        let back = markdown::desktop(row(vec![pane("a"), tile()]), 3);
        arrange(&mut world, vec![back], vec![]);
        assert_eq!(said(&world, "play").as_deref(), Some("Play"));
        assert_eq!(world.daemon.sent_of("file_open").len(), asked);
    }

    #[test]
    fn a_tile_keeps_its_place_while_the_window_shows_another_profile() {
        let mut world = tiled();
        world.gesture(|app| app.click(Target::key("play")));
        play_for(&mut world, 5);
        world.gesture(|app| app.click(Target::key("play")));
        let asked = world.daemon.sent_of("file_open").len();

        show_other_profile(&mut world);
        assert_eq!(said(&world, "time"), None);
        let back = markdown::desktop(row(vec![pane("a"), tile()]), 2);
        arrange(&mut world, vec![back], vec![]);
        turn_on(&mut world);
        assert_eq!(world.daemon.sent_of("file_open").len(), asked + 1);
        assert_eq!(said(&world, "time").as_deref(), Some("0:05 / 0:20"));
        world.gesture(|app| app.click(Target::key("play")));
        play_for(&mut world, 2);
        assert_eq!(said(&world, "time").as_deref(), Some("0:07 / 0:20"));
    }

    #[test]
    fn a_tile_takes_only_the_answer_it_still_waits_for_and_takes_it_where_it_moved_to() {
        let mut world = tiled();
        hold_file_opens(&world);
        let asked = world.daemon.sent_of("file_open").len();
        for seq in [2, 3] {
            show_other_profile(&mut world);
            let back = markdown::desktop(row(vec![pane("a"), tile()]), seq);
            arrange(&mut world, vec![back], vec![]);
            turn_on(&mut world);
        }
        let waits = world.daemon.sent_of("file_open").split_off(asked);
        assert_eq!(waits.len(), 2);
        world.daemon.reply_to(&waits[0], no_file());
        world.settle();
        assert_eq!(said(&world, "clip.failed"), None);

        move_to_another_desktop(&mut world);
        world.daemon.reply_to(&waits[1], the_first_file());
        world.settle();
        assert_eq!(said(&world, "time").as_deref(), Some("0:00 / 0:20"));
    }

    #[test]
    fn full_screen_ends_as_the_window_leaves_the_recordings_profile() {
        let mut world = tiled();
        world.gesture(|app| app.click(Target::key("screen")));
        world.settle();
        assert!(fills(&world));
        show_other_profile(&mut world);
        assert!(!fills(&world));
    }

    #[test]
    fn a_tile_keeps_its_place_when_it_moves_to_another_desktop() {
        let mut world = tiled();
        world.gesture(|app| app.click(Target::key("play")));
        play_for(&mut world, 5);
        world.gesture(|app| app.click(Target::key("play")));

        move_to_another_desktop(&mut world);
        assert_eq!(said(&world, "time").as_deref(), Some("0:05 / 0:20"));
    }

    #[test]
    fn a_recording_starts_at_the_links_second_and_the_keys_pause_jump_step_and_change_its_speed() {
        let mut world = watching("clip.mp4#t=12");
        assert_eq!(said(&world, "time").as_deref(), Some("0:12 / 0:20"));
        assert_eq!(said(&world, "play").as_deref(), Some("Pause"));
        play_for(&mut world, 3);
        assert_eq!(said(&world, "time").as_deref(), Some("0:15 / 0:20"));

        press(&mut world, "space");
        assert_eq!(said(&world, "play").as_deref(), Some("Play"));
        for (chord, time) in [
            ("left", "0:10 / 0:20"),
            ("right", "0:15 / 0:20"),
            (".", "0:15.10 / 0:20"),
            (",", "0:15.00 / 0:20"),
            ("[", "0.5× · 0:15.00 / 0:20"),
            ("]", "0:15.00 / 0:20"),
        ] {
            press(&mut world, chord);
            assert_eq!(said(&world, "time").as_deref(), Some(time), "after {chord}");
            let [_, _, along, _] = rect_of(&mut world, "position");
            let [_, _, played, _] = rect_of(&mut world, "position.gone");
            let at = if time.contains("0:10") { 10.0 } else { 15.0 };
            assert!(
                (played / (along - THUMB) - at / 20.0).abs() < 0.02,
                "after {chord} the bar shows {played} of {along}"
            );
        }
    }

    #[test]
    fn a_link_in_a_document_plays_from_its_second_in_the_tile_it_opens_in_the_main_window() {
        for has_own_window in [false, true] {
            let mut world = linked(Shown::Document, &["clip.mp4#t=12"]);
            world
                .daemon
                .on_file_open(|_| Ok(include_bytes!("../fixtures/twenty-seconds.mp4").to_vec()));
            world.daemon.on("desktop_dock_tile", |asked| {
                    json!({"event": "profile_action_result", "request_id": asked["request_id"], "success": true})
                });
            let mut document = markdown::document_tile("m", "/far/notes.md");
            if has_own_window {
                document["window"] = json!({"x": 100, "y": 80, "width": 640, "height": 480});
                let popped = markdown::desktop(row(vec![pane("a"), document.clone()]), 2);
                arrange(&mut world, vec![popped], vec![]);
                let window = world.tile_windows()[0].key.clone();
                let link = Target::role("link").name("clip.mp4#t=12");
                world.tile_gesture(&window, |app| app.click(link));
                world.settle();
            } else {
                follow(&mut world, Shown::Document, "clip.mp4#t=12", 0);
            }

            let docked = world.daemon.sent_of("desktop_dock_tile").remove(0);
            let opened = json!({
                "type": "tile", "tile_id": docked["tile_id"], "tile_kind": docked["tile_kind"],
                "tile_params": docked["tile_params"],
            });
            let mut both = markdown::desktop(row(vec![pane("a"), document, opened]), 3);
            both.active_pane_id = docked["tile_id"].as_str().unwrap().into();
            arrange(&mut world, vec![both], vec![]);
            let case = format!("In its own window: {has_own_window}");
            play_for(&mut world, 2);
            assert_eq!(
                said(&world, "time").as_deref(),
                Some("0:14 / 0:20"),
                "{case}"
            );
        }
    }

    #[test]
    fn a_tile_restored_with_the_window_loads_its_recording_and_waits_for_play() {
        let mut world = tiled();
        assert_eq!(said(&world, "time").as_deref(), Some("0:00 / 0:20"));
        assert_eq!(said(&world, "play").as_deref(), Some("Play"));
        world.gesture(|app| app.click(Target::key("play")));
        play_for(&mut world, 3);
        assert_eq!(said(&world, "time").as_deref(), Some("0:03 / 0:20"));
    }

    #[test]
    fn an_agents_picture_of_a_tile_out_of_view_loads_its_recording_and_plays_nothing() {
        let mut world = unplayed();
        toggle_maximize(&mut world);
        turn_on(&mut world);
        assert_eq!(said(&world, "time"), None);
        assert!(world.daemon.sent_of("file_open").is_empty());
        let desktop = markdown::desktop(serde_json::Value::Null, 1).id;
        picture_its_video(&mut world, &desktop, "m");

        play_for(&mut world, 3);
        toggle_maximize(&mut world);
        assert_eq!(world.daemon.sent_of("file_open").len(), 1);
        assert_eq!(said(&world, "time").as_deref(), Some("0:00 / 0:20"));
        assert_eq!(said(&world, "play").as_deref(), Some("Play"));
    }

    #[test]
    fn a_paused_or_hidden_recording_is_at_rest_and_plays_on_once_it_shows_again() {
        let mut world = watching("clip.mp4");
        assert!(!world.runtime_rests_for(UNTIL_NEXT_SECOND));
        press(&mut world, "space");
        play_for(&mut world, 1);
        assert!(world.runtime_rests_for(QUIET));
        press(&mut world, "space");

        world.cover(true);
        world.advance(Duration::from_secs(1));
        assert!(world.runtime_rests_for(QUIET));
        let hidden = said(&world, "time");
        world.advance(Duration::from_secs(5));
        world.cover(false);
        world.settle();
        assert_eq!(said(&world, "time"), hidden);
        play_for(&mut world, 2);
        assert_ne!(said(&world, "time"), hidden);
    }

    #[test]
    fn full_screen_shows_the_recording_over_the_window_and_escape_returns_to_the_ask() {
        let mut world = watching("clip.mp4#t=3");
        press(&mut world, "f");
        let [x, y, w, h] = world.rect(FILLING);
        let [_, _, width, height] = rect_of(&mut world, "clip");
        assert_eq!([x, y], [0.0, 0.0]);
        assert!(width == w || height == h, "{width}×{height} in {w}×{h}");
        play_for(&mut world, 4);
        let strip = Target::key("strip");
        assert!(world.screen().find(strip.clone()).is_none());
        press(&mut world, "space");
        assert!(world.screen().find(strip).is_some());
        press(&mut world, "escape");
        assert!(!fills(&world));
        assert_eq!(said(&world, "play").as_deref(), Some("Play"));
        press(&mut world, "space");
        assert_eq!(said(&world, "play").as_deref(), Some("Pause"));
    }

    fn fills(world: &World) -> bool {
        let screen = world.screen();
        assert!(!screen.to_string().contains("Stopped drawing"), "{screen}");
        screen.find(Target::key(FILLING)).is_some()
    }

    #[test]
    fn no_key_sends_the_ask_that_a_video_filling_the_window_covers() {
        for send in ["mod+enter", "ctrl+enter"] {
            let mut world = watching("clip.mp4");
            press(&mut world, "f");
            assert!(fills(&world));
            press(&mut world, send);
            assert!(world.daemon.sent_of("ask_dismiss").is_empty(), "{send}");
            assert!(fills(&world));

            press(&mut world, "escape");
            assert!(!fills(&world));
            press(&mut world, send);
            assert_eq!(world.daemon.sent_of("ask_dismiss").len(), 1, "{send}");
        }
    }

    #[test]
    fn arrange_ends_a_video_filling_the_window_and_has_its_keys() {
        let mut world = tiled();
        world.gesture(|app| app.click(Target::key("screen")));
        world.settle();
        assert!(fills(&world));

        world.gesture(|app| app.key(chord_of(Action::ArrangeToggle)));
        world.settle();
        let arranging = |world: &World| {
            let hints = world.screen().find(Target::key("arrange.hints"));
            hints.is_some()
        };
        assert!(arranging(&world));
        assert!(!fills(&world));
        press(&mut world, "space");
        assert_eq!(said(&world, "play").as_deref(), Some("Play"));
        press(&mut world, "escape");
        assert!(!arranging(&world));
    }

    #[test]
    fn two_recordings_play_side_by_side() {
        let of = |id: &str, path: &str| {
            json!({
                "type": "tile", "tile_id": id, "tile_kind": "module",
                "tile_params": params(None, path).to_string(),
            })
        };
        let tiles = row(vec![of("m", "/far/a.mp4"), of("n", "/far/b.mp4")]);
        let mut world = markdown::start_with_state(tiles, InitialStateMessage::new());
        world
            .daemon
            .on_file_open(|_| Ok(include_bytes!("../fixtures/twenty-seconds.mp4").to_vec()));
        turn_on(&mut world);
        for _ in 0..2 {
            let play = Target::role("button").name("Play");
            world.gesture(|app| app.click(play));
            play_for(&mut world, 3);
        }
        let times = world.screen().all(Target::key("time"));
        let times: Vec<String> = times.into_iter().filter_map(|time| time.name).collect();
        assert_eq!(times, ["0:06 / 0:20", "0:03 / 0:20"]);
    }

    #[test]
    fn shift_with_an_arrow_does_not_jump() {
        let mut world = watching("clip.mp4#t=12");
        press(&mut world, "space");
        press(&mut world, "shift+right");
        assert_eq!(said(&world, "time").as_deref(), Some("0:12 / 0:20"));
    }
}

#[test]
fn an_old_untagged_video_tile_asks_to_open_again_without_crashing() {
    let old_params =
        json!({"module": "video", "screen": "player", "subject": {"path": "/far/clip.mp4"}});
    let tile = json!({
        "type": "tile", "tile_id": "old-video", "tile_kind": "module",
        "tile_params": old_params.to_string(),
    });
    let mut world =
        super::markdown::start_with_state(tile, attn_protocol::InitialStateMessage::new());
    turn_on(&mut world);
    world.settle_until("the old video tile draws", |world| {
        said(world, "reopen").is_some()
    });
    assert_eq!(
        said(&world, "reopen").as_deref(),
        Some("Open this video again.")
    );
    assert!(
        world.screen().to_string().contains("Video")
            && !world.screen().to_string().contains("clip.mp4"),
        "untagged subject is not guessed as a file title: {}",
        world.screen()
    );
}
