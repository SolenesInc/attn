//! The built-in Board module, where a person and agents draw on the same items.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_protocol::{
    ModuleAsk, ModuleItemList, ModulePersonCommand, ModuleScreen, ModuleSourceEvent, ProfileID,
};
use attn_testkit::{Target, World};
use serde_json::{Value, json};

use super::module_kept_data::{data_changed, every_module_of, keep_data};
use super::module_messages::take_messages;
use super::module_screens::in_a_window_beside_an_agent;

const FILES: [(&str, &str); 9] = [
    (
        "board.luau",
        include_str!("../../../../../internal/modules/builtin/draw/board.luau"),
    ),
    (
        "deleted.luau",
        include_str!("../../../../../internal/modules/builtin/draw/deleted.luau"),
    ),
    (
        "hand.luau",
        include_str!("../../../../../internal/modules/builtin/draw/hand.luau"),
    ),
    (
        "icons.luau",
        include_str!("../../../../../internal/modules/builtin/draw/icons.luau"),
    ),
    (
        "kinds.luau",
        include_str!("../../../../../internal/modules/builtin/draw/kinds.luau"),
    ),
    (
        "letters.luau",
        include_str!("../../../../../internal/modules/builtin/draw/letters.luau"),
    ),
    (
        "rough.luau",
        include_str!("../../../../../internal/modules/builtin/draw/rough.luau"),
    ),
    (
        "strokes.luau",
        include_str!("../../../../../internal/modules/builtin/draw/strokes.luau"),
    ),
    (
        "touch.luau",
        include_str!("../../../../../internal/modules/builtin/draw/touch.luau"),
    ),
];

pub(super) fn draw() -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: "draw".into(),
        title: "Board".into(),
        profile_id: ProfileID::new("work"),
        built_in: Some(true),
        files: BTreeMap::from(FILES.map(|(name, text)| (name.to_owned(), text.to_owned()))),
        screens: vec![ModuleScreen {
            name: "board".into(),
            place: attn_protocol::ModulePlace::Tile,
            script: Some("board.luau".into()),
            ..ModuleScreen::default()
        }],
        commands: vec![
            ModulePersonCommand {
                name: "open".into(),
                title: "Open a board".into(),
                screen: Some("board".into()),
                ask: Some(ModuleAsk {
                    words: "Find a board, or name a new one".into(),
                    arg: "board".into(),
                    optional: false,
                    list: Some(ModuleItemList {
                        data: "boards".into(),
                        title: "name".into(),
                        newest: Some("used".into()),
                    }),
                }),
                new: Some("new".into()),
                ..ModulePersonCommand::default()
            },
            ModulePersonCommand {
                name: "new".into(),
                title: "New board".into(),
                screen: Some("board".into()),
                ask: Some(ModuleAsk {
                    words: "Name the board, or leave it blank".into(),
                    arg: "name".into(),
                    optional: true,
                    list: None,
                }),
                ..ModulePersonCommand::default()
            },
        ],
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
        rune_luau::clock::count_time(Duration::ZERO);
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

    /// Pulls a selection around the whole page, which the Board shows in the middle.
    fn select_all(&mut self) {
        let body = Target::key("module.module-tile.body");
        let [x, y, w, h] = self.world.screen().bounds(body).expect("the board shows");
        let (from, to) = ((x + 6.0, y + h - 84.0), (x + w - 6.0, y + 6.0));
        self.world.gesture(|app| app.drag_from(from, to));
        self.world.gesture(|app| app.release(to));
        self.world.settle();
    }

    fn drags_all(&mut self) {
        self.click_beside_the_items();
        self.select_all();
        let (x, y) = self.middle();
        self.world
            .gesture(|app| app.drag_from((x, y), (x + 30.0, y)));
        self.world.gesture(|app| app.release((x + 60.0, y + 30.0)));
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
    assert_eq!(items["text-2"]["type"], "text");
    assert!(items["text-2"]["x"].is_number() && items["text-2"]["y"].is_number());

    board.press("u");
    let without = json!({"box-1": api["box-1"], "text-1": theirs});
    assert_eq!(board.items(), without);

    board.starts_a_text_beside_the_items();
    board.press("Escape");
    board.press("u");
    assert_eq!(board.items(), without);
}

#[test]
fn cancelling_or_undoing_a_new_text_leaves_an_empty_page_removable_and_clean() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    board.clicks("Add a page");
    assert!(board.shows("Page 2 of 2"));
    let added = board.added_page();
    let mid = board.middle();

    board.press("t");
    board.world.gesture(|app| app.click_at(mid));
    board.world.advance(Duration::from_millis(50));
    board.press("Escape");

    board.world.gesture(|app| app.click_at(mid));
    board.world.settle();
    assert_eq!(board.page(&added), Value::Null);
    assert!(!board.shows("Erase what is selected"));
    board.opens_board("Plan", "Remove this empty page");
    assert!(!board.shows("Page 2 of 2"));

    board.clicks("Add a page");
    assert!(board.shows("Page 2 of 2"));
    let second = board.added_page();
    board.press("t");
    board.world.gesture(|app| app.click_at(mid));
    board.world.advance(Duration::from_millis(50));
    board.press("Escape");

    board.press("t");
    board.world.gesture(|app| app.click_at(mid));
    board.world.advance(Duration::from_millis(50));
    board.types("kept");
    board.press("Enter");
    let placed = &board.page(&second)["text-1"];
    assert_eq!(placed["type"], "text");
    assert_eq!(placed["text"], "kept");
    assert!(placed["x"].is_number() && placed["y"].is_number());
    assert!(!board.shows("Cannot draw"));

    board.press("u");
    assert_eq!(board.page(&second), json!({}));
    board.opens_board("Plan", "Remove this empty page");
    assert!(!board.shows("Page 2 of 2"));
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
fn a_message_from_the_board_says_what_is_selected_and_where_to_read_how_to_draw_in_four_lines() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    let middle = board.middle();
    board.world.gesture(|app| app.click_at(middle));
    let words = sends_a_message(&mut board, "Add a database");
    let lines: Vec<&str> = words.lines().collect();
    assert_eq!(lines.len(), 4, "{words}");
    assert_eq!(lines[0], "Add a database");
    let about = r#"From the board "Plan" (board plan, page plan). Selected: box-1. In view: x "#;
    assert!(lines[2].starts_with(about), "{words}");
    assert!(lines[3].ends_with("attn module guide board"), "{words}");
}

#[test]
fn a_message_from_a_later_page_tells_the_agent_which_page_it_is() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    board.clicks("Add a page");
    let added = board.added_page();
    let words = sends_a_message(&mut board, "Add a database");
    let about = format!(
        r#"From the board "Plan", page 2 of 2 (board plan, page {added}). About the whole page."#
    );
    assert!(words.contains(&about), "{words}");
}

#[test]
fn a_message_sent_while_a_box_is_written_in_saves_its_words_first() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "hi")}));
    take_messages(&board.world);
    let agent = ["boards", "plan", "agent"].map(str::to_owned).to_vec();
    (board.world.daemon).emit(data_changed("draw", agent, Some(json!("a1"))));
    board.world.settle();
    board.writes_in_the_middle_item();
    board.world.gesture(|app| {
        app.press("mod+a");
        app.type_text("1+1=");
    });
    board
        .world
        .gesture(|app| app.click(Target::role("text-input").name("Message")));
    board.world.gesture(|app| {
        app.type_text("What is it?");
        app.press("Enter");
    });
    board.world.settle_until("the message is sent", |world| {
        !world.daemon.sent_of("quick_capture_send").is_empty()
    });
    assert_eq!(board.items()["box-1"]["text"], "1+1=");
    board.agent_changes("box-1", Some(api(0, 0, "2")));
    assert!(!board.shows("Changed meanwhile"), "the box is still open");
    board.click_beside_the_items();
    assert_eq!(board.items()["box-1"]["text"], "2");
}

#[test]
fn the_send_button_saves_an_open_box_before_the_message_goes() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "hi")}));
    take_messages(&board.world);
    let agent = ["boards", "plan", "agent"].map(str::to_owned).to_vec();
    (board.world.daemon).emit(data_changed("draw", agent, Some(json!("a1"))));
    board.world.settle();
    board.world.gesture(|app| {
        app.click(Target::role("text-input").name("Message"));
        app.type_text("What is it?");
    });
    board.writes_in_the_middle_item();
    board.world.gesture(|app| {
        app.press("mod+a");
        app.type_text("1+1=");
    });
    (board.world).gesture(|app| app.click(Target::role("button").name("Send")));
    board.world.settle_until("the message is sent", |world| {
        !world.daemon.sent_of("quick_capture_send").is_empty()
    });
    assert_eq!(board.items()["box-1"]["text"], "1+1=");
}

#[test]
fn words_written_in_a_box_that_an_agent_erases_bring_the_box_back() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "hi")}));
    board.writes_in_the_middle_item();
    board.world.gesture(|app| {
        app.press("mod+a");
        app.type_text("mine");
    });
    board.agent_changes("box-1", None);
    assert!(board.shows("Erased meanwhile"));
    board.press("Enter");
    assert_eq!(board.items()["box-1"], api(0, 0, "mine"));
    assert!(board.shows("Your words brought back"));
    board.press("u");
    assert!(board.items().get("box-1").is_none());
}

#[test]
fn a_box_erased_by_its_button_while_written_in_stays_erased_and_undo_brings_its_words_back() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "hi")}));
    board.writes_in_the_middle_item();
    board.world.gesture(|app| {
        app.press("mod+a");
        app.type_text("mine");
    });
    board.clicks("Erase what is selected");
    assert!(board.items().get("box-1").is_none());
    board.clicks("Undo");
    assert_eq!(board.items()["box-1"]["text"], "mine");
}

#[test]
fn a_box_erased_with_a_key_after_a_tool_was_picked_while_writing_stays_erased() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "hi")}));
    board.writes_in_the_middle_item();
    board.world.gesture(|app| {
        app.press("mod+a");
        app.type_text("mine");
    });
    board.clicks("Select, move and resize");
    assert_eq!(board.items()["box-1"]["text"], "mine");
    board.press("x");
    assert!(board.items().get("box-1").is_none());
    board.click_beside_the_items();
    assert!(board.items().get("box-1").is_none());
}

#[test]
fn an_open_box_shows_what_an_agent_wrote_there_and_undo_brings_that_back_over_the_persons_words() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "hi")}));
    board.writes_in_the_middle_item();
    board.world.gesture(|app| {
        app.press("mod+a");
        app.type_text("mine");
    });
    board.agent_changes("box-1", Some(api(0, 0, "theirs")));
    assert!(board.shows(r#"Changed meanwhile to \"theirs\""#));
    board.press("Enter");
    assert_eq!(board.items()["box-1"]["text"], "mine");
    assert!(board.shows("Your words replaced"));
    board.press("u");
    assert_eq!(board.items()["box-1"]["text"], "theirs");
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
fn a_long_note_opens_after_a_nearly_full_page() {
    let line = "The orders service writes each order to the queue";
    let text = [line; 40].join("\n");
    let note = json!({"note-1": {"type": "text", "x": 0, "y": 0, "text": text, "z": 1}});
    let mut board = Board::beside(written(198, 200), note);
    for (from, to) in [("Plan", "Costs"), ("Costs", "Plan")] {
        board.opens_board(from, to);
        assert!(!board.shows("not drawn"), "{to} after {from}");
        assert!(!board.shows("stopped"), "{to} after {from}");
    }
}

/// Answers the Board's changes as a home does that keeps them, beside `items`.
fn keep_again(board: &mut Board, items: Value) {
    let kept = keep_data(&board.world, "draw");
    let mut data = board.kept.lock().unwrap().clone();
    data["items"]["plan"] = items;
    *kept.lock().unwrap() = data;
    board.kept = kept;
}

fn line(x: i64, y: i64) -> Value {
    json!({"type": "pen", "x": x, "y": y, "points": [0, 0, 60, 20, 120, 40], "z": 1})
}

#[test]
fn an_undo_leaves_a_stroke_that_an_agent_moved_since_and_a_move_keeps_the_color_an_agent_gave() {
    let mut board = Board::with(json!({"pen-1": line(0, 0)}));
    board.drags_all();
    let moved = board.items()["pen-1"].clone();
    assert_ne!(moved["x"], json!(0));
    board.agent_changes("pen-1", Some(line(700, 300)));
    board.press("u");
    assert_eq!(board.items(), json!({"pen-1": line(700, 300)}));
    assert!(board.shows("changed since: pen-1"));

    let mut board = Board::with(json!({"pen-1": line(0, 0)}));
    board.drags_all();
    let mut red = board.items()["pen-1"].clone();
    red["color"] = json!("error");
    board.agent_changes("pen-1", Some(red.clone()));
    board.press("u");
    red["x"] = json!(0);
    red["y"] = json!(0);
    assert_eq!(board.items(), json!({"pen-1": red}));
}

#[test]
fn a_stroke_whose_move_the_home_refuses_is_back_where_it_was() {
    let old = json!({"pen-1": line(0, 0)});
    let mut board = Board::with(old.clone());
    board.world.daemon.on("change_module_data", |request| {
        vec![json!({
            "event": "change_module_data_result", "request_id": request["request_id"],
            "success": false, "error": "the disk is full"
        })]
    });
    board.drags_all();
    assert!(board.shows("Not saved"));
    keep_again(&mut board, old.clone());
    board.drags_all();
    let once = board.items()["pen-1"].clone();

    let mut other = Board::with(old);
    other.drags_all();
    assert_eq!(once, other.items()["pen-1"]);
}

#[test]
fn a_move_sent_again_leaves_a_later_move_of_the_same_stroke() {
    let mut board = Board::with(json!({"pen-1": line(0, 0)}));
    let data = board.kept.lock().unwrap().clone();
    board.world.daemon.on("change_module_data", |_| Vec::new());
    board.drags_all();
    keep_again(&mut board, data["items"]["plan"].clone());
    board.world.daemon.disconnect();
    board.world.settle();
    board.world.advance(Duration::from_secs(1));
    board.world.settle();
    (board.world.daemon).emit(every_module_of("work", [(draw(), data)]));
    board.world.settle();
    board.press("l");
    for _ in 0..20 {
        board.world.advance(Duration::from_secs(1));
        board.world.settle();
    }
    let at = board.items()["pen-1"].clone();
    assert_eq!((&at["x"], &at["y"]), (&json!(60), &json!(25)));
}

#[test]
fn a_page_that_was_moved_is_saved_whole_while_the_board_is_out_of_sight() {
    let stroke = |n: usize| {
        let at = json!({"type": "pen", "x": n % 40 * 20, "y": n / 40 * 20, "points": [0, 0, 18, 14], "z": n});
        (format!("pen-{n}"), at)
    };
    let page = Value::Object((0..800).map(stroke).collect());
    let mut board = Board::with(page.clone());
    board.select_all();
    let (x, y) = board.middle();
    board
        .world
        .gesture(|app| app.drag_from((x, y), (x + 30.0, y)));
    let waiting = |board: &Board| {
        let items = board.items();
        let still = |id: &&String| items[&id[..]]["x"] == page[&id[..]]["x"];
        page.as_object().unwrap().keys().filter(still).count()
    };
    (board.world).gesture_in_motion(|app| app.release((x + 60.0, y + 30.0)));
    let mut d1 = (super::queue::one_desktop(vec![super::sidebar::session("a1", "working")])
        .desktops
        .unwrap())
    .remove(0);
    let tile = json!({
        "type": "tile",
        "tile_id": "module-tile",
        "tile_kind": "module",
        "tile_params": json!({"module": "draw", "screen": "board"}).to_string(),
    });
    d1.tree_json = attn_testkit::tree::row([attn_testkit::tree::pane("p0"), tile]).to_string();
    d1.active_pane_id = "p0".into();
    (board.world).gesture_in_motion(|app| {
        app.update(|state, tx| {
            attn_app::dispatch(state, attn_app::Action::SessionGoToDashboard, tx);
        });
    });
    board
        .world
        .deliver_one_frame(attn_protocol::ProfileArrangementChangedMessage {
            profile: attn_protocol::Profile {
                id: ProfileID::new("work"),
                name: "Work".into(),
                current_desktop_id: "work/home".into(),
                ..attn_protocol::Profile::default()
            },
            desktops: vec![super::queue::home_desktop(), d1],
            ..attn_protocol::ProfileArrangementChangedMessage::new()
        });
    let body = Target::key("module.module-tile.body");
    assert!(
        board.world.screen().bounds(body).is_none(),
        "the Board still shows"
    );
    let hidden_with = waiting(&board);
    assert!(hidden_with > 0, "all was saved before the Board was hidden");
    for _ in 0..80 {
        board.world.advance(Duration::from_millis(16));
        board.world.settle();
    }
    assert_eq!(waiting(&board), 0, "of {hidden_with}");
}

#[test]
fn a_whole_page_of_small_strokes_moves_and_takes_a_color_as_one_and_undo_brings_it_back() {
    let stroke = |n: usize| {
        let at = json!({"type": "pen", "x": n % 40 * 20, "y": n / 40 * 20, "points": [0, 0, 18, 14], "z": n, "note": n});
        (format!("pen-{n}"), at)
    };
    let page = Value::Object((0..800).map(stroke).collect());
    let mut board = Board::with(page.clone());
    board.select_all();
    let (x, y) = board.middle();
    board
        .world
        .gesture(|app| app.drag_from((x, y), (x + 30.0, y)));
    board.world.gesture(|app| app.release((x + 60.0, y + 30.0)));
    board.world.settle();
    let moved = board.items();
    let by = |id: &str, field: &str| {
        moved[id][field].as_f64().unwrap() - page[id][field].as_f64().unwrap()
    };
    let first = (by("pen-0", "x"), by("pen-0", "y"));
    assert!(first.0 > 0.0 && first.1 > 0.0, "{first:?}");
    for id in page.as_object().unwrap().keys() {
        assert_eq!((by(id, "x"), by(id, "y")), first, "{id}");
        assert_eq!(moved[id]["points"], page[id]["points"]);
        assert_eq!(moved[id]["note"], page[id]["note"]);
    }

    board.press("5");
    let red = |items: &Value| {
        let items = items.as_object().unwrap().values();
        items.filter(|it| it["color"] == "error").count()
    };
    assert_eq!(red(&board.items()), 800);
    board.press("u");
    assert_eq!(red(&board.items()), 0);
    board.press("u");
    for (id, was) in page.as_object().unwrap() {
        let now = &board.items()[id];
        assert_eq!((&now["x"], &now["y"]), (&was["x"], &was["y"]), "{id}");
    }
}

#[test]
fn a_full_page_stays_drawn_while_much_of_it_is_erased_or_moved() {
    let stroke = |n: usize| {
        let points: Vec<_> = (0..1850).flat_map(|i| [i * 2 / 5, i % 5]).collect();
        let at = json!({"type": "pen", "x": 0, "y": n * 40, "points": points, "z": n});
        (format!("pen-{n}"), at)
    };
    let page = Value::Object((0..21).map(stroke).collect());
    for (chord, moves) in [("e", false), ("v", true)] {
        let mut board = Board::with(page.clone());
        board.click_beside_the_items();
        board.press(chord);
        if moves {
            board.select_all();
        }
        assert!(!board.shows("stopped"), "after {chord}");
        let drags = if moves { 4 } else { 1 };
        for _ in 0..drags {
            let (x, y) = board.middle();
            let far = |step: i32| (x + 10.0, y + 4.0 * step as f32);
            board.world.gesture(|app| app.drag_from((x, y), far(1)));
            for step in 2..110 {
                board.world.gesture(|app| app.move_to(far(step)));
            }
            board.world.settle();
            assert!(!board.shows("stopped"), "held after {chord}");
            board.world.gesture(|app| app.release(far(109)));
            board.world.settle();
            assert!(!board.shows("stopped"), "let go after {chord}");
        }
        let left = board.items();
        let count = left.as_object().unwrap().len();
        assert!(
            if moves { count == 21 } else { count < 13 },
            "{chord} left {count}"
        );
        if moves {
            let still = |id: &String| left[id]["y"] == page[id]["y"];
            assert_eq!(
                left.as_object()
                    .unwrap()
                    .keys()
                    .filter(|id| still(id))
                    .count(),
                0
            );
        }
        assert!(left != page, "{chord}");
        for _ in 0..drags {
            board.press("u");
        }
        assert!(board.items() == page, "{chord}, undone");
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

/// Data that the board "plan" with two pages leaves nothing of.
fn without_the_plan(board: &Board) {
    let kept = board.kept.lock().unwrap().clone();
    for path in ["boards", "items", "pages"] {
        assert_eq!(kept[path].get("plan"), None, "{kept:#}");
    }
    let items = kept["items"].as_object().unwrap();
    assert!(
        items.keys().all(|page| !page.starts_with("plan")),
        "{kept:#}"
    );
    for path in ["opened", "pages"] {
        assert_eq!(kept["last"][path].get("plan"), None, "{kept:#}");
    }
    assert_eq!(kept["last"].get("board"), None, "{kept:#}");
}

impl Board {
    fn is_deleted_elsewhere(&mut self) {
        let path = ["boards", "plan"].map(str::to_owned).to_vec();
        (self.kept.lock().unwrap()["boards"].as_object_mut().unwrap()).remove("plan");
        self.world.daemon.emit(data_changed("draw", path, None));
        self.world.settle();
    }
}

#[test]
fn a_board_deleted_from_its_own_menu_goes_whole_and_a_new_one_of_its_name_starts_empty() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    board.clicks("Add a page");
    board.draws_a_stroke();
    board.opens_board("Plan", "Delete this board");
    assert!(board.shows("Deletes its 2 pages and everything on them. This cannot be undone."));
    board.clicks("Cancel");
    assert_eq!(board.items(), json!({"box-1": api(0, 0, "API")}));

    board.opens_board("Plan", "Delete this board");
    board.clicks("Delete board");
    without_the_plan(&board);
    assert!(board.shows("“Plan” was deleted"));

    board.opens_board("Board", "New board");
    board.types("Plan");
    board.press("enter");
    let made = board.kept.lock().unwrap()["boards"].clone();
    let (id, _) = (made.as_object().unwrap().iter())
        .find(|(_, made)| made["name"] == "Plan")
        .expect("the new board");
    assert_ne!(id, "plan");
    assert_eq!(board.page(id), Value::Null);
}

#[test]
fn a_stroke_that_waits_to_be_saved_when_its_board_is_deleted_elsewhere_brings_nothing_back() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    let mut data = board.kept.lock().unwrap().clone();
    board.world.daemon.on("change_module_data", |_| Vec::new());
    board.click_beside_the_items();
    board.draws_a_stroke();
    data["boards"].as_object_mut().unwrap().remove("plan");
    data["items"].as_object_mut().unwrap().remove("plan");
    board.comes_back_with(data.clone());
    board.world.advance(Duration::from_secs(20));
    board.world.settle();

    assert!(board.shows("“Plan” was deleted"));
    let kept = board.kept.lock().unwrap().clone();
    assert_eq!(kept["items"].get("plan"), None, "{kept:#}");
    assert_eq!(kept["boards"], data["boards"]);
}

#[test]
fn a_board_deleted_elsewhere_while_a_person_writes_on_it_ends_there_and_takes_no_more_words() {
    let mut board = Board::with(json!({"box-1": api(0, 0, "API")}));
    board.writes_in_the_middle_item();
    board.types("mine");
    board.is_deleted_elsewhere();
    assert!(board.shows("“Plan” was deleted"));
    let after = board.kept.lock().unwrap().clone();
    board.press("enter");
    board.press("u");
    board.press("p");
    let to = board.holds_from_the_middle((60.0, 30.0));
    board.world.gesture(|app| app.release(to));
    board.world.settle();
    assert_eq!(*board.kept.lock().unwrap(), after);

    board.opens_board("Board", "Costs");
    assert!(!board.shows("was deleted"));
}
