use attn_protocol::{Desktop, DesktopPane, InitialStateMessage, Profile, ProfileID};
use attn_testkit::{Daemon, World, tree};
use serde_json::json;

/// Wide enough for two tiles at the narrowest width.
const TWO_TILES_FIT: (f32, f32) = (1600.0, 900.0);

fn pane(id: &str) -> DesktopPane {
    DesktopPane {
        desktop_id: "d1".into(),
        pane_id: id.into(),
        runtime_id: attn_protocol::TerminalID::new(format!("r-{id}")),
        title: format!("Agent {id}"),
        kind: attn_protocol::LayoutPaneKind::Agent,
        ..DesktopPane::default()
    }
}

fn two_tiles() -> World {
    let mut world = World::start_sized(
        Daemon::scripted().state(InitialStateMessage {
            selected_profile_id: Some(ProfileID::new("work")),
            profiles: Some(vec![Profile {
                id: ProfileID::new("work"),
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
                profile_id: ProfileID::new("work"),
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
fn a_target_aimed_by_key_role_or_name_finds_or_presses_only_that_element_and_says_so() {
    let mut world = two_tiles();
    assert_eq!(keyboard(&mut world), "t1");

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

    let through_veil = world
        .automate("press", json!({"target": {"key": "terminal.r-t2"}}))
        .unwrap();
    assert_eq!(through_veil["matched"], true, "{through_veil}");
    assert_eq!(through_veil["landed"], "terminal.r-t2", "{through_veil}");
    assert_eq!(
        keyboard(&mut world),
        "t2",
        "a press through the veil of an inactive agent took the keyboard"
    );

    let receipt = world
        .automate(
            "press",
            json!({"target": {"role": "group", "name": "Agent t1"}}),
        )
        .unwrap();
    assert_eq!(receipt["matched"], true, "{receipt}");
    assert_eq!(receipt["target"]["key"], "tile.t1");
    assert_eq!(keyboard(&mut world), "t1", "the press took the keyboard");
    let inside = world
        .automate("hover", json!({"target": {"key": "tiles"}}))
        .unwrap();
    assert_eq!(
        inside["matched"], true,
        "a point on a child is inside its parent: {inside}"
    );
    assert!(world.runtime_is_at_rest());
}
