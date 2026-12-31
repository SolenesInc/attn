use attn_protocol::{
    BrowserTab, Desktop, DesktopDockTileMessage, DesktopUpdateTileMessage,
    ProfileActionResultMessage,
};
use attn_testworld::{App, CLAUDE, World};
use serde::Serialize;
use serde_json::Value;

const TILE: &str = "tile-browser";
const FAVORITES: &str = "browser.favorites";

#[test]
fn names_of_a_pinned_tab_and_a_favorite_outlive_a_restart() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let desktop = only_desktop(&w.app()).id;
    let dock = DesktopDockTileMessage {
        desktop_id: desktop.clone(),
        edge: attn_protocol::LayoutDockEdge::Right,
        request_id: "dock".into(),
        tile_id: TILE.into(),
        tile_kind: "browser".into(),
        tile_params: Some("https://mail.example/".into()),
        ..DesktopDockTileMessage::new()
    };
    acted(&app, &dock, "dock");
    let named = tab("mail", "https://mail.example/", Some("📬"));
    let without_a_name = tab("docs", "https://docs.example/", None);
    let update = DesktopUpdateTileMessage {
        desktop_id: desktop,
        request_id: "name".into(),
        tile_id: TILE.into(),
        tile_tabs: Some(vec![named, without_a_name]),
        tile_tab_shown: Some(0),
        ..DesktopUpdateTileMessage::new()
    };
    acted(&app, &update, "name");
    let favorites = r#"[{"url":"https://docs.example/","name":"📚","title":"The docs"}]"#;
    app.set(FAVORITES, favorites);

    w.restart();
    let app = w.app();
    let tree: Value = serde_json::from_str(&only_desktop(&app).tree_json).unwrap();
    let tile = tile_in(&tree).expect("the browser tile came back");
    assert_eq!(tile["tabs"][0]["name"], "📬", "{tile}");
    assert_eq!(tile["tabs"][1].get("name"), None, "{tile}");
    let settings = app.initial.settings.clone().unwrap_or_default();
    assert_eq!(settings.get(FAVORITES).map(String::as_str), Some(favorites));
}

fn tab(id: &str, url: &str, name: Option<&str>) -> BrowserTab {
    BrowserTab {
        id: id.into(),
        url: url.into(),
        title: Some("Its page".into()),
        name: name.map(Into::into),
        pinned: Some(true),
    }
}

fn acted(app: &App, command: &impl Serialize, request: &str) {
    let result = |told: &ProfileActionResultMessage| told.request_id == request;
    let told = app.request(command, "profile_action_result", result);
    assert!(told.success, "{request}: {:?}", told.error);
}

fn only_desktop(app: &App) -> Desktop {
    let desktops: Vec<_> = (app.initial.desktops.iter().flatten())
        .filter(|desktop| !desktop.panes.is_empty())
        .cloned()
        .collect();
    let [desktop] = desktops.as_slice() else {
        panic!("one desktop with a session, not {desktops:?}");
    };
    desktop.clone()
}

fn tile_in(node: &Value) -> Option<&Value> {
    if node["tile_id"] == TILE {
        return Some(node);
    }
    node["children"].as_array()?.iter().find_map(tile_in)
}
