//! The palette rows a module declares in its module.toml, and the one argument some of them ask for.

use std::collections::BTreeMap;
use std::time::Duration;

use attn_app::Action;
use attn_protocol::{
    Desktop, ModuleAsk, ModuleItemList, ModuleOrigin, ModuleOriginKind, ModulePersonCommand,
    ModulePlace, ModuleRemovedEvent, ModuleScreen, ModuleSourceEvent, ProfileID,
};
use attn_testkit::tree::{pane, row};
use attn_testkit::{Request, Target, World};
use serde_json::{Value, json};

use super::bots::arrangement;
use super::module_kept_data::every_module_of;
use super::module_screens::with_modules;
use super::module_titled::{ended, selected};
use super::palette;
use super::queue::one_desktop;
use super::sidebar::session;

const CANVAS: &str = r#"
local ui = require("@rune/ui")
local heard = "nothing"
return {
	action = function(command, args)
		heard = `{command} drawing={args.drawing} name={args.name}`
	end,
	render = function() return ui.text(heard) end,
}
"#;
const TILE: &str = "tile-module-ascii-canvas";
const HEARD: &str = "tile.tile-module-ascii-canvas.render";
const DRAWING_ROW: &str = "palette.row.command:module-command-ascii/open";

fn screen(name: &str) -> ModuleScreen {
    ModuleScreen {
        name: name.into(),
        place: ModulePlace::Tile,
        script: Some("canvas.luau".into()),
        ..ModuleScreen::default()
    }
}

fn module(name: &str, title: &str, screens: &[&str]) -> ModuleSourceEvent {
    ModuleSourceEvent {
        module: name.into(),
        title: title.into(),
        profile_id: ProfileID::new("work"),
        files: BTreeMap::from([("canvas.luau".to_owned(), CANVAS.to_owned())]),
        screens: screens.iter().map(|name| screen(name)).collect(),
        ..ModuleSourceEvent::new()
    }
}

fn asks(words: &str, arg: &str, optional: bool) -> Option<ModuleAsk> {
    Some(ModuleAsk {
        words: words.into(),
        arg: arg.into(),
        optional,
        list: None,
    })
}

fn command(name: &str, title: &str) -> ModulePersonCommand {
    ModulePersonCommand {
        name: name.into(),
        title: title.into(),
        ..ModulePersonCommand::default()
    }
}

fn ascii(name_is_optional: bool) -> ModuleSourceEvent {
    let list = ModuleItemList {
        data: "drawings".into(),
        title: "name".into(),
        newest: Some("used".into()),
    };
    let open = ModulePersonCommand {
        description: Some("The last one opened first".into()),
        search: Some(vec!["doodle".into()]),
        icon: Some("pencil".into()),
        screen: Some("canvas".into()),
        ask: asks("Find a drawing", "drawing", false).map(|ask| ModuleAsk {
            list: Some(list),
            ..ask
        }),
        new: Some("new".into()),
        ..command("open", "Open a drawing")
    };
    let new = ModulePersonCommand {
        screen: Some("canvas".into()),
        ask: asks("Drawing name", "name", name_is_optional),
        ..command("new", "New drawing")
    };
    ModuleSourceEvent {
        commands: vec![open, new],
        ..module("ascii", "ASCII art", &["canvas"])
    }
}

fn quick_notes() -> ModuleSourceEvent {
    let add = ModulePersonCommand {
        data: Some("notes".into()),
        ask: asks("Write a note", "text", false),
        ..command("add", "Jot it down")
    };
    ModuleSourceEvent {
        commands: vec![add],
        ..module("quick-notes", "Quick notes", &["list"])
    }
}

fn drawings() -> Value {
    json!({"drawings": {
        "d1": {"name": "Whale", "used": "2026-12-29T10:00:00+02:00"},
        "d2": {"name": "Release banner", "used": "2026-12-29T09:00:00Z"},
        "d3": {"name": "Sleeping cat"},
        "d4": {"used": "2026-12-01T09:00:00Z"},
    }})
}

struct Shown(World);

fn with(modules: Vec<(ModuleSourceEvent, Value)>, settings: &[(&str, &str)]) -> Shown {
    with_beside(modules, settings, None)
}

/// An agent's desktop, with `tile` beside the agent.
fn with_beside(
    modules: Vec<(ModuleSourceEvent, Value)>,
    settings: &[(&str, &str)],
    tile: Option<Value>,
) -> Shown {
    let mut initial = with_modules(one_desktop(vec![session("a1", "working")]));
    let kept = initial.settings.as_mut().unwrap();
    kept.remove("sidebar.screen");
    kept.extend(settings.iter().map(|(k, v)| ((*k).into(), (*v).into())));
    let desktop = &mut initial.desktops.as_mut().unwrap()[0];
    if let Some(tile) = tile {
        desktop.tree_json = row([pane("p0"), tile]).to_string();
        desktop.active_pane_id = "p0".into();
    }
    let docked = desktop.clone();
    let mut world = World::start(palette::daemon(initial, vec![]));
    world.daemon.on("desktop_dock_tile", move |request| {
        let tile = json!({"type": "tile", "tile_id": request["tile_id"], "tile_kind": "module",
            "tile_params": request["tile_params"]});
        let arranged = arrangement(Desktop {
            tree_json: row([pane("p0"), tile]).to_string(),
            active_pane_id: request["tile_id"].as_str().unwrap().into(),
            revision: docked.revision + 1,
            ..docked.clone()
        });
        let done = json!({"event": "profile_action_result", "request_id": request["request_id"], "success": true});
        vec![arranged, done]
    });
    world.daemon.emit(every_module_of("work", modules));
    world.settle();
    world.open_desktop();
    Shown(world)
}

fn ascii_and_quick_notes() -> Shown {
    with(
        vec![(ascii(true), drawings()), (quick_notes(), json!({}))],
        &[],
    )
}

impl Shown {
    fn keys(&mut self, chord: &str) {
        self.0.gesture(|app| app.press(chord));
        self.0.settle();
    }

    fn types(&mut self, words: &str) {
        self.0.gesture(|app| app.type_text(words));
        self.0.settle();
    }

    fn commands(&mut self, words: &str) {
        self.0
            .gesture(|app| app.key(palette::chord(Action::UiCommandPalette)));
        self.types(words);
    }

    fn rows(&self) -> Vec<String> {
        palette::titles(&self.0)
    }

    fn text(&self, key: &str) -> Option<String> {
        (self.0.screen().find(Target::key(key))).and_then(|n| n.name.or(n.value))
    }

    fn field(&self) -> Option<String> {
        (self.0.screen().find(Target::key("palette.field"))).and_then(|n| n.value)
    }

    fn asks(&self) -> Option<String> {
        self.text("palette.badge")
    }

    fn hears(&mut self) -> Option<String> {
        self.0.advance(Duration::from_millis(100));
        self.0.settle();
        self.text(HEARD)
    }

    fn runs(&self) -> Vec<Request> {
        self.0.daemon.sent_of("run_module_command")
    }
}

#[test]
fn a_module_names_its_rows_and_a_screen_that_none_of_them_opens_keeps_one() {
    let mut built_in = module("pad", "Pad", &["page"]);
    built_in.built_in = Some(true);
    built_in.commands = vec![ModulePersonCommand {
        screen: Some("page".into()),
        ..command("open", "Browse the pad")
    }];
    let mut shown = with(
        vec![
            (ascii(true), drawings()),
            (quick_notes(), json!({})),
            (built_in, json!({})),
        ],
        &[],
    );
    shown.commands("ascii");
    assert_eq!(shown.rows(), ["Open a drawing", "New drawing"]);
    assert_eq!(
        shown.text(&format!("{DRAWING_ROW}.aside")).as_deref(),
        Some("ASCII art")
    );
    shown.keys("escape");

    shown.commands("doodle");
    assert_eq!(shown.rows(), ["Open a drawing"]);
    shown.keys("escape");

    shown.commands("quick notes");
    assert_eq!(shown.rows(), ["Open Quick notes", "Jot it down"]);
    let opens = "palette.row.command:module-tile-quick-notes/list.aside";
    assert_eq!(shown.text(opens).as_deref(), Some("Module"));
    shown.keys("escape");

    shown.commands("browse the pad");
    assert_eq!(shown.rows(), ["Browse the pad"]);
    let page = "palette.row.command:module-command-pad/open.aside";
    assert_eq!(shown.text(page), None);
}

#[test]
fn a_picked_item_reaches_the_screen_that_the_command_opens() {
    let mut shown = ascii_and_quick_notes();
    shown.commands("open a draw");
    shown.keys("enter");
    assert_eq!(shown.asks().as_deref(), Some("Open a drawing"));
    let by_last_use = [
        "Release banner",
        "Whale",
        "d4",
        "Sleeping cat",
        "New drawing",
    ];
    assert_eq!(shown.rows(), by_last_use);

    shown.types("whal");
    assert_eq!(shown.rows(), ["Whale", "New drawing"]);
    shown.keys("enter");
    assert_eq!(shown.asks(), None, "the palette is closed");
    assert_eq!(shown.hears().as_deref(), Some("open drawing=d1 name=nil"));
    assert_eq!(shown.0.daemon.sent_of("desktop_dock_tile").len(), 1);
    assert!(shown.runs().is_empty());
}

#[test]
fn the_last_row_makes_an_item_of_the_typed_text_and_asks_for_it_only_when_it_must() {
    let mut shown = ascii_and_quick_notes();
    shown.commands("open a draw");
    shown.keys("enter");
    shown.types("whal");
    shown.keys("down");
    shown.keys("enter");
    assert_eq!(shown.hears().as_deref(), Some("new drawing=nil name=whal"));

    let mut shown = ascii_and_quick_notes();
    shown.commands("open a draw");
    shown.keys("enter");
    shown.types("zzz");
    assert_eq!(shown.rows(), ["New drawing"]);
    for _ in "zzz".chars() {
        shown.keys("backspace");
    }
    for _ in 0..4 {
        shown.keys("down");
    }
    shown.keys("enter");
    assert_eq!(shown.hears().as_deref(), Some("new drawing=nil name=nil"));

    let mut shown = with(vec![(ascii(false), json!({}))], &[]);
    shown.commands("open a draw");
    shown.keys("enter");
    assert_eq!(shown.rows(), ["New drawing"]);
    shown.keys("enter");
    assert_eq!(shown.asks().as_deref(), Some("New drawing"));
    shown.keys("enter");
    assert_eq!(shown.asks().as_deref(), Some("New drawing"));
    shown.types("Otter");
    shown.keys("enter");
    assert_eq!(shown.hears().as_deref(), Some("new drawing=nil name=Otter"));
}

#[test]
fn a_typed_text_is_saved_by_the_home_and_the_notice_says_where_or_why_not() {
    for (outcome, reason, said) in [
        ("ok", None, "Saved to Quick notes: Buy milk"),
        (
            "refused",
            Some("the disk is full"),
            "Could not save to Quick notes: the disk is full",
        ),
    ] {
        let mut shown = ascii_and_quick_notes();
        (shown.0.daemon).on("run_module_command", move |r| {
            ended(r, outcome, reason, None)
        });
        shown.commands("jot");
        shown.keys("enter");
        shown.keys("enter");
        assert!(shown.runs().is_empty(), "the text is not optional");
        shown.types(" Buy milk ");
        shown.keys("enter");
        let runs = shown.runs();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0]["command"], "add");
        assert_eq!(runs[0]["args"], json!({"text": "Buy milk"}));
        assert_eq!(shown.asks(), None, "the palette is closed");
        assert_eq!(shown.text("notice.text").as_deref(), Some(said));
        assert!(shown.0.daemon.sent_of("desktop_dock_tile").is_empty());
    }
}

#[test]
fn the_name_of_a_module_finds_its_own_commands_before_the_one_that_reloads_it() {
    for kind in [ModuleOriginKind::Folder, ModuleOriginKind::Git] {
        let mut drawing = ascii(true);
        drawing.origin = Some(ModuleOrigin {
            kind,
            path: Some("/work/ascii".into()),
            url: Some("https://example.com/ascii.git".into()),
            ..ModuleOrigin::default()
        });
        let mut shown = with(vec![(drawing, drawings())], &[]);
        for name in ["ascii", "art", "ascii art"] {
            shown.commands(name);
            let rows = shown.rows();
            assert_eq!(
                rows[..2],
                ["Open a drawing", "New drawing"],
                "{name}: {rows:?}"
            );
            assert!(rows[2].ends_with("ASCII art"), "{name}: {rows:?}");
            shown.keys("escape");
        }
    }
}

#[test]
fn escape_goes_back_to_the_commands_or_closes_a_question_that_a_key_opened() {
    let keys = json!({"ascii/open": {"key": "y", "meta": true, "alt": true}}).to_string();
    let modules = vec![(ascii(true), drawings())];
    let mut shown = with(modules, &[("module.keys", &keys)]);
    shown.commands("ascii");
    shown.keys("enter");
    shown.types("wha");
    shown.keys("escape");
    assert_eq!(shown.field().as_deref(), Some(">ascii"));
    assert_eq!(shown.rows(), ["Open a drawing", "New drawing"]);
    shown.keys("escape");
    assert_eq!(shown.field(), None);

    shown.keys("mod+alt+y");
    assert_eq!(shown.asks().as_deref(), Some("Open a drawing"));
    assert_eq!(shown.field().as_deref(), Some(""));
    shown.keys("escape");
    assert_eq!(shown.field(), None);
    assert_eq!(shown.hears(), None);
}

#[test]
fn a_question_goes_with_its_module() {
    let mut shown = ascii_and_quick_notes();
    shown.commands("open a draw");
    shown.keys("enter");
    shown.0.daemon.emit(ModuleRemovedEvent {
        module: "ascii".into(),
        profile_id: ProfileID::new("work"),
        ..ModuleRemovedEvent::new()
    });
    shown.0.settle();
    assert_eq!(shown.field().as_deref(), Some(">open a draw"));
    assert!(shown.rows().is_empty());
}

#[test]
fn a_screen_in_a_window_of_its_own_hears_the_command_there() {
    let bounds = json!({"x": 10.0, "y": 20.0, "width": 900.0, "height": 700.0});
    let tile = json!({"type": "tile", "tile_id": TILE, "tile_kind": "module",
        "tile_params": r#"{"module":"ascii","screen":"canvas"}"#, "window": bounds});
    let mut shown = with_beside(vec![(ascii(true), drawings())], &[], Some(tile));
    let window = shown.0.tile_windows()[0].key.clone();
    shown.commands("open a draw");
    shown.keys("enter");
    shown.types("whale");
    shown.keys("enter");
    shown.0.advance(Duration::from_millis(100));
    shown.0.settle();
    let heard = shown.0.tile_screen(&window).find(Target::key(HEARD));
    let heard = heard.and_then(|n| n.name.or(n.value));
    assert_eq!(heard.as_deref(), Some("open drawing=d1 name=nil"));
    assert!(shown.0.daemon.sent_of("desktop_dock_tile").is_empty());
}

#[test]
fn a_key_in_a_tiles_own_window_asks_and_opens_the_screen_in_the_main_window() {
    let key = |key: &str| json!({"key": key, "meta": true, "alt": true});
    let keys = json!({"ascii/open": key("y"), "ascii/clear": key("u")}).to_string();
    let bounds = json!({"x": 10.0, "y": 20.0, "width": 900.0, "height": 700.0});
    let notes = json!({"type": "tile", "tile_id": "tile-module-quick-notes-list", "tile_kind": "module",
        "tile_params": r#"{"module":"quick-notes","screen":"list"}"#, "window": bounds});
    for (chord, heard) in [
        ("mod+alt+u", "clear drawing=nil name=nil"),
        ("mod+alt+y", "open drawing=d1 name=nil"),
    ] {
        let mut drawing = ascii(true);
        drawing.commands.push(ModulePersonCommand {
            screen: Some("canvas".into()),
            ..command("clear", "Clear the canvas")
        });
        let modules = vec![(drawing, drawings()), (quick_notes(), json!({}))];
        let mut shown = with_beside(modules, &[("module.keys", &keys)], Some(notes.clone()));
        let window = shown.0.tile_windows()[0].key.clone();
        shown.0.tile_gesture(&window, |app| app.press(chord));
        shown.0.settle();
        if chord == "mod+alt+y" {
            assert_eq!(shown.asks().as_deref(), Some("Open a drawing"));
            shown.types("whale");
            shown.keys("enter");
        }
        assert_eq!(shown.hears().as_deref(), Some(heard));
        assert_eq!(shown.asks(), None);
    }
}

#[test]
fn a_question_does_not_follow_the_person_to_another_profile() {
    let mut shown = with(vec![(quick_notes(), json!({}))], &[]);
    shown.commands("jot it");
    shown.keys("enter");
    assert_eq!(shown.asks().as_deref(), Some("Jot it down"));
    let settings = [("modules_enabled".to_owned(), "true".to_owned())];
    let theirs = ModuleSourceEvent {
        profile_id: ProfileID::new("home"),
        ..quick_notes()
    };
    selected(&mut shown.0, "home", settings.into(), theirs);
    shown.types("Buy milk");
    shown.keys("enter");
    assert_eq!(shown.runs(), Vec::<Request>::new());
}
