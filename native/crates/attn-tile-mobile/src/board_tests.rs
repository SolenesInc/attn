//! The built-in Board drawn as the phone app draws it, written on by hand.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use serde_json::{Map, Value, json};

use crate::headless::LayerHost;
use crate::{Phone, View, spec};

const IPAD: (f32, f32) = (820.0, 1180.0);

fn board_files() -> String {
    let folder = std::path::PathBuf::from(
        std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
    )
    .join("../../../internal/modules/builtin/draw");
    let files: Map<String, Value> = [
        "board.luau",
        "deleted.luau",
        "hand.luau",
        "icons.luau",
        "kinds.luau",
        "letters.luau",
        "rough.luau",
        "strokes.luau",
        "touch.luau",
    ]
    .into_iter()
    .map(|name| {
        let source = std::fs::read_to_string(folder.join(name)).unwrap();
        (name.to_owned(), json!(source))
    })
    .collect();
    Value::Object(files).to_string()
}

struct Board {
    view: View,
    items: Map<String, Value>,
    made: Vec<Value>,
    /// Every write that the board asked for.
    wrote: Vec<Value>,
    /// What the board asked the home for: the home withholds every other page that has items.
    wanted: Vec<Value>,
}

impl Board {
    fn new(items: Value) -> Board {
        let mut board = Board::opened(items);
        board.see(Board::named_page());
        board
    }

    fn named_page() -> Vec<Value> {
        vec![
            json!({"path": ["draw", "boards", "page"], "value": {"name": "Page", "style": "hand", "made": 1}}),
            json!({"path": ["draw", "last", "board"], "value": "page"}),
        ]
    }

    fn opened(items: Value) -> Board {
        Board::opened_about(items, r#"{"hand":true}"#)
    }

    fn opened_about(items: Value, subject: &str) -> Board {
        let mut view = View::new(LayerHost::new(spec(), Phone::new(false, 2.0), IPAD));
        view.set_module("draw", "board.luau", &board_files(), subject)
            .unwrap();
        view.set_fits(false, false);
        view.shown(true);
        Board {
            view,
            items: items.as_object().unwrap().clone(),
            made: Vec::new(),
            wrote: Vec::new(),
            wanted: Vec::new(),
        }
    }

    /// Feeds the board its first data: `changes` and the items.
    fn see(&mut self, mut changes: Vec<Value>) {
        for (id, item) in &self.items {
            changes.push(json!({"path": ["draw", "items", "page", id], "value": item}));
        }
        let fed = json!({"module": "draw", "reset": true, "changes": changes});
        self.view.feed(&fed.to_string()).unwrap();
        self.rest();
    }

    fn frame(&mut self) -> bool {
        self.view.frame().animating
    }

    /// Answers what the board wrote, as the home does: the change first, then how the write ended.
    fn home(&mut self) {
        let Some(asks) = self.view.take_asks() else {
            return;
        };
        let asks: Vec<Value> = serde_json::from_str(&asks).unwrap();
        for ask in asks {
            if let Some(wants) = ask["wants"].as_array() {
                self.wanted.extend(wants.iter().cloned());
                continue;
            }
            self.wrote.push(ask.clone());
            let path = ask["path"].as_array().unwrap().clone();
            if path[0] == "boards" && path.len() == 2 {
                self.made.push(ask["value"].clone());
            }
            if path[0] == "items" && path.len() == 2 {
                self.items.clear();
            } else if path[0] == "items" {
                let id = path[2].as_str().unwrap().to_owned();
                match ask.get("value") {
                    Some(value) => self.items.insert(id, value.clone()),
                    None => self.items.remove(&id),
                };
            }
            let withheld = path[0] == "items" && !self.wanted.contains(&json!(path[..2]));
            let mut full = vec![json!("draw")];
            full.extend(path);
            if withheld {
                full.truncate(3);
            }
            let mut change = json!({ "path": full });
            if withheld {
                change["withheld"] = json!(true);
            } else if let Some(value) = ask.get("value") {
                change["value"] = value.clone();
            }
            let fed = json!({"module": "draw", "changes": [change]});
            self.view.feed(&fed.to_string()).unwrap();
            let ended = json!({"id": ask["id"], "outcome": "ok"});
            self.view.answer(&ended.to_string()).unwrap();
        }
    }

    fn rest(&mut self) -> usize {
        let mut frames = 0;
        for quiet in 0.. {
            let animating = self.frame();
            self.home();
            frames += 1;
            if (!animating && quiet > 4) || frames > 600 {
                break;
            }
        }
        frames
    }

    fn offers(&self, button: &str) -> bool {
        let part = attn_tile::part_key("phone", button);
        self.view.host.runtime().find(&part).is_some()
    }

    fn pick(&mut self, button: &str) {
        self.pick_and(button, |board| board.home());
    }

    fn pick_and(&mut self, button: &str, mut each_frame: impl FnMut(&mut Board)) {
        let part = attn_tile::part_key("phone", button);
        let (x, y) =
            (self.view.host.runtime().find(&part)).unwrap_or_else(|| panic!("no {button}"));
        for phase in [0, 2] {
            self.view.touch(1, phase, x, y, f64::from(phase) / 40.0);
            self.frame();
        }
        for _ in 0..8 {
            self.frame();
            each_frame(self);
        }
        self.rest();
    }
}

const FINGER: f32 = 20.0;
const HAND: f32 = 70.0;

impl Board {
    /// Where on the screen a place on the page is, with the page as it opened: all of it in view.
    fn screen_place_of(&self, (x, y): (f32, f32)) -> (f32, f32) {
        let zoom = ((IPAD.0 - 80.0) / 760.0).min((IPAD.1 - 170.0) / 680.0);
        (
            IPAD.0 / 2.0 + (x - 380.0) * zoom,
            (IPAD.1 - 10.0) / 2.0 + (y - 340.0) * zoom,
        )
    }

    fn blank() -> Board {
        Board::new(json!({}))
    }

    fn contact(
        &mut self,
        id: u64,
        phase: i32,
        (x, y): (f32, f32),
        time: f64,
        pen: bool,
        size: f32,
    ) {
        self.view.contact(crate::Contact {
            id,
            phase,
            x,
            y,
            time,
            pen,
            size,
        });
        self.frame();
        self.home();
    }

    fn line(&mut self, id: u64, from: (f32, f32), to: (f32, f32), time: f64, pen: bool) {
        let size = if pen { 1.0 } else { FINGER };
        self.contact(id, 0, from, time, pen, size);
        for i in 1..=10 {
            let t = i as f32 / 10.0;
            let at = (
                from.0 + (to.0 - from.0) * t,
                from.1 + (to.1 - from.1) * t + (t * 9.0).sin() * 6.0,
            );
            self.contact(id, 1, at, time + f64::from(t) / 10.0, pen, size);
        }
        self.contact(id, 2, to, time + 0.12, pen, size);
        self.rest();
    }

    /// The person leaves the Board, and the home answers what it still saves. No frame is drawn.
    fn leave(&mut self) {
        for _ in 0..40 {
            self.view.shown(false);
            self.home();
        }
    }

    fn strokes(&self) -> usize {
        self.items.values().filter(|it| it["type"] == "pen").count()
    }

    fn first_point(&self) -> (f64, f64) {
        let pen = self.items.values().find(|it| it["type"] == "pen").unwrap();
        let at = |field: &str, i: usize| {
            pen[field].as_f64().unwrap() + pen["points"][i].as_f64().unwrap()
        };
        (at("x", 0), at("y", 1))
    }
}

#[test]
fn a_finger_moves_the_view_until_the_pen_is_picked_and_again_once_it_is_put_away() {
    let mut board = Board::blank();
    board.line(1, (300.0, 400.0), (500.0, 500.0), 1.0, false);
    assert_eq!(board.strokes(), 0);
    board.pick("tool-pen");
    board.line(1, (300.0, 400.0), (500.0, 500.0), 2.0, false);
    assert_eq!(board.strokes(), 1);
    board.pick("tool-pen");
    board.line(1, (300.0, 400.0), (500.0, 500.0), 3.0, false);
    assert_eq!(board.strokes(), 1);
}

#[test]
fn a_pen_draws_only_while_the_pen_tool_is_on() {
    let mut board = Board::blank();
    board.line(1, (300.0, 400.0), (500.0, 500.0), 1.0, true);
    assert_eq!(board.strokes(), 0);
    board.pick("tool-pen");
    board.line(1, (300.0, 400.0), (500.0, 500.0), 2.0, true);
    assert_eq!(board.strokes(), 1);
}

#[test]
fn a_palm_that_lands_before_with_or_after_the_pen_leaves_no_mark_and_moves_nothing() {
    let mut steady = Board::blank();
    steady.pick("tool-pen");
    steady.line(1, (300.0, 400.0), (500.0, 500.0), 1.0, true);
    let expected = steady.first_point();

    let mut board = Board::blank();
    board.pick("tool-pen");
    board.contact(7, 0, (600.0, 700.0), 1.0, false, HAND);
    board.contact(8, 0, (640.0, 760.0), 1.01, false, HAND);
    board.contact(7, 1, (605.0, 706.0), 1.02, false, HAND);
    board.line(1, (300.0, 400.0), (500.0, 500.0), 1.05, true);
    board.contact(9, 0, (560.0, 720.0), 1.2, false, FINGER);
    board.contact(9, 1, (500.0, 640.0), 1.25, false, FINGER);
    for id in [7, 8, 9] {
        board.contact(id, 2, (600.0, 700.0), 1.3, false, HAND);
    }
    board.rest();
    assert_eq!(board.strokes(), 1);
    let drawn = board.first_point();
    assert!(
        (drawn.0 - expected.0).abs() < 1.5 && (drawn.1 - expected.1).abs() < 1.5,
        "the palm moved the page: {drawn:?} for {expected:?}"
    );
}

#[test]
fn a_palm_beside_the_buttons_over_the_page_leaves_the_stroke_alone() {
    let mut board = Board::blank();
    board.pick("tool-pen");
    for (n, y) in (0..14).map(|n| (n, 12.0 + 12.0 * n as f32)) {
        let time = f64::from(n) * 2.0 + 1.0;
        board.contact(1, 0, (300.0, 400.0), time, true, 1.0);
        board.contact(1, 1, (350.0, 450.0), time + 0.05, true, 1.0);
        board.contact(9, 0, (IPAD.0 - 14.0, y), time + 0.06, false, HAND);
        board.contact(1, 1, (450.0, 480.0), time + 0.1, true, 1.0);
        board.contact(1, 2, (500.0, 500.0), time + 0.12, true, 1.0);
        board.contact(9, 2, (IPAD.0 - 14.0, y), time + 0.2, false, HAND);
        board.rest();
        assert_eq!(board.strokes(), n as usize + 1, "with a palm at y {y}");
    }
}

#[test]
fn a_palm_beside_a_pen_that_writes_line_after_line_leaves_no_mark() {
    let mut board = Board::blank();
    board.pick("tool-pen");
    for line in 0..5u8 {
        let (n, time) = (f32::from(line), f64::from(line));
        board.contact(20, 0, (600.0, 600.0 + n * 30.0), time + 0.9, false, HAND);
        board.line(
            1,
            (200.0, 300.0 + n * 30.0),
            (500.0, 300.0 + n * 30.0),
            time + 1.0,
            true,
        );
        board.contact(20, 2, (610.0, 604.0 + n * 30.0), time + 1.5, false, HAND);
    }
    assert_eq!(board.strokes(), 5);
}

#[test]
fn two_fingers_move_and_zoom_while_the_pen_is_on_and_leave_no_mark() {
    let mut board = Board::blank();
    board.pick("tool-pen");
    board.line(1, (300.0, 400.0), (500.0, 400.0), 1.0, false);
    let near = board.items.clone();
    board.contact(1, 0, (300.0, 600.0), 2.0, false, FINGER);
    board.contact(1, 1, (298.0, 600.0), 2.02, false, FINGER);
    board.contact(2, 0, (400.0, 600.0), 2.04, false, FINGER);
    for i in 1..=10 {
        let by = i as f32 * 10.0;
        board.contact(1, 1, (298.0 - by, 600.0), 2.1, false, FINGER);
        board.contact(2, 1, (400.0 + by, 600.0), 2.1, false, FINGER);
    }
    board.contact(1, 2, (198.0, 600.0), 2.2, false, FINGER);
    board.contact(2, 1, (450.0, 650.0), 2.25, false, FINGER);
    board.contact(2, 2, (450.0, 650.0), 2.3, false, FINGER);
    board.rest();
    assert_eq!(board.items, near);
    board.line(1, (300.0, 700.0), (500.0, 700.0), 3.0, false);
    assert_eq!(board.strokes(), 2);
    let wide = |items: &Map<String, Value>| {
        let mut all: Vec<f64> = (items.values().filter(|it| it["type"] == "pen"))
            .map(|it| {
                let xs: Vec<f64> = (it["points"].as_array().unwrap().iter().step_by(2))
                    .map(|x| x.as_f64().unwrap())
                    .collect();
                xs.iter().copied().fold(f64::MIN, f64::max)
                    - xs.iter().copied().fold(f64::MAX, f64::min)
            })
            .collect();
        all.sort_by(f64::total_cmp);
        all
    };
    let widths = wide(&board.items);
    assert!(
        widths[1] / widths[0] > 1.8,
        "the page did not zoom: {widths:?}"
    );
}

#[test]
fn a_stroke_the_home_did_not_get_is_sent_again_and_stays_drawn() {
    let mut board = Board::blank();
    board.pick("tool-pen");
    let mut asks = Vec::new();
    for (phase, x) in [(0, 300.0), (1, 350.0), (1, 400.0), (2, 420.0)] {
        board.view.contact(crate::Contact {
            id: 1,
            phase,
            x,
            y: 500.0,
            time: f64::from(x) / 100.0,
            pen: true,
            size: 1.0,
        });
        board.view.frame();
        asks.extend(board.view.take_asks());
    }
    let first: Vec<Value> = serde_json::from_str(&asks[0]).unwrap();
    let lost =
        json!({"id": first[0]["id"], "outcome": "unknown", "reason": "The connection dropped."});
    board.view.answer(&lost.to_string()).unwrap();
    board.view.frame();
    for _ in 0..12 {
        (board.view.host.runtime_mut()).frame(0.1);
        board.frame();
        board.home();
    }
    assert_eq!(board.strokes(), 1);
    assert_eq!(
        board
            .items
            .keys()
            .filter(|id| id.starts_with("pen"))
            .count(),
        1
    );
}

fn ring(turns: usize) -> Vec<(f32, f32)> {
    (0..=turns)
        .map(|i| {
            let a = i as f32 / turns as f32 * std::f32::consts::TAU;
            (300.0 + a.cos() * 8.0, 500.0 + a.sin() * 9.0)
        })
        .collect()
}

#[test]
fn a_closed_loop_keeps_its_shape_however_its_points_arrive() {
    for at_once in [false, true] {
        let mut board = Board::blank();
        board.pick("tool-pen");
        let points = ring(40);
        for (i, (x, y)) in points.iter().copied().enumerate() {
            let phase = if i == 0 { 0 } else { 1 + i32::from(i == 40) };
            board.view.contact(crate::Contact {
                id: 1,
                phase,
                x,
                y,
                time: 1.0 + i as f64 / 240.0,
                pen: false,
                size: FINGER,
            });
            if !at_once {
                board.frame();
            }
        }
        board.rest();
        let pen = board.items.values().find(|it| it["type"] == "pen").unwrap();
        let kept = pen["points"].as_array().unwrap().len() / 2;
        assert!(kept > 6, "{kept} points kept, at once: {at_once}");
    }
}

#[test]
fn a_finger_picks_with_a_tap_and_then_moves_what_it_picked() {
    let mut board = Board::new(json!({
        "api": {"type": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "", "z": 1},
        "far": {"type": "box", "x": 600, "y": 600, "w": 160, "h": 80, "text": "", "z": 2},
    }));
    let before = board.items.clone();
    let at = board.screen_place_of((80.0, 40.0));
    board.line(1, at, (at.0 + 100.0, at.1 + 60.0), 1.0, false);
    assert_eq!(board.items, before);

    let at = (at.0 + 100.0, at.1 + 60.0);
    board.contact(1, 0, at, 2.0, false, FINGER);
    board.contact(1, 2, at, 2.05, false, FINGER);
    board.line(1, at, (at.0 + 100.0, at.1 + 60.0), 3.0, false);
    assert_ne!(board.items["api"]["x"], before["api"]["x"]);
    assert_eq!(board.items["far"], before["far"]);
}

#[test]
fn a_finger_moves_the_page_while_space_is_held_with_the_pen_picked() {
    let mut board = Board::blank();
    board.pick("tool-pen");
    board.line(1, (300.0, 400.0), (500.0, 500.0), 1.0, false);
    let before = board.first_point();
    board.items.clear();
    board.view.key("Space", true, false);
    board.line(1, (300.0, 400.0), (300.0, 600.0), 2.0, false);
    board.view.key("Space", false, false);
    assert_eq!(board.strokes(), 0);
    board.line(1, (300.0, 400.0), (500.0, 500.0), 3.0, false);
    assert!((before.1 - board.first_point().1) > 50.0);
}

#[test]
fn a_still_tap_at_a_corner_of_a_picked_item_leaves_its_size() {
    let mut board = Board::new(json!({
        "api": {"type": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "", "z": 1},
        "far": {"type": "box", "x": 600, "y": 600, "w": 160, "h": 80, "text": "", "z": 2},
    }));
    let before = board.items.clone();
    let middle = board.screen_place_of((80.0, 40.0));
    let corner = board.screen_place_of((160.0, 80.0));
    let near = (corner.0 - 14.0, corner.1 - 14.0);
    for (at, time) in [(middle, 1.0), (near, 2.0)] {
        board.contact(1, 0, at, time, false, FINGER);
        board.contact(1, 1, (at.0 + 2.0, at.1), time + 0.02, false, FINGER);
        board.contact(1, 2, at, time + 0.05, false, FINGER);
        board.rest();
    }
    assert_eq!(board.items, before);

    board.line(1, near, (near.0 + 80.0, near.1 + 60.0), 3.0, false);
    assert_ne!(board.items["api"]["w"], before["api"]["w"]);
    assert_eq!(board.items["api"]["x"], before["api"]["x"]);
}

#[test]
fn words_open_where_a_finger_taps_a_moved_page_and_stay_in_view_when_the_keyboard_comes() {
    let mut board = Board::blank();
    board.line(1, (300.0, 400.0), (340.0, 440.0), 0.5, false);
    board.pick("tool-text");
    let low = (400.0, 1000.0);
    board.contact(1, 0, low, 1.0, false, FINGER);
    board.contact(1, 2, low, 1.05, false, FINGER);
    board.rest();
    let field_y = |board: &Board| {
        let field = attn_tile::part_key("phone", "words.at");
        (board.view.host.runtime().find(&field))
            .expect("the field is open")
            .1
    };
    let opened = field_y(&board);
    assert!(
        (opened - low.1).abs() < 30.0,
        "the field opened at {opened}"
    );
    board.view.resize(IPAD.0, 700.0, 2.0);
    board.rest();
    let shown = field_y(&board);
    assert!(shown < 700.0, "the field is at {shown}");
}

#[test]
fn a_new_text_stays_where_the_finger_put_it_however_its_field_closes() {
    type Close = fn(&mut Board);
    let closings: [(&str, Close); 3] = [
        ("Return", |board| board.view.key("Enter", true, false)),
        ("a tap elsewhere", |board| {
            board.contact(1, 0, (600.0, 900.0), 2.0, false, FINGER);
            board.contact(1, 2, (600.0, 900.0), 2.05, false, FINGER);
        }),
        ("another tool", |board| board.pick("tool-pen")),
    ];
    for (closing, close) in closings {
        let mut board = Board::blank();
        board.pick("tool-text");
        board.contact(1, 0, (300.0, 400.0), 1.0, false, FINGER);
        board.contact(1, 2, (300.0, 400.0), 1.05, false, FINGER);
        board.rest();
        board.view.typed("milk", 4, 4);
        board.rest();
        close(&mut board);
        board.rest();

        let kept: Vec<_> = board.items.values().collect();
        let text =
            json!({"type": "text", "text": "milk", "x": 240, "y": 298, "color": "text", "z": 1});
        assert_eq!(kept, [&text], "closed with {closing}");
    }
}

#[test]
fn a_text_still_being_written_is_saved_when_the_person_leaves() {
    let mut board = Board::blank();
    board.pick("tool-text");
    board.contact(1, 0, (300.0, 400.0), 1.0, false, FINGER);
    board.contact(1, 2, (300.0, 400.0), 1.05, false, FINGER);
    board.rest();
    board.view.typed("milk", 4, 4);
    board.rest();
    board.leave();

    let kept: Vec<_> = board
        .items
        .values()
        .map(|it| (&it["type"], &it["text"]))
        .collect();
    assert_eq!(kept, [(&json!("text"), &json!("milk"))]);
    let id = board
        .items
        .keys()
        .find(|id| id.starts_with("text-"))
        .unwrap();
    assert_ne!(id, "text-1", "a device apart could have made it too");
}

#[test]
fn more_strokes_than_are_sent_at_once_are_all_saved_when_the_person_leaves_at_once() {
    let mut board = Board::blank();
    board.pick("tool-pen");
    for i in 0..150 {
        let (y, time) = (200.0 + 4.0 * i as f32, 2.0 + f64::from(i));
        board.contact(1, 0, (200.0, y), time, true, 1.0);
        board.contact(1, 1, (300.0, y + 2.0), time + 0.1, true, 1.0);
        board.contact(1, 2, (400.0, y), time + 0.2, true, 1.0);
    }
    board.leave();
    assert_eq!(board.strokes(), 150);
}

#[test]
fn a_page_the_home_still_withholds_is_asked_for_and_takes_no_ink_until_it_is_there() {
    let mut board = Board::opened(json!({}));
    let mut opened = Board::named_page();
    opened.push(json!({"path": ["draw", "items", "page"], "withheld": true}));
    board.see(opened);
    assert_eq!(board.wanted, [json!(["items", "page"])]);
    board.pick("tool-pen");
    board.line(1, (300.0, 400.0), (500.0, 500.0), 5.0, true);
    assert_eq!(board.strokes(), 0);

    let mark = json!({"type": "pen", "x": 0, "y": 0, "points": [0, 0, 90, 40], "z": 7});
    let given = json!({"module": "draw", "changes": [
        {"path": ["draw", "items", "page"]},
        {"path": ["draw", "items", "page", "agents-mark"], "value": mark},
    ]});
    board.items.insert("agents-mark".into(), mark);
    board.view.feed(&given.to_string()).unwrap();
    board.rest();
    board.line(1, (300.0, 400.0), (500.0, 500.0), 6.0, true);
    assert_eq!(board.strokes(), 2);
    let above = board
        .items
        .values()
        .filter(|it| it["z"].as_i64() == Some(8));
    assert_eq!(above.count(), 1);
}

#[test]
fn a_phone_with_no_board_offers_a_new_one_and_one_of_paper_pages() {
    for (button, paper) in [("first", false), ("first-paper", true)] {
        let mut board = Board::opened(json!({}));
        board.see(Vec::new());
        board.pick(button);
        assert_eq!(board.made.len(), 1);
        assert_eq!(board.made[0]["paper"] == json!(true), paper);

        board.pick("tool-pen");
        board.line(1, (300.0, 400.0), (500.0, 500.0), 5.0, true);
        board.line(1, (300.0, 600.0), (500.0, 700.0), 6.0, true);
        assert_eq!(board.strokes(), 2);
    }
}

fn two_boards() -> Vec<Value> {
    let mut boards = Board::named_page();
    boards.push(json!({"path": ["draw", "boards", "plan"], "value": {"name": "Plan", "made": 2}}));
    boards.push(json!({"path": ["draw", "items", "plan"], "withheld": true}));
    boards
}

#[test]
fn a_board_picked_on_the_phone_opens_and_becomes_the_last_one_opened() {
    let mut board = Board::opened_about(json!({}), r#"{"hand":true,"board":"plan"}"#);
    board.view.act("open:plan");
    board.see(two_boards());
    assert_eq!(board.wanted, [json!(["items", "plan"])]);
    let opened = |wrote: &Value| wrote["path"] == json!(["last", "opened", "plan"]);
    assert_eq!(board.wrote.iter().filter(|wrote| opened(wrote)).count(), 1);
}

#[test]
fn a_new_page_on_an_ipad_ends_above_the_message_field() {
    let mut board = Board::opened_about(json!({}), r#"{"hand":true,"new":true}"#);
    let under_its_bars = 1086.0;
    board.view.resize(IPAD.0, under_its_bars, 2.0);
    board.view.act("new:Wed 30 Dec, 21:45");
    board.see(two_boards());
    let above_the_field = under_its_bars - 72.0;
    board.line(
        1,
        (300.0, above_the_field),
        (500.0, above_the_field),
        5.0,
        true,
    );
    let last = board.items.values().next().unwrap()["y"].as_f64().unwrap();
    assert!((1100.0..1130.0).contains(&last), "{last} of 1130");
}

#[test]
fn a_new_board_opens_though_the_data_came_before_the_screen() {
    let mut view = View::new(LayerHost::new(spec(), Phone::new(false, 2.0), IPAD));
    let fed = json!({"module": "draw", "reset": true, "changes": two_boards()});
    view.feed(&fed.to_string()).unwrap();
    let subject = r#"{"hand":true,"new":true}"#;
    view.set_module("draw", "board.luau", &board_files(), subject)
        .unwrap();
    view.act("new:Wed 30 Dec, 21:45");
    view.set_fits(false, false);
    view.shown(true);
    let mut board = Board {
        view,
        items: Default::default(),
        made: Vec::new(),
        wrote: Vec::new(),
        wanted: Vec::new(),
    };
    board.rest();
    let id = board.wanted[0][1].as_str().unwrap();
    assert!(id.starts_with("wed-30-dec-21-45-"), "{id}");
}

#[test]
fn a_new_board_from_the_phone_is_kept_with_its_first_stroke_and_leaves_nothing_before() {
    let mut board = Board::opened_about(json!({}), r#"{"hand":true,"new":true}"#);
    board.view.act("new:Wed 30 Dec, 21:45");
    board.see(two_boards());
    assert_eq!(board.wanted.len(), 1, "it shows no other board before");
    let id = board.wanted[0][1].as_str().unwrap().to_owned();
    assert!(id.starts_with("wed-30-dec-21-45-"), "{id}");
    assert_eq!(
        board.wrote,
        Vec::<Value>::new(),
        "a blank board is not kept"
    );

    board.line(1, (300.0, 400.0), (500.0, 500.0), 5.0, true);
    board.line(1, (300.0, 600.0), (500.0, 700.0), 6.0, true);
    assert_eq!(board.made.len(), 1);
    assert_eq!(board.made[0]["name"], "Wed 30 Dec, 21:45");
    assert_eq!(board.made[0]["paper"], true);
    let paths: Vec<_> = board.wrote.iter().map(|wrote| &wrote["path"]).collect();
    assert_eq!(paths[0], &json!(["boards", id]));
    let drawn = |path: &&&Value| path[0] == "items" && path[1] == id.as_str();
    assert_eq!(paths.iter().filter(drawn).count(), 2);
    assert!(paths.contains(&&json!(["last", "opened", id])));
}

#[test]
fn a_new_board_can_be_deleted_from_its_menu_once_it_is_kept_and_leaves_nothing() {
    let mut board = Board::opened_about(json!({}), r#"{"hand":true,"new":true}"#);
    board.view.act("new:Sums");
    board.see(two_boards());
    let id = board.wanted[0][1].as_str().unwrap().to_owned();
    board.pick("boards");
    assert!(board.offers("boards.menu.rename"));
    assert!(!board.offers("boards.menu.delete"));
    board.pick("boards");

    board.line(1, (300.0, 400.0), (500.0, 500.0), 5.0, true);
    board.wrote.clear();
    board.pick("boards");
    board.pick("boards.menu.delete");
    assert!(board.wrote.is_empty(), "it asks first");
    board.pick("deleting.delete");
    let removed: Vec<_> = board.wrote.iter().map(|wrote| &wrote["path"]).collect();
    let all = [
        json!(["boards", id]),
        json!(["items", id]),
        json!(["pages", id]),
        json!(["last", "opened", id]),
        json!(["last", "pages", id]),
        json!(["last", "board"]),
    ];
    assert_eq!(removed, all.iter().collect::<Vec<_>>());
    assert!(board.wrote.iter().all(|wrote| wrote.get("value").is_none()));
    assert!(board.offers("first"), "no other board opens by itself");
}

#[test]
fn a_screen_drawn_anew_after_its_board_was_made_shows_the_last_one_instead_of_nothing() {
    let mut board = Board::opened_about(json!({}), r#"{"hand":true,"new":true}"#);
    board.see(two_boards());
    assert!(board.wanted.is_empty());
    for _ in 0..6 * 60 {
        board.frame();
    }
    board.rest();
    assert!(board.made.is_empty());
    assert_eq!(board.wanted, [json!(["items", "page"])]);
}

#[test]
fn a_new_board_is_one_button_away_beside_the_open_one() {
    for (button, paper) in [("naming.ok", false), ("naming.new-paper", true)] {
        let mut board = Board::blank();
        board.pick("new");
        board.view.typed("Sums", 4, 4);
        board.rest();
        board.pick(button);
        assert_eq!(board.made.len(), 1);
        assert_eq!(board.made[0]["name"], "Sums");
        assert_eq!(board.made[0]["paper"] == json!(true), paper);

        board.pick("tool-pen");
        board.line(1, (300.0, 400.0), (500.0, 500.0), 5.0, true);
        board.line(1, (300.0, 600.0), (500.0, 700.0), 6.0, true);
        assert_eq!(board.strokes(), 2);
    }
}

fn png_size(ask: &Value) -> (u32, u32) {
    let png = BASE64_STANDARD
        .decode(
            ask["png"]
                .as_str()
                .unwrap_or_else(|| panic!("no picture in {ask}")),
        )
        .unwrap();
    assert_eq!(&png[1..4], b"PNG");
    let side = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
    (side(16), side(20))
}

#[test]
fn a_stroke_puts_the_keyboard_of_the_message_away() {
    let mut board = Board::blank();
    board.pick("say");
    assert!(board.view.editor().is_some());
    board.pick("tool-pen");
    board.pick("say");
    board.line(1, (300.0, 400.0), (500.0, 500.0), 1.0, false);
    assert!(board.view.editor().is_none());
    assert_eq!(board.strokes(), 1);
}

#[test]
fn a_message_from_the_page_waits_until_the_keyboard_is_gone_and_carries_all_of_the_page() {
    const KEYBOARD: f32 = 400.0;
    let mut board = Board::blank();
    board.view.resize(IPAD.0, IPAD.1, 2.0);
    let fed = json!({"module": "attn", "reset": true, "changes": [
        {"path": ["attn", "sessions", "s1"], "value": {"id": "s1", "label": "Planner", "state": "idle"}},
    ]});
    board.view.feed(&fed.to_string()).unwrap();
    let agent = json!({"path": ["draw", "boards", "page", "agent"], "value": "s1"});
    let fed = json!({"module": "draw", "changes": [agent]});
    board.view.feed(&fed.to_string()).unwrap();
    board.rest();

    board.pick("say");
    assert!(
        board.view.editor().is_some(),
        "the message field is not focused"
    );
    board.view.resize(IPAD.0, IPAD.1 - KEYBOARD, 2.0);
    board.view.typed("What is this?", 13, 13);
    board.rest();

    let part = attn_tile::part_key("phone", "send.go");
    let (x, y) = board.view.host.runtime().find(&part).expect("no Send");
    for phase in [0, 2] {
        board
            .view
            .touch(1, phase, x, y, 1.0 + f64::from(phase) / 40.0);
        board.frame();
    }
    let mut asked = None;
    let mut taken: Option<Value> = None;
    for frame in 0..120 {
        if frame == 6 {
            assert!(board.view.editor().is_none(), "the keyboard stays");
            board.view.resize(IPAD.0, IPAD.1, 2.0);
        }
        board.frame();
        if let Some(asks) = board.view.take_asks() {
            let asks: Vec<Value> = serde_json::from_str(&asks).unwrap();
            for ask in asks {
                if ask["command"] == "agent.message" {
                    asked = Some(ask);
                } else if ask.get("taken").is_some() {
                    taken = Some(ask);
                }
            }
        }
        if taken.is_some() {
            assert!(frame > 6 + 18, "pictured while the keyboard was going");
            break;
        }
        assert!(
            frame < 3 || asked.is_some(),
            "the phone does not have the message"
        );
    }
    let asked = asked.expect("nothing was sent");
    assert_eq!(asked["args"]["id"], "s1");
    let text = asked["args"]["text"].as_str().unwrap();
    assert!(text.contains("What is this?"), "{text}");
    assert_eq!(asked["awaits_picture"], true);
    let taken = taken.expect("no picture");
    assert_eq!(taken["id"], asked["id"]);
    let (w, h) = png_size(&taken["taken"]);
    assert!((1500..=1570).contains(&h), "{w}x{h}");
    assert!(
        (w as f32 / h as f32 - IPAD.0 / IPAD.1).abs() < 0.01,
        "{w}x{h}"
    );

    let ended = json!({"id": asked["id"], "outcome": "refused", "reason": "it is closed"});
    board.view.answer(&ended.to_string()).unwrap();
    board.rest();
    let shown = board.view.host.runtime().accessibility_json().to_string();
    assert!(shown.contains("it is closed"), "{shown}");
}

#[test]
fn a_message_from_a_new_unsaved_board_saves_it_and_reaches_the_agent() {
    let open_with_agent = || {
        let mut board = Board::opened_about(json!({}), r#"{"hand":true,"new":true}"#);
        board.view.act("new:Wed 30 Dec, 21:45");
        let sessions = json!({"module": "attn", "reset": true, "changes": [
            {"path": ["attn", "sessions", "s1"], "value": {"id": "s1", "label": "Planner", "state": "idle"}},
        ]});
        board.view.feed(&sessions.to_string()).unwrap();
        board.see(two_boards());
        let id = board.wanted[0][1].as_str().unwrap().to_owned();
        board.pick("to");
        board.pick("agents.menu.s1");
        assert!(
            board.wrote.is_empty(),
            "picking an agent does not save a blank board"
        );
        (board, id)
    };

    let (mut blank, blank_id) = open_with_agent();
    blank.pick("say");
    blank.view.typed("Draw a box", 10, 10);
    blank.rest();
    let send = attn_tile::part_key("phone", "send.go");
    let (x, y) = blank.view.host.runtime().find(&send).expect("no Send");
    let mut asks = Vec::new();
    for phase in [0, 2] {
        blank
            .view
            .touch(1, phase, x, y, 1.0 + f64::from(phase) / 40.0);
        blank.frame();
        if let Some(got) = blank.view.take_asks() {
            asks.extend(serde_json::from_str::<Vec<Value>>(&got).unwrap());
        }
    }
    for _ in 0..120 {
        blank.frame();
        if let Some(got) = blank.view.take_asks() {
            asks.extend(serde_json::from_str::<Vec<Value>>(&got).unwrap());
        }
        if asks.iter().any(|ask| ask.get("taken").is_some()) {
            break;
        }
    }
    let write_at = asks
        .iter()
        .position(|ask| ask["path"] == json!(["boards", &blank_id]))
        .unwrap_or_else(|| panic!("no board write in {asks:?}"));
    let message_at = asks
        .iter()
        .position(|ask| ask["command"] == "agent.message")
        .unwrap_or_else(|| panic!("no agent.message in {asks:?}"));
    assert!(
        write_at < message_at,
        "board write must precede agent.message: {asks:?}"
    );
    let message = &asks[message_at];
    assert_eq!(message["args"]["id"], "s1");
    assert_eq!(message["awaits_picture"], true);
    let text = message["args"]["text"].as_str().unwrap();
    assert!(text.contains("Draw a box"), "{text}");
    assert!(text.contains(&blank_id), "{text}");
    assert_eq!(asks[write_at]["value"]["agent"], "s1");
    let taken = asks
        .iter()
        .find(|ask| ask.get("taken").is_some())
        .expect("no picture");
    assert_eq!(taken["id"], message["id"]);

    let feed = json!({"module": "draw", "changes": [
        {"path": ["draw", "boards", &blank_id], "value": asks[write_at]["value"]},
    ]});
    blank.view.feed(&feed.to_string()).unwrap();
    blank
        .view
        .answer(&json!({"id": asks[write_at]["id"], "outcome": "ok"}).to_string())
        .unwrap();
    blank
        .view
        .answer(&json!({"id": message["id"], "outcome": "ok"}).to_string())
        .unwrap();
    blank.rest();
    let shown = blank.view.host.runtime().accessibility_json().to_string();
    assert!(shown.contains("Sent to Planner"), "{shown}");
    assert!(!shown.contains(attn_tile::MESSAGE_NEEDS_A_PRESS), "{shown}");

    let (mut saving, saving_id) = open_with_agent();
    let mut held = Vec::new();
    for (phase, x) in [(0, 300.0), (1, 360.0), (1, 420.0), (2, 460.0)] {
        saving.view.contact(crate::Contact {
            id: 1,
            phase,
            x,
            y: 500.0,
            time: 1.0 + f64::from(x) / 1000.0,
            pen: true,
            size: 1.0,
        });
        saving.frame();
        if let Some(got) = saving.view.take_asks() {
            held.extend(serde_json::from_str::<Vec<Value>>(&got).unwrap());
        }
    }
    let board_write = held
        .iter()
        .find(|ask| ask["path"] == json!(["boards", &saving_id]))
        .unwrap_or_else(|| panic!("stroke did not start board write: {held:?}"))
        .clone();

    let say = attn_tile::part_key("phone", "say");
    let (x, y) = saving.view.host.runtime().find(&say).expect("no say");
    for phase in [0, 2] {
        saving
            .view
            .touch(1, phase, x, y, 2.0 + f64::from(phase) / 40.0);
        saving.frame();
    }
    saving.view.typed("Look at this", 12, 12);
    saving.frame();
    saving.view.key("Enter", true, false);
    for _ in 0..120 {
        saving.frame();
        if let Some(got) = saving.view.take_asks() {
            held.extend(serde_json::from_str::<Vec<Value>>(&got).unwrap());
        }
        if held.iter().any(|ask| ask.get("taken").is_some()) {
            break;
        }
    }
    let message = held
        .iter()
        .find(|ask| ask["command"] == "agent.message")
        .unwrap_or_else(|| panic!("no agent.message while board write in flight: {held:?}"))
        .clone();
    assert_eq!(message["args"]["id"], "s1");
    assert!(
        message["args"]["text"]
            .as_str()
            .unwrap()
            .contains("Look at this")
    );

    let feed = json!({"module": "draw", "changes": [
        {"path": ["draw", "boards", &saving_id], "value": board_write["value"]},
    ]});
    saving.view.feed(&feed.to_string()).unwrap();
    saving
        .view
        .answer(&json!({"id": board_write["id"], "outcome": "ok"}).to_string())
        .unwrap();
    saving
        .view
        .answer(&json!({"id": message["id"], "outcome": "ok"}).to_string())
        .unwrap();
    for _ in 0..10 {
        saving.view.host.runtime_mut().frame(0.05);
        saving.frame();
        saving.home();
    }
    saving.rest();
    let board_writes = held
        .iter()
        .chain(saving.wrote.iter())
        .filter(|ask| ask["path"] == json!(["boards", &saving_id]))
        .count();
    assert_eq!(board_writes, 1, "board should be written once");
    assert_eq!(saving.strokes(), 1);
    let shown = saving.view.host.runtime().accessibility_json().to_string();
    assert!(shown.contains("Sent to Planner"), "{shown}");
    assert!(!shown.contains(attn_tile::MESSAGE_NEEDS_A_PRESS), "{shown}");

    let (mut dropped, dropped_id) = open_with_agent();
    dropped.pick("say");
    dropped.view.typed("Draw a tree", 11, 11);
    dropped.rest();
    let send = attn_tile::part_key("phone", "send.go");
    let (x, y) = dropped.view.host.runtime().find(&send).expect("no Send");
    let mut dropped_asks = Vec::new();
    for phase in [0, 2] {
        dropped
            .view
            .touch(1, phase, x, y, 1.0 + f64::from(phase) / 40.0);
        dropped.frame();
        if let Some(got) = dropped.view.take_asks() {
            dropped_asks.extend(serde_json::from_str::<Vec<Value>>(&got).unwrap());
        }
    }
    for _ in 0..120 {
        dropped.frame();
        if let Some(got) = dropped.view.take_asks() {
            dropped_asks.extend(serde_json::from_str::<Vec<Value>>(&got).unwrap());
        }
        if dropped_asks.iter().any(|ask| ask.get("taken").is_some()) {
            break;
        }
    }
    let first_write = dropped_asks
        .iter()
        .find(|ask| ask["path"] == json!(["boards", &dropped_id]))
        .unwrap_or_else(|| panic!("no initial board write in {dropped_asks:?}"));
    let dropped_message = dropped_asks
        .iter()
        .find(|ask| ask["command"] == "agent.message")
        .unwrap_or_else(|| panic!("no agent.message in {dropped_asks:?}"));
    dropped
        .view
        .answer(
            &json!({"id": first_write["id"], "outcome": "unknown", "reason": "The connection dropped."})
                .to_string(),
        )
        .unwrap();
    dropped.frame();
    dropped
        .view
        .answer(&json!({"id": dropped_message["id"], "outcome": "ok"}).to_string())
        .unwrap();
    dropped.rest();
    assert_eq!(dropped.made.len(), 1, "dropped board write must be retried");
    assert_eq!(dropped.made[0]["agent"], "s1");
    assert!(
        dropped
            .wrote
            .iter()
            .any(|ask| ask["path"] == json!(["boards", &dropped_id]))
    );
    assert!(
        dropped
            .wrote
            .iter()
            .any(|ask| ask["path"] == json!(["last", "opened", &dropped_id]))
    );
}
