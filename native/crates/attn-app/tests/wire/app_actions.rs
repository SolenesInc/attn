use attn_app::Action;
use attn_testkit::{Daemon, Target, World};
use serde_json::{Value, json};

use super::queue::{changes, daemon_shows, one_desktop, queue, turn, with_home_switching};
use super::sidebar::{chord, session};

fn launch(analytics: &str) -> World {
    let mut state = queue(one_desktop(vec![turn("s1", 120), turn("s2", 120)]));
    state
        .settings
        .get_or_insert_default()
        .insert("analytics.enabled".into(), analytics.into());
    World::start(with_home_switching(Daemon::scripted(), state))
}

fn use_the_app(world: &mut World) {
    let (s1, s2) = (turn("s1", 120), turn("s2", 120));
    world.gesture(|app| app.click(Target::key("queue-turn.s1")));
    changes(world, session("s1", "idle"));
    daemon_shows(world, &[&s1, &s2], "s2");
    changes(world, session("s2", "idle"));
    changes(world, turn("s1", 0));
    world.gesture(|app| app.key(chord(Action::UiOpenSettings)));
    world.gesture(|app| app.click(Target::key("settings.nav.desktop")));
    world.gesture(|app| app.click(Target::key("settings.nav.desktop")));
    world.gesture(|app| app.key(chord(Action::UiOpenSettings)));
    world.gesture(|app| app.key(chord(Action::UiOpenSettings)));
}

fn app_actions(world: &World) -> Vec<Value> {
    world
        .daemon
        .sent_of("record_analytics")
        .iter()
        .map(|r| json!({ "stream": r["stream"], "name": r["name"], "props": r["props"] }))
        .collect()
}

#[test]
fn shortcuts_settings_sections_and_queue_advances_are_recorded_with_their_wait_while_analytics_is_on()
 {
    let mut world = launch("true");
    use_the_app(&mut world);

    let recorded = app_actions(&world);
    assert_eq!(
        recorded,
        [
            json!({ "stream": "app", "name": "queue_advance", "props": { "reason": "turn_closed", "to": "session", "wait_ms": 2 * 60 * 60 * 1000 } }),
            json!({ "stream": "app", "name": "queue_advance", "props": { "reason": "turn_closed", "to": "dashboard" } }),
            json!({ "stream": "app", "name": "queue_advance", "props": { "reason": "follow", "to": "session", "wait_ms": 0 } }),
            json!({ "stream": "app", "name": "settings_section", "props": { "section": "connectivity" } }),
            json!({ "stream": "app", "name": "shortcut", "props": { "id": "ui.openSettings" } }),
            json!({ "stream": "app", "name": "settings_section", "props": { "section": "desktop" } }),
            json!({ "stream": "app", "name": "shortcut", "props": { "id": "ui.openSettings" } }),
            json!({ "stream": "app", "name": "settings_section", "props": { "section": "desktop" } }),
            json!({ "stream": "app", "name": "shortcut", "props": { "id": "ui.openSettings" } }),
        ]
    );
}
