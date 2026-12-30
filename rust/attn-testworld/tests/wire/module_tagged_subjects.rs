#![allow(clippy::disallowed_methods)]

use std::fs;

use attn_protocol::{
    Desktop, DesktopDockTileMessage, ModuleCommandRunResult, ModuleOpenResult, ModuleRunTile,
    OpenResult, ProfileActionResultMessage, RunModuleCommandMessage, RunModuleCommandResultEvent,
};
use attn_testworld::{App, CLAUDE, World};
use serde_json::{Value, json};
use uuid::Uuid;

const MODULES: &str = "modules_enabled";

const BROWSER_MANIFEST: &str = r#"name  = "browse"
title = "Browse"

[screen.folder]
surface = "shown"
place   = "tile"
subject = "folder"

[screen.plain]
surface = "shown"
place   = "tile"

[screen.csv]
surface = "shown"
place   = "tile"
opens   = ["csv"]

[data.shown]

[data.whole]
saved = true

[data.pages]
saved = true
split = true

[program.worker]
run  = ["./worker"]
when = "always"

[command.ping]
program   = "worker"
read_only = true
result    = { where = "string", "subject?" = "string" }
"#;

const WORKER: &str = r#"#!/bin/sh
case "$PWD" in
  */.outpost/*) tag="outpost" ;;
  *) tag="home" ;;
esac
while IFS= read -r line; do
  id=$(printf '%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '{"run":"%s","outcome":"ok","result":{"where":"%s"}}\n' "$id" "$tag"
done
"#;

fn desktop_of(app: &App) -> Desktop {
    app.initial
        .desktops
        .as_ref()
        .expect("desktops")
        .iter()
        .find(|d| d.kind != "home")
        .expect("one desktop")
        .clone()
}

fn tile_params_by_id(app: &App, tile_id: &str) -> Value {
    let desktop = desktop_of(app);
    let tree: Value = serde_json::from_str(&desktop.tree_json).unwrap();
    fn find(node: &Value, id: &str) -> Option<String> {
        if node.get("tile_id").and_then(Value::as_str) == Some(id) {
            return node
                .get("tile_params")
                .and_then(Value::as_str)
                .map(str::to_owned);
        }
        node.get("children")
            .and_then(Value::as_array)
            .and_then(|kids| kids.iter().find_map(|kid| find(kid, id)))
    }
    let raw = find(&tree, tile_id).unwrap_or_else(|| panic!("tile {tile_id} not in {tree}"));
    serde_json::from_str(&raw).unwrap()
}

fn dock_tile(app: &App, desktop: &Desktop, tile_id: &str, params: &str) {
    let tree: Value = serde_json::from_str(&desktop.tree_json).unwrap();
    fn first_leaf(node: &Value) -> Option<String> {
        for key in ["pane_id", "tile_id"] {
            if let Some(id) = node
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
            {
                return Some(id.to_owned());
            }
        }
        node.get("children")
            .and_then(Value::as_array)
            .and_then(|kids| kids.iter().find_map(first_leaf))
    }
    let anchor = first_leaf(&tree).expect("anchor");
    let req_id = Uuid::new_v4().to_string();
    let msg = DesktopDockTileMessage {
        anchor_id: Some(anchor),
        desktop_id: desktop.id.clone(),
        edge: "right".into(),
        request_id: req_id.clone(),
        tile_id: tile_id.into(),
        tile_kind: "module".into(),
        tile_params: Some(params.into()),
        ..DesktopDockTileMessage::new()
    };
    let reply: ProfileActionResultMessage = app.request(
        &msg,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == req_id,
    );
    assert!(reply.success, "dock {tile_id}: {:?}", reply.error);
}

#[test]
fn open_and_module_open_subject_write_tagged_subjects_and_route_home_and_outpost_commands() {
    let mut home = World::with_fake_terminals();
    let outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let home_id = app
        .initial
        .home_machine_id
        .clone()
        .expect("home_machine_id");
    assert!(!home_id.is_empty() && home_id != paired.id);
    app.set(MODULES, "true");

    let home_shop = home.write_folder("shop", &[("cities.csv", "city\nLund\n"), ("a.mp4", "a")]);
    let home_sub = home_shop.join("sub");
    fs::create_dir_all(&home_sub).unwrap();

    let outpost_shop = outpost.path("shop");
    let outpost_dir = outpost_shop.join("dir");
    fs::create_dir_all(&outpost_dir).unwrap();
    fs::write(outpost_shop.join("remote.csv"), "city\nOslo\n").unwrap();
    fs::write(outpost_shop.join("remote.mp4"), "b").unwrap();

    home.install_module(
        "browse",
        &[("module.toml", BROWSER_MANIFEST), ("worker", WORKER)],
    );

    let home_session = home.spawn(&app, CLAUDE, &home_shop, |_| {});
    let cli = home.client();

    let _: OpenResult = cli.run_in(
        &home_session,
        "open",
        json!({"path": home_shop.join("cities.csv")}),
    );
    let app = home.app();
    let listed: Value = cli.run_in(&home_session, "tile ls", json!({}));
    let tiles = listed["tiles"].as_array().unwrap();
    let csv_tile = tiles
        .iter()
        .find(|t| t["title"] == "browse/csv cities.csv")
        .expect("browse/csv tile titled by tagged file");
    let csv_tile_id = csv_tile["tile"].as_str().unwrap().to_owned();
    assert_eq!(
        tile_params_by_id(&app, &csv_tile_id),
        json!({
            "module": "browse",
            "screen": "csv",
            "subject": {
                "attn": "file",
                "machine": home_id,
                "path": home_shop.join("cities.csv"),
            }
        })
    );

    let opened_same: ModuleOpenResult = cli.run_in(
        &home_session,
        "module open",
        json!({"module": "browse", "screen": "csv", "subject": "cities.csv"}),
    );
    assert!(
        !opened_same.added,
        "module open --subject deduplicates against attn open on the same home file"
    );
    assert_eq!(opened_same.tile_id, csv_tile_id);

    let bare_opens = cli.refusal("module open", json!({"module": "browse", "screen": "csv"}));
    assert!(
        bare_opens.message.contains("needs a file") && bare_opens.message.contains("{subject}"),
        "{bare_opens:?}"
    );

    let no_subject = cli.refusal(
        "module open",
        json!({"module": "browse", "screen": "plain", "subject": "sub"}),
    );
    assert_eq!(no_subject.message, "browse/plain takes no subject.");

    let bare_folder: ModuleOpenResult = cli.run_in(
        &home_session,
        "module open",
        json!({"module": "browse", "screen": "folder"}),
    );
    assert!(bare_folder.added);
    assert_eq!(
        tile_params_by_id(&home.app(), &bare_folder.tile_id),
        json!({"module": "browse", "screen": "folder"})
    );

    let home_folder: ModuleOpenResult = cli.run_in(
        &home_session,
        "module open",
        json!({"module": "browse", "screen": "folder", "subject": "sub"}),
    );
    assert!(home_folder.added);
    assert_eq!(
        tile_params_by_id(&home.app(), &home_folder.tile_id),
        json!({
            "module": "browse",
            "screen": "folder",
            "subject": {"attn": "folder", "machine": home_id, "path": home_sub}
        })
    );

    let remote_folder: ModuleOpenResult = cli.run_in(
        &home_session,
        "module open",
        json!({
            "module": "browse",
            "screen": "folder",
            "subject": format!("studio:{}", outpost_dir.display()),
        }),
    );
    assert!(remote_folder.added);
    assert_eq!(
        tile_params_by_id(&home.app(), &remote_folder.tile_id),
        json!({
            "module": "browse",
            "screen": "folder",
            "subject": {"attn": "folder", "machine": paired.id, "path": outpost_dir}
        })
    );

    let file_for_folder = cli.refusal_as(
        &home_session,
        "module open",
        json!({"module": "browse", "screen": "folder", "subject": "cities.csv"}),
    );
    assert!(
        file_for_folder.message.contains("is not a folder"),
        "{file_for_folder:?}"
    );

    let folder_for_file = cli.refusal_as(
        &home_session,
        "module open",
        json!({"module": "browse", "screen": "csv", "subject": "sub"}),
    );
    assert!(
        folder_for_file.message.contains("is not a regular file"),
        "{folder_for_file:?}"
    );

    let missing_folder = cli.refusal_as(
        &home_session,
        "module open",
        json!({"module": "browse", "screen": "folder", "subject": "studio:/no/such/folder"}),
    );
    assert!(
        missing_folder
            .message
            .contains("there is no folder at /no/such/folder on studio"),
        "{missing_folder:?}"
    );

    let app = home.app();
    let desktop = desktop_of(&app);
    let untagged_params = json!({
        "module": "browse",
        "screen": "plain",
        "subject": {"path": "/api", "machine": paired.id}
    })
    .to_string();
    dock_tile(&app, &desktop, "tile-untagged", &untagged_params);

    let listed: Value = cli.run_in(&home_session, "tile ls", json!({}));
    let tiles = listed["tiles"].as_array().unwrap();
    let untagged_listing = tiles
        .iter()
        .find(|t| t["tile"] == "tile-untagged")
        .expect("untagged tile listed");
    assert_eq!(
        untagged_listing["title"], "browse/plain",
        "untagged path/machine is not guessed as a file title"
    );

    let ran_module: ModuleCommandRunResult =
        cli.run("module run", json!({"module": "browse", "command": "ping"}));
    assert_eq!(ran_module.outcome, "ok");
    assert_eq!(ran_module.result, Some(json!({"where": "home"})));

    let home_tile_call: Value = cli.run_in(
        &home_session,
        "tile call",
        json!({"tile": csv_tile_id, "method": "ping"}),
    );
    assert_eq!(
        home_tile_call,
        json!({"where": "home"}),
        "a home file carrying home_machine_id runs at the home via tile call"
    );

    let profile_id = app.initial.selected_profile_id.clone().unwrap();
    let req_id = Uuid::new_v4().to_string();
    let app_run: RunModuleCommandResultEvent = app.request(
        &RunModuleCommandMessage {
            command: "ping".into(),
            module: "browse".into(),
            profile_id: profile_id.clone(),
            request_id: Some(req_id.clone()),
            run_id: Uuid::new_v4().to_string(),
            tile: Some(ModuleRunTile {
                desktop_id: desktop.id.clone(),
                tile_id: csv_tile_id.clone(),
                ..ModuleRunTile::default()
            }),
            ..RunModuleCommandMessage::new()
        },
        "run_module_command_result",
        |r: &RunModuleCommandResultEvent| r.request_id.as_deref() == Some(req_id.as_str()),
    );
    assert_eq!(
        app_run.result.as_ref().and_then(|r| r.result.as_ref()),
        Some(&json!({"where": "home"})),
        "a home file carrying home_machine_id runs at the home via app attn.run"
    );

    let remote_tile_call: Value = cli.run_in(
        &home_session,
        "tile call",
        json!({"tile": remote_folder.tile_id, "method": "ping"}),
    );
    assert_eq!(
        remote_tile_call,
        json!({"where": "outpost"}),
        "an outpost folder tile routes commands to that outpost"
    );

    let untagged_tile_call: Value = cli.run_in(
        &home_session,
        "tile call",
        json!({"tile": "tile-untagged", "method": "ping"}),
    );
    assert_eq!(
        untagged_tile_call,
        json!({"where": "home"}),
        "an untagged {{path, machine}} subject never routes to an outpost"
    );
}
