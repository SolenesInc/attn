use attn_testkit::{Daemon, Target, World};
use rune::prefs::Prefs;

use super::queue::one_desktop;

const PRIMARY: &str = "whats-new.primary";

#[test]
fn whats_new_closed_once_stays_closed_when_the_app_starts_again() {
    let dir = tempfile::tempdir().unwrap();
    let launched = || {
        let daemon = Daemon::scripted().state(one_desktop(vec![]));
        World::launch_native_app(daemon, Prefs::at(dir.path().join("prefs.json")))
    };
    let greeted = |world: &World| world.screen().find(Target::key(PRIMARY)).is_some();

    let mut world = launched();
    assert!(greeted(&world), "a first start shows What's new");
    world.gesture(|app| app.press("escape"));
    assert!(!greeted(&world), "Escape closes What's new");
    drop(world);

    assert!(
        !greeted(&launched()),
        "What's new came back to someone who closed it"
    );
}
