//! The built-in Board module, where a person and agents draw on the same items.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{ModuleScreen, ModuleSourceEvent};
use attn_testkit::{Target, World};
use serde_json::{Value, json};

use super::module_kept_data::{data_changed, every_module_of, keep_data};
use super::module_messages::take_messages;
use super::module_screens::in_a_window_beside_an_agent;

const FILES: [(&str, &str); 4] = [
    (
        "board.luau",
        include_str!("../../../../../internal/modules/builtin/draw/board.luau"),
    ),
    (
        "hand.luau",
        include_str!("../../../../../internal/modules/builtin/draw/hand.luau"),
    ),
    (
        "letters.luau",
        include_str!("../../../../../internal/modules/builtin/draw/letters.luau"),
    ),
    (
        "rough.luau",
        include_str!("../../../../../internal/modules/builtin/draw/rough.luau"),
    ),
];

fn draw() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "draw".into(),
        title: "Board".into(),
        profile_id: "work".into(),
        built_in: Some(true),
        files: BTreeMap::from(FILES.map(|(name, text)| (name.to_owned(), text.to_owned()))),
        screens: vec![ModuleScreen {
            name: "board".into(),
            place: "tile".into(),
            script: Some("board.luau".into()),
            ..ModuleScreen::default()
        }],
        ..ModuleSourceEvent::new()
    }
}

struct Board {
    world: World,
    kept: Arc<Mutex<Value>>,
}

impl Board {
    /// The board "plan" with `items`, shown whole, so that the middle of one item is the middle of the view.
    fn with(items: Value) -> Board {
        Board::beside(items, json!({}))
    }

    /// The board "plan" with `items`, and a board "costs" with `others`.
    fn beside(items: Value, others: Value) -> Board {
        let data = json!({
            "boards": {
                "plan": {"name": "Plan", "style": "hand", "made": 1},
                "costs": {"name": "Costs", "style": "hand", "made": 1},
            },
            "items": {"plan": items, "costs": others},
            "last": {"board": "plan"},
        });
        let mut world = in_a_window_beside_an_agent(draw(), &[], (2400.0, 1000.0));
        let kept = keep_data(&world, "draw");
        *kept.lock().unwrap() = data.clone();
        world.daemon.emit(every_module_of("work", [(draw(), data)]));
        world.settle();
        Board { world, kept }
    }

    fn items(&self) -> Value {
        self.kept.lock().unwrap()["items"]["plan"].clone()
    }

    fn agent_changes(&mut self, id: &str, item: Option<Value>) {
        let mut kept = self.kept.lock().unwrap();
        let items = kept["items"]["plan"].as_object_mut().unwrap();
        match item.clone() {
            Some(item) => items.insert(id.into(), item),
            None => items.remove(id),
        };
        drop(kept);
        let path = ["items", "plan", id].map(str::to_owned).to_vec();
        self.world.daemon.emit(data_changed("draw", path, item));
        self.world.settle();
    }

    fn middle(&self) -> (f32, f32) {
        let body = Target::key("module.module-tile.body");
        let [x, y, w, h] = self.world.screen().bounds(body).expect("the board shows");
        (x + w / 2.0, y + (h - 10.0) / 2.0)
    }

    fn holds_from_the_middle(&mut self, by: (f32, f32)) -> (f32, f32) {
        let (x, y) = self.middle();
        let to = (x + by.0, y + by.1);
        self.world.gesture(|app| app.drag_from((x, y), to));
        to
    }

    fn click_beside_the_items(&mut self) {
        let (x, y) = self.middle();
        self.world.gesture(|app| app.click_at((x, y + 300.0)));
        self.world.settle();
    }

    fn writes_in_the_middle_item(&mut self) {
        let middle = self.middle();
        self.world.gesture(|app| app.click_at(middle));
        self.press("i");
        self.world.advance(Duration::from_millis(50));
    }

    fn starts_a_text_beside_the_items(&mut self) {
        self.click_beside_the_items();
        self.press("t");
        self.click_beside_the_items();
        self.world.advance(Duration::from_millis(50));
    }

    fn types(&mut self, words: &str) {
        self.world.gesture(|app| app.type_text(words));
        self.world.settle();
    }

    fn opens_board(&mut self, from: &str, to: &str) {
        let shown = format!("{from} ▾");
        (self.world).gesture(|app| app.click(Target::role("button").name(&shown)));
        self.world.settle();
        self.world
            .gesture(|app| app.click(Target::role("menu-item").name(to)));
        self.world.settle();
    }

    fn press(&mut self, chord: &str) {
        self.world.gesture(|app| app.press(chord));
        self.world.settle();
    }
}

fn api(x: i64, y: i64, text: &str) -> Value {
    json!({"type": "box", "x": x, "y": y, "w": 160, "h": 80, "text": text, "z": 1})
}

#[test]
fn a_person_and_an_agent_who_change_a_board_at_once_keep_each_others_items() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    let to = board.holds_from_the_middle((120.0, 60.0));
    let store = json!({"type": "database", "x": 0, "y": 200, "text": "Orders"});
    let reads = json!({"type": "arrow", "from": "box-1", "to": "orders", "text": "reads"});
    board.agent_changes("orders", Some(store.clone()));
    board.agent_changes("reads", Some(reads.clone()));
    let not_heard_of_yet = api(0, 400, "Late");
    board.kept.lock().unwrap()["items"]["plan"]["late"] = not_heard_of_yet.clone();
    board.world.gesture(|app| app.release(to));
    board.world.settle();

    let moved = board.items();
    assert_eq!(moved["orders"], store);
    assert_eq!(moved["reads"], reads);
    assert_eq!(moved["late"], not_heard_of_yet);
    assert_eq!(moved["box-1"], api(100, 50, "API"));

    board.press("u");
    let undone = json!({"box-1": api(0, 0, "API"), "orders": store, "reads": reads,
        "late": not_heard_of_yet});
    assert_eq!(board.items(), undone);
}

#[test]
fn an_undo_leaves_an_item_that_an_agent_changed_or_erased_since() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    let to = board.holds_from_the_middle((120.0, 60.0));
    board.world.gesture(|app| app.release(to));
    board.world.settle();
    let renamed = api(100, 50, "Orders API");
    board.agent_changes("box-1", Some(renamed.clone()));

    board.press("u");
    assert_eq!(board.items(), json!({"box-1": renamed}));

    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    let to = board.holds_from_the_middle((120.0, 60.0));
    board.world.gesture(|app| app.release(to));
    board.world.settle();
    board.agent_changes("box-1", None);

    board.press("u");
    assert_eq!(board.items(), json!({}));
}

#[test]
fn an_open_text_field_that_the_person_left_as_it_was_keeps_an_agents_words() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    board.writes_in_the_middle_item();
    board.agent_changes("box-1", Some(api(0, 0, "Orders API")));
    board.click_beside_the_items();
    assert_eq!(board.items(), json!({"box-1": api(0, 0, "Orders API")}));

    let mut board = Board::with(json!({"box-1": api(0, 0, "")}));
    board.writes_in_the_middle_item();
    board.agent_changes("box-1", Some(api(0, 0, "Web")));
    board.click_beside_the_items();
    assert_eq!(board.items(), json!({"box-1": api(0, 0, "Web")}));
}

#[test]
fn words_typed_on_one_board_stay_on_it_when_another_board_opens() {
    let mut board = Board::beside(
        json!({"box-1": api(0, 0, "API")}),
        json!({"box-1": api(0, 0, "Billing")}),
    );
    board.writes_in_the_middle_item();
    board.types("Gateway");
    board.opens_board("Plan", "Costs");
    board.click_beside_the_items();

    assert_eq!(board.items(), json!({"box-1": api(0, 0, "Gateway")}));
    let costs = board.kept.lock().unwrap()["items"]["costs"].clone();
    assert_eq!(costs, json!({"box-1": api(0, 0, "Billing")}));
}

#[test]
fn a_new_text_leaves_an_agents_text_of_the_same_name_and_undo_takes_all_of_it_back() {
    let api = json!({"box-1": api(0, 0, "API")});
    let mut board = Board::with(api.clone());
    board.starts_a_text_beside_the_items();
    let theirs = json!({"type": "text", "x": 0, "y": -200, "text": "from an agent"});
    board.agent_changes("text-1", Some(theirs.clone()));
    board.types("mine");
    board.press("Enter");
    let items = board.items();
    assert_eq!(items["text-1"], theirs);
    assert_eq!(items["text-2"]["text"], "mine");

    board.press("u");
    let without = json!({"box-1": api["box-1"], "text-1": theirs});
    assert_eq!(board.items(), without);

    board.starts_a_text_beside_the_items();
    board.press("Escape");
    board.press("u");
    assert_eq!(board.items(), without);
}

#[test]
fn a_box_that_the_person_is_drawing_leaves_an_agents_box_of_the_same_name() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    board.click_beside_the_items();
    board.press("r");
    let (x, y) = board.middle();
    let to = (x + 420.0, y + 210.0);
    (board.world).gesture(|app| app.drag_from((x + 240.0, y + 120.0), to));
    let theirs = api(0, 400, "from an agent");
    board.agent_changes("box-2", Some(theirs.clone()));
    board.world.gesture(|app| app.release(to));
    board.world.settle();

    let items = board.items();
    assert_eq!(items["box-2"], theirs);
    assert_eq!(items["box-3"]["type"], "box");
}

#[test]
fn a_new_box_is_saved_as_agents_read_it() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    board.click_beside_the_items();
    board.press("r");
    let (x, y) = board.middle();
    let from = (x + 240.0, y + 120.0);
    let to = (from.0 + 180.0, from.1 + 90.0);
    board.world.gesture(|app| {
        app.drag_from(from, to);
        app.release(to);
    });
    board.world.settle();
    board.world.gesture(|app| {
        app.type_text("Web");
        app.press("Enter");
    });
    board.world.settle();

    let drawn = json!({"type": "box", "x": 280, "y": 140, "w": 150, "h": 75, "text": "Web",
        "color": "text", "fill": "none", "z": 2});
    assert_eq!(
        board.items(),
        json!({"box-1": api(0, 0, "API"), "box-2": drawn})
    );
}

#[test]
fn every_kind_of_item_that_boards_hold_is_drawn_and_a_broken_one_is_named() {
    let mut board = Board::with(json!({
        "box-1": {"type": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "API", "fill": "light", "z": 1},
        "ellipse-1": {"type": "ellipse", "x": 240, "y": 0, "w": 160, "h": 80, "fill": "hatch", "fill_color": "accent"},
        "orders": {"type": "database", "x": 0, "y": 200, "text": "Orders", "color": "success"},
        "arrow-1": {"type": "arrow", "from": "box-1", "to": "orders", "text": "reads"},
        "arrow-2": {"type": "arrow", "x": 0, "y": 400, "x2": 90, "y2": 420},
        "text-1": {"type": "text", "x": 240, "y": 200, "text": "a note", "size": 20},
        "pen-1": {"type": "pen", "x": 240, "y": 300, "points": [0, 0, 10.5, 5, 20, 0]},
    }));
    board.click_beside_the_items();
    board.press("g");
    let shown = board.world.screen().to_string();
    assert!(shown.contains("7 items"), "{shown}");

    let pen = json!({"type": "pen", "x": 0, "y": 0, "points": [0, 0, 10]});
    let arrow = json!({"type": "arrow", "from": "box-1", "to": "gone"});
    for (broken, why) in [
        (
            json!({"type": "box", "text": "no place"}),
            "lost needs x and y",
        ),
        (pen, "lost needs points, as x and y in turn"),
        (arrow, "lost is joined to gone, which is not on the board"),
    ] {
        board.agent_changes("lost", Some(broken));
        let shown = board.world.screen().to_string();
        assert!(shown.contains(why), "{shown}");
    }
}

fn sends_a_message(board: &mut Board, words: &str) -> String {
    take_messages(&board.world);
    let agent = ["boards", "plan", "agent"].map(str::to_owned).to_vec();
    let picks = data_changed("draw", agent, Some(json!("a1")));
    board.world.daemon.emit(picks);
    board.world.settle();
    board.press("s");
    board.world.gesture(|app| {
        app.type_text(words);
        app.press("Enter");
    });
    board.world.settle_until("the message is sent", |world| {
        !world.daemon.sent_of("quick_capture_send").is_empty()
    });
    let sent = board.world.daemon.sent_of("quick_capture_send");
    assert_eq!(sent[0]["mailbox"]["session_id"], "a1");
    sent[0]["content"].as_str().unwrap().to_owned()
}

#[test]
fn a_message_from_the_board_tells_the_agent_what_is_selected_and_how_to_draw_on_it() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    let middle = board.middle();
    board.world.gesture(|app| app.click_at(middle));
    let words = sends_a_message(&mut board, "Add a database");
    assert!(words.starts_with("Add a database\n"), "{words}");
    for told in [
        r#"the board "Plan" in attn (module draw, board id plan). Selected: box-1."#,
        r#"attn module data put draw '["items","plan","<id>"]'"#,
    ] {
        assert!(words.contains(told), "{words}");
    }
}

#[test]
fn a_message_from_a_later_page_tells_the_agent_which_page_it_is_and_how_to_draw_there() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    board.clicks("Add a page");
    let added = board.added_page();
    let words = sends_a_message(&mut board, "Add a database");
    for told in [
        r#"page 2 of 2 of the board "Plan" in attn (module draw, board id plan). Nothing is selected, so it is about the whole page."#.to_owned(),
        format!(r#"attn module data put draw '["items","{added}","<id>"]'"#),
        r#"attn module data get draw '["pages","plan"]'"#.to_owned(),
    ] {
        assert!(words.contains(&told), "{words}");
    }
}

impl Board {
    /// The app loses the daemon and finds it again with `data`.
    fn comes_back_with(&mut self, data: Value) {
        self.kept = keep_data(&self.world, "draw");
        *self.kept.lock().unwrap() = data.clone();
        self.world.daemon.disconnect();
        self.world.settle();
        self.world.advance(Duration::from_secs(1));
        self.world.settle();
        (self.world.daemon).emit(every_module_of("work", [(draw(), data)]));
        self.world.settle();
    }

    fn page(&self, id: &str) -> Value {
        self.kept.lock().unwrap()["items"][id].clone()
    }

    fn added_page(&self) -> String {
        let kept = self.kept.lock().unwrap();
        let pages = kept["pages"]["plan"].as_object().expect("a page was added");
        pages.keys().next_back().unwrap().clone()
    }

    fn clicks(&mut self, button: &str) {
        self.world
            .gesture(|app| app.click(Target::role("button").name(button)));
        self.world.settle();
    }

    fn shows(&self, words: &str) -> bool {
        self.world.screen().to_string().contains(words)
    }

    fn draws_a_stroke(&mut self) {
        self.press("p");
        let to = self.holds_from_the_middle((60.0, 30.0));
        self.world.gesture(|app| app.release(to));
        self.press("v");
    }
}

#[test]
fn a_board_from_before_pages_keeps_its_drawing_on_the_first_page_and_a_new_page_starts_empty() {
    let old = json!({"box-1": api(0, 0, "API")});
    let mut board = Board::with(old.clone());
    assert!(!board.shows("Page 1 of"));

    board.clicks("Add a page");
    assert!(board.shows("Page 2 of 2"));
    let added = board.added_page();
    assert!(added.starts_with("plan/"), "{added}");
    board.draws_a_stroke();
    let drawn = board.page(&added);
    let strokes: Vec<_> = drawn.as_object().unwrap().values().collect();
    assert_eq!(strokes.len(), 1);
    assert_eq!(strokes[0]["type"], "pen");
    assert_eq!(board.items(), old);

    board.press("[");
    assert!(board.shows("Page 1 of 2"));
    let to = board.holds_from_the_middle((120.0, 60.0));
    board.world.gesture(|app| app.release(to));
    board.world.settle();
    assert_eq!(board.items(), json!({"box-1": api(100, 50, "API")}));
    assert_eq!(board.page(&added), drawn);

    board.press("]");
    board.press("u");
    assert_eq!(board.page(&added), json!({}));
    assert_eq!(board.items(), json!({"box-1": api(100, 50, "API")}));
}

#[test]
fn a_stroke_whose_saving_was_cut_off_is_saved_on_its_page_after_the_person_turned_it() {
    let old = json!({"box-1": api(0, 0, "API")});
    let mut board = Board::with(old.clone());
    board.clicks("Add a page");
    let added = board.added_page();
    let data = board.kept.lock().unwrap().clone();
    board.world.daemon.on("change_module_data", |_| Vec::new());
    board.draws_a_stroke();
    board.press("[");
    assert_eq!(board.page(&added), Value::Null);

    board.comes_back_with(data);
    assert_eq!(board.page(&added), Value::Null);
    board.world.advance(Duration::from_secs(2));
    board.world.settle();

    assert_eq!(board.page(&added).as_object().unwrap().len(), 1);
    assert_eq!(board.items(), old);
}

#[test]
fn a_change_whose_saving_was_cut_off_leaves_what_an_agent_wrote_there_meanwhile() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    let mut data = board.kept.lock().unwrap().clone();
    board.world.daemon.on("change_module_data", |_| Vec::new());
    let to = board.holds_from_the_middle((120.0, 60.0));
    board.world.gesture(|app| app.release(to));

    let theirs = json!({"box-1": api(500, 500, "Orders API")});
    data["items"]["plan"] = theirs.clone();
    board.comes_back_with(data);
    board.world.advance(Duration::from_secs(2));
    board.world.settle();

    assert_eq!(board.items(), theirs);
    assert!(board.shows("box-1 was changed meanwhile"));
}

#[test]
fn a_tap_of_the_pen_leaves_a_dot_that_shows() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    board.click_beside_the_items();
    board.press("p");
    board.click_beside_the_items();
    let items = board.items();
    let dot = (items.as_object().unwrap().iter()).find(|(id, _)| id.starts_with("pen-"));
    let points = dot.expect("a dot").1["points"].as_array().unwrap().clone();
    assert_eq!(points.len(), 4, "{points:?}");
    assert_ne!(points[..2], points[2..], "{points:?}");
}

fn written(strokes: usize, points: usize) -> Value {
    let stroke = |n: usize| {
        let points: Vec<_> = (0..points).flat_map(|i| [i % 90, i % 7]).collect();
        let at =
            json!({"type": "pen", "x": 10 + n % 7 * 100, "y": n * 5, "points": points, "z": n});
        (format!("pen-{n}"), at)
    };
    Value::Object((0..strokes).map(stroke).collect())
}

#[test]
fn a_nearly_full_page_shows_all_its_strokes_again_after_another_page() {
    let mut board = Board::beside(written(100, 190), written(195, 200));
    for (from, to) in [("Plan", "Costs"), ("Costs", "Plan"), ("Plan", "Costs")] {
        board.opens_board(from, to);
        assert!(!board.shows("not drawn"), "{to} after {from}");
        assert!(!board.shows("stopped"), "{to} after {from}");
    }
}

#[test]
fn a_board_with_more_than_can_be_drawn_at_once_shows_the_rest_when_zoomed_in() {
    let mut board = Board::with(written(400, 200));
    assert!(board.shows("not drawn"));
    board.click_beside_the_items();
    for _ in 0..8 {
        board.press("+");
    }
    assert!(!board.shows("not drawn"));
    assert!(!board.shows("stopped"));
}

#[test]
fn a_press_on_a_button_that_can_do_nothing_leaves_no_ink_under_it() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    board.clicks("Add a page");
    let added = board.added_page();
    board.click_beside_the_items();
    board.press("p");
    let after = Target::role("button").name("Page after");
    let [x, y, w, h] = board.world.screen().bounds(after).expect("the button");
    board
        .world
        .gesture(|app| app.click_at((x + w / 2.0, y + h / 2.0)));
    board.world.settle();
    assert_eq!(board.page(&added), Value::Null);
}

#[test]
fn a_page_of_long_notes_stays_drawn_when_an_agent_changes_one() {
    let line = "The orders service writes each order to the queue";
    let note = |n: i64, first: &str| {
        let text = format!("{first}\n{}", [line; 9].join("\n"));
        json!({"type": "text", "x": n % 2 * 700, "y": n / 2 * 500, "text": text, "z": n})
    };
    let notes = (0..4).map(|n| (format!("note-{n}"), note(n, line)));
    let mut board = Board::with(Value::Object(notes.collect()));
    for turn in 0..4 {
        board.agent_changes("note-2", Some(note(2, &format!("Changed {turn}"))));
        board.world.settle();
        assert!(!board.shows("stopped"), "after change {turn}");
    }
}
