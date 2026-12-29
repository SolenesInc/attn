//! The built-in Board drawn as the phone app draws it, written on by hand.

use std::time::Instant;

use serde_json::{Map, Value, json};

use crate::headless::LayerHost;
use crate::{Phone, View, spec};

const IPAD: (f32, f32) = (820.0, 1180.0);

fn board_files() -> String {
    let folder = std::env::var("ATTN_BOARD_FOLDER").unwrap_or_else(|_| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../internal/modules/builtin/draw"
        )
        .to_owned()
    });
    let files: Map<String, Value> = ["board.luau", "hand.luau", "letters.luau", "rough.luau"]
        .into_iter()
        .map(|name| {
            let source = std::fs::read_to_string(format!("{folder}/{name}")).unwrap();
            (name.to_owned(), json!(source))
        })
        .collect();
    Value::Object(files).to_string()
}

struct Board {
    view: View,
    items: Map<String, Value>,
    slowest_ms: f64,
    frames: Vec<f64>,
}

impl Board {
    fn new(items: Value) -> Board {
        let mut view = View::new(LayerHost::new(spec(), Phone::new(false, 2.0), IPAD));
        view.set_module("draw", "board.luau", &board_files(), r#"{"hand":true}"#)
            .unwrap();
        view.set_fits(false, false);
        view.shown(true);
        let mut board = Board {
            view,
            items: items.as_object().unwrap().clone(),
            slowest_ms: 0.0,
            frames: Vec::new(),
        };
        let mut changes = vec![
            json!({"path": ["draw", "boards", "page"], "value": {"name": "Page", "style": "hand", "made": 1}}),
            json!({"path": ["draw", "last", "board"], "value": "page"}),
        ];
        for (id, item) in &board.items {
            changes.push(json!({"path": ["draw", "items", "page", id], "value": item}));
        }
        let fed = json!({"module": "draw", "reset": true, "changes": changes});
        board.view.feed(&fed.to_string()).unwrap();
        board.rest();
        board
    }

    fn frame(&mut self) -> bool {
        let start = Instant::now();
        let animating = self.view.frame().animating;
        self.frames.push(start.elapsed().as_secs_f64() * 1000.0);
        animating
    }

    /// Answers what the board wrote, as the home does: the change first, then how the write ended.
    fn home(&mut self) {
        let Some(asks) = self.view.take_asks() else {
            return;
        };
        let asks: Vec<Value> = serde_json::from_str(&asks).unwrap();
        for ask in asks {
            let path = ask["path"].as_array().unwrap().clone();
            if path[0] == "items" {
                let id = path[2].as_str().unwrap().to_owned();
                match ask.get("value") {
                    Some(value) => self.items.insert(id, value.clone()),
                    None => self.items.remove(&id),
                };
            }
            let mut full = vec![json!("draw")];
            full.extend(path);
            let mut change = json!({ "path": full });
            if let Some(value) = ask.get("value") {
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

    fn pick(&mut self, button: &str) {
        let part = attn_tile::part_key("phone", button);
        let (x, y) =
            (self.view.host.runtime().find(&part)).unwrap_or_else(|| panic!("no {button}"));
        for phase in [0, 2] {
            self.view.touch(1, phase, x, y, f64::from(phase) / 40.0);
            self.frame();
        }
        self.rest();
    }

    fn write_stroke(&mut self, stroke: &[f32], at: (f32, f32), zoom: f32) {
        let to = |i: usize| (at.0 + stroke[i] * zoom, at.1 + stroke[i + 1] * zoom);
        let (x, y) = to(0);
        self.view.touch(1, 0, x, y, 0.0);
        self.frame();
        let last = stroke.len() - 2;
        let mut i = 2;
        while i < last {
            for _ in 0..2 {
                if i < last {
                    let (x, y) = to(i);
                    self.view.touch(1, 1, x, y, i as f64 / 480.0);
                    i += 2;
                }
            }
            self.frame();
        }
        let (x, y) = to(last);
        self.view.touch(1, 2, x, y, 1.0);
        self.frame();
        self.home();
    }

    fn spread(&mut self, what: &str) {
        let mut ms = std::mem::take(&mut self.frames);
        ms.sort_by(f64::total_cmp);
        let at = |share: f64| ms[((ms.len() - 1) as f64 * share) as usize];
        println!(
            "{what}: {} frames, median {:.2} ms, p95 {:.2}, p99 {:.2}, worst {:.2}",
            ms.len(),
            at(0.5),
            at(0.95),
            at(0.99),
            at(1.0)
        );
        self.slowest_ms = at(1.0);
    }
}

fn page() -> Vec<Vec<f32>> {
    let path = std::env::var("ATTN_INK_PAGE").expect("ATTN_INK_PAGE names the page of strokes");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn saved(share: f64) -> Value {
    let path =
        std::env::var("ATTN_INK_ITEMS").expect("ATTN_INK_ITEMS names the page as it is saved");
    let items: Map<String, Value> =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let some = (items.len() as f64 * share) as i64;
    let held = items
        .into_iter()
        .filter(|(_, item)| item["z"].as_i64().unwrap() <= some);
    Value::Object(held.collect())
}

#[test]
#[ignore = "a measurement that needs ATTN_INK_PAGE"]
fn measure_a_page_full_of_handwriting() {
    let strokes = page();
    for share in [0.0, 0.25, 0.5, 1.0] {
        let mut board = Board::new(saved(share));
        let some = board.items.len();
        let frames = board.rest();
        board.spread(&format!("{some} strokes held, open ({frames} to rest)"));
        board.pick("tool-pen");
        board.rest();
        board.frames.clear();
        let had = board.items.len();
        for stroke in strokes.iter().take(60) {
            board.write_stroke(stroke, (10.0, 60.0), 1.0);
        }
        board.spread("  60 strokes written");
        board.rest();
        assert_eq!(board.items.len() - had, 60, "strokes saved");
    }
}

const FINGER: f32 = 20.0;
const HAND: f32 = 70.0;

impl Board {
    fn blank() -> Board {
        Board::new(json!({
            "page-1": {"type": "page", "x": 0, "y": 0, "w": 800, "h": 1130, "z": -1},
        }))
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
    let start = Instant::now();
    while board.strokes() == 0 && start.elapsed().as_secs() < 5 {
        std::thread::sleep(std::time::Duration::from_millis(50));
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

#[test]
fn what_the_phone_measured_of_the_ink_is_saved() {
    let mut board = Board::blank();
    let told = json!({"module": "draw", "changes": [{"path": ["draw", "phone", "ink"], "value": {"strokes": 10}}]});
    board.view.feed(&told.to_string()).unwrap();
    let mut asked = String::new();
    for _ in 0..5 {
        board.view.frame();
        asked += &board.view.take_asks().unwrap_or_default();
    }
    assert!(asked.contains("timing"), "{asked}");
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
