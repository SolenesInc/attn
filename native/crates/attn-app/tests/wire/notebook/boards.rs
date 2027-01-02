//! The boards of the Board in the Notebook: found, opened, renamed and deleted beside notes.

use attn_protocol::SettingsUpdatedMessage;

use super::new_note::serve_index;
use super::*;
use crate::wire::module_draw::draw;
use crate::wire::module_kept_data::{data_changed, every_module_of, keep_data};

const FILES: &str = "notebook.tile.n";

fn boards() -> Value {
    let board = |name: &str, made: &str| json!({"name": name, "style": "hand", "made": made});
    let item = json!({"type": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "API"});
    json!({
        "boards": {
            "costs": board("Costs", "2026-12-01T10:00:00Z"),
            "plan": board("Plan", "2026-12-02T10:00:00Z"),
            "roadmap": board("Roadmap", "2026-12-03T10:00:00Z"),
        },
        "items": {"plan": {"a": item}, "plan/2": {"b": item}, "plan/3": {"c": item}, "costs": {"d": item}},
        "pages": {"plan": {"plan/2": {"place": 1}, "plan/3": {"place": 2}}},
        "last": {
            "board": "plan",
            "opened": {"plan": "2026-12-29T10:00:00Z", "roadmap": "2026-12-28T10:00:00Z"},
            "pages": {"plan": "plan/3", "roadmap": "roadmap"},
        },
    })
}

struct Notes {
    world: World,
    kept: Arc<Mutex<Value>>,
}

/// The Notebook in the tile `n` with its files shown, beside a tile of the Board.
fn beside_the_board() -> Notes {
    let disk = Disk::with(&[("costs.md", "# Costs\n"), ("fitness.md", "# Fitness\n")]);
    let board = json!({"type": "tile", "tile_id": "b", "tile_kind": "module",
        "tile_params": r#"{"module":"draw","screen":"board"}"#});
    let tree = row(vec![pane("a"), editor_tile("n", "{}"), board]);
    let three_tiles_wide = Window {
        size: (2600.0, 1000.0),
        text: 1.0,
    };
    let mut world = start_in(&disk, Some(tree), three_tiles_wide);
    serve_index(&world, &disk);
    let settings = [("notebook.root.effective", NOTEBOOK)];
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings.map(|(k, v)| (k.to_owned(), v.to_owned())).into()),
        ..SettingsUpdatedMessage::new()
    });
    let kept = keep_data(&world, "draw");
    *kept.lock().unwrap() = boards();
    (world.daemon).emit(every_module_of("work", [(draw(), boards())]));
    world.settle();
    show_files(&mut world, FILES);
    Notes { world, kept }
}

impl Notes {
    fn listed(&self) -> Vec<String> {
        let screen = self.world.screen();
        let list = Target::key(format!("{FILES}.boards.list"));
        if screen.find(list.clone()).is_none() {
            return Vec::new();
        }
        let rows = screen.descendants(list);
        (rows.into_iter())
            .filter(|row| {
                row.role == "link" || row.key.as_deref().is_some_and(|k| k.ends_with("board.new"))
            })
            .filter_map(|row| row.name)
            .collect()
    }

    /// The board on the Board's tile, as the button that opens its own menu names it.
    fn shown(&mut self) -> Option<String> {
        self.world.advance(Duration::from_millis(100));
        self.world.settle();
        let buttons = self.world.screen().all(Target::role("button"));
        (buttons.into_iter())
            .filter_map(|button| button.name)
            .find_map(|name| name.strip_suffix(" ▾").map(str::to_owned))
    }

    fn clicks(&mut self, key: &str) {
        self.world.gesture(|d| d.click(Target::key(key.to_owned())));
        self.world.settle();
    }

    fn row(&self, board: &str) -> String {
        format!("{FILES}.board.{board}")
    }

    fn presses(&mut self, board: &str, part: &str) {
        let row = self.row(board);
        let bounds = self.world.screen().bounds(Target::key(row.clone()));
        let [x, y, w, h] = bounds.expect("the row shows");
        (self.world).gesture(|d| d.move_to((x + w / 2.0, y + h / 2.0)));
        self.clicks(&format!("{row}.{part}"));
    }

    fn deletes_elsewhere(&mut self, board: &str) {
        let mut kept = self.kept.lock().unwrap();
        kept["boards"].as_object_mut().unwrap().remove(board);
        drop(kept);
        let path = vec!["boards".to_owned(), board.to_owned()];
        self.world.daemon.emit(data_changed("draw", path, None));
        self.world.settle();
    }

    fn says(&self, words: &str) -> bool {
        self.world.screen().to_string().contains(words)
    }
}

#[test]
fn the_notebook_lists_boards_by_last_use_and_opens_and_finds_them() {
    let mut notes = beside_the_board();
    assert_eq!(notes.listed(), ["New board", "Plan", "Roadmap", "Costs"]);
    let row = notes.row("roadmap");
    notes.clicks(&row);
    assert_eq!(notes.shown().as_deref(), Some("Roadmap"));
    assert_eq!(notes.listed(), ["New board", "Roadmap", "Plan", "Costs"]);

    notes.clicks("notebook.tile.n.search");
    notes.world.gesture(|d| d.type_text("costs"));
    notes.world.settle();
    let screen = notes.world.screen();
    assert!(
        screen
            .find(Target::key("notebook.finder.row.costs.md"))
            .is_some()
    );
    notes.clicks("notebook.finder.board.costs");
    assert_eq!(notes.shown().as_deref(), Some("Costs"));
}

#[test]
fn enter_in_the_finder_opens_the_note_that_matches_better_than_a_board() {
    let mut notes = beside_the_board();
    let board = json!({"name": "My first board", "style": "hand"});
    let path = vec!["boards".to_owned(), "first".to_owned()];
    (notes.world.daemon).emit(data_changed("draw", path, Some(board)));
    notes.world.settle();
    notes.clicks("notebook.tile.n.search");
    notes.world.gesture(|d| d.type_text("fit"));
    notes.world.settle();
    let screen = notes.world.screen();
    let top = |key: &str| screen.bounds(Target::key(key.to_owned())).unwrap()[1];
    assert!(top("notebook.finder.row.fitness.md") < top("notebook.finder.board.first"));
    notes.world.gesture(|d| d.press("enter"));
    notes.world.settle();
    let title = notes
        .world
        .screen()
        .get(Target::key("notebook.tile.n.document.title"));
    assert_eq!(title.name.as_deref(), Some("fitness"));
}

#[test]
fn a_board_renamed_in_the_notebook_has_its_new_name_everywhere_and_keeps_its_drawing() {
    let mut notes = beside_the_board();
    notes.presses("plan", "rename");
    notes.world.gesture(|d| d.type_text("Launch"));
    notes.world.gesture(|d| d.press("enter"));
    notes.world.settle();

    let mut renamed = boards();
    renamed["boards"]["plan"]["name"] = json!("Launch");
    assert_eq!(*notes.kept.lock().unwrap(), renamed);
    assert_eq!(notes.listed(), ["New board", "Launch", "Roadmap", "Costs"]);
    assert_eq!(notes.shown().as_deref(), Some("Launch"));
}

#[test]
fn a_board_deleted_in_the_notebook_goes_whole_after_it_asked_and_the_board_says_so() {
    let mut notes = beside_the_board();
    notes.presses("plan", "delete");
    assert!(notes.says("Deletes its 3 pages and everything on them. This cannot be undone."));
    notes.clicks("tile.dialog:cancel");
    assert_eq!(*notes.kept.lock().unwrap(), boards());

    notes.presses("plan", "delete");
    let page = vec!["pages".to_owned(), "plan".to_owned(), "plan/4".to_owned()];
    notes.kept.lock().unwrap()["pages"]["plan"]["plan/4"] = json!({"place": 3});
    (notes.world.daemon).emit(data_changed("draw", page, Some(json!({"place": 3}))));
    notes.world.settle();
    assert!(notes.says("Deletes its 4 pages and everything on them."));
    notes.clicks("tile.dialog:yes");
    let kept = notes.kept.lock().unwrap().clone();
    let all = boards();
    let left = json!({
        "boards": {"costs": all["boards"]["costs"], "roadmap": all["boards"]["roadmap"]},
        "items": {"costs": all["items"]["costs"]},
        "pages": {},
        "last": {
            "opened": {"roadmap": "2026-12-28T10:00:00Z"},
            "pages": {"roadmap": "roadmap"},
        },
    });
    assert_eq!(kept, left);
    assert_eq!(notes.listed(), ["New board", "Roadmap", "Costs"]);
    assert_eq!(notes.shown().as_deref(), Some("Board"));
    assert!(notes.says("“Plan” was deleted"));
}

#[test]
fn a_rename_or_delete_that_waits_closes_when_the_board_is_deleted_elsewhere() {
    let mut notes = beside_the_board();
    notes.presses("plan", "delete");
    notes.deletes_elsewhere("plan");
    assert!(!notes.says("This cannot be undone."));

    notes.presses("costs", "rename");
    notes.world.gesture(|d| d.type_text("Prices"));
    notes.deletes_elsewhere("costs");
    notes.world.gesture(|d| d.press("enter"));
    notes.world.settle();
    let kept = notes.kept.lock().unwrap()["boards"].clone();
    assert_eq!(kept, json!({"roadmap": boards()["boards"]["roadmap"]}));
}

#[test]
fn while_the_board_is_off_the_notebook_shows_and_finds_only_notes() {
    let mut notes = beside_the_board();
    (notes.world.daemon).emit(every_module_of("work", []));
    notes.world.settle();
    assert!(notes.listed().is_empty());
    notes.clicks("notebook.tile.n.search");
    notes.world.gesture(|d| d.type_text("costs"));
    notes.world.settle();
    let screen = notes.world.screen();
    assert!(
        screen
            .find(Target::key("notebook.finder.row.costs.md"))
            .is_some()
    );
    assert!(
        screen
            .find(Target::key("notebook.finder.board.costs"))
            .is_none()
    );
}
