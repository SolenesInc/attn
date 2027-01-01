//! Copying the id of an agent or a seed from where the window shows it.

use std::time::Duration;

use attn_protocol::DesktopPane;
use attn_testkit::tree::{below, pane as leaf};
use attn_testkit::{Driver, Target, World};
use rune::{Key, KeyEvent, Mods, PointerButton};

use super::ledger::ledger_daemon;
use super::terminal::{pane, showing};
use super::terminal_ids::{BUILDER, BUILDER_SHORT, MAPPER, MAPPER_SHORT, agent, held_accelerator};

pub(super) type At = [f32; 4];

pub(super) fn copier(short: &str) -> Target {
    Target::role("button").name(format!("Copy {short}"))
}

/// Where the window draws the letters of `short` that copy it.
pub(super) fn letters(world: &World, short: &str) -> At {
    let screen = world.screen();
    screen
        .bounds(copier(short))
        .unwrap_or_else(|| panic!("no letters copy {short}:\n{screen}"))
}

pub(super) fn middle([x, y, w, h]: At) -> (f32, f32) {
    (x + w / 2.0, y + h / 2.0)
}

/// Presses the letters of `short`, which the window answers over them wherever they are.
pub(super) fn click(world: &mut World, short: &str) {
    let at = middle(letters(world, short));
    world.gesture(|app| app.click_at(at));
    assert!(answer(world).is_some(), "a press on {short} is answered");
}

/// Where the lines of each link to `href` are drawn, in the order of the text.
pub(super) fn lines_to(world: &World, href: &str) -> Vec<Vec<At>> {
    let links = world.runtime().links("attn").into_iter();
    links
        .filter(|link| link.id == href)
        .map(|link| link.lines.clone())
        .collect()
}

/// The middle of the mark of words that start on `line`, in text that runs to the right.
pub(super) fn mark_before(line: At, kind: Mark) -> (f32, f32) {
    let (size, gap) = kind.size_and_gap();
    (line[0] - gap - size / 2.0, line[1] + line[3] / 2.0)
}

#[derive(Clone, Copy)]
pub(super) enum Mark {
    Seed,
    Agent,
}

impl Mark {
    pub(super) fn size_and_gap(self) -> (f32, f32) {
        match self {
            Mark::Seed => (17.0, 3.0),
            Mark::Agent => (8.0, 5.0),
        }
    }
}

pub(super) fn click_at(world: &mut World, at: (f32, f32), mods: Mods) {
    world.gesture(|app| {
        app.hold(mods);
        app.click_at(at);
        app.hold(Mods::default());
    });
}

pub(super) fn right_click_at(world: &mut World, at: (f32, f32)) {
    world.gesture(|app| press_secondary(app, at));
}

pub(super) fn click_holding(world: &mut World, short: &str, mods: Mods) {
    let at = middle(letters(world, short));
    world.gesture(|app| {
        app.hold(mods);
        app.click_at(at);
        app.hold(Mods::default());
    });
}

pub(super) fn press_secondary(app: &mut Driver, (x, y): (f32, f32)) {
    app.runtime.pointer_move(x, y);
    app.runtime.button_down(x, y, PointerButton::Secondary);
    app.runtime.button_up(x, y, PointerButton::Secondary);
}

pub(super) fn right_click(world: &mut World, short: &str) {
    let at = middle(letters(world, short));
    world.gesture(|app| press_secondary(app, at));
}

/// The choices of the menu that is open.
pub(super) fn menu(world: &World) -> Vec<String> {
    let items = world.screen().all(Target::role("menu-item"));
    items
        .into_iter()
        .filter(|item| !item.is("disabled"))
        .filter_map(|item| item.name)
        .collect()
}

/// Presses a choice of the open menu, or closes it with Escape.
pub(super) fn pick(world: &mut World, choice: Option<&str>) {
    match choice {
        Some(choice) => {
            world.gesture(|app| app.click(Target::role("menu-item").name(choice)));
        }
        None => key(world, Key::Escape, Mods::NONE),
    }
    assert!(menu(world).is_empty(), "the menu closes");
}

pub(super) fn copied(world: &World) -> Option<String> {
    world.clipboard.text().map(|text| text.to_string())
}

pub(super) fn takes_copied(world: &mut World) -> Option<String> {
    let text = copied(world);
    world.clipboard.set_text("");
    text.filter(|text| !text.is_empty())
}

pub(super) fn key(world: &mut World, key: Key, mods: Mods) {
    world.gesture(|app: &mut Driver| app.key(KeyEvent { key, mods }));
}

pub(super) fn focused(world: &World) -> Option<String> {
    world.screen().focused()?.name
}

/// Moves the keyboard from control to control until it is on the letters of `short`.
pub(super) fn tab_to(world: &mut World, short: &str) {
    let wanted = format!("Copy {short}");
    for _ in 0..80 {
        if focused(world).as_deref() == Some(&wanted) {
            return;
        }
        key(world, Key::Tab, Mods::default());
    }
    panic!("Tab never reaches {wanted}:\n{}", world.screen());
}

fn of(session: &str, id: &str) -> DesktopPane {
    DesktopPane {
        session_id: attn_protocol::SessionID::new(session),
        ..pane(id, &format!("r-{id}"))
    }
}

/// The header of `BUILDER` in full, and under it that of `MAPPER` folded to one line.
fn headers() -> World {
    let mut state = showing(vec![of(BUILDER, "a"), of(MAPPER, "b")], "daemon-1");
    let mut tree = below(leaf("a"), leaf("b"));
    tree["accordion"] = true.into();
    for desktop in state.desktops.iter_mut().flatten() {
        desktop.tree_json = tree.to_string();
    }
    state.sessions = Some(vec![agent(BUILDER, "Builder"), agent(MAPPER, "Mapper")]);
    let mut world = World::start_sized(ledger_daemon(state, vec![]), (1400.0, 900.0));
    world.open_desktop();
    world
}

/// Everything the window asked the daemon to show other than the tile `own`, which a press
/// anywhere in it gives the keyboard.
fn went(world: &World, own: &str) -> usize {
    let sent = |command| world.daemon.sent_of(command);
    let tiles = sent("desktop_show_leaf");
    let others = tiles.iter().filter(|shown| shown["leaf_id"] != own);
    others.count() + sent("desktop_show_session").len() + sent("open_seed").len()
}

fn acts(world: &mut World, short: &str, action: rune::a11y::Action) {
    let name = format!("Copy {short}");
    world.gesture(|app| {
        let runtime = &mut app.runtime;
        let took = runtime.accessibility_action_by_role("button", &name, action, None);
        assert_eq!(took, Ok(true), "{name} takes {action:?}");
    });
}

/// What the window shows over the id that was pressed.
pub(super) fn answer(world: &World) -> Option<String> {
    let elements = world.runtime().elements().into_iter();
    let mut said = elements.filter_map(|e| e.text);
    said.find(|text| {
        ["Session id copied", "Seed id copied", "Couldn’t copy"].contains(&text.as_str())
    })
}

#[test]
fn the_session_id_in_a_full_and_a_folded_header_only_copies_its_short_form() {
    let mut world = headers();
    world.listen_as_screen_reader();
    let before = went(&world, "a");
    for (short, tile) in [(BUILDER_SHORT, "a"), (MAPPER_SHORT, "b")] {
        let copies = |world: &mut World, how: &str| {
            assert_eq!(takes_copied(world).as_deref(), Some(short), "{how}");
            let said = Some(format!("Session id copied, {short}"));
            assert_eq!(world.said(), said, "{how}");
            assert_eq!(went(world, tile), before, "{how} goes nowhere");
        };
        click(&mut world, short);
        copies(&mut world, "a click");
        click_holding(&mut world, short, held_accelerator());
        copies(&mut world, "a click that opens elsewhere");

        right_click(&mut world, short);
        assert_eq!(menu(&world), ["Copy ID"]);
        pick(&mut world, Some("Copy ID"));
        copies(&mut world, "the menu");

        acts(&mut world, short, rune::a11y::Action::Click);
        copies(&mut world, "a screen reader");

        acts(&mut world, short, rune::a11y::Action::Focus);
        let held = Some(format!("Copy {short}"));
        for (pressed, mods) in [
            (Key::Enter, Mods::NONE),
            (Key::Text(" ".into()), Mods::NONE),
            (Key::Enter, held_accelerator()),
        ] {
            key(&mut world, pressed, mods);
            copies(&mut world, "the keyboard");
            assert_eq!(focused(&world), held, "a copy keeps the keyboard");
        }
        let shift = Mods {
            shift: true,
            ..Mods::NONE
        };
        key(&mut world, Key::Function(10), shift);
        assert_eq!(menu(&world), ["Copy ID"]);
        pick(&mut world, None);
        assert_eq!(
            focused(&world),
            held,
            "a closed menu gives the keyboard back"
        );
    }
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn the_answer_to_a_copy_leaves_and_the_window_rests_again() {
    for still in [false, true] {
        let mut world = headers();
        if still {
            world.reduce_motion();
        }
        click(&mut world, BUILDER_SHORT);
        assert_eq!(answer(&world).as_deref(), Some("Session id copied"));
        world.advance(Duration::from_secs(3));
        assert_eq!(answer(&world), None);
        assert!(world.runtime_is_at_rest());
    }
}

#[test]
fn a_clipboard_that_refuses_an_id_says_so_until_the_next_copy_answers() {
    let mut world = headers();
    world.listen_as_screen_reader();
    world.clipboard.set_text("what was there");
    world.clipboard.fail_writes(Some("no clipboard"));
    click(&mut world, BUILDER_SHORT);
    assert_eq!(answer(&world).as_deref(), Some("Couldn’t copy"));
    assert_eq!(world.said(), Some(format!("Couldn’t copy {BUILDER_SHORT}")));
    assert_eq!(copied(&world).as_deref(), Some("what was there"));

    world.clipboard.fail_writes(None);
    world.advance(Duration::from_secs(1));
    click(&mut world, MAPPER_SHORT);
    assert_eq!(answer(&world).as_deref(), Some("Session id copied"));
    assert_eq!(
        world.said(),
        Some(format!("Session id copied, {MAPPER_SHORT}"))
    );
    world.advance(Duration::from_millis(1500));
    assert_eq!(
        answer(&world).as_deref(),
        Some("Session id copied"),
        "the first answer's time does not end the second's"
    );
}

#[test]
fn of_two_copies_at_once_only_the_later_one_is_answered() {
    let mut world = headers();
    world.listen_as_screen_reader();
    let (first, second) = (
        middle(letters(&world, BUILDER_SHORT)),
        middle(letters(&world, MAPPER_SHORT)),
    );
    world.gesture(|app| {
        for at in [first, second] {
            app.runtime.pointer_move(at.0, at.1);
            app.runtime.pointer_down(at.0, at.1);
            app.runtime.pointer_up(at.0, at.1);
        }
    });
    assert_eq!(copied(&world).as_deref(), Some(MAPPER_SHORT));
    let said = Some(format!("Session id copied, {MAPPER_SHORT}"));
    assert_eq!(world.said(), said);
    assert_eq!(world.said(), said, "nothing else was waiting to be said");
}

#[test]
fn a_tile_in_its_own_window_answers_a_copy_there_and_rests_again() {
    let mut apart = leaf("a");
    apart["window"] = serde_json::json!({"x": 10.0, "y": 20.0, "width": 900.0, "height": 500.0});
    let mut state = showing(vec![of(BUILDER, "a"), of(MAPPER, "b")], "daemon-1");
    for desktop in state.desktops.iter_mut().flatten() {
        desktop.tree_json = attn_testkit::tree::row([apart.clone(), leaf("b")]).to_string();
    }
    state.sessions = Some(vec![agent(BUILDER, "Builder"), agent(MAPPER, "Mapper")]);
    let mut world = World::start_sized(ledger_daemon(state, vec![]), (1400.0, 900.0));
    world.open_desktop();
    let window = world.tile_windows()[0].key.clone();
    let says = |world: &World| {
        let elements = world.tile_runtime(&window).elements().into_iter();
        elements
            .filter_map(|e| e.text)
            .any(|text| text == "Session id copied")
    };
    let at = world.tile_screen(&window).bounds(copier(BUILDER_SHORT));
    let at = middle(at.expect("the window shows the id"));
    world.tile_gesture(&window, |app| app.click_at(at));
    assert!(says(&world));
    assert_eq!(answer(&world), None, "the main window says nothing");
    world.advance(Duration::from_secs(3));
    assert!(!says(&world));
    assert!(world.tile_windows_are_at_rest());

    world.tile_gesture(&window, |app| press_secondary(app, at));
    let copy = Target::role("menu-item").name("Copy ID");
    world.tile_gesture(&window, |app| app.click(copy));
    assert!(says(&world));
}

#[test]
fn a_sidebar_row_named_by_an_id_stays_one_row_that_opens_its_agent() {
    let mut state = showing(vec![of(BUILDER, "a")], "daemon-1");
    state.sessions = Some(vec![agent(BUILDER, BUILDER_SHORT)]);
    let mut world = World::start_sized(ledger_daemon(state, vec![]), (1400.0, 900.0));
    world.open_desktop();
    let row = Target::key(format!("sidebar.session.{BUILDER}"));
    let screen = world.screen();
    assert_eq!(
        screen.get(row.clone()).name,
        Some(format!("Open {BUILDER_SHORT}"))
    );
    let inside = screen.descendants(row.clone());
    assert!(
        (inside.iter()).all(|n| n.name.as_deref() != Some(&format!("Copy {BUILDER_SHORT}"))),
        "{inside:?}"
    );

    let before = world.daemon.sent_of("desktop_show_session").len();
    world.gesture(|app| app.click(row));
    assert_eq!(
        world.daemon.sent_of("desktop_show_session").len(),
        before + 1
    );
    assert_eq!(copied(&world), None);
    assert_eq!(answer(&world), None);
}
