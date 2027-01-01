#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::BTreeMap;

use attn_protocol::{
    Desktop, DesktopDockTileMessage, DesktopUpdateTileMessage, ModuleLoaded, ModuleSourcesEvent,
    OpenResult, ProfileActionResultMessage, SettingsUpdatedMessage,
};
use attn_testworld::{App, CLAUDE, World};
use rusqlite::Connection;
use serde_json::{Value, json};

const RECORDINGS: [&str; 3] = ["m4v", "mov", "mp4"];

#[test]
fn recordings_open_in_the_video_module_by_default() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    let by_the_module: std::collections::BTreeMap<String, String> = RECORDINGS
        .map(|of| (of.to_owned(), "video/player".to_owned()))
        .into();
    assert_eq!(initial_openers(&app), by_the_module);
    let running = loaded(&app);
    assert!(running.iter().any(|module| module.module == "video"));
    let refusal = cli.refusal("module open", json!({"module": "video"}));
    assert!(refusal.message.contains("needs a file"), "{refusal:?}");
    let chosen = openers(&app, "file_openers", r#"{"mp4":"system"}"#);
    assert_eq!(chosen["mp4"], "");
}

#[test]
fn an_agent_opens_a_recording_in_a_tile_that_keeps_its_file_over_a_restart() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    let cli = w.client();
    app.leave_home();
    let session = w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let folder = w.write_folder("shop", &[("a.mp4", "a"), ("b.mp4", "b")]);
    let open = |name: &str| {
        let path = json!({"path": folder.join(name)});
        let _: OpenResult = cli.run_in(&session, "open", path);
    };
    for name in ["a.mp4", "b.mp4", "a.mp4"] {
        open(name);
    }
    let shown = |app: &App| -> Vec<Value> {
        let tiles = tiles_of(&only_desktop(app));
        let params = tiles
            .iter()
            .map(|tile| tile["tile_params"].as_str().unwrap());
        params
            .map(|text| serde_json::from_str(text).unwrap())
            .collect()
    };
    let app = w.app();
    let home_id = app
        .initial
        .home_machine_id
        .clone()
        .expect("home_machine_id");
    let on = |name: &str| json!({"module": "video", "screen": "player", "subject": {"attn": "file", "machine": home_id, "path": folder.join(name)}});
    let mut both = shown(&app);
    both.sort_by_key(Value::to_string);
    assert_eq!(both, [on("a.mp4"), on("b.mp4")]);

    let listed: Value = cli.run_in(&session, "tile ls", json!({}));
    for title in ["video/player a.mp4", "video/player b.mp4"] {
        let tiles = listed["tiles"].as_array().unwrap();
        assert!(tiles.iter().any(|tile| tile["title"] == title), "{listed}");
    }
    let recording = (listed["tiles"].as_array().unwrap().iter())
        .find(|tile| tile["title"] == "video/player a.mp4")
        .unwrap();
    let about: Value = cli.run_in(&session, "tile show", json!({"tile": recording["tile"]}));
    assert_eq!(about["opens"], json!(["mp4", "mov", "m4v"]), "{about}");

    let desktop = only_desktop(&app);
    let far = json!({"module": "video", "screen": "player", "subject": {"attn": "file", "machine": "box", "path": "/far/c.mp4"}});
    let dock = docking(&desktop, "tile-far", "module", &far.to_string());
    assert!(acted(&app, &dock).success);
    let other = DesktopUpdateTileMessage {
        desktop_id: desktop.id,
        request_id: "tile-far".into(),
        tile_id: "tile-far".into(),
        tile_params: Some(on("a.mp4").to_string()),
        ..DesktopUpdateTileMessage::new()
    };
    let told = |told: &ProfileActionResultMessage| told.request_id == "tile-far";
    let told: ProfileActionResultMessage = app.request(&other, "profile_action_result", told);
    assert!(!told.success, "a tile of a recording took another file");

    w.restart();
    let after = shown(&w.app());
    assert_eq!(after.len(), 3);
    for file in [on("a.mp4"), on("b.mp4"), far] {
        assert!(after.contains(&file), "{file} is not among {after:?}");
    }
}

#[test]
fn a_desktop_saved_with_a_tile_of_the_former_player_opens_with_its_other_tiles() {
    let mut w = World::with_fake_terminals();
    let app = w.app();
    app.leave_home();
    w.spawn(&app, CLAUDE, &w.path("shop"), |_| {});
    let app = w.app();
    let desktop = only_desktop(&app);
    for id in ["tile-former", "tile-machines"] {
        assert!(acted(&app, &docking(&desktop, id, "machines", "")).success);
    }
    w.stop();
    let saved = Connection::open(w.data().join("home.db")).unwrap();
    let mut tree: Value = serde_json::from_str(&saved_tree(&saved, &desktop.id)).unwrap();
    let tile = tile_named(&mut tree, "tile-former").unwrap();
    tile["tile_kind"] = "video".into();
    tile["tile_params"] = "/recordings/demo.mp4".into();
    let changed = "UPDATE desktops SET tree_json = ? WHERE id = ?";
    saved
        .execute(changed, (tree.to_string(), &desktop.id))
        .unwrap();
    drop(saved);

    w.start();
    let app = w.app();
    let desktop = only_desktop(&app);
    assert_eq!(desktop.panes.len(), 1);
    let mut ids: Vec<String> = (tiles_of(&desktop).iter())
        .map(|tile| tile["tile_id"].as_str().unwrap().to_owned())
        .collect();
    ids.sort();
    assert_eq!(ids, ["tile-former", "tile-machines"]);
}

/// Gives what currently opens each file type from initial settings, "" being the system's app.
fn initial_openers(app: &App) -> BTreeMap<String, String> {
    parse_openers(
        app.initial
            .settings
            .as_ref()
            .and_then(|s| s.get("file_openers.effective"))
            .map(String::as_str),
    )
}

/// Sets the setting and gives what then opens each file type, "" being the system's app.
fn openers(app: &App, setting: &str, value: &str) -> BTreeMap<String, String> {
    app.take_events::<SettingsUpdatedMessage>("settings_updated");
    app.set(setting, value);
    let told: SettingsUpdatedMessage = app
        .await_event("settings_updated", |told: &SettingsUpdatedMessage| {
            told.changed_key.as_deref() == Some(setting)
        });
    let of = told
        .settings
        .unwrap_or_default()
        .remove("file_openers.effective");
    parse_openers(of.as_deref())
}

fn parse_openers(raw: Option<&str>) -> BTreeMap<String, String> {
    let of: BTreeMap<String, Value> =
        serde_json::from_str(raw.unwrap_or_default()).unwrap_or_default();
    (of.into_iter())
        .map(|(file_type, of)| {
            (
                file_type,
                of["opener"].as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

fn loaded(app: &App) -> Vec<ModuleLoaded> {
    let sent: ModuleSourcesEvent = app.await_event("module_sources", |_| true);
    sent.modules
}

fn docking(desktop: &Desktop, id: &str, kind: &str, params: &str) -> DesktopDockTileMessage {
    DesktopDockTileMessage {
        desktop_id: desktop.id.clone(),
        edge: attn_protocol::LayoutDockEdge::Right,
        request_id: id.into(),
        tile_id: id.into(),
        tile_kind: kind.into(),
        tile_params: Some(params.into()),
        ..DesktopDockTileMessage::new()
    }
}

fn acted(app: &App, dock: &DesktopDockTileMessage) -> ProfileActionResultMessage {
    let request = &dock.request_id;
    app.request(
        dock,
        "profile_action_result",
        |told: &ProfileActionResultMessage| told.request_id == *request,
    )
}

fn only_desktop(app: &App) -> Desktop {
    let mut desktops = app.initial.desktops.iter().flatten();
    let with_a_session = desktops.find(|desktop| !desktop.panes.is_empty());
    with_a_session.expect("the session's desktop").clone()
}

fn saved_tree(saved: &Connection, desktop: &str) -> String {
    let read = "SELECT tree_json FROM desktops WHERE id = ?";
    saved.query_row(read, [desktop], |row| row.get(0)).unwrap()
}

fn tiles_of(desktop: &Desktop) -> Vec<Value> {
    fn gather(node: &Value, tiles: &mut Vec<Value>) {
        if node["tile_id"].is_string() {
            tiles.push(node.clone());
        }
        for child in node["children"].as_array().into_iter().flatten() {
            gather(child, tiles);
        }
    }
    let mut tiles = Vec::new();
    gather(
        &serde_json::from_str(&desktop.tree_json).unwrap(),
        &mut tiles,
    );
    tiles
}

fn tile_named<'a>(node: &'a mut Value, id: &str) -> Option<&'a mut Value> {
    if node["tile_id"] == id {
        return Some(node);
    }
    let children = node.get_mut("children")?.as_array_mut()?;
    children.iter_mut().find_map(|child| tile_named(child, id))
}
