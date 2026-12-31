//! The ways to open or make a board from outside the Board's own tile.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    Desktop, RecentLocation, RecentLocationsResultMessage, SettingsUpdatedMessage,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::{Value, json};

use super::bots::arrangement;
use super::keys::{state, two_terminals};
use super::module_draw::draw;
use super::module_kept_data::{every_module_of, keep_data};
use super::module_screens::with_modules;
use super::queue::one_desktop;
use super::sidebar::session;

const SIZE: (f32, f32) = (1600.0, 1000.0);
const TILE: &str = "tile-module-draw-board";

struct Boards {
    world: World,
    kept: Arc<Mutex<Value>>,
}

/// An agent's desktop in a profile that keeps `data` for the Board, whose tile `beside` is there already. With no data,
/// the desktop is empty too.
fn with(data: Value, beside: Option<Value>) -> Boards {
    let mut initial = with_modules(one_desktop(vec![session("a1", "working")]));
    (initial.settings.as_mut().unwrap()).remove("sidebar.screen");
    let desktop = initial.desktops.as_mut().unwrap().first_mut().unwrap();
    if data == json!({}) {
        desktop.panes.clear();
        desktop.tree_json.clear();
        desktop.active_pane_id.clear();
    } else if let Some(tile) = beside {
        desktop.tree_json = row([pane("p0"), tile]).to_string();
        desktop.active_pane_id = "p0".into();
    }
    let docked = desktop.clone();
    let mut world = World::start_sized(Daemon::scripted().state(initial), SIZE);
    world.daemon.on("desktop_dock_tile", move |request| {
        let tile = json!({"type": "tile", "tile_id": request["tile_id"], "tile_kind": "module",
            "tile_params": request["tile_params"]});
        let arranged = arrangement(Desktop {
            tree_json: match docked.panes.is_empty() {
                true => tile.to_string(),
                false => row([pane("p0"), tile]).to_string(),
            },
            active_pane_id: TILE.into(),
            revision: docked.revision + 1,
            ..docked.clone()
        });
        let done = json!({"event": "profile_action_result", "request_id": request["request_id"], "success": true});
        vec![arranged, done]
    });
    world.daemon.on("get_recent_locations", |_| {
        message(RecentLocationsResultMessage {
            success: true,
            recent_locations: vec![RecentLocation {
                path: "/work/shop".into(),
                last_seen: "2026-12-29T10:00:00Z".into(),
                use_count: 1,
                repo_root: Some("/work/shop".into()),
                ..RecentLocation::default()
            }],
            ..RecentLocationsResultMessage::new()
        })
    });
    let kept = keep_data(&world, "draw");
    *kept.lock().unwrap() = data.clone();
    world.daemon.emit(every_module_of("work", [(draw(), data)]));
    world.settle();
    world.open_desktop();
    Boards { world, kept }
}

fn several() -> Value {
    let board = |name: &str, used: Option<&str>| {
        let mut board = json!({"name": name, "style": "hand", "made": "2026-10-01T10:00:00Z"});
        if let Some(used) = used {
            board["used"] = json!(used);
        }
        board
    };
    json!({
        "boards": {
            "costs": board("Costs", None),
            "ideas": board("Ideas", None),
            "plan": board("Plan", Some("2026-10-28T10:00:00Z")),
            "roadmap": board("Roadmap", Some("2026-10-29T10:00:00Z")),
        },
        "items": {"plan": {"box-1": {"type": "box", "x": 0, "y": 0, "w": 160, "h": 80, "text": "API"}}},
        "last": {"board": "roadmap", "opened": {"plan": "2026-10-28T10:00:00Z", "roadmap": "2026-10-29T10:00:00Z"}},
    })
}

fn tile(window: Option<Value>) -> Value {
    let mut tile = json!({"type": "tile", "tile_id": TILE, "tile_kind": "module",
        "tile_params": r#"{"module":"draw","screen":"board"}"#});
    if let Some(window) = window {
        tile["window"] = window;
    }
    tile
}

impl Boards {
    fn runs(&mut self, action: Action) {
        self.world.gesture(|app| {
            app.update(move |state, tx| {
                attn_app::dispatch(state, action, tx);
            })
        });
        self.world.settle();
    }

    fn keys(&mut self, chord: &str) {
        self.world.gesture(|app| app.press(chord));
        self.world.settle();
    }

    fn types(&mut self, words: &str) {
        self.world.gesture(|app| app.type_text(words));
        self.world.settle();
    }

    /// The home says that its settings are the ones that turn modules on, and `key`.
    fn told(&mut self, key: &str, value: &str) {
        let settings = [("modules_enabled", "true"), (key, value)];
        self.world.daemon.emit(SettingsUpdatedMessage {
            settings: Some(settings.map(|(k, v)| (k.to_owned(), v.to_owned())).into()),
            ..SettingsUpdatedMessage::new()
        });
        self.world.settle();
    }

    /// Presses the key that opens the list of boards by default.
    fn opens_the_list(&mut self) {
        self.keys(match attn_testkit::mac() {
            true => "mod+alt+b",
            false => "mod+shift+b",
        });
    }

    fn clicks(&mut self, key: &str) {
        super::shortcut_editor::click(&mut self.world, key);
        self.world.settle();
    }

    fn asked(&self) -> Option<String> {
        let badge = self.world.screen().find(Target::key("palette.badge"))?;
        badge.name.or(badge.value)
    }

    /// The rows of the list, with the one that Enter takes in brackets.
    fn listed(&self) -> Vec<String> {
        let rows = self.world.screen().all(Target::role("list-box-option"));
        (rows.into_iter())
            .map(|row| {
                let taken = row.is("selected");
                let name = row.name.unwrap_or_default();
                if taken { format!("[{name}]") } else { name }
            })
            .collect()
    }

    fn has(&self, key: &str) -> bool {
        self.world.screen().find(Target::key(key)).is_some()
    }

    /// The board on screen, as the button that opens the Board's own menu names it.
    fn shown(&mut self) -> Option<String> {
        self.world.advance(Duration::from_millis(100));
        self.world.settle();
        let buttons = self.world.screen().all(Target::role("button"));
        (buttons.into_iter())
            .filter_map(|button| button.name)
            .find_map(|name| name.strip_suffix(" ▾").map(str::to_owned))
    }

    fn zoom(&self) -> String {
        let labels = self.world.screen().all(Target::role("label"));
        (labels.into_iter().filter_map(|label| label.name))
            .find(|name| name.ends_with('%'))
            .expect("the Board says how far it is zoomed")
    }

    /// Whether the Board acts on a key, here by zooming out.
    fn takes_keys(&mut self) -> bool {
        let before = self.zoom();
        self.keys("-");
        self.zoom() != before
    }

    fn made(&self) -> Value {
        self.kept.lock().unwrap()["boards"].clone()
    }
}

#[test]
fn board_in_the_launcher_asks_for_a_name_and_makes_a_board_under_an_id_of_its_own() {
    let mut boards = with(several(), None);
    let before = boards.made();
    boards.runs(Action::SessionNew);
    boards.keys("alt+b");
    assert!(!boards.has("new-session"));
    assert_eq!(boards.asked().as_deref(), Some("New board"));
    boards.types("Plan");
    boards.keys("enter");

    assert_eq!(boards.shown().as_deref(), Some("Plan"));
    let made = boards.made();
    let before_ids = before.as_object().unwrap();
    let added: Vec<_> = made
        .as_object()
        .unwrap()
        .iter()
        .filter(|(id, _)| !before_ids.contains_key(*id))
        .collect();
    assert_eq!(added.len(), 1, "expected one new board: {made}");
    let (new_id, new_board) = added[0];
    assert!(new_id.starts_with("plan-"), "{new_id}");
    assert_eq!(new_board["name"], "Plan");
    assert_eq!(made["plan"], before["plan"]);
    assert_eq!(boards.kept.lock().unwrap()["last"]["board"], *new_id);

    assert!(boards.takes_keys());

    boards.runs(Action::SessionNew);
    boards.keys("alt+b");
    boards.keys("enter");
    assert_eq!(boards.shown().as_deref(), Some("Untitled board"));
    assert_eq!(boards.world.daemon.sent_of("desktop_dock_tile").len(), 1);
}

#[test]
fn the_boards_key_lists_boards_by_last_use_and_opens_the_one_that_is_typed() {
    let mut boards = with(several(), None);
    boards.opens_the_list();
    let all = ["[Roadmap]", "Plan", "Costs", "Ideas", "New board"];
    assert_eq!(boards.listed(), all);
    boards.types("cos");
    assert_eq!(boards.listed(), ["[Costs]", "New board"]);
    boards.keys("enter");
    assert_eq!(boards.shown().as_deref(), Some("Costs"));

    let used = boards.made()["costs"]["used"].clone();
    assert!(used.is_string(), "the list orders the boards by it");
    let last = boards.kept.lock().unwrap()["last"].clone();
    assert_eq!(last["board"], "costs");
    assert_eq!(last["opened"]["costs"], used, "phones order them by it");

    boards.opens_the_list();
    let now = ["[Costs]", "Roadmap", "Plan", "Ideas", "New board"];
    assert_eq!(boards.listed(), now);
    boards.keys("down");
    boards.keys("enter");
    assert_eq!(boards.shown().as_deref(), Some("Roadmap"));
}

#[test]
fn the_list_makes_a_board_of_a_name_that_no_board_has_on_an_empty_desktop() {
    let mut boards = with(json!({}), None);
    assert!(boards.has("launcher.path.field"));
    boards.opens_the_list();
    assert_eq!(boards.listed(), ["[New board]"]);
    boards.types("Launch: plan b");
    assert_eq!(boards.listed(), ["[New board]"]);
    boards.keys("enter");
    assert_eq!(boards.shown().as_deref(), Some("Launch: plan b"));
    let made = boards.made();
    let made_ids = made.as_object().unwrap();
    assert_eq!(made_ids.len(), 1, "expected one new board: {made}");
    let (new_id, new_board) = made_ids.iter().next().unwrap();
    assert!(new_id.starts_with("launch-plan-b-"), "{new_id}");
    assert_eq!(new_board["name"], "Launch: plan b");
    assert_eq!(boards.kept.lock().unwrap()["last"]["board"], *new_id);
    assert!(boards.takes_keys());
}

#[test]
fn picking_the_board_that_is_open_keeps_its_drawing_in_view() {
    let mut data = several();
    data["last"]["board"] = json!("plan");
    let mut boards = with(data, Some(tile(None)));
    assert_eq!(boards.shown().as_deref(), Some("Plan"));
    let before = boards.zoom();
    assert_ne!(before, "100%");
    boards.opens_the_list();
    boards.types("plan");
    boards.keys("enter");
    assert_eq!(boards.shown().as_deref(), Some("Plan"));
    assert_eq!(boards.zoom(), before);
}

#[test]
fn opening_another_board_keeps_the_words_being_typed_on_the_one_that_was_open() {
    let mut data = several();
    data["last"]["board"] = json!("plan");
    let mut boards = with(data, Some(tile(None)));
    let body = Target::key(format!("module.{TILE}.body"));
    let [x, y, w, h] = boards.world.screen().bounds(body).expect("the board shows");
    let middle = (x + w / 2.0, y + (h - 10.0) / 2.0);
    boards.world.gesture(|app| app.click_at(middle));
    boards.keys("i");
    boards.world.advance(Duration::from_millis(50));
    boards.types("Gateway");

    boards.opens_the_list();
    boards.types("costs");
    boards.keys("enter");

    assert_eq!(boards.shown().as_deref(), Some("Costs"));
    let items = boards.kept.lock().unwrap()["items"].clone();
    assert_eq!(items["plan"]["box-1"]["text"], "Gateway");
    assert_eq!(items["costs"], Value::Null);
}

#[test]
fn a_board_in_a_window_of_its_own_opens_the_board_that_was_picked() {
    let bounds = json!({"x": 10.0, "y": 20.0, "width": 900.0, "height": 700.0});
    let mut boards = with(several(), Some(tile(Some(bounds))));
    let window = boards.world.tile_windows()[0].key.clone();
    boards.opens_the_list();
    boards.types("costs");
    boards.keys("enter");
    boards.world.advance(Duration::from_millis(100));
    boards.world.settle();

    let shown = Target::role("button").name("Costs ▾");
    assert!(boards.world.tile_screen(&window).find(shown).is_some());
}

#[test]
fn while_the_board_is_off_nothing_offers_a_board() {
    let on_f5 = r#"{"draw/open":{"key":"F5"}}"#;
    let settings = [("modules_enabled", "true"), ("module.keys", on_f5)];
    let initial = state(two_terminals(), &settings);
    let mut world = World::start_sized(Daemon::scripted().state(initial), SIZE);
    let kept = keep_data(&world, "draw");
    (world.daemon).emit(every_module_of("work", [(draw(), several())]));
    world.open_desktop();
    world.settle();
    let mut boards = Boards { world, kept };
    boards.keys("f5");
    assert_eq!(boards.asked().as_deref(), Some("Open a board"));
    assert!(boards.world.daemon.sent_of("pty_input").is_empty());
    boards.keys("escape");

    (boards.world.daemon).emit(every_module_of("work", []));
    boards.world.settle();
    boards.keys("f5");
    assert_eq!(boards.asked(), None);
    let typed = boards.world.daemon.sent_of("pty_input");
    assert_eq!(typed.len(), 1, "the terminal gets the key");

    boards.runs(Action::SessionNew);
    assert!(boards.has("new-session.kind.note"));
    assert!(!boards.has("new-session.kind.board"));
    boards.keys("alt+b");
    assert_eq!(boards.asked(), None);
    boards.keys("escape");

    boards.runs(Action::UiCommandPalette);
    boards.types("board");
    let offered = boards.world.screen().to_string();
    assert!(!offered.contains("New board"), "{offered}");
    assert!(!offered.contains("Open a board"), "{offered}");
}

#[test]
fn the_boards_default_key_can_be_unbound_and_given_back_and_yields_to_a_shortcut_of_the_person() {
    let mut boards = with(several(), None);
    let written = |boards: &Boards| {
        let writes = boards.world.daemon.sent_of("set_setting");
        let last = writes.iter().rfind(|write| write["key"] == "module.keys");
        last.map(|write| write["value"].as_str().unwrap().to_owned())
    };
    boards.runs(Action::OpenShortcutEditor);
    boards.clicks("shortcut-editor.unbind.module.draw/open");
    assert_eq!(written(&boards).as_deref(), Some(r#"{"draw/open":null}"#));
    boards.keys("escape");
    boards.told("module.keys", r#"{"draw/open":null}"#);
    boards.opens_the_list();
    assert_eq!(boards.asked(), None);

    boards.runs(Action::OpenShortcutEditor);
    boards.clicks("shortcut-editor.reset.module.draw/open");
    assert_eq!(written(&boards).as_deref(), Some(""));
    boards.keys("escape");
    boards.told("module.keys", "");
    boards.opens_the_list();
    assert_eq!(boards.asked().as_deref(), Some("Open a board"));
    boards.keys("escape");

    let taken = json!({"key": "b", "meta": true, "alt": attn_testkit::mac(), "shift": !attn_testkit::mac()});
    let theirs = json!({"version": 1, "overrides": {"ui.showShortcuts": taken}}).to_string();
    boards.told("keybindings_config", &theirs);
    boards.opens_the_list();
    assert_eq!(boards.asked(), None);
    assert!(boards.has("shortcuts-dialog"));
}
