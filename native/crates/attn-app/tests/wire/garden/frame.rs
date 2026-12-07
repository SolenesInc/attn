use std::path::Path;

use attn_app::whats_new::{BANNER_PREF, RELEASE, SEEN_PREF};
use attn_testkit::{Target, World};
use rune::Key;
use rune::prefs::Prefs;

use super::*;

fn seeds() -> Vec<Seed> {
    vec![seed("s-alone1", "unrelated work")]
}

fn board_shown(world: &World) -> bool {
    world
        .screen()
        .find(Target::role("region").name("The garden board"))
        .is_some()
}

fn launch(prefs: &Path) -> World {
    World::start_with_prefs(daemon(seeds(), Vec::new()), Prefs::at(prefs))
}

#[test]
fn keeps_the_chosen_fullscreen_view_through_dismissal_the_dock_and_a_relaunch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("prefs.json");
    let mut prefs = Prefs::at(&path);
    for key in [SEEN_PREF, BANNER_PREF] {
        prefs.set(key, &RELEASE.to_owned()).unwrap();
    }

    let mut world = launch(&path);
    world.gesture(|app| app.key(super::board()));
    world.gesture(|app| app.key(super::board()));
    click(&mut world, "board");
    assert!(board_shown(&world));

    key(&mut world, Key::Escape);
    assert_eq!(shown(&world), "closed");
    world.gesture(|app| app.key(super::board()));
    assert!(board_shown(&world));

    world.gesture(|app| app.key(super::board()));
    assert_eq!(shown(&world), "dock");
    assert!(!board_shown(&world));

    world.gesture(|app| app.key(super::board()));
    assert!(board_shown(&world));
    assert!(world.runtime_is_at_rest());
    drop(world);

    let mut relaunched = launch(&path);
    relaunched.gesture(|app| app.key(super::board()));
    assert_eq!(shown(&relaunched), "full");
    assert!(board_shown(&relaunched));
    assert!(relaunched.runtime_is_at_rest());
}
