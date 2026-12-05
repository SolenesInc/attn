//! An agent sees and drives a view tile through the home: a shot is a picture of the tile alone,
//! one pixel a point, and keys, presses and drags reach the tile while the person keeps the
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
fn a_shot_or_press_of_a_tile_the_window_does_not_show_is_refused() {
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
}

#[test]
fn keys_reach_the_script_while_another_tile_keeps_the_keyboard() {
    let mut world = beside_the_keyboard();
    show(&mut world, scripted(&cards("v1"), two_cards()));
    let held = focus(&world);

    let answer = ask(&mut world, "keys", keys(&["a", "x"]));
    assert_eq!(answer["missed"], json!(["x"]), "{answer}");
    let said = shown_in(&world, "m").join(" ");
    assert!(
        said.contains("1 keys"),
        "the script did not hear a: {said:?}"
    );
    assert_eq!(focus(&world), held, "the agent's key moved the keyboard");

    typed(&mut world, "a");
    let said = shown_in(&world, "m").join(" ");
    assert!(
        said.contains("1 keys"),
        "the person's key reached the tile beside theirs: {said:?}"
    );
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

#[test]
fn a_point_in_a_view_without_a_script_is_refused() {
    let mut world = beside_the_keyboard();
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
fn every_key_name_reaches_the_script_as_ui_keys_names_it() {
    let mut world = beside_the_keyboard();
    show(&mut world, scripted(KEYS, two_cards()));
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
    let answer = ask(&mut world, "names", keys(&names));
    assert_eq!(answer["missed"], json!([]), "{answer}");
    let said = shown_in(&world, "m").join(" ");
    assert!(
        said.contains(&format!("heard {}", names.join(" "))),
        "{said:?}"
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
