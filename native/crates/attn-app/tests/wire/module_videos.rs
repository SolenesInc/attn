//! A module's screen that shows a video with `ui.video` and works it with `attn.video`.

use std::collections::BTreeMap;
use std::time::Duration;

use attn_protocol::{
    ModuleScreen, ModuleSourceEvent, ProfileID, SettingsUpdatedMessage, TileRequestMessage,
};
use attn_testkit::{Target, World};

use super::module_agent_presses::middle_in;
use super::module_screens::{in_a_window_beside_an_agent, says};
use super::video_player::{hold_file_opens, no_file, the_first_file};

const WIDE: (f32, f32) = (1600.0, 1000.0);

const CLIP: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local clip = attn.video("clip")
local renders = 0
local shows = true
local chosen = nil
local function button(key, label, press)
	return ui.button({ key = key, label = label, onPress = press })
end
return {
	render = function()
		renders += 1
		local now = clip:status()
		local file = chosen or attn.subject() or "/far/clip.mp4"
		return ui.col({ grow = 1, minH = 0, w = "full" }, {
			ui.col({ key = "room", grow = 1, minH = 0, w = "full" }, {
				if shows then ui.video({ key = "clip", file = file }) else ui.text("no video"),
			}),
			ui.slider({ key = "position", video = "clip", label = "Position" }),
			ui.row({}, {
				button("play", "Play", function() clip:play() end),
				button("pause", "Pause", function() clip:pause() end),
				button("seek", "Seek", function() clip:seek(12) end),
				button("back", "Back", function() clip:step(-1) end),
				button("slow", "Slow", function() clip:setSpeed(0.5) end),
				button("other", "Other", function()
					chosen = "/far/other.mp4"
					clip:seek(5)
					clip:play()
				end),
				button("hide", "Hide", function() shows = not shows end),
			}),
			ui.text(`{now.state} {if now.playing then "plays" else "rests"} {math.floor(clip:at())}/{math.floor(now.length or 0)} at {now.speed}`, { key = "said" }),
			ui.text(`{renders}`, { key = "renders" }),
		})
	end,
}
"#;

fn clips(version: i64) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "clips".into(),
        title: "Clips".into(),
        profile_id: ProfileID::new("work"),
        version,
        files: BTreeMap::from([("player.luau".to_owned(), format!("{CLIP}-- {version}\n"))]),
        screens: vec![ModuleScreen {
            name: "player".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("player.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

/// The app on a desktop that holds the clip's screen in a tile beside an agent.
fn beside_an_agent(settings: &[(&str, &str)], size: (f32, f32)) -> World {
    in_a_window_beside_an_agent(clips(1), settings, size)
}

#[test]
fn a_screen_whose_video_attn_does_not_play_says_so_and_opens_it_in_the_persons_player() {
    if crate::wire::mac() {
        return;
    }
    let mut world = beside_an_agent(&[], (1600.0, 1000.0));
    let screen = world.screen().to_string();
    assert!(screen.contains("attn plays video on the Mac"), "{screen}");
    assert_eq!(
        says(&world, "said").as_deref(),
        Some("failed rests 0/0 at 1")
    );
    let openers = serde_json::json!({"mp4": {"opener": "clips/player", "default": "system", "options": ["clips/player"]}});
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([
            ("modules_enabled".into(), "true".into()),
            ("file_openers.effective".into(), openers.to_string()),
        ])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    world.gesture(|app| app.click(Target::role("button").name("Open in your player")));
    world.settle();
    assert_eq!(world.opened_links(), ["file:///far/clip.mp4"]);
}

#[test]
fn only_a_video_of_a_screen_reaches_the_systems_app_whoever_presses() {
    if crate::wire::mac() {
        return;
    }
    let button = || Target::role("button").name("Open in your player");
    let press = |world: &mut World, by_agent: bool| {
        if !by_agent {
            world.gesture(|app| app.click(button()));
            return world.settle();
        }
        let at = middle_in(&world.screen(), "module.module-tile.body", button());
        let answer = world.agent_asks(TileRequestMessage {
            action: attn_protocol::TileAction::Press,
            request_id: "p1".into(),
            desktop_id: "d1".into(),
            tile_id: "module-tile".into(),
            at: Some(at),
            ..TileRequestMessage::new()
        });
        assert_eq!(answer.expect("the window answers")["success"], true);
    };
    let places = [(None, "/far"), (Some("box"), "/brought")];
    let files = [
        ("clip.mp4", true),
        ("clip.webm", true),
        ("run.command", false),
        ("run.sh", false),
        ("app.dmg", false),
        ("page.html", false),
    ];
    const DEFAULT_CLIP: &str = r#""/far/clip.mp4""#;
    for (machine, folder) in places {
        for by_agent in [false, true] {
            for (name, is_video) in files {
                let mut world = beside_an_agent(&[], (1600.0, 1000.0));
                world.daemon.on_file_open(|_| Ok(b"\0packed".to_vec()));
                let mut shows = clips(2);
                let source = shows.files.get_mut("player.luau").unwrap();
                let replacement = match machine {
                    None => format!(r#""/far/{name}""#),
                    Some(host) => {
                        format!(r#"{{ attn = "file", path = "/far/{name}", machine = "{host}" }}"#)
                    }
                };
                assert!(
                    source.contains(DEFAULT_CLIP),
                    "player.luau no longer contains {DEFAULT_CLIP}"
                );
                *source = source.replace(DEFAULT_CLIP, &replacement);
                world.daemon.emit(shows);
                world.settle();
                press(&mut world, by_agent);

                let case = format!("{name} in {folder}, pressed by an agent: {by_agent}");
                let at = format!("{folder}/{name}");
                let (opened, revealed) = (world.opened_links(), world.revealed_paths());
                if is_video {
                    assert_eq!(opened, [format!("file://{at}")], "{case}");
                    assert!(revealed.is_empty(), "{case}: {revealed:?}");
                } else {
                    assert!(opened.is_empty(), "{case}: {opened:?}");
                    assert_eq!(revealed, [at], "{case}");
                }
            }
        }
    }
}

fn started(size: (f32, f32)) -> World {
    let mut world = beside_an_agent(&[("modules_enabled", "false")], size);
    world
        .daemon
        .on_file_open(|_| Ok(include_bytes!("../fixtures/twenty-seconds.mp4").to_vec()));
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(BTreeMap::from([("modules_enabled".into(), "true".into())])),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    world
}

fn said(world: &World) -> String {
    says(world, "said").unwrap_or_default()
}

fn click(world: &mut World, key: &str) {
    world.gesture(|app| app.click(Target::key(key)));
    world.advance(Duration::from_millis(100));
    world.settle();
}

#[test]
fn a_late_answer_for_a_file_that_the_screen_shows_no_more_changes_nothing() {
    if !crate::wire::mac() {
        return;
    }
    for late in [the_first_file(), no_file()] {
        let mut world = started(WIDE);
        hold_file_opens(&world);
        click(&mut world, "hide");
        click(&mut world, "hide");
        click(&mut world, "other");
        let asked = world.daemon.sent_of("file_open");
        assert_eq!(asked.len(), 3);
        assert_eq!(asked[2]["address"]["path"]["path"], "/far/other.mp4");

        world.daemon.reply_to(&asked[1], &late);
        world.settle();
        assert_eq!(said(&world), "loading rests 0/0 at 1", "after {late}");
        world.daemon.reply_to(&asked[2], no_file());
        world.settle();
        assert_eq!(said(&world), "failed rests 0/0 at 1", "after {late}");
    }
}

#[cfg(target_os = "macos")]
mod on_the_mac {
    use attn_protocol::{AskReference, LeafMoved, Profile, ProfileArrangementChangedMessage};
    use attn_testkit::tree::{pane, row};
    use serde_json::{Value, json};

    use super::super::asks::{api_working, ask, open_sheet, prose, start_on};
    use super::super::file_links::{Shown, follow, outpost};
    use super::super::module_shots::{ONE_TILE, arrange};
    use super::super::queue::one_desktop;
    use super::super::sidebar::session;
    use super::super::video_player::on_the_mac::picture_its_video;
    use super::*;

    fn module_tile() -> Value {
        json!({"type": "tile", "tile_id": "module-tile", "tile_kind": "module",
            "tile_params": json!({"module": "clips", "screen": "player"}).to_string()})
    }

    fn renders(world: &World) -> u32 {
        says(world, "renders").unwrap().parse().unwrap()
    }

    fn play_for(world: &mut World, seconds: u64) {
        for _ in 0..seconds {
            world.advance(Duration::from_secs(1));
            world.settle();
        }
    }

    fn file_opens(world: &World) -> usize {
        world.daemon.sent_of("file_open").len()
    }

    #[test]
    fn a_restored_tile_waits_and_its_script_plays_pauses_seeks_steps_and_changes_speed() {
        let mut world = started(WIDE);
        play_for(&mut world, 2);
        assert_eq!(
            said(&world),
            "ready rests 0/20 at 1",
            "a restored tile does not play"
        );

        click(&mut world, "play");
        play_for(&mut world, 3);
        assert_eq!(said(&world), "ready plays 3/20 at 1");
        click(&mut world, "pause");
        play_for(&mut world, 2);
        assert_eq!(said(&world), "ready rests 3/20 at 1");
        click(&mut world, "seek");
        assert_eq!(said(&world), "ready rests 12/20 at 1");
        click(&mut world, "back");
        assert_eq!(said(&world), "ready rests 11/20 at 1");
        click(&mut world, "slow");
        click(&mut world, "play");
        play_for(&mut world, 3);
        assert_eq!(said(&world), "ready plays 13/20 at 0.5");
    }

    #[test]
    fn an_agents_press_seeks_a_video_and_starts_it() {
        let mut world = started(WIDE);
        play_for(&mut world, 1);
        for button in ["seek", "play"] {
            let at = middle_in(
                &world.screen(),
                "module.module-tile.body",
                Target::key(button),
            );
            let answer = world.agent_asks(TileRequestMessage {
                action: attn_protocol::TileAction::Press,
                request_id: button.into(),
                desktop_id: "d1".into(),
                tile_id: "module-tile".into(),
                at: Some(at),
                ..TileRequestMessage::new()
            });
            assert_eq!(answer.expect("the window answers")["success"], true);
            play_for(&mut world, 2);
        }
        assert_eq!(said(&world), "ready plays 14/20 at 1");
    }

    #[test]
    fn one_press_shows_another_file_and_plays_it_from_where_the_script_says() {
        let mut world = started(WIDE);
        click(&mut world, "play");
        play_for(&mut world, 2);
        click(&mut world, "other");
        play_for(&mut world, 3);
        assert_eq!(said(&world), "ready plays 8/20 at 1");
        assert_eq!(file_opens(&world), 2);
    }

    #[test]
    fn a_failed_video_says_why_and_try_again_loads_it() {
        let mut world = started(WIDE);
        world.daemon.on_file_open(|_| Err("box is away".into()));
        click(&mut world, "hide");
        click(&mut world, "hide");
        assert_eq!(said(&world), "failed rests 0/0 at 1");
        assert!(world.screen().to_string().contains("box is away"));
        world
            .daemon
            .on_file_open(|_| Ok(include_bytes!("../fixtures/twenty-seconds.mp4").to_vec()));
        world.gesture(|app| app.click(Target::role("button").name("Try again")));
        world.settle();
        assert_eq!(said(&world), "ready rests 0/20 at 1");
    }

    #[test]
    fn a_video_goes_on_when_its_script_restarts_and_ends_once_the_screen_draws_it_no_more() {
        let mut world = started(WIDE);
        click(&mut world, "play");
        play_for(&mut world, 3);
        let opens = file_opens(&world);
        world.daemon.emit(clips(2));
        world.settle();
        play_for(&mut world, 2);
        assert_eq!(said(&world), "ready plays 5/20 at 1");
        assert_eq!(file_opens(&world), opens);

        click(&mut world, "hide");
        play_for(&mut world, 1);
        assert_eq!(said(&world), "loading rests 0/0 at 1");
        assert!(world.runtime_rests_for(Duration::from_secs(60)));
        click(&mut world, "hide");
        assert_eq!(said(&world), "ready rests 0/20 at 1");
        assert_eq!(file_opens(&world), opens + 1);
    }

    #[test]
    fn a_video_goes_on_when_its_tile_moves_to_another_desktop() {
        let mut world = started(WIDE);
        click(&mut world, "play");
        play_for(&mut world, 3);
        let opens = file_opens(&world);

        let mut second = (one_desktop(vec![session("a1", "working")]).desktops)
            .and_then(|mut d| d.pop())
            .expect("one desktop");
        let from = second.id.clone();
        second.id = "d2".into();
        second.tree_json = module_tile().to_string();
        second.active_pane_id = "module-tile".into();
        second.panes = vec![];
        world.daemon.emit(ProfileArrangementChangedMessage {
            profile: Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: second.id.clone(),
                ..Profile::default()
            },
            desktops: vec![second],
            moved_leaves: Some(vec![LeafMoved {
                from_desktop_id: from,
                from_leaf_id: "module-tile".into(),
                to_desktop_id: "d2".into(),
                to_leaf_id: "module-tile".into(),
            }]),
            ..ProfileArrangementChangedMessage::new()
        });
        world.settle();
        play_for(&mut world, 2);
        assert_eq!(said(&world), "ready plays 5/20 at 1");
        assert_eq!(file_opens(&world), opens);
    }

    #[test]
    fn a_video_goes_on_in_a_window_of_its_own_and_back() {
        let mut world = started(WIDE);
        click(&mut world, "play");
        play_for(&mut world, 3);
        let opens = file_opens(&world);

        let mut apart = module_tile();
        apart["window"] = json!({"x": 100, "y": 80, "width": 640, "height": 480});
        arrange(&mut world, &row([pane("p0"), apart]), "p0");
        let window = world.tile_windows()[0].key.clone();
        play_for(&mut world, 2);
        let there = world.tile_screen(&window).to_string();
        assert!(there.contains("ready plays 5/20 at 1"), "{there}");

        arrange(&mut world, &row([pane("p0"), module_tile()]), "p0");
        assert!(said(&world).starts_with("ready plays "), "{}", said(&world));
        assert_eq!(file_opens(&world), opens);
    }

    #[test]
    fn a_link_with_a_start_time_opens_the_modules_screen_there_and_plays() {
        let openers = json!({"mp4": {"opener": "clips/player", "default": "video", "options": ["clips/player"]}});
        for host in [None, Some("box")] {
            let words = prose("[clip](/far/clip.mp4#t=12)");
            let mut asked = ask("a-1", "api", "Files", 5, vec![words]);
            asked.base_dir = "/far".into();
            asked.references = Some(vec![AskReference {
                kind: attn_protocol::AskReferenceKind::File,
                text: "/far/clip.mp4#t=12".into(),
                host: host.map(str::to_owned),
                path: "/far/clip.mp4".into(),
                ..AskReference::default()
            }]);
            let mut state = one_desktop(vec![api_working()]);
            state.outposts = Some(vec![outpost()]);
            let mut world = start_on(state, vec![asked], &[]);
            open_sheet(&mut world);
            world.daemon.emit(SettingsUpdatedMessage {
                settings: Some(BTreeMap::from([
                    ("modules_enabled".into(), "true".into()),
                    ("file_openers.effective".into(), openers.to_string()),
                ])),
                ..SettingsUpdatedMessage::new()
            });
            world.daemon.emit(clips(1));
            world
                .daemon
                .on_file_open(|_| Ok(include_bytes!("../fixtures/twenty-seconds.mp4").to_vec()));
            world.settle();
            follow(&mut world, Shown::Ask, "clip", 0);
            play_for(&mut world, 2);
            assert_eq!(said(&world), "ready plays 14/20 at 1", "{host:?}");
            let read = world.daemon.sent_of("file_open");
            let from = &read.last().unwrap()["address"]["path"];
            assert_eq!(from.get("host").and_then(Value::as_str), host);
        }
    }

    #[test]
    fn the_script_draws_nothing_while_paused_and_at_most_once_a_second_while_playing() {
        let mut world = started(WIDE);
        let paused = renders(&world);
        play_for(&mut world, 60);
        assert_eq!(renders(&world) - paused, 0, "renders over 60 s paused");
        assert!(world.runtime_rests_for(Duration::from_secs(60)));

        let mut playing = 0;
        for _ in 0..4 {
            click(&mut world, "play");
            let before = renders(&world);
            play_for(&mut world, 15);
            playing += renders(&world) - before;
            click(&mut world, "pause");
            click(&mut world, "seek");
            world.gesture(|app| app.drag(Target::key("position"), (820.0, 990.0)));
            world.settle();
        }
        println!("{playing} renders over 60 s playing");
        assert!(
            (1..=60).contains(&playing),
            "{playing} renders over 60 s playing"
        );
    }

    #[test]
    fn an_agents_picture_of_a_tile_out_of_view_loads_its_video_and_plays_nothing() {
        let mut world = started(ONE_TILE);
        world.gesture(|app| app.press("tab"));
        assert!(world.screen().find(Target::key("said")).is_none());
        picture_its_video(&mut world, "d1", "module-tile");
        assert_eq!(file_opens(&world), 1);

        play_for(&mut world, 3);
        arrange(&mut world, &row([pane("p0"), module_tile()]), "module-tile");
        assert_eq!(said(&world), "ready rests 0/20 at 1");
    }

    #[test]
    fn a_video_that_its_script_starts_out_of_view_waits_until_the_person_sees_it() {
        let mut world = started(ONE_TILE);
        world.gesture(|app| app.press("tab"));
        let mut starts = clips(2);
        let source = starts.files.get_mut("player.luau").unwrap();
        *source = source.replace(
            "local renders = 0",
            "local renders = 0\ntask.delay(0, function() clip:play() end)",
        );
        world.daemon.emit(starts);
        world.settle();
        picture_its_video(&mut world, "d1", "module-tile");
        play_for(&mut world, 3);

        arrange(&mut world, &row([pane("p0"), module_tile()]), "module-tile");
        assert_eq!(said(&world), "ready plays 0/20 at 1");
        play_for(&mut world, 2);
        assert_eq!(said(&world), "ready plays 2/20 at 1");
    }
}
