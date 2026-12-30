use attn_app::Action;
use attn_app::browser::{self, Found, Heard, Seek};
use attn_testkit::{Target, World, key_event};
use rune::{Key, KeyEvent, Mods};
use serde_json::json;

use super::browser::{
    Asked, DESKTOP, Engine, START, TILE, address_key, arrange, chord_of, desktop_on, focused, key,
    page_id, page_says, press, rest, start, start_popped_out, tabs, with_browser,
};
use super::keys::shortcut_records;

const OTHER: &str = "https://other.example/";
fn shift() -> Mods {
    Mods {
        shift: true,
        ..Mods::default()
    }
}

fn bar() -> String {
    format!("tile.{TILE}.find.{DESKTOP}")
}

fn field_of(tab: &str) -> String {
    format!("{}.{tab}", bar())
}

fn tab_id(index: usize) -> String {
    format!("tab-{index}")
}

fn step_key(shift: bool) -> KeyEvent {
    let chord = if shift { "mod+shift+g" } else { "mod+g" };
    key_event(&rune::Chord::parse(chord).unwrap())
}

fn finds(engine: &Engine) -> Vec<Asked> {
    (engine.take().into_iter())
        .filter(|asked| matches!(asked, Asked::Find(..) | Asked::StopFinding(_)))
        .collect()
}

fn find(tab: usize, query: &str, seek: Seek) -> Asked {
    Asked::Find(tab_id(tab), query.into(), seek)
}

fn count(world: &World) -> Option<String> {
    let count = Target::key(format!("{}.count", bar()));
    world.screen().find(count).and_then(|count| count.name)
}

fn is_open(world: &World) -> bool {
    world.screen().find(Target::key(bar())).is_some()
}

fn page_has_found(world: &mut World, tab: usize, count: u32, current: Option<u32>) {
    let found = Found {
        count,
        more: false,
        current,
    };
    page_says(
        world,
        Heard::Found {
            page: page_id(),
            tab: tab_id(tab),
            found,
        },
    );
}

fn give_page_keys(world: &mut World) {
    page_says(world, Heard::Focused { page: page_id() });
    arrange(world, desktop_on(with_browser(START), 2, TILE));
}

/// Two tabs, the first shown with the keyboard in its page, which left the find key to attn.
fn finding(query: &str) -> (World, Engine) {
    let (mut world, engine) = start(START);
    page_says(&mut world, tabs(&[START, OTHER], 0));
    give_page_keys(&mut world);
    page_says(&mut world, Heard::FindKey { page: page_id() });
    world.gesture(|app| app.type_text(query));
    engine.take();
    (world, engine)
}

#[test]
fn a_page_gets_the_find_key_first_and_attn_opens_its_field_when_the_page_leaves_it() {
    let (mut world, engine) = start(START);
    page_says(&mut world, tabs(&[START, OTHER], 0));
    give_page_keys(&mut world);
    let find_key = chord_of(Action::BrowserFind);
    assert!(!browser::claims_key(&find_key));
    assert!(browser::finds(&find_key));
    assert!(!is_open(&world));

    page_says(&mut world, Heard::FindKey { page: page_id() });
    assert_eq!(focused(&world), Some(field_of("tab-0")));
    assert_eq!(shortcut_records(&world), ["browser.find"]);
    rest(&mut world);
    world.gesture(|app| app.type_text("é🙂"));
    let asked = engine.take();
    let focus: Vec<_> = (asked.iter())
        .filter(|asked| matches!(asked, Asked::Focus(_)))
        .collect();
    assert_eq!(
        focus,
        [&Asked::Focus(false)],
        "the field keeps the keyboard"
    );
    assert!(asked.contains(&find(0, "é🙂", Seek::New)), "{asked:?}");
}

#[test]
fn the_find_key_in_the_address_field_and_the_header_button_open_the_field() {
    type Way = (&'static str, fn(&mut World));
    let ways: [Way; 2] = [
        ("address", |world| {
            world.gesture(|app| app.click(Target::key(address_key())));
            press(world, Action::BrowserFind);
        }),
        ("button", |world| {
            let button = Target::key(format!("tile.{TILE}.find-in-page"));
            world.gesture(|app| app.click(button));
        }),
    ];
    for (way, open) in ways {
        let (mut world, engine) = start(START);
        page_says(&mut world, tabs(&[START, OTHER], 0));
        open(&mut world);
        assert_eq!(focused(&world), Some(field_of("tab-0")), "{way}");
        world.gesture(|app| app.type_text("first"));
        press(&mut world, Action::BrowserFind);
        world.gesture(|app| app.type_text("x"));
        assert_eq!(
            finds(&engine).last(),
            Some(&find(0, "x", Seek::New)),
            "{way}: the key again selects what the field holds"
        );
    }

    let (mut world, _) = start(START);
    world.gesture(|app| app.click(Target::key("tile.a")));
    press(&mut world, Action::TerminalFind);
    assert!(!is_open(&world), "another tile keeps its find key");
    let terminals = world.screen().get(Target::key("terminal.r-a.find.field"));
    assert!(terminals.is("focused"));
}

#[test]
fn enter_and_the_step_keys_walk_the_matches_only_while_the_field_is_open() {
    let (mut world, engine) = finding("apple");
    assert!(browser::steps_find(&page_id(), &step_key(false)));
    assert!(browser::steps_find(&page_id(), &step_key(true)));
    let steps: [(&str, KeyEvent, Seek); 4] = [
        (
            "enter",
            KeyEvent {
                key: Key::Enter,
                mods: Mods::default(),
            },
            Seek::Next,
        ),
        (
            "shift+enter",
            KeyEvent {
                key: Key::Enter,
                mods: shift(),
            },
            Seek::Previous,
        ),
        ("mod+g", step_key(false), Seek::Next),
        ("mod+shift+g", step_key(true), Seek::Previous),
    ];
    for (name, ev, toward) in steps {
        world.gesture(|app| app.key(ev));
        assert_eq!(finds(&engine), [find(0, "apple", toward)], "{name}");
    }

    give_page_keys(&mut world);
    world.gesture(|app| app.key(step_key(false)));
    assert_eq!(
        finds(&engine),
        [find(0, "apple", Seek::Next)],
        "from the page"
    );
    assert!(world.screen().find(Target::key("overview")).is_none());

    press(&mut world, Action::BrowserFind);
    world.gesture(|app| app.click(Target::key(address_key())));
    press(&mut world, Action::BrowserFind);
    key(&mut world, Key::Escape, Mods::default());
    assert!(!browser::steps_find(&page_id(), &step_key(false)));
    press(&mut world, Action::DesktopOverview);
    assert!(world.screen().find(Target::key("overview")).is_some());
}

#[test]
fn the_field_says_which_match_is_current_and_when_there_is_none() {
    let (mut world, _) = finding("apple");
    page_has_found(&mut world, 0, 12, Some(3));
    assert_eq!(count(&world).as_deref(), Some("3 of 12"));
    page_has_found(&mut world, 0, 12, None);
    assert_eq!(count(&world).as_deref(), Some("12 matches"));
    page_has_found(&mut world, 0, 0, None);
    assert_eq!(count(&world).as_deref(), Some("No matches"));
    rest(&mut world);
}

#[test]
fn escape_closes_the_field_takes_the_marks_off_and_gives_the_page_the_keyboard() {
    let (mut world, engine) = finding("apple");
    key(&mut world, Key::Escape, Mods::default());
    assert!(!is_open(&world));
    let asked = engine.take();
    assert!(asked.contains(&Asked::StopFinding(tab_id(0))), "{asked:?}");
    assert!(asked.contains(&Asked::Focus(true)), "{asked:?}");
}

#[test]
fn each_tab_keeps_its_own_field() {
    let (mut world, engine) = finding("apple");
    page_says(&mut world, tabs(&[START, OTHER], 1));
    assert!(!is_open(&world));
    assert!(!browser::steps_find(&page_id(), &step_key(false)));
    assert!(finds(&engine).is_empty());
    page_says(&mut world, tabs(&[START, OTHER], 0));
    let field = world.screen().get(Target::key(field_of("tab-0")));
    assert_eq!(field.value.as_deref(), Some("apple"));
}

#[test]
fn a_reload_searches_again_and_another_page_closes_the_field() {
    let (mut world, engine) = finding("apple");
    page_has_found(&mut world, 0, 12, Some(3));
    page_says(
        &mut world,
        Heard::DocumentLoaded {
            page: page_id(),
            tab: tab_id(0),
        },
    );
    assert!(
        finds(&engine).is_empty(),
        "a page still loading keeps its match"
    );
    assert_eq!(count(&world).as_deref(), Some("3 of 12"));
    let arrives = |reload| Heard::NewDocument {
        page: page_id(),
        tab: tab_id(0),
        reload,
    };
    let loads = || Heard::DocumentLoaded {
        page: page_id(),
        tab: tab_id(0),
    };
    page_says(&mut world, arrives(true));
    assert!(is_open(&world));
    assert_ne!(count(&world).as_deref(), Some("3 of 12"));
    assert_eq!(finds(&engine), [Asked::StopFinding(tab_id(0))]);
    page_says(&mut world, loads());
    assert_eq!(finds(&engine), [find(0, "apple", Seek::New)]);

    page_says(&mut world, arrives(false));
    assert!(!is_open(&world));
    engine.take();
    page_says(&mut world, loads());
    assert!(finds(&engine).is_empty());
}

#[test]
fn the_field_shows_through_the_page_which_keeps_its_size_and_place() {
    let (mut world, engine) = start(START);
    page_says(&mut world, tabs(&[START, OTHER], 0));
    give_page_keys(&mut world);
    let before = engine.shown().expect("the page shows");
    assert!(before.holes.is_empty());
    page_says(&mut world, Heard::FindKey { page: page_id() });
    rest(&mut world);
    let open = engine.shown().expect("the page shows");
    assert_eq!((open.frame, open.visible), (before.frame, before.visible));
    let [[x, y, w, h]] = open.holes[..] else {
        panic!("the field shows through");
    };
    let [vx, vy, vw, vh] = open.visible;
    assert!(x >= vx && y >= vy && x + w <= vx + vw && y + h <= vy + vh);
    assert!(w < vw / 2.0 && h < vh / 4.0);
    key(&mut world, Key::Escape, Mods::default());
    assert_eq!(engine.shown(), Some(before));
}

#[test]
fn the_palette_opens_the_field_of_a_popped_out_tile() {
    let (mut world, _, window) = start_popped_out(START);
    page_says(&mut world, tabs(&[START, OTHER], 0));
    let frame = world.tile_windows()[0].frame;
    world.move_tile_window(&window, frame);
    assert_eq!(world.keyboard_window(), None);
    (world.daemon).on("get_command_usage", |r| super::palette::history(r, vec![]));
    world.daemon.on("record_command_usage", |r| {
        json!({"event": "record_command_usage_result", "request_id": r["request_id"], "success": true})
    });
    super::palette::run_command(&mut world, "Find in the browser page");
    world.settle();
    let field = world
        .tile_screen(&window)
        .find(Target::key(field_of("tab-0")));
    assert!(field.is_some_and(|field| field.is("focused")));
    assert_eq!(world.keyboard_window(), Some(window.as_str()));
}

#[test]
fn a_popped_out_tile_searches_in_its_own_window() {
    let (mut world, engine, window) = start_popped_out(START);
    page_says(&mut world, tabs(&[START, OTHER], 0));
    page_says(&mut world, Heard::Focused { page: page_id() });
    page_says(&mut world, Heard::FindKey { page: page_id() });
    world.settle();
    engine.take();
    world.tile_gesture(&window, |app| app.type_text("apple"));
    assert_eq!(finds(&engine).last(), Some(&find(0, "apple", Seek::New)));
    page_has_found(&mut world, 0, 2, Some(1));
    world.settle();
    let said = Target::key(format!("{}.count", bar()));
    assert_eq!(
        world.tile_screen(&window).get(said).name.as_deref(),
        Some("1 of 2")
    );
    assert!(!is_open(&world));
}
