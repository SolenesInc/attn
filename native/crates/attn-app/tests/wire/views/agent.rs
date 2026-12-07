//! An agent sees and drives a view tile through the home: a shot is a picture of the tile alone,
//! one pixel a point, and keys, pointer moves, presses and drags reach the tile while the person keeps the
//! keyboard and the pointer, and none of them starts, confirms or sends.

use attn_protocol::{ViewTileDrag, ViewTilePoint, ViewTileRequestMessage};
use attn_testkit::tree::row;
use attn_testkit::{Target, World};
use base64::Engine as _;
use serde_json::{Value, json};

use super::scripts::{
    NEIGHBOR, cards, desktop, popped_out, said_in_window, scripted, shown_in, start_on, tile,
    two_cards,
};
use super::{
    COMMANDS, DESKTOP, LINT_STOP, QUESTION, QUESTION_FILE, VIEW, chat, chats_view, click, content,
    given, jobs_view, note_text, note_view, parts_of, start, typed,
};

/// Says how often its button was pressed and how far its card was dragged.
const BOARD: &str = r#"
local ui = require("@rune/ui")
local pressed, moved = 0, "not moved"
return {
	render = function()
		return ui.col({}, {
			ui.button({ label = "Go", onPress = function() pressed += 1 end }),
			ui.drag({ onDrag = function(e)
				if e.phase == "up" then moved = `moved {e.dx},{e.dy}` end
			end }, { ui.box({ w = 120, h = 40 }, { ui.text("Drag me") }) }),
			ui.text(`{pressed} presses, {moved}`),
		})
	end,
}
"#;

/// Says every key `ui.keys` names as the tile hears it.
const KEYS: &str = r#"
local ui = require("@rune/ui")
local names = { "Up", "Down", "Left", "Right", "Enter", "Escape", "Home", "End", "PageUp", "PageDown", "Backspace", "Delete", "Space", "q" }
local keys = {}
for _, name in names do
	table.insert(keys, { name, "hear it" })
end
local heard = {}
return {
	render = function()
		return ui.keys({ keys = keys, onKey = function(e)
			table.insert(heard, (if e.shift then "Shift+" else "") .. e.name)
		end }, { ui.text("heard " .. table.concat(heard, " ")) })
	end,
}
"#;

/// The view tile `m` beside the tile `n`, which holds the keyboard.
fn beside_the_keyboard() -> World {
    start_on(desktop(
        row(vec![tile("m", VIEW), tile("n", NEIGHBOR)]),
        "n",
    ))
}

fn show(world: &mut World, view: attn_protocol::ViewDocument) {
    world.daemon.emit(content(Some(view), None));
    world.settle();
}

fn ask(world: &mut World, id: &str, request: ViewTileRequestMessage) -> Value {
    world.daemon.emit(ViewTileRequestMessage {
        request_id: id.into(),
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        ..request
    });
    world.settle();
    world.settle();
    (world.daemon.sent_of("view_tile_result").into_iter())
        .find(|r| r["request_id"] == id)
        .unwrap_or_else(|| panic!("the window never answered {id}"))
}

fn shot() -> ViewTileRequestMessage {
    ViewTileRequestMessage {
        action: "shot".into(),
        ..ViewTileRequestMessage::new()
    }
}

fn keys(names: &[&str]) -> ViewTileRequestMessage {
    ViewTileRequestMessage {
        action: "press".into(),
        keys: Some(names.iter().map(|n| (*n).to_owned()).collect()),
        ..ViewTileRequestMessage::new()
    }
}

fn point([x, y]: [f32; 2]) -> ViewTilePoint {
    ViewTilePoint {
        x: f64::from(x),
        y: f64::from(y),
    }
}

/// Where the element the tile names `name`, with `role`, sits, from the tile's top left.
fn in_tile(world: &World, role: &str, name: &str) -> [f32; 2] {
    let screen = world.screen();
    let [x, y, w, h] = (screen.bounds(Target::role(role).name(name)))
        .unwrap_or_else(|| panic!("the window shows no {role} named {name:?}"));
    let [tx, ty, ..] = screen.bounds(Target::key("tile.m.view")).unwrap();
    [x + w / 2.0 - tx, y + h / 2.0 - ty]
}

fn focus(world: &World) -> Option<String> {
    world.screen().focused().and_then(|n| n.key)
}

fn png_size(png: &[u8]) -> (u32, u32) {
    assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "the shot is no PNG");
    let at = |i: usize| u32::from_be_bytes(png[i..i + 4].try_into().unwrap());
    (at(16), at(20))
}

#[test]
fn a_shot_is_a_picture_of_the_tile_alone_one_pixel_a_point() {
    let mut world = beside_the_keyboard();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    let [_, _, w, h] = world.screen().bounds(Target::key("tile.m.view")).unwrap();

    let answer = ask(&mut world, "shot-1", shot());
    let png = (base64::engine::general_purpose::STANDARD)
        .decode(
            answer["png"]
                .as_str()
                .unwrap_or_else(|| panic!("no picture in {answer}")),
        )
        .unwrap();
    assert_eq!(
        png_size(&png),
        (w.round() as u32, h.round() as u32),
        "the window draws two pixels a point, and the tile is {w}x{h} points"
    );
}

#[test]
fn the_window_refuses_a_tile_it_does_not_show_and_a_point_in_a_view_without_a_script() {
    let mut world = beside_the_keyboard();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    for (id, request) in [("shot", shot()), ("press", keys(&["a"]))] {
        let gone = ViewTileRequestMessage {
            tile_id: "gone".into(),
            ..request
        };
        world.daemon.emit(ViewTileRequestMessage {
            request_id: id.into(),
            desktop_id: DESKTOP.into(),
            ..gone
        });
        world.settle();
        let answer = (world.daemon.sent_of("view_tile_result").into_iter())
            .find(|r| r["request_id"] == id)
            .unwrap();
        assert_eq!(answer["refused"], "not_shown", "{id}: {answer}");
    }

    let mut view = scripted(&cards("v1"), two_cards());
    view.parts = parts_of(QUESTION);
    show(&mut world, view);
    let answer = ask(
        &mut world,
        "point",
        ViewTileRequestMessage {
            action: "press".into(),
            at: Some(point([5.0, 5.0])),
            ..ViewTileRequestMessage::new()
        },
    );
    assert_eq!(answer["refused"], "needs_script", "{answer}");
}

#[test]
fn a_shot_of_a_view_without_a_script_is_the_whole_view_past_what_the_tile_shows() {
    let mut world = beside_the_keyboard();
    let chats = (1..=12)
        .map(|n| chat(&format!("c{n}"), "ada", "said", &format!("message {n}")))
        .collect();
    show(&mut world, chats_view(chats));

    let answer = ask(&mut world, "shot", shot());
    let png = (base64::engine::general_purpose::STANDARD)
        .decode(
            answer["png"]
                .as_str()
                .unwrap_or_else(|| panic!("no picture in {answer}")),
        )
        .unwrap();
    let screen = world.screen();
    let [_, _, w, h] = screen.bounds(Target::key("tile.m.view")).unwrap();
    let [.., shown] = screen.bounds(Target::key("tile.m.document")).unwrap();
    assert!(
        h > shown,
        "the view is {h} points tall and its tile shows {shown}"
    );
    assert_eq!(png_size(&png), (w.round() as u32, h.round() as u32));
}

#[test]
fn keys_reach_the_views_own_keys_but_take_no_field_and_start_nothing() {
    let mut world = beside_the_keyboard();
    let mut view = scripted(&cards("v1"), two_cards());
    view.parts = parts_of(QUESTION);
    show(&mut world, view);
    let held = focus(&world);

    let answer = ask(&mut world, "digit", keys(&["1"]));
    assert_eq!(answer["missed"], json!([]), "{answer}");
    assert_eq!(given(&world).len(), 1, "the digit picked no choice");
    assert_eq!(focus(&world), held, "the agent's digit moved the keyboard");

    let mut waiting = scripted(&cards("v1"), two_cards());
    waiting.parts = parts_of(COMMANDS);
    waiting
        .commands
        .iter_mut()
        .for_each(|c| c.state = "waiting".into());
    show(&mut world, waiting);
    let answer = ask(&mut world, "start", keys(&["r"]));
    assert_eq!(answer["missed"], json!(["r"]), "{answer}");
    assert!(
        world.daemon.sent_of("view_start").is_empty(),
        "the agent's r started the view's commands"
    );
}

#[test]
fn a_press_and_a_drag_reach_the_script_while_another_tile_keeps_the_keyboard() {
    let mut world = beside_the_keyboard();
    show(&mut world, scripted(BOARD, two_cards()));
    let held = focus(&world);

    let go = in_tile(&world, "button", "Go");
    let pressed = ask(
        &mut world,
        "press",
        ViewTileRequestMessage {
            action: "press".into(),
            at: Some(point(go)),
            ..ViewTileRequestMessage::new()
        },
    );
    assert_eq!(pressed["success"], true, "{pressed}");
    let card = in_tile(&world, "label", "Drag me");
    let dragged = ask(
        &mut world,
        "drag",
        ViewTileRequestMessage {
            action: "press".into(),
            drag: Some(ViewTileDrag {
                from: point(card),
                to: point([card[0] + 30.0, card[1] + 5.0]),
            }),
            ..ViewTileRequestMessage::new()
        },
    );
    assert_eq!(dragged["success"], true, "{dragged}");
    let said = shown_in(&world, "m").join(" ");
    assert!(said.contains("1 presses, moved 30,5"), "{said:?}");
    assert_eq!(focus(&world), held, "the agent's press moved the keyboard");
}

/// A latency chart: says the sample under the pointer, as `onPointer` hears it, and how many presses
/// reached the chart.
const SAMPLES: &str = r#"
local ui = require("@rune/ui")
local tile = require("@attn/tile")
tile.canvas("plot")
local samples = { 41, 72, 1535, 88 }
local said = "point at a sample"
local presses = 0
return {
	render = function()
		return ui.col({}, {
			ui.text(said),
			ui.col({ w = "full", onPress = function() presses += 1 end }, {
				ui.canvas({ draw = "plot", w = "full", h = 60, onPointer = function(e)
					local i = math.clamp(math.floor(e.x / e.w * #samples) + 1, 1, #samples)
					said = `sample {i}: {samples[i]} ms`
				end }),
				ui.text(`{presses} presses`),
			}),
		})
	end,
}
"#;

/// Where on the chart of [`SAMPLES`] a point at `across` of its width falls, from the tile's top
/// left, and the same point in the window.
fn on_the_chart(world: &World, across: f32) -> ([f32; 2], (f32, f32)) {
    let screen = world.screen();
    let [_, ly, _, lh] = (screen.bounds(Target::role("label").name("point at a sample")))
        .expect("the chart's line before any pointer");
    let [tx, ty, w, _] = screen.bounds(Target::key("tile.m.view")).unwrap();
    let at = [w * across, ly + lh + 30.0 - ty];
    (at, (tx + at[0], ty + at[1]))
}

fn hover(at: [f32; 2]) -> ViewTileRequestMessage {
    ViewTileRequestMessage {
        action: "press".into(),
        hover: Some(point(at)),
        ..ViewTileRequestMessage::new()
    }
}

#[test]
fn an_agents_hover_shows_the_pointed_sample_while_the_person_keeps_pointer_and_keyboard() {
    let mut world = beside_the_keyboard();
    show(&mut world, scripted(SAMPLES, two_cards()));
    let held = focus(&world);
    let (third, _) = on_the_chart(&world, 0.6);
    let (_, first_in_window) = on_the_chart(&world, 0.1);
    let [tx, ty, w, _] = world.screen().bounds(Target::key("tile.m.view")).unwrap();
    world.gesture(|app| app.runtime.pointer_move(tx + w + 40.0, ty + 20.0));
    let pointer = world.runtime().pointer();

    let answer = ask(&mut world, "hover", hover(third));
    assert_eq!(answer["success"], true, "{answer}");
    let said = shown_in(&world, "m").join(" ");
    assert!(
        said.contains("sample 3: 1535 ms") && said.contains("0 presses"),
        "{said:?}"
    );
    assert_eq!(
        world.runtime().pointer(),
        pointer,
        "the agent's hover moved the person's pointer"
    );
    assert_eq!(focus(&world), held, "the agent's hover moved the keyboard");

    world.gesture(|app| {
        app.runtime
            .pointer_move(first_in_window.0, first_in_window.1)
    });
    let said = shown_in(&world, "m").join(" ");
    assert!(
        said.contains("sample 1: 41 ms"),
        "the person's pointer takes the tile back: {said:?}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_press_on_a_canvas_moves_the_pointer_there_first_as_the_persons_press_would() {
    let mut world = beside_the_keyboard();
    show(&mut world, scripted(SAMPLES, two_cards()));
    let (second, _) = on_the_chart(&world, 0.35);
    let answer = ask(
        &mut world,
        "press",
        ViewTileRequestMessage {
            action: "press".into(),
            at: Some(point(second)),
            ..ViewTileRequestMessage::new()
        },
    );
    assert_eq!(answer["success"], true, "{answer}");
    let said = shown_in(&world, "m").join(" ");
    assert!(
        said.contains("sample 2: 72 ms") && said.contains("1 presses"),
        "{said:?}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_window_a_tile_is_popped_out_into_answers_for_it() {
    let mut world = start_on(popped_out());
    show(&mut world, scripted(&cards("v1"), two_cards()));
    let window = world.tile_windows().remove(0).key;

    let shot = ask(&mut world, "shot", shot());
    assert!(shot["png"].is_string(), "{shot}");
    let pressed = ask(&mut world, "keys", keys(&["a"]));
    assert_eq!(pressed["missed"], json!([]), "{pressed}");
    let said = said_in_window(&world, &window);
    assert!(
        said.contains("1 keys"),
        "the popped-out script did not hear a: {said:?}"
    );
}

#[test]
fn every_key_name_reaches_the_script_as_ui_keys_names_it_while_another_tile_keeps_the_keyboard() {
    let mut world = beside_the_keyboard();
    show(&mut world, scripted(KEYS, two_cards()));
    let held = focus(&world);
    let names = [
        "Up",
        "Down",
        "Left",
        "Right",
        "Enter",
        "Escape",
        "Home",
        "End",
        "PageUp",
        "PageDown",
        "Backspace",
        "Delete",
        "Space",
        "q",
        "Shift+Left",
    ];
    let mut sent = names.to_vec();
    sent.push("x");
    let answer = ask(&mut world, "names", keys(&sent));
    assert_eq!(answer["missed"], json!(["x"]), "{answer}");
    let said = shown_in(&world, "m").join(" ");
    assert!(
        said.contains(&format!("heard {}", names.join(" "))),
        "{said:?}"
    );
    assert_eq!(focus(&world), held, "the agent's key moved the keyboard");

    typed(&mut world, "q");
    assert_eq!(
        shown_in(&world, "m").join(" "),
        said,
        "the person's key reached the tile beside theirs"
    );
}

#[test]
fn an_agents_keys_answer_no_confirmation_and_take_no_field() {
    let mut world = start();
    show(&mut world, jobs_view(true));
    click(&mut world, Target::key(LINT_STOP));
    let dialog = || attn_testkit::Target::role("dialog").name("Stop lint?");
    assert!(world.screen().find(dialog()).is_some());
    let runs = world.daemon.sent_of("view_run").len();
    let answer = ask(&mut world, "confirm", keys(&["Enter", "y"]));
    assert_eq!(answer["missed"], json!(["Enter", "y"]), "{answer}");
    assert!(
        world.screen().find(dialog()).is_some(),
        "the agent's key closed the dialog"
    );
    assert_eq!(
        world.daemon.sent_of("view_run").len(),
        runs,
        "the agent's key confirmed the command"
    );

    let mut world = start();
    show(&mut world, note_view());
    let held = focus(&world);
    let letters: Vec<String> = ('a'..='z').map(String::from).collect();
    let letters: Vec<&str> = letters.iter().map(String::as_str).collect();
    ask(&mut world, "entry", keys(&letters));
    assert_eq!(focus(&world), held, "an agent's letter took the entry line");
    assert_eq!(
        note_text(&world),
        "",
        "an agent's letters were typed in the entry line"
    );

    let mut file = scripted(&cards("v1"), two_cards());
    file.parts = parts_of(QUESTION_FILE);
    show(&mut world, file);
    let answer = ask(&mut world, "file", keys(&["Enter", "f"]));
    assert_eq!(answer["missed"], json!(["Enter", "f"]), "{answer}");
}

/// Rows whose fill moves to the row pressed, as a selected row's fill fades.
const ROWS: &str = r#"
local ui = require("@rune/ui")
local names = { "alpha", "bravo", "charlie" }
local picked = 1
return {
	render = function()
		local rows = {}
		for i, name in names do
			rows[i] = ui.row({ pad = 8, selected = i == picked, onPress = function() picked = i end }, { ui.text(name) })
		end
		return ui.col({ w = "full" }, rows)
	end,
}
"#;

#[test]
fn a_shot_asked_for_the_moment_a_press_is_answered_pictures_the_tile_the_press_left_at_rest() {
    let mut world = beside_the_keyboard();
    show(&mut world, scripted(ROWS, two_cards()));
    let charlie = in_tile(&world, "label", "charlie");
    world.daemon.on("view_tile_result", |answer| {
        (answer["request_id"] == "press").then(|| {
            serde_json::to_value(ViewTileRequestMessage {
                request_id: "at-once".into(),
                desktop_id: DESKTOP.into(),
                tile_id: "m".into(),
                ..shot()
            })
            .unwrap()
        })
    });

    world.deliver_one_frame(ViewTileRequestMessage {
        request_id: "press".into(),
        desktop_id: DESKTOP.into(),
        tile_id: "m".into(),
        action: "press".into(),
        at: Some(point(charlie)),
        ..ViewTileRequestMessage::new()
    });
    world.next_frame();
    world.next_frame();
    world.settle();
    let at_once = (world.daemon.sent_of("view_tile_result").into_iter())
        .find(|r| r["request_id"] == "at-once")
        .expect("the daemon's shot was never answered");
    let at_rest = ask(&mut world, "at-rest", shot());
    assert!(at_once["png"].is_string(), "{at_once}");
    assert!(
        at_once["png"] == at_rest["png"],
        "the shot asked for as the press was answered pictures the rows before they rest"
    );
}
