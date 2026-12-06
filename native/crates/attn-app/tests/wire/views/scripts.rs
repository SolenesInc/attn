//! Scripted views: the tile script draws the whole tile from the view's values, reaches the home
//! through the view's answers and commands, takes the keyboard its tile holds, and runs only
//! while its tile is on screen.

use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    Desktop, DesktopTileContentMessage, InitialStateMessage, LeafMoved, Profile,
    ProfileArrangementChangedMessage, ViewAnswer, ViewDocument, ViewPart, ViewRunCommand,
    ViewSource, ViewValues,
};
use attn_testkit::tree::{below, row};
use attn_testkit::{Daemon, Target, World};
use rune::Key;
use serde_json::{Value, json};

use super::{
    COMMANDS, DESKTOP, VIEW, content, given, home_keeps_answers, parts_of, press, press_action,
    says, show, shown, start, start_opened_by_a, typed,
};

const FRAME: Duration = Duration::from_millis(16);

/// Counts the cards the view gives it and the keys it hears, gives an answer on a and runs the
/// view's sync on r.
const CARDS: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
local heard = 0
local function onKey(e)
	heard += 1
	if e.name == "a" then tile.answer("move", { card = "c-1", column = 2 }) end
	if e.name == "r" then tile.run("sync", "from the tile") end
end
return {
	render = function()
		local move = tile.answers().move
		local moved = if move then `, moved to {move.column}` else ""
		return ui.keys({ keys = { { "a", "" }, { "r", "" }, { "Escape", "" } }, onKey = onKey }, {
			ui.text(`VERSION: {#tile.value("cards")} cards, {heard} keys{moved}`),
		})
	end,
}
"#;

/// Says whether its canvas has a size yet, which a script learns once its tile is laid out and
/// it hears the tile's box.
const SIZED: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
local cv = tile.canvas("plot")
return {
	render = function()
		local said = if cv:size() > 0 then "drawn" else "blank"
		return ui.col({}, { ui.text(`VERSION: {said}`), ui.canvas({ draw = "plot", w = "full", h = 40 }) })
	end,
}
"#;

/// Counts its frames, and says how long it was away and at which frame it came back.
const AWAY: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
local frames = 0
local back = "never away"
tile.animate(true)
tile.changed:Connect(function(name, what)
	if name == "shown" then back = `back after {math.floor(what.away)} s at frame {frames}` end
end)
return {
	frame = function() frames += 1 end,
	render = function() return ui.text(`{frames} frames, {back}`) end,
}
"#;

const PLAIN: &str = r#"
local ui = require("@rune/ui")
return {
	render = function() return ui.text("nothing to focus") end,
}
"#;

/// Reads a field of nothing on line 5 each time it renders.
const BROKEN: &str = r#"
local ui = require("@rune/ui")
return function()
	local card = nil
	return ui.text(card.title)
end
"#;

/// Moves a live value each frame and says its tree is unchanged until frame 60.
const GLIDING: &str = r##"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
local at = ui.live(0, 0)
local frames = 0
tile.animate(true)
return {
	frame = function()
		frames += 1
		at:set(frames, 0)
		if frames < 60 then return false end
		return nil
	end,
	render = function()
		return ui.col({}, {
			ui.text(`{frames} frames`),
			ui.box({ w = 10, h = 10, fill = "#00ff00", offset = at }),
		})
	end,
}
"##;

const ENDLESS: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
tile.animate(true)
return {
	frame = function() while true do end end,
	render = function() return ui.text("spinning") end,
}
"#;

/// Says how many changes it heard, the card count the last change of its cards carried, and how
/// many frames it ran. With ANIMATES it asks for frames on each change of its cards, until its
/// frames reach a multiple of 30.
const COUNTS_CHANGES: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
local heard, last, frames = 0, "none", 0
tile.changed:Connect(function(name, value)
	heard += 1
	if name == "cards" then
		last = tostring(#value)
		if ANIMATES then tile.animate(true) end
	end
end)
return {
	frame = function()
		frames += 1
		if frames % 30 == 0 then tile.animate(false) end
		return true
	end,
	render = function() return ui.text(`{heard} changes, last {last} cards, {frames} frames`) end,
}
"#;

#[test]
fn a_tile_that_exports_frame_draws_what_it_heard_of_a_changed_value_whether_or_not_it_animates() {
    for animates in [false, true] {
        let source = COUNTS_CHANGES.replace("ANIMATES", &animates.to_string());
        let mut world = start();
        show(&mut world, scripted(&source, two_cards()));
        world.advance(Duration::from_secs(1));

        let three = json!([{"id": "c-1"}, {"id": "c-2"}, {"id": "c-3"}]);
        show(&mut world, scripted(&source, three));
        assert!(
            says(&world, "last 3 cards"),
            "animates {animates}: the tile does not draw the change it heard: {:#?}",
            shown(&world)
        );
        if animates {
            assert!(
                !world.runtime_rests_for(Duration::from_secs(50)),
                "the window gives no frame to the tile that asked for frames"
            );
            frames(&mut world, 40);
            assert!(says(&world, "30 frames"), "{:#?}", shown(&world));
        }
        assert!(
            world.runtime_rests_for(Duration::from_secs(50)),
            "animates {animates}: the window repaints after the change"
        );
    }
}

pub(super) fn cards(version: &str) -> String {
    CARDS.replace("VERSION", version)
}

fn script(source: &str) -> ViewPart {
    serde_json::from_value(json!({
        "name": "script",
        "line": 7,
        "script": {"file": "tile.luau", "source": source},
    }))
    .unwrap()
}

/// A view that draws its tile from `source`, with `cards` as its `cards` and the view's
/// commands started.
pub(super) fn scripted(source: &str, cards: Value) -> ViewDocument {
    let mut parts: Vec<ViewPart> = (parts_of(COMMANDS).into_iter())
        .filter(|part| part.commands.is_some())
        .collect();
    parts.push(script(source));
    ViewDocument {
        language: 1,
        parts,
        sources: vec![ViewSource {
            id: "cards.json".into(),
            kind: "file".into(),
            data: true,
            r#as: Some("cards".into()),
            state: "ok".into(),
            ..ViewSource::default()
        }],
        values: vec![ViewValues {
            source: "cards.json".into(),
            kind: "file".into(),
            values: cards,
        }],
        commands: vec![ViewRunCommand {
            line: "sync: scripts/sync.sh".into(),
            name: Some("sync".into()),
            script_sha256: "7a2c".into(),
            state: "started".into(),
            ..ViewRunCommand::default()
        }],
        ..ViewDocument::default()
    }
}

pub(super) fn two_cards() -> Value {
    json!([{"id": "c-1"}, {"id": "c-2"}])
}

fn frames(world: &mut World, n: usize) {
    for _ in 0..n {
        world.advance(FRAME);
    }
}

/// The number the tile says just before `what`.
fn counted(world: &World, tile: &str, what: &str) -> u64 {
    let said = shown_in(world, tile).join(" ");
    let at = said
        .find(what)
        .unwrap_or_else(|| panic!("{what:?} is not said in {said:?}"));
    let digits: String = said[..at]
        .trim_end()
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.chars().rev().collect::<String>().parse().unwrap()
}

pub(super) fn shown_in(world: &World, tile: &str) -> Vec<String> {
    world
        .screen()
        .descendants(attn_testkit::Target::key(format!("tile.{tile}")))
        .into_iter()
        .flat_map(|n| [n.name, n.value])
        .flatten()
        .collect()
}

#[test]
fn a_scripted_view_draws_from_its_values_and_draws_again_when_they_change() {
    let mut world = start();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    assert!(says(&world, "v1: 2 cards"), "{:#?}", shown(&world));

    let three = json!([{"id": "c-1"}, {"id": "c-2"}, {"id": "c-3"}]);
    show(&mut world, scripted(&cards("v1"), three));
    assert!(says(&world, "v1: 3 cards"), "{:#?}", shown(&world));
}

#[test]
fn a_scripted_view_is_named_by_its_title_and_draws_only_its_script() {
    let mut world = start();
    world.daemon.emit(DesktopTileContentMessage {
        content: "<!-- attn-view 1 -->\n# Board\n\n:::script file=\"tile.luau\"\n:::\n".into(),
        ..content(Some(scripted(&cards("v1"), two_cards())), None)
    });
    world.settle();

    let screen = world.screen();
    let frame = screen.get(Target::key("tile.m")).name;
    let row = (screen.get(Target::key("sidebar.tile.work/desktop_1.m"))).name;
    assert_eq!(
        (frame.as_deref(), row.as_deref()),
        (Some("Board"), Some("Open Board"))
    );
    let body = shown_in(&world, "m.view");
    assert!(body.iter().any(|t| t.contains("v1: 2 cards")), "{body:#?}");
    assert!(!body.iter().any(|t| t.contains("Board")), "{body:#?}");
}

#[test]
fn a_scripts_answer_and_command_reach_the_home_and_the_answer_comes_back_to_it() {
    let mut world = start();
    let view = scripted(&cards("v1"), two_cards());
    home_keeps_answers(&world, &view);
    show(&mut world, view);

    typed(&mut world, "a");
    let answers: Vec<(Option<String>, Option<String>)> = (given(&world).into_iter())
        .map(|ViewAnswer { part, text, .. }| (part, text))
        .collect();
    assert_eq!(
        answers,
        vec![(
            Some("move".into()),
            Some(r#"{"card":"c-1","column":2}"#.into())
        )]
    );
    assert!(says(&world, "moved to 2"), "{:#?}", shown(&world));

    typed(&mut world, "r");
    let runs = world.daemon.sent_of("view_run");
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(
        (
            &runs[0]["tile_id"],
            &runs[0]["command"],
            &runs[0]["text"],
            &runs[0]["part"]
        ),
        (
            &json!("m"),
            &json!("sync"),
            &json!("from the tile"),
            &json!(7)
        )
    );
}

#[test]
fn the_tile_holding_the_keyboard_hears_keys_until_escape_and_attns_chords_stay_attns() {
    let mut world = start();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    typed(&mut world, "a");
    assert!(says(&world, "1 keys"), "{:#?}", shown(&world));

    let palette = super::super::palette::chord(Action::UiCommandPalette);
    world.gesture(|app| app.key(palette));
    world.settle();
    assert!(
        world.screen().find(Target::key("palette.dialog")).is_some(),
        "attn's palette chord did not reach attn"
    );
    press(&mut world, Key::Escape);
    world.settle();
    assert!(
        says(&world, "1 keys"),
        "the tile heard attn's chord: {:#?}",
        shown(&world)
    );

    press(&mut world, Key::Escape);
    typed(&mut world, "a");
    assert!(
        says(&world, "1 keys"),
        "Escape left the tile: {:#?}",
        shown(&world)
    );

    press(&mut world, Key::Enter);
    typed(&mut world, "a");
    assert!(
        says(&world, "2 keys"),
        "↩ went back in: {:#?}",
        shown(&world)
    );
}

#[test]
fn a_still_scripted_tile_leaves_the_window_at_rest() {
    let mut world = start();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_rests_for(Duration::from_secs(50)),
        "the window repaints while the tile is still: animating {}, wakes at {:?}",
        world.runtime().animating,
        world.runtime().wake_deadline()
    );
}

#[test]
fn a_tile_with_nothing_to_focus_holding_the_keyboard_commits_nothing_on_frames() {
    let mut world = start();
    show(&mut world, scripted(PLAIN, two_cards()));
    frames(&mut world, 5);
    let commits = world.runtime().stats.commits;
    frames(&mut world, 30);
    assert_eq!(
        world.runtime().stats.commits,
        commits,
        "the window commits on frames while the tile holds the keyboard"
    );
}

#[test]
fn a_tile_whose_frame_says_its_tree_is_unchanged_moves_with_no_commit() {
    let mut world = start();
    show(&mut world, scripted(GLIDING, two_cards()));
    frames(&mut world, 5);
    let commits = world.runtime().stats.commits;
    frames(&mut world, 10);
    assert_eq!(
        world.runtime().stats.commits,
        commits,
        "the window commits on frames that change only live values"
    );
    frames(&mut world, 60);
    assert!(counted(&world, "m", "frames") >= 60, "{:#?}", shown(&world));
}

#[test]
fn a_hidden_tile_runs_no_entry_and_hears_how_long_it_was_away() {
    let mut world = start();
    show(&mut world, scripted(AWAY, two_cards()));
    frames(&mut world, 10);
    let before = counted(&world, "m", "frames");
    assert!(before >= 10, "{:#?}", shown(&world));

    world.cover(true);
    world.advance(Duration::from_secs(5));
    assert!(
        world.runtime_rests_for(Duration::from_secs(50)),
        "a hidden tile keeps the window drawing"
    );
    world.cover(false);
    frames(&mut world, 2);
    let back = format!("back after 5 s at frame {before}");
    assert!(
        says(&world, &back),
        "{back:?} is not said in {:#?}",
        shown(&world)
    );
}

#[test]
fn an_edited_script_starts_the_tile_again() {
    let mut world = start();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    show(&mut world, scripted(&cards("v2"), two_cards()));
    assert!(says(&world, "v2: 2 cards, 0 keys"), "{:#?}", shown(&world));
    typed(&mut world, "a");
    assert!(says(&world, "v2: 2 cards, 1 keys"), "{:#?}", shown(&world));
    show(&mut world, scripted(&cards("v3"), two_cards()));
    assert!(says(&world, "v3: 2 cards, 0 keys"), "{:#?}", shown(&world));
}

#[test]
fn an_edited_script_hears_its_tiles_box_and_draws_as_the_first_did() {
    let mut world = start();
    show(
        &mut world,
        scripted(&SIZED.replace("VERSION", "v1"), two_cards()),
    );
    assert!(says(&world, "v1: drawn"), "{:#?}", shown(&world));
    show(
        &mut world,
        scripted(&SIZED.replace("VERSION", "v2"), two_cards()),
    );
    assert!(says(&world, "v2: drawn"), "{:#?}", shown(&world));
    assert!(world.runtime_is_at_rest());
}

pub(super) fn tile(id: &str, path: &str) -> Value {
    json!({
        "type": "tile",
        "tile_id": id,
        "tile_kind": "markdown",
        "tile_params": json!({ "path": path }).to_string(),
    })
}

fn profile() -> Profile {
    Profile {
        id: "work".into(),
        name: "Work".into(),
        current_desktop_id: DESKTOP.into(),
        ..Profile::default()
    }
}

pub(super) fn desktop(tree: Value, active: &str) -> Desktop {
    Desktop {
        id: DESKTOP.into(),
        profile_id: "work".into(),
        name: "Desktop 1".into(),
        shortcut_slot: Some(1),
        order_key: "1".into(),
        tree_json: tree.to_string(),
        active_pane_id: active.into(),
        revision: 1,
        ..Desktop::default()
    }
}

pub(super) fn start_on(desktop: Desktop) -> World {
    let daemon = Daemon::scripted().state(InitialStateMessage {
        selected_profile_id: Some("work".into()),
        profiles: Some(vec![profile()]),
        desktops: Some(vec![desktop]),
        ..InitialStateMessage::new()
    });
    let mut world = World::start_sized(daemon, (1600.0, 1400.0));
    world.open_desktop();
    world
}

/// The scripted view tile `m` and its neighbor `n`, side by side.
fn start_two() -> World {
    start_on(desktop(
        row(vec![tile("m", VIEW), tile("n", NEIGHBOR)]),
        "m",
    ))
}

/// The scripted view tile `m` above its neighbor `n` in an accordion stack that opens `open`.
fn stacked(open: &str) -> Desktop {
    let mut tree = below(tile("m", VIEW), tile("n", NEIGHBOR));
    tree["children"][0]["accordion"] = true.into();
    desktop(tree, open)
}

fn arrange(world: &mut World, desktop: Desktop) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![desktop],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

pub(super) const NEIGHBOR: &str = "/work/a/release/neighbor.md";

#[test]
fn a_tile_that_never_returns_is_stopped_while_its_neighbor_draws_on() {
    let mut world = start_two();
    world
        .daemon
        .emit(content(Some(scripted(ENDLESS, two_cards())), None));
    let mut neighbor = content(Some(scripted(AWAY, two_cards())), None);
    neighbor.tile_id = "n".into();
    neighbor.path = NEIGHBOR.into();
    world.daemon.emit(neighbor);
    world.settle();

    frames(&mut world, 20);
    let stopped = shown_in(&world, "m").join(" ");
    assert!(
        stopped.contains("attn stopped this tile"),
        "the endless tile still runs: {stopped:?}"
    );
    let before = counted(&world, "n", "frames");
    frames(&mut world, 30);
    assert!(
        counted(&world, "n", "frames") >= before + 30,
        "the neighbor stopped drawing: {:#?}",
        shown_in(&world, "n")
    );
}

#[test]
fn a_tile_folded_in_an_accordion_stack_runs_no_entry_and_hears_how_long_it_was_folded() {
    let mut world = start_on(stacked("m"));
    show(&mut world, scripted(AWAY, two_cards()));
    frames(&mut world, 10);
    let before = counted(&world, "m", "frames");
    assert!(before >= 10, "{:#?}", shown(&world));

    arrange(&mut world, stacked("n"));
    world.advance(Duration::from_secs(5));
    assert!(
        world.runtime_rests_for(Duration::from_secs(50)),
        "a folded tile keeps the window drawing"
    );
    arrange(&mut world, stacked("m"));
    frames(&mut world, 2);
    let said = shown_in(&world, "m").join(" ");
    let back_at: u64 = (said.split_once("back after 5 s at frame "))
        .and_then(|(_, rest)| rest.split_whitespace().next()?.parse().ok())
        .unwrap_or_else(|| panic!("the tile did not hear it was folded 5 s: {said:?}"));
    assert!(
        back_at <= before + 1,
        "the tile ran frames while folded, past the one its fold landed in: {said:?}"
    );
}

/// The scripted view tile `m` popped out into a window of its own, beside its neighbor `n`.
pub(super) fn popped_out() -> Desktop {
    let mut m = tile("m", VIEW);
    m["window"] = json!({"x": 600.0, "y": 20.0, "width": 700.0, "height": 500.0});
    desktop(row(vec![tile("n", NEIGHBOR), m]), "n")
}

pub(super) fn said_in_window(world: &World, window: &str) -> String {
    (world
        .tile_screen(window)
        .descendants(Target::key("tile.m"))
        .into_iter())
    .flat_map(|n| [n.name, n.value])
    .flatten()
    .collect::<Vec<_>>()
    .join(" ")
}

#[test]
fn a_popped_out_tile_whose_window_is_off_screen_runs_no_entry_and_hears_how_long_it_was_away() {
    let mut world = start_on(popped_out());
    show(&mut world, scripted(AWAY, two_cards()));
    let window = world.tile_windows().remove(0).key;
    frames(&mut world, 10);
    let said = said_in_window(&world, &window);
    let before: u64 = (said.split_once(" frames"))
        .and_then(|(count, _)| count.split_whitespace().last()?.parse().ok())
        .unwrap_or_else(|| panic!("the popped-out tile counts no frames: {said:?}"));
    assert!(before >= 10, "{said:?}");

    world.cover_tile_window(&window, true);
    world.advance(Duration::from_secs(5));
    assert!(
        world.tile_windows_are_at_rest(),
        "an off-screen tile window keeps drawing"
    );
    world.cover_tile_window(&window, false);
    frames(&mut world, 2);
    let back = format!("back after 5 s at frame {before}");
    let said = said_in_window(&world, &window);
    assert!(said.contains(&back), "{back:?} is not said in {said:?}");
}

#[test]
fn a_tile_under_a_surface_that_holds_the_window_runs_no_entry_and_hears_how_long_it_was_away() {
    let dispatch = |world: &mut World, action: &Action| {
        world.gesture(|app| {
            app.update(|state, tx| {
                attn_app::dispatch(state, action.clone(), tx);
            })
        });
    };
    let docked_garden = [Action::BoardOpen];
    for (before_it, surface) in [
        (&[][..], Action::SessionsOpen),
        (&[], Action::NotebookOpenFullscreen),
        (&[], Action::OpenCrew),
        (&[], Action::ShowAsks { ask: None }),
        (&docked_garden, Action::BoardOpen),
    ] {
        let mut world = start();
        show(&mut world, scripted(AWAY, two_cards()));
        frames(&mut world, 10);
        for action in before_it {
            dispatch(&mut world, action);
        }
        let before = counted(&world, "m", "frames");

        dispatch(&mut world, &surface);
        world.advance(Duration::from_secs(5));
        world.gesture(|app| {
            app.key(rune::KeyEvent {
                key: Key::Escape,
                mods: rune::Mods::default(),
            })
        });
        frames(&mut world, 2);
        let named = surface.id();
        assert!(
            world.screen().find(Target::key("tile.m")).is_some(),
            "{named} still holds the window"
        );
        let back = format!("back after 5 s at frame {before}");
        assert!(
            says(&world, &back),
            "under {named}: {back:?} is not said in {:#?}",
            shown_in(&world, "m")
        );
    }
}

#[test]
fn a_scripted_view_shown_alone_is_named_by_its_title_in_its_tab_beside_a_documents_file_name() {
    let mut world = start_two();
    world.daemon.emit(DesktopTileContentMessage {
        content: "<!-- attn-view 1 -->\n# Board\n\n:::script file=\"tile.luau\"\n:::\n".into(),
        ..content(Some(scripted(&cards("v1"), two_cards())), None)
    });
    world.daemon.emit(DesktopTileContentMessage {
        tile_id: "n".into(),
        path: NEIGHBOR.into(),
        content: "# Notes\n\nA plain document.\n".into(),
        ..content(None, None)
    });
    world.settle();

    world.gesture(|app| app.click(Target::key("tile.m.focus")));
    world.settle();
    let tabs: Vec<String> = (world.screen().all(Target::role("tab")).into_iter())
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with("review.tab."))
        })
        .filter_map(|n| n.name)
        .collect();
    assert_eq!(tabs, ["Board", "neighbor.md"]);
}

/// What the app told the home about tile `m`'s script, newest last: whether it runs it, and its
/// problem and line, or neither while it runs well.
fn reports(world: &World) -> Vec<(bool, Option<String>, Option<i64>)> {
    (world.daemon.sent_of("view_script_report").iter())
        .filter(|r| r["tile_id"] == "m")
        .map(|r| {
            (
                r["runs"] == true,
                r["problem"].as_str().map(str::to_owned),
                r["line"].as_i64(),
            )
        })
        .collect()
}

#[test]
fn the_home_hears_that_the_app_runs_a_script_why_it_failed_or_was_stopped_and_again_after_a_reconnect()
 {
    let mut world = start();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    frames(&mut world, 1);
    assert_eq!(reports(&world), [(true, None, None)]);

    show(&mut world, scripted(BROKEN, two_cards()));
    frames(&mut world, 2);
    let failed = reports(&world);
    assert!(
        matches!(failed.last(), Some((true, Some(why), Some(5))) if why.contains("tile.luau:5: attempt to index nil")),
        "{failed:?}"
    );

    show(&mut world, scripted(ENDLESS, two_cards()));
    frames(&mut world, 20);
    let stopped = reports(&world);
    assert!(
        matches!(stopped.last(), Some((true, Some(why), None)) if why.starts_with("attn stopped the tile")),
        "{stopped:?}"
    );

    show(&mut world, scripted(&cards("v1"), two_cards()));
    frames(&mut world, 1);
    assert_eq!(reports(&world).last(), Some(&(true, None, None)));

    show(&mut world, scripted(BROKEN, two_cards()));
    frames(&mut world, 2);
    let before = reports(&world).len();
    world.reconnect();
    frames(&mut world, 1);
    let again = reports(&world);
    assert_eq!(again.len(), before + 1, "{again:?}");
    assert_eq!(again.last(), again.get(before - 1), "{again:?}");
}

#[test]
fn a_tile_no_window_shows_is_reported_as_not_running_and_with_its_current_problem_once_shown_again()
{
    let mut world = start_on(stacked("m"));
    show(&mut world, scripted(&cards("v1"), two_cards()));
    frames(&mut world, 1);
    assert_eq!(reports(&world).last(), Some(&(true, None, None)));

    arrange(&mut world, stacked("n"));
    frames(&mut world, 1);
    assert_eq!(reports(&world).last(), Some(&(false, None, None)), "folded");

    show(&mut world, scripted(BROKEN, two_cards()));
    frames(&mut world, 2);
    assert_eq!(
        reports(&world).last(),
        Some(&(false, None, None)),
        "edited while folded"
    );

    arrange(&mut world, stacked("m"));
    frames(&mut world, 2);
    let shown = reports(&world);
    assert!(
        matches!(shown.last(), Some((true, Some(why), Some(5))) if why.contains("attempt to index nil")),
        "{shown:?}"
    );
}

/// Where the app told the home tile `m`'s script ran, newest last: the desktop, and whether it
/// runs there.
fn placed(world: &World) -> Vec<(String, bool)> {
    (world.daemon.sent_of("view_script_report").iter())
        .filter(|r| r["tile_id"] == "m")
        .map(|r| {
            (
                r["desktop_id"].as_str().unwrap_or_default().to_owned(),
                r["runs"] == true,
            )
        })
        .collect()
}

const HOME_DESKTOP: &str = "home/desktop_1";

/// Moves the window to the home profile, whose desktop holds a tile `m` showing the same view.
fn move_to_home(world: &mut World) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "home".into(),
            name: "Home".into(),
            current_desktop_id: HOME_DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: HOME_DESKTOP.into(),
            profile_id: "home".into(),
            ..desktop(tile("m", VIEW), "m")
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: HOME_DESKTOP.into(),
        ..content(Some(scripted(&cards("v1"), two_cards())), None)
    });
    world.settle();
    frames(world, 2);
}

#[test]
fn a_tile_of_the_same_id_in_the_profile_the_window_moves_to_starts_its_own_script() {
    let mut world = start_on(desktop(tile("m", VIEW), "m"));
    show(&mut world, scripted(&cards("v1"), two_cards()));
    typed(&mut world, "a");
    assert!(says(&world, "v1: 2 cards, 1 keys"), "{:#?}", shown(&world));

    move_to_home(&mut world);

    assert!(says(&world, "v1: 2 cards, 0 keys"), "{:#?}", shown(&world));
    assert_eq!(
        placed(&world),
        [
            (DESKTOP.to_owned(), true),
            (DESKTOP.to_owned(), false),
            (HOME_DESKTOP.to_owned(), true)
        ]
    );
}

#[test]
fn a_tile_of_the_same_id_that_drew_the_same_as_the_last_place_hears_keys_in_its_own_script() {
    let mut world = start_on(desktop(tile("m", VIEW), "m"));
    show(&mut world, scripted(&cards("v1"), two_cards()));
    frames(&mut world, 1);
    assert!(says(&world, "v1: 2 cards, 0 keys"), "{:#?}", shown(&world));

    move_to_home(&mut world);
    typed(&mut world, "a");

    assert!(says(&world, "v1: 2 cards, 1 keys"), "{:#?}", shown(&world));
}

const OTHER_DESKTOP: &str = "work/desktop_2";

/// Moves tile `m` from beside `n` to another desktop of the work profile, as the home says
/// a move.
fn move_to_other_desktop(world: &mut World) {
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            current_desktop_id: OTHER_DESKTOP.into(),
            ..profile()
        },
        desktops: vec![
            Desktop {
                revision: 2,
                ..desktop(tile("n", NEIGHBOR), "n")
            },
            Desktop {
                id: OTHER_DESKTOP.into(),
                name: "Desktop 2".into(),
                shortcut_slot: Some(2),
                order_key: "2".into(),
                ..desktop(tile("m", VIEW), "m")
            },
        ],
        moved_leaves: Some(vec![LeafMoved {
            from_desktop_id: DESKTOP.into(),
            from_leaf_id: "m".into(),
            to_desktop_id: OTHER_DESKTOP.into(),
            to_leaf_id: "m".into(),
        }]),
        ..ProfileArrangementChangedMessage::new()
    });
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: OTHER_DESKTOP.into(),
        ..content(Some(scripted(&cards("v1"), two_cards())), None)
    });
    world.settle();
    frames(world, 2);
}

#[test]
fn a_scripted_tile_moved_to_another_desktop_of_its_profile_keeps_its_script() {
    let mut world = start_two();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    typed(&mut world, "a");
    assert!(says(&world, "v1: 2 cards, 1 keys"), "{:#?}", shown(&world));

    move_to_other_desktop(&mut world);

    assert!(says(&world, "v1: 2 cards, 1 keys"), "{:#?}", shown(&world));
    assert_eq!(
        placed(&world),
        [
            (DESKTOP.to_owned(), true),
            (DESKTOP.to_owned(), false),
            (OTHER_DESKTOP.to_owned(), true)
        ]
    );
}

/// The work desktop holding `tiles` in a row, beside agent a.
fn arranged(world: &mut World, tiles: Vec<Value>, revision: i64) {
    let mut row_of = vec![attn_testkit::tree::pane("a")];
    row_of.extend(tiles);
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: "work".into(),
            name: "Work".into(),
            current_desktop_id: DESKTOP.into(),
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: DESKTOP.into(),
            profile_id: "work".into(),
            name: "Desktop 1".into(),
            shortcut_slot: Some(1),
            order_key: "1".into(),
            tree_json: row(row_of).to_string(),
            active_pane_id: "a".into(),
            panes: vec![attn_protocol::DesktopPane {
                desktop_id: DESKTOP.into(),
                pane_id: "a".into(),
                runtime_id: "r-a".into(),
                session_id: "s-a".into(),
                kind: "agent".into(),
                ..attn_protocol::DesktopPane::default()
            }],
            revision,
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
}

#[test]
fn a_script_reads_its_answer_back_after_its_tile_is_closed_and_opened_again() {
    let mut world = start();
    let view = scripted(&cards("v1"), two_cards());
    let kept = home_keeps_answers(&world, &view);
    show(&mut world, view.clone());
    typed(&mut world, "a");
    assert!(
        says(&world, "v1: 2 cards, 1 keys, moved to 2"),
        "{:#?}",
        shown(&world)
    );

    arranged(&mut world, vec![], 2);
    assert!(
        world.screen().find(Target::key("tile.m")).is_none(),
        "the tile is still open"
    );
    let tile = json!({
        "type": "tile",
        "tile_id": "m",
        "tile_kind": "markdown",
        "tile_params": json!({ "path": VIEW }).to_string(),
    });
    arranged(&mut world, vec![tile], 3);
    let answers = kept.lock().unwrap().clone();
    world.daemon.emit(content(Some(view), Some(answers)));
    world.settle();
    assert!(
        says(&world, "v1: 2 cards, 0 keys, moved to 2"),
        "a new script reads the answer the home kept: {:#?}",
        shown(&world)
    );
}

#[test]
fn a_scripted_view_an_agent_opened_offers_to_send_once_its_script_answered() {
    let mut world = start_opened_by_a();
    let view = scripted(&cards("v1"), two_cards());
    home_keeps_answers(&world, &view);
    show(&mut world, view);
    let send = Target::key("tile.m.view.send");
    assert!(
        world.screen().find(send.clone()).is_none(),
        "nothing to send yet"
    );

    typed(&mut world, "a");
    assert!(world.screen().find(send).is_some(), "{:#?}", shown(&world));
    press_action(&mut world, &attn_app::Action::MarkdownSendAnnotations);
    assert_eq!(world.daemon.sent_of("view_send").len(), 1);
}
