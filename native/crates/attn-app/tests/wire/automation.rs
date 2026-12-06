use attn_protocol::{Desktop, DesktopPane, InitialStateMessage, Profile};
use attn_testkit::{Daemon, World, tree};
use serde_json::json;

/// Wide enough for two tiles at the narrowest width.
const TWO_TILES_FIT: (f32, f32) = (1600.0, 900.0);

fn pane(id: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: "d1".into(),
        pane_id: id.into(),
        runtime_id: format!("r-{id}"),
        title: format!("Agent {id}"),
        kind: "agent".into(),
        ..DesktopPane::default()
    }
}

fn two_tiles() -> World {
    let mut world = World::start_sized(
        Daemon::scripted().state(InitialStateMessage {
            selected_profile_id: Some("work".into()),
            profiles: Some(vec![Profile {
                id: "work".into(),
                name: "Work".into(),
                current_desktop_id: "d1".into(),
                ..Profile::default()
            }]),
            desktops: Some(vec![Desktop {
                id: "d1".into(),
                name: "d1".into(),
                active_pane_id: "t1".into(),
                tree_json: tree::panes_in_a_row(&["t1", "t2"]),
                panes: vec![pane("t1"), pane("t2")],
                profile_id: "work".into(),
                ..Desktop::default()
            }]),
            ..InitialStateMessage::new()
        }),
        TWO_TILES_FIT,
    );
    world.open_desktop();
    world
}

fn keyboard(world: &mut World) -> serde_json::Value {
    world.automate("state", json!({"of": "window"})).unwrap()["keyboard"]["pane"].clone()
}

#[test]
fn a_press_aimed_by_role_and_name_lands_on_that_element_and_says_so() {
    let mut world = two_tiles();
    assert_eq!(keyboard(&mut world), "t1");

    let receipt = world
        .automate(
            "press",
            json!({"target": {"role": "group", "name": "Agent t2"}}),
        )
        .unwrap();

    assert_eq!(receipt["matched"], true, "{receipt}");
    assert_eq!(receipt["target"]["key"], "tile.t2");
    assert_eq!(keyboard(&mut world), "t2", "the press took the keyboard");
    let inside = world
        .automate("hover", json!({"target": {"key": "tiles"}}))
        .unwrap();
    assert_eq!(
        inside["matched"], true,
        "a point on a child is inside its parent: {inside}"
    );
    assert!(world.runtime_is_at_rest());
}

#[test]
fn a_key_with_a_name_matches_only_while_that_element_carries_the_name() {
    let mut world = two_tiles();

    let named = world
        .automate(
            "find",
            json!({"target": {"key": "tile.t2", "name": "Agent t2"}}),
        )
        .unwrap();
    assert_eq!(named["key"], "tile.t2", "{named}");

    let renamed = world.automate(
        "find",
        json!({"target": {"key": "tile.t2", "name": "Agent t1"}}),
    );
    assert!(
        renamed.as_ref().map_or(true, |found| found.is_null()),
        "another name does not match: {renamed:?}"
    );
}

#[test]
fn a_press_through_the_veil_on_an_inactive_agent_lands_on_its_terminal() {
    let mut world = two_tiles();
    assert_eq!(keyboard(&mut world), "t1");

    let receipt = world
        .automate("press", json!({"target": {"key": "terminal.r-t2"}}))
        .unwrap();

    assert_eq!(receipt["matched"], true, "{receipt}");
    assert_eq!(receipt["landed"], "terminal.r-t2", "{receipt}");
    assert_eq!(keyboard(&mut world), "t2", "the press took the keyboard");
    assert!(world.runtime_is_at_rest());
}
