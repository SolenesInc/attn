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
    says, show, shown, start, start_away_from_home, start_opened_by_a, typed,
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

/// A reply box: keeps the text it hears, says each paste, and clears on Backspace.
pub(super) const DRAFT: &str = r#"
local ui = require("@rune/ui")
local draft, pastes = "", 0
local function onText(e)
	draft ..= e.text
	if e.paste then pastes += 1 end
end
local function onKey(e)
	if e.name == "Backspace" then draft = "" end
end
return {
	render = function()
		return ui.keys({ keys = { { "Backspace", "" } }, onKey = onKey, onText = onText }, {
			ui.text(`draft [{draft}] {pastes} pastes`),
		})
	end,
}
"#;

/// A reply box that takes pasted screenshots: says each image it hears, or why it has none, and
/// hands the image's file to the view's sync.
const SNAP: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
local said = "no image"
local function onPaste(e)
	if e.error then
		said = `no {e.kind}: {e.error}`
		return
	end
	said = `{e.kind} {e.width}x{e.height}`
	tile.run("sync", e.path)
end
return {
	render = function()
		return ui.keys({ keys = {}, onText = function() end, onPaste = onPaste }, {
			ui.text(said),
		})
	end,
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

#[test]
fn a_changed_value_costs_the_window_one_commit_that_draws_what_the_script_heard() {
    let source = COUNTS_CHANGES.replace("ANIMATES", "false");
    let mut world = start();
    show(&mut world, scripted(&source, two_cards()));
    world.advance(Duration::from_secs(1));
    let commits = world.runtime().stats.commits;

    let three = json!([{"id": "c-1"}, {"id": "c-2"}, {"id": "c-3"}]);
    show(&mut world, scripted(&source, three));
    world.advance(Duration::from_secs(1));
    assert!(says(&world, "last 3 cards"), "{:#?}", shown(&world));
    assert_eq!(
        world.runtime().stats.commits - commits,
        1,
        "a changed value the script heard cost more than one commit"
    );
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
fn a_scripted_view_draws_from_its_values_draws_again_when_they_change_and_rests_while_still() {
    let mut world = start();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    assert!(says(&world, "v1: 2 cards"), "{:#?}", shown(&world));

    let three = json!([{"id": "c-1"}, {"id": "c-2"}, {"id": "c-3"}]);
    show(&mut world, scripted(&cards("v1"), three));
    assert!(says(&world, "v1: 3 cards"), "{:#?}", shown(&world));

    world.advance(Duration::from_secs(1));
    assert!(
        world.runtime_rests_for(Duration::from_secs(50)),
        "the window repaints while the tile is still: animating {}, wakes at {:?}",
        world.runtime().animating,
        world.runtime().wake_deadline()
    );
}

#[test]
fn a_scripts_answer_and_command_reach_the_home_and_the_answer_comes_back_ready_to_send() {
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
    assert!(world.screen().find(send).is_some(), "{:#?}", shown(&world));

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

    press_action(&mut world, &Action::MarkdownSendAnnotations);
    assert_eq!(world.daemon.sent_of("view_send").len(), 1);
}

#[test]
fn the_tile_holding_the_keyboard_hears_keys_until_escape_and_attns_chords_stay_attns() {
    let mut world = start();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    typed(&mut world, "a");
    assert!(says(&world, "1 keys"), "{:#?}", shown(&world));
    assert!(
        !input_method_on(&world),
        "an input method would swallow the keys of a tile without onText"
    );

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

/// The scripted view tile `m` popped out into a window of its own, beside its neighbor `n`.
pub(super) fn popped_out() -> Desktop {
    desktop(row(vec![tile("n", NEIGHBOR), popped_out_m()]), "n")
}

fn popped_out_m() -> Value {
    let mut m = tile("m", VIEW);
    m["window"] = json!({"x": 600.0, "y": 20.0, "width": 700.0, "height": 500.0});
    m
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
fn a_popped_out_tile_moved_to_another_desktop_keeps_its_script_running() {
    let mut world = start_on(popped_out());
    show(&mut world, scripted(AWAY, two_cards()));
    let window = world.tile_windows().remove(0).key;
    frames(&mut world, 10);
    let count = |world: &World| -> u64 {
        let said = said_in_window(world, &window);
        (said.split_once(" frames"))
            .and_then(|(count, _)| count.split_whitespace().last()?.parse().ok())
            .unwrap_or_else(|| panic!("the popped-out tile counts no frames: {said:?}"))
    };
    let before = count(&world);
    assert!(before >= 10, "{before}");

    let [n, m] = [tile("n", NEIGHBOR), popped_out_m()];
    let mut to = desktop(m, "m");
    to.id = "work/desktop_2".into();
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: profile(),
        desktops: vec![desktop(n, "n"), to.clone()],
        moved_leaves: Some(vec![LeafMoved {
            from_desktop_id: DESKTOP.into(),
            from_leaf_id: "m".into(),
            to_desktop_id: to.id.clone(),
            to_leaf_id: "m".into(),
        }]),
        ..ProfileArrangementChangedMessage::new()
    });
    world.daemon.emit(DesktopTileContentMessage {
        desktop_id: to.id,
        ..content(Some(scripted(AWAY, two_cards())), None)
    });
    world.settle();
    frames(&mut world, 2);
    assert!(
        count(&world) > before,
        "{:?}",
        said_in_window(&world, &window)
    );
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

fn alt(text: &str) -> rune::KeyEvent {
    rune::KeyEvent {
        key: Key::Text(text.into()),
        mods: rune::Mods {
            alt: true,
            ..rune::Mods::default()
        },
    }
}

#[test]
fn the_tile_holding_the_keyboard_hears_typed_composed_option_and_pasted_text() {
    let mut world = start();
    show(&mut world, scripted(DRAFT, two_cards()));
    world.settle();
    assert!(
        input_method_on(&world),
        "dead keys compose only with the input method on"
    );
    typed(&mut world, "Hi ");
    for composed in ["'", "é", "ã", "ç"] {
        world.gesture(|app| app.runtime.ime(rune::Ime::Commit(composed.into())));
    }
    for option in ["å", "ä", "ö"] {
        world.gesture(|app| app.key(alt(option)));
    }
    world.settle();
    assert!(
        says(&world, "draft [Hi 'éãçåäö] 0 pastes"),
        "{:#?}",
        shown(&world)
    );

    world.clipboard.set_text("ok 👍");
    world.gesture(|app| app.press("mod+v"));
    world.settle();
    assert!(
        says(&world, "draft [Hi 'éãçåäöok 👍] 1 pastes"),
        "{:#?}",
        shown(&world)
    );

    press(&mut world, Key::Backspace);
    assert!(says(&world, "draft [] 1 pastes"), "{:#?}", shown(&world));
}

#[test]
fn text_stays_out_of_the_tile_after_escape() {
    let mut world = start();
    show(&mut world, scripted(DRAFT, two_cards()));
    press(&mut world, Key::Escape);
    typed(&mut world, "x");
    world.gesture(|app| app.runtime.ime(rune::Ime::Commit("é".into())));
    world.clipboard.set_text("p");
    world.gesture(|app| app.press("mod+v"));
    world.settle();
    assert!(
        says(&world, "draft [] 0 pastes"),
        "text reached the tile after Escape: {:#?}",
        shown(&world)
    );
    assert!(
        !input_method_on(&world),
        "the input method stayed on after Escape"
    );

    press(&mut world, Key::Enter);
    world.settle();
    assert!(
        input_method_on(&world),
        "↩ back into the tile left the input method off"
    );
}

fn input_method_on(world: &World) -> bool {
    world.runtime().ime_area.is_some()
}

/// A 3×2 picture, as a screenshot puts one on the clipboard.
pub(crate) fn screenshot() -> rune::ClipboardImage {
    let rgba: Vec<u8> = (0..24).map(|i| i * 10).collect();
    rune::ClipboardImage::from_rgba(3, 2, &rgba).unwrap()
}

pub(crate) fn paste_screenshot(world: &mut World) {
    world
        .clipboard
        .set_content(rune::ClipboardContent::new("").with_image(screenshot()));
    world.gesture(|app| app.press("mod+v"));
    world.settle();
}

#[test]
fn a_pasted_screenshot_reaches_the_script_as_a_png_file_its_command_can_read() {
    let mut world = start();
    show(&mut world, scripted(SNAP, two_cards()));
    paste_screenshot(&mut world);
    assert!(says(&world, "image 3x2"), "{:#?}", shown(&world));

    let runs = world.daemon.sent_of("view_run");
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0]["command"], json!("sync"));
    let path = std::path::PathBuf::from(runs[0]["text"].as_str().unwrap());
    let written = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(written, screenshot().png(), "{}", path.display());
    assert_eq!(path.extension().unwrap(), "png");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let folder = std::fs::metadata(path.parent().unwrap()).unwrap();
        assert_eq!(folder.permissions().mode() & 0o777, 0o700);
    }
}

#[test]
fn a_screenshot_stays_out_of_the_tile_after_escape_and_out_of_a_view_on_another_machine() {
    let mut world = start();
    show(&mut world, scripted(SNAP, two_cards()));
    press(&mut world, Key::Escape);
    paste_screenshot(&mut world);
    assert!(says(&world, "no image"), "{:#?}", shown(&world));

    let mut away = content(Some(scripted(SNAP, two_cards())), None);
    away.host = Some("studio".into());
    world.daemon.emit(away);
    world.settle();
    press(&mut world, Key::Enter);
    paste_screenshot(&mut world);
    assert!(
        says(
            &world,
            "no image: the image stays on this machine, and the view is on studio"
        ),
        "{:#?}",
        shown(&world)
    );
    assert!(world.daemon.sent_of("view_run").is_empty());
}

#[test]
fn with_the_home_on_another_machine_a_screenshot_reaches_only_a_view_on_the_apps_machine() {
    let mut world = start_away_from_home();
    show(&mut world, scripted(SNAP, two_cards()));
    paste_screenshot(&mut world);
    assert!(
        says(
            &world,
            "no image: the image stays on this machine, and the view is on oma"
        ),
        "{:#?}",
        shown(&world)
    );
    assert!(world.daemon.sent_of("view_run").is_empty());

    let mut here = content(Some(scripted(SNAP, two_cards())), None);
    here.host = Some("mac-1".into());
    world.daemon.emit(here);
    world.settle();
    paste_screenshot(&mut world);
    assert!(says(&world, "image 3x2"), "{:#?}", shown(&world));
    let runs = world.daemon.sent_of("view_run");
    assert_eq!(runs.len(), 1, "{runs:?}");
    let path = std::path::PathBuf::from(runs[0]["text"].as_str().unwrap());
    let written = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(written, screenshot().png(), "{}", path.display());
    assert!(world.runtime_is_at_rest());
}
