//! `ui.video` and `attn.video` in a module's screen, with the test as the host that plays them.

#[allow(dead_code)]
mod world;

use attn_tile::store::{Change, path};
use attn_tile::{Data, NoVideos, VideoAct, VideoFile, VideoNow, VideoStage, part_key};
use rune::Key;
use world::Window;

const CLIP: &str = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local clip = attn.video("clip")
local renders = 0
local shows = true
return {
	render = function()
		renders += 1
		local now = clip:status()
		return ui.col({ grow = 1, w = "full" }, {
			ui.col({ grow = 1, minH = 0, w = "full" }, { if shows then ui.video({ key = "clip", file = { path = "/tmp/demo.mp4" } }) else ui.text("none") }),
			ui.row({ w = 212 }, { ui.slider({ key = "position", video = "clip", label = "Position" }) }),
			ui.row({}, {
			ui.button({ key = "hide", label = "Hide", onPress = function() shows = not shows end }),
			ui.button({ key = "play", label = "Play", onPress = function()
				store.put("plays", "clip", true)
				clip:play()
			end }),
			ui.button({ key = "start", label = "Start", onPress = function()
				clip:play()
				store.put("plays", "clip", true)
			end }),
			ui.button({ key = "move", label = "Move", onPress = function()
				clip:pause()
				clip:seek(12.5)
				clip:step(-1)
				clip:setSpeed(0.5)
			end }),
			}),
			ui.text(`{now.state} {now.playing and "plays" or "rests"} at {math.floor(clip:at())} of {now.length or "?"}, render {renders}`, {}),
		})
	end,
}
"#;

fn said(window: &Window) -> String {
    window.rt.accessibility_json().to_string()
}

fn problems(window: &mut Window) -> Vec<String> {
    (window.world_mut().scripts.reports().into_iter())
        .flat_map(|report| report.problem.into_iter().chain(report.warnings))
        .collect()
}

fn give(window: &mut Window, now: VideoNow) {
    window.update(|world| {
        world.scripts.give_video(&"player".to_owned(), "clip", now);
    });
    window.frames(1);
}

fn asked(window: &mut Window) -> Vec<VideoAct> {
    let acts = window.world_mut().scripts.take_video_acts();
    acts.into_iter().map(|(_, _, act)| act).collect()
}

fn press(window: &mut Window, key: &str) {
    let (x, y) = window.rt.find(&part_key("player", key)).unwrap();
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    window.frames(1);
}

fn playing(at: f64) -> VideoNow {
    VideoNow {
        stage: VideoStage::Ready,
        size: Some((320, 180)),
        playing: true,
        at,
        length: Some(20.0),
        ..VideoNow::default()
    }
}

fn player() -> Window {
    let mut window = Window::screen("player", CLIP);
    window.frames(3);
    window
}

/// Answers the one write to the module's data that the last press led to.
fn answer_the_store(window: &mut Window) {
    let mut stored = std::mem::take(&mut window.world_mut().called);
    assert_eq!(stored.len(), 1, "the press stores something");
    stored.remove(0).outcome.ok();
    window.frames(2);
}

#[test]
fn a_screen_names_the_file_of_its_video_and_its_script_asks_things_of_it_from_a_press() {
    let mut window = player();
    let drawn = window.world().scripts.videos(&"player".to_owned()).unwrap();
    let [clip] = &drawn[..] else {
        panic!("one video: {drawn:?}")
    };
    assert_eq!((clip.key.as_str(), clip.points), ("clip", 212.0));
    let file = VideoFile {
        machine: None,
        path: "/tmp/demo.mp4".into(),
    };
    assert_eq!(clip.file, file);
    assert!(said(&window).contains("loading rests at 0 of ?"));

    for button in ["play", "start"] {
        press(&mut window, button);
        answer_the_store(&mut window);
        assert_eq!(asked(&mut window), [VideoAct::Play], "{button}");
    }

    press(&mut window, "move");
    let moves = [
        VideoAct::Pause,
        VideoAct::Seek(12.5),
        VideoAct::Step(-1),
        VideoAct::Speed(0.5),
    ];
    assert_eq!(asked(&mut window), moves);
}

#[test]
fn a_screen_draws_again_only_as_its_video_turns_or_another_whole_second_shows() {
    let mut window = player();
    give(&mut window, playing(3.0));
    assert!(said(&window).contains("ready plays at 3 of 20, render 2"));
    for at in [3.2, 3.4, 3.6, 3.8] {
        give(&mut window, playing(at));
    }
    assert!(said(&window).contains("render 2"), "{}", said(&window));
    assert!((share(&window) - 0.19).abs() < 0.001, "the slider moved on");
    give(&mut window, playing(4.0));
    assert!(said(&window).contains("at 4 of 20, render 3"));
    let paused = VideoNow {
        playing: false,
        ..playing(4.0)
    };
    give(&mut window, paused.clone());
    assert!(said(&window).contains("rests at 4 of 20, render 4"));
    give(&mut window, paused);
    assert!(said(&window).contains("render 4"));
}

fn share(window: &Window) -> f64 {
    let tree = window.tree().to_string();
    let range = tree.split("\"range\":[").nth(1).expect("a slider");
    range.split(',').next().unwrap().parse().unwrap()
}

#[test]
fn a_slider_of_a_video_moves_the_video_as_the_person_drags_and_the_script_draws_nothing() {
    let mut window = player();
    let (x, y) = window.rt.find(&part_key("player", "position")).unwrap();
    window.rt.pointer_down(x, y);
    window.rt.pointer_up(x, y);
    assert_eq!(
        asked(&mut window),
        [],
        "it stands still while the video loads"
    );

    give(&mut window, playing(5.0));
    window.rt.pointer_down(x, y);
    window.rt.pointer_move(x + 60.0, y);
    window.frames(1);
    assert!((share(&window) - 0.8).abs() < 0.01);
    give(&mut window, playing(5.5));
    assert!(
        (share(&window) - 0.8).abs() < 0.01,
        "the line stays under the pointer"
    );
    window.rt.pointer_up(x + 60.0, y);
    window.frames(1);
    let acts = asked(&mut window);
    assert!(
        matches!(acts.last(), Some(VideoAct::Drag { share, lets_go: true }) if (share - 0.8).abs() < 0.01),
        "{acts:?}"
    );
    assert!(said(&window).contains("render 2"), "{}", said(&window));

    window.update_tx(|_, tx| tx.focus(part_key("player", "position"), true));
    window.frames(1);
    for key in [Key::Right, Key::Left, Key::Home] {
        window.rt.key(rune::KeyEvent {
            key,
            mods: rune::Mods::default(),
        });
        window.frames(1);
    }
    let keys = [VideoAct::Leap(1), VideoAct::Leap(-1), VideoAct::Seek(0.0)];
    assert_eq!(asked(&mut window), keys);
}

#[test]
fn a_script_cannot_start_a_video_from_a_timer_from_data_or_as_it_draws() {
    for (when, starts) in [
        ("a timer", "task.delay(0, function() clip:play() end)"),
        (
            "data",
            "if store.of(\"t\").read.value(\"by\") then clip:play() end",
        ),
        ("a render", "clip:play()"),
    ] {
        let source = format!(
            r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local store = require("@attn/store")
local clip = attn.video("clip")
return {{ render = function()
	{starts}
	return ui.col({{ grow = 1 }}, {{ ui.video({{ key = "clip", file = {{ path = "/tmp/demo.mp4" }} }}) }})
end }}"#
        );
        let mut window = Window::screen("player", &source);
        window.frames(3);
        window.update(|world| {
            let by = Change::put(path(&["t", "by"]), Data::from("the clock"));
            world.scripts.apply(vec![by]);
        });
        window.frames(3);
        assert_eq!(asked(&mut window), [], "{when}");
        let problems = problems(&mut window);
        assert!(
            problems
                .iter()
                .any(|p| p.contains("allowed only from the person's own press or key")),
            "{when}: {problems:?}"
        );
    }
}

fn assert_refused_to_play(window: &mut Window) {
    assert_eq!(asked(window), []);
    let problems = problems(window);
    let refused = "allowed only from the person's own press or key";
    assert!(problems.iter().any(|p| p.contains(refused)), "{problems:?}");
}

/// Sends a press on the part `key` as the app sends an agent's.
fn agent_presses(window: &mut Window, key: &str) {
    let part = part_key("player", key);
    let (x, y) = window.rt.find(&part).unwrap();
    window.update_tx(|_, tx| {
        let _tag = rune::input_tag::scope(Some("r1".into()));
        tx.press_in(part, [x, y]);
    });
    window.frames(1);
}

#[test]
fn an_agents_press_moves_a_video_but_does_not_start_it() {
    let mut window = player();
    agent_presses(&mut window, "start");
    assert_refused_to_play(&mut window);
    agent_presses(&mut window, "play");
    answer_the_store(&mut window);
    assert_refused_to_play(&mut window);

    agent_presses(&mut window, "move");
    assert!(asked(&mut window).contains(&VideoAct::Seek(12.5)));
    press(&mut window, "start");
    assert_eq!(asked(&mut window), [VideoAct::Play]);
}

#[test]
fn a_call_from_a_frame_that_changes_nothing_else_still_reaches_the_video() {
    let source = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
return {
	frame = function()
		attn.everyFrame(false)
		attn.video("clip"):pause()
	end,
	render = function()
		return ui.col({ grow = 1 }, {
			ui.video({ key = "clip", file = { path = "/tmp/demo.mp4" } }),
			ui.button({ key = "go", label = "Go", onPress = function() attn.everyFrame(true) end }),
		})
	end,
}"#;
    let mut window = Window::screen("player", source);
    window.frames(2);
    press(&mut window, "go");
    window.frames(3);
    assert_eq!(asked(&mut window), [VideoAct::Pause]);
}

/// The phone never takes what a script asks, so a call kept there would keep it awake.
#[test]
fn a_call_where_the_host_plays_no_videos_leaves_nothing_to_do() {
    let mut window = player();
    window.update(|world| {
        world.scripts.play_no_videos(Some(NoVideos {
            said: "Videos play on a computer",
            opens_elsewhere: false,
        }));
    });
    window.frames(2);
    press(&mut window, "start");
    answer_the_store(&mut window);
    press(&mut window, "move");
    assert_eq!(asked(&mut window), []);
}

#[test]
fn a_drag_that_the_screen_cuts_short_lets_go_and_the_line_follows_the_video_again() {
    let source = r#"
local ui = require("@rune/ui")
local attn = require("@attn/attn")
local clip = attn.video("clip")
return { render = function()
	local speed = clip:status().speed
	return ui.col({ grow = 1 }, {
		ui.video({ key = "clip", file = { path = "/tmp/demo.mp4" } }),
		ui.row({ w = 212 }, {
			if speed ~= 0.5 then ui.slider({ key = "position", video = "clip", label = "Position", disabled = speed == 2 }) else ui.text("none"),
		}),
	})
end }"#;
    let fast = |speed| VideoNow {
        speed,
        ..playing(5.0)
    };
    for (how, cut) in [
        ("the video loads again", VideoNow::default()),
        ("the slider is disabled", fast(2.0)),
        ("the slider is gone", fast(0.5)),
    ] {
        let mut window = Window::screen("player", source);
        window.frames(2);
        give(&mut window, playing(5.0));
        let (x, y) = window.rt.find(&part_key("player", "position")).unwrap();
        window.rt.pointer_down(x, y);
        window.rt.pointer_move(x + 60.0, y);
        window.frames(1);
        let loads = cut.stage == VideoStage::Loading;
        give(&mut window, cut);
        window.frames(1);
        window.rt.pointer_up(x + 60.0, y);
        window.frames(1);
        let acts = asked(&mut window);
        let let_go = matches!(acts.last(), Some(VideoAct::Drag { lets_go: true, .. }));
        assert!(let_go || loads, "{how}: {acts:?}");

        give(&mut window, playing(5.0));
        window.frames(1);
        assert!((share(&window) - 0.25).abs() < 0.01, "{how}");
    }
}

#[test]
fn a_video_the_screen_no_longer_draws_reads_as_loading_and_hears_nothing() {
    let mut window = player();
    give(&mut window, playing(3.0));
    press(&mut window, "hide");
    window.frames(1);
    let drawn = window.world().scripts.videos(&"player".to_owned());
    assert_eq!(drawn.unwrap(), []);
    assert!(said(&window).contains("loading rests at 0 of ?"));
    press(&mut window, "move");
    assert_eq!(asked(&mut window), []);
}

#[test]
fn a_failed_video_says_why_and_attns_own_button_tries_again() {
    let mut window = player();
    let failed = VideoNow {
        stage: VideoStage::Failed("the file is gone".into()),
        ..VideoNow::default()
    };
    give(&mut window, failed);
    let now = said(&window);
    assert!(now.contains("Could not play this video: the file is gone") && now.contains("failed"));
    press(&mut window, "clip.retry");
    assert_eq!(asked(&mut window), [VideoAct::TryAgain]);
}

#[test]
fn a_video_or_its_slider_without_what_it_needs_says_so() {
    let clip = r#"ui.video({ key = "clip", file = { path = "/tmp/demo.mp4" } })"#;
    for (parts, says) in [
        (
            r#"ui.video({ file = { path = "/a.mp4" } })"#.to_owned(),
            "ui.video: needs a key",
        ),
        (
            r#"ui.video({ key = "clip" })"#.to_owned(),
            "ui.video: needs file, such as attn.subject()",
        ),
        (
            r#"ui.video({ key = "clip", file = { path = "demo.mp4" } })"#.to_owned(),
            "ui.video: needs file.path as a full path",
        ),
        (
            format!("{clip}, {clip}"),
            "ui.video: duplicate key \"clip\"",
        ),
        (
            r#"ui.slider({ key = "s", label = "S", video = "clip", value = 0 })"#.to_owned(),
            "ui.slider: takes video or value, not both",
        ),
        (
            r#"ui.slider({ key = "s", label = "S", video = "clip", onChange = print })"#.to_owned(),
            "ui.slider: takes video or onChange, not both",
        ),
    ] {
        let source = format!(
            "local ui = require(\"@rune/ui\")\nreturn {{ render = function() return ui.col({{}}, {{ {parts} }}) end }}"
        );
        let mut window = Window::screen("player", &source);
        window.frames(2);
        let problems = problems(&mut window);
        assert!(
            problems.iter().any(|p| p.contains(says)),
            "{parts}: {problems:?}"
        );
    }
}
