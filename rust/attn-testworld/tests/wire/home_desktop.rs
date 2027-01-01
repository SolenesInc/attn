use attn_protocol::{
    Desktop, DesktopDockTileMessage, DesktopKind, DesktopResetHomeMessage, LayoutDockEdge,
    ProfileActionResultMessage, ProfileRef,
};
use attn_testworld::{App, World};
use serde_json::Value;

fn home_tiles(app: &App) -> (Desktop, Vec<String>) {
    let home = app
        .initial
        .desktops
        .iter()
        .flatten()
        .find(|d| d.kind == DesktopKind::Home)
        .expect("Home desktop is always listed")
        .clone();
    let mut ids = Vec::new();
    fn gather(node: &Value, ids: &mut Vec<String>) {
        if let Some(id) = node["tile_id"].as_str() {
            assert_eq!(
                node["tile_kind"].as_str(),
                Some("module"),
                "Home tile {id} should be a module screen: {node}"
            );
            ids.push(id.to_owned());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            gather(child, ids);
        }
    }
    let tree: Value = serde_json::from_str(&home.tree_json).unwrap();
    gather(&tree, &mut ids);
    ids.sort();
    (home, ids)
}

#[test]
fn home_is_always_a_desktop_of_module_screens_and_reset_keeps_added_tiles() {
    let mut w = World::new(&[]);
    let app = w.app();
    let profile_id = app
        .initial
        .selected_profile_id
        .clone()
        .expect("selected_profile_id");
    let own_tiles = vec![
        "tile-module-about-attn".to_owned(),
        "tile-module-pull-requests-pull-requests".to_owned(),
        "tile-module-sessions-home".to_owned(),
    ];

    let (home, tiles) = home_tiles(&app);
    assert_eq!(
        tiles, own_tiles,
        "fresh Home desktop has its 3 built-in tiles"
    );

    let sidebar = "tile-module-sessions-sessions";
    let dock = DesktopDockTileMessage {
        desktop_id: home.id.clone(),
        edge: LayoutDockEdge::Right,
        request_id: "dock-home".into(),
        tile_id: sidebar.into(),
        tile_kind: "module".into(),
        tile_params: Some(r#"{"module":"sessions","screen":"sessions"}"#.into()),
        ..DesktopDockTileMessage::new()
    };
    let docked: ProfileActionResultMessage = app.request(
        &dock,
        "profile_action_result",
        |m: &ProfileActionResultMessage| m.request_id == "dock-home",
    );
    assert!(docked.success, "dock on Home: {docked:?}");

    let reset = DesktopResetHomeMessage {
        profile_id: ProfileRef::new(profile_id.as_str()),
        request_id: "reset-home".into(),
        ..DesktopResetHomeMessage::new()
    };
    let outcome: ProfileActionResultMessage = app.request(
        &reset,
        "profile_action_result",
        |m: &ProfileActionResultMessage| m.request_id == "reset-home",
    );
    assert!(outcome.success, "reset Home: {outcome:?}");

    let mut want = own_tiles;
    want.push(sidebar.to_owned());
    want.sort();
    let (_, after_reset) = home_tiles(&w.app());
    assert_eq!(
        after_reset, want,
        "reset Home keeps its 3 built-in tiles and tiles the person placed"
    );
}
