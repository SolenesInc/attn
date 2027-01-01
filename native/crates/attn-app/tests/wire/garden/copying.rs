//! Seed ids in the garden's rows, cards and seeds, where the same press elsewhere does something else.

use std::time::Duration;

use attn_testkit::{Target, World};
use rune::{Key, Mods};

use super::*;
use crate::wire::copy_ids::{
    answer, click as copy, click_holding, copied, focused as on, key as press, letters, menu,
    middle, pick, right_click, tab_to, takes_copied,
};
use crate::wire::terminal_ids::held_accelerator;

const SEED: &str = "s-else01";

fn listed() -> World {
    open_garden(vec![
        seed(SEED, "unrelated field work"),
        seed("s-next01", "the next one"),
    ])
}

fn opened(world: &World) -> bool {
    heading(world).as_deref() == Some("unrelated field work")
}

#[test]
fn a_rows_seed_id_copies_and_opens_the_seed_with_the_modifier_or_from_its_menu() {
    let mut world = listed();
    copy(&mut world, SEED);
    assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));
    assert_eq!(answer(&world).as_deref(), Some("Seed id copied"));
    assert!(!opened(&world), "the press was the id's, not the row's");

    right_click(&mut world, SEED);
    assert_eq!(menu(&world), ["Copy ID", "Open seed"]);
    pick(&mut world, Some("Copy ID"));
    assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));
    assert!(!opened(&world));

    right_click(&mut world, SEED);
    pick(&mut world, Some("Open seed"));
    assert!(opened(&world));
    assert_eq!(answer(&world), None, "the id it answered over is gone");

    let mut world = listed();
    click_holding(&mut world, SEED, held_accelerator());
    assert!(opened(&world));

    let mut world = listed();
    open_row(&mut world, "unrelated field work");
    assert!(opened(&world));
    assert_eq!(copied(&world), None);
}

#[test]
fn the_keyboard_copies_a_rows_seed_id_and_opens_the_seed_as_the_pointer_does() {
    let mut world = listed();
    world.gesture(|app| app.click(Target::key("garden.search.field")));
    tab_to(&mut world, SEED);
    let held = on(&world);
    for pressed in [Key::Enter, Key::Text(" ".into())] {
        press(&mut world, pressed, Mods::NONE);
        assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));
        assert_eq!(on(&world), held);
        assert!(!opened(&world));
    }
    let shift = Mods {
        shift: true,
        ..Mods::NONE
    };
    press(&mut world, Key::Function(10), shift);
    assert_eq!(menu(&world), ["Copy ID", "Open seed"]);
    pick(&mut world, None);
    assert_eq!(on(&world), held);

    press(&mut world, Key::Enter, held_accelerator());
    assert!(opened(&world));
    assert_eq!(copied(&world).unwrap_or_default(), "");
}

#[test]
fn a_cards_seed_id_copies_and_still_drags_the_card() {
    let mut world = board::open_board(board::garden(), Vec::new());
    copy(&mut world, "s-work11");
    assert_eq!(takes_copied(&mut world).as_deref(), Some("s-work11"));
    assert!(world.daemon.sent_of("seed_transition").is_empty());

    world.advance(Duration::from_secs(3));
    let closed = world
        .runtime()
        .find("garden.board.column.closed")
        .expect("the Closed column is laid out");
    let from = middle(letters(&world, "s-work11"));
    world.gesture(|app| app.drag_from(from, closed));
    let zone = world
        .screen()
        .find(Target::key("garden.board.zone.harvest"));
    assert!(zone.is_some(), "the card comes along");
    world.gesture(|app| app.release(closed));
    assert_eq!(copied(&world).unwrap_or_default(), "");
    assert_eq!(answer(&world), None);
}

#[test]
fn another_profile_ends_the_answer_to_a_copy_in_the_one_it_left() {
    let mut world = listed();
    copy(&mut world, SEED);
    assert!(answer(&world).is_some());
    switch_profile(&mut world, "home", vec![seed(SEED, "the same id at home")]);
    assert_eq!(answer(&world), None);
    world.advance(Duration::from_secs(3));
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_found_seed_and_an_open_seed_copy_their_ids_and_a_found_one_opens_from_its_id() {
    let mut world = listed();
    type_query(&mut world, "s-else01");
    copy(&mut world, SEED);
    assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));
    assert!(!opened(&world));
    right_click(&mut world, SEED);
    assert_eq!(menu(&world), ["Copy ID", "Open seed"]);
    pick(&mut world, Some("Open seed"));
    assert!(opened(&world));

    copy(&mut world, SEED);
    assert_eq!(takes_copied(&mut world).as_deref(), Some(SEED));
    assert_eq!(answer(&world).as_deref(), Some("Seed id copied"));
    assert!(opened(&world));
}

#[test]
fn an_answer_to_a_copy_goes_with_the_row_that_scrolls_from_under_it() {
    let many = (0..40).map(|n| seed(&format!("s-many{n:02}"), &format!("seed number {n}")));
    let mut world = open_garden(many.collect());
    copy(&mut world, "s-many03");
    assert!(answer(&world).is_some());
    let at = middle(letters(&world, "s-many03"));
    world.gesture(|app| {
        app.runtime
            .wheel_event(rune::WheelEvent::new(0.0, -120.0).at(at.0, at.1))
    });
    assert_eq!(answer(&world), None);
}
