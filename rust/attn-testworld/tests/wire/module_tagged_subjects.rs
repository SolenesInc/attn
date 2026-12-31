#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::collections::BTreeMap;
use std::fs;

use attn_protocol::{
    Desktop, DesktopDockTileMessage, ModuleCommandRunResult, ModuleOpenResult, ModuleRunTile,
    OpenResult, ProfileActionResultMessage, RunModuleCommandMessage, RunModuleCommandResultEvent,
    SettingsUpdatedMessage,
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
run  = ["python3", "worker.py"]
when = "always"

[command.ping]
program   = "worker"
read_only = true
result    = { where = "string", "tile_json?" = "string" }
"#;

const WORKER: &str = r#"import json, os, sys
tag = "outpost" if "/.outpost/" in os.getcwd() else "home"
for raw in sys.stdin:
    line = json.loads(raw)
    if "run" not in line:
        continue
    result = {"where": tag}
    if "tile" in line:
        result["tile_json"] = json.dumps(line["tile"], sort_keys=True)
    print(json.dumps({"run": line["run"], "outcome": "ok", "result": result}), flush=True)
"#;

const TABLES_MANIFEST: &str = r#"name  = "tables"
title = "Tables"

[screen.grid]
surface = "shown"
place   = "tile"
opens   = ["csv"]

[screen.chart]
surface = "shown"
place   = "tile"
opens   = ["csv"]

[data.shown]
"#;

fn desktop_of(app: &App) -> Desktop {
    app.initial
        .desktops
        .as_ref()
        .expect("desktops")
        .iter()
        .find(|d| d.kind != attn_protocol::DesktopKind::Home)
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

fn tile_nodes(app: &App) -> BTreeMap<String, (String, Value)> {
    let desktop = desktop_of(app);
    let tree: Value = serde_json::from_str(&desktop.tree_json).unwrap();
    fn walk(node: &Value, out: &mut BTreeMap<String, (String, Value)>) {
        if let Some(id) = node.get("tile_id").and_then(Value::as_str) {
            let kind = node
                .get("tile_kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let params = node
                .get("tile_params")
                .and_then(Value::as_str)
                .and_then(|raw| serde_json::from_str(raw).ok())
                .unwrap_or(Value::Null);
            out.insert(id.to_owned(), (kind, params));
        }
        if let Some(kids) = node.get("children").and_then(Value::as_array) {
            for kid in kids {
                walk(kid, out);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(&tree, &mut out);
    out
}

fn open_file_tile(
    home: &mut World,
    cli: &attn_testworld::Client,
    session: &str,
    path: &std::path::Path,
) -> Option<(String, String, Value)> {
    let before = tile_nodes(&home.app());
    let _: OpenResult = cli.run_in(session, "open", json!({"path": path}));
    let after = tile_nodes(&home.app());
    after
        .into_iter()
        .find(|(id, _)| !before.contains_key(id))
        .map(|(id, (kind, params))| (id, kind, params))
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
        edge: attn_protocol::LayoutDockEdge::Right,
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

fn outpost_notebook_copy(outpost: &World) -> std::path::PathBuf {
    fs::read_dir(outpost.data())
        .unwrap()
        .find_map(|entry| {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            name.starts_with("notebook-notebook-").then(|| entry.path())
        })
        .expect("paired outpost notebook copy")
}

#[test]
fn open_and_module_open_subject_write_tagged_subjects_and_route_home_and_outpost_commands() {
    let mut home = World::with_fake_terminals();
    let home_notebook = home.data().join("notebook");
    fs::create_dir_all(&home_notebook).unwrap();
    fs::write(home_notebook.join("synced.csv"), "city\nBergen\n").unwrap();
    let outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let outpost_notebook = outpost_notebook_copy(&outpost);
    let outpost_synced_csv = outpost_notebook.join("synced.csv");
    assert!(
        outpost_synced_csv.is_file(),
        "outpost synced notebook file must exist after pairing: {}",
        outpost_synced_csv.display()
    );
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
        &[("module.toml", BROWSER_MANIFEST), ("worker.py", WORKER)],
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

    let home_tilde: ModuleOpenResult = cli.run_in(
        &home_session,
        "module open",
        json!({"module": "browse", "screen": "folder", "subject": "~"}),
    );
    assert!(home_tilde.added);
    assert_eq!(
        tile_params_by_id(&home.app(), &home_tilde.tile_id),
        json!({
            "module": "browse",
            "screen": "folder",
            "subject": {"attn": "folder", "machine": home_id, "path": home.home()}
        })
    );

    let outpost_tilde: ModuleOpenResult = cli.run_in(
        &home_session,
        "module open",
        json!({"module": "browse", "screen": "folder", "subject": "studio:~"}),
    );
    assert!(outpost_tilde.added);
    assert_eq!(
        tile_params_by_id(&home.app(), &outpost_tilde.tile_id),
        json!({
            "module": "browse",
            "screen": "folder",
            "subject": {"attn": "folder", "machine": paired.id, "path": outpost.home()}
        })
    );

    let remote_notebook_csv: ModuleOpenResult = cli.run_in(
        &home_session,
        "module open",
        json!({
            "module": "browse",
            "screen": "csv",
            "subject": format!("studio:{}", outpost_synced_csv.display()),
        }),
    );
    assert!(remote_notebook_csv.added);
    assert_eq!(
        tile_params_by_id(&home.app(), &remote_notebook_csv.tile_id),
        json!({
            "module": "browse",
            "screen": "csv",
            "subject": {"attn": "file", "machine": paired.id, "path": outpost_synced_csv}
        }),
        "outpost synced notebook file stays on the outpost instead of remapping to home"
    );

    let outpost_data_file = outpost.data().join("enrollment.json");
    assert!(outpost_data_file.is_file());
    let data_dir_refused = cli.refusal_as(
        &home_session,
        "module open",
        json!({
            "module": "browse",
            "screen": "csv",
            "subject": format!("studio:{}", outpost_data_file.display()),
        }),
    );
    assert!(
        data_dir_refused.message.contains("attn's own data folder"),
        "{data_dir_refused:?}"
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
    assert_eq!(ran_module.outcome, attn_protocol::ModuleCommandOutcome::Ok);
    assert_eq!(ran_module.result, Some(json!({"where": "home"})));

    let home_tile_call: Value = cli.run_in(
        &home_session,
        "tile call",
        json!({"tile": csv_tile_id, "method": "ping"}),
    );
    assert_eq!(
        home_tile_call["where"], "home",
        "a home file carrying home_machine_id runs at the home via tile call"
    );
    let heard_tile: Value =
        serde_json::from_str(home_tile_call["tile_json"].as_str().expect("tile_json")).unwrap();
    assert_eq!(
        heard_tile,
        json!({
            "id": format!("{}/{csv_tile_id}", desktop.id),
            "subject": {
                "attn": "file",
                "machine": home_id,
                "path": home_shop.join("cities.csv"),
            }
        }),
        "the program hears tile = {{id, subject}} with the tagged subject"
    );

    let profile_id = app.initial.selected_profile_id.clone().unwrap();
    let req_id = Uuid::new_v4().to_string();
    let app_run: RunModuleCommandResultEvent = app.request(
        &RunModuleCommandMessage {
            command: "ping".into(),
            module: "browse".into(),
            profile_id: attn_protocol::ProfileRef::new(profile_id.as_str()),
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
    let app_result = app_run
        .result
        .as_ref()
        .and_then(|r| r.result.as_ref())
        .unwrap();
    assert_eq!(
        app_result["where"], "home",
        "a home file carrying home_machine_id runs at the home via app attn.run"
    );
    assert_eq!(
        serde_json::from_str::<Value>(app_result["tile_json"].as_str().unwrap()).unwrap(),
        heard_tile,
        "app attn.run also passes tile = {{id, subject}} with the tagged subject"
    );

    let offline_params = json!({
        "module": "browse",
        "screen": "csv",
        "subject": {"attn": "file", "machine": "box", "path": "/srv/cities.csv"}
    })
    .to_string();
    dock_tile(&app, &desktop, "tile-offline", &offline_params);
    let offline_req = Uuid::new_v4().to_string();
    let offline_run: RunModuleCommandResultEvent = app.request(
        &RunModuleCommandMessage {
            command: "ping".into(),
            module: "browse".into(),
            profile_id: attn_protocol::ProfileRef::new(profile_id.as_str()),
            request_id: Some(offline_req.clone()),
            run_id: Uuid::new_v4().to_string(),
            tile: Some(ModuleRunTile {
                desktop_id: desktop.id.clone(),
                tile_id: "tile-offline".into(),
                ..ModuleRunTile::default()
            }),
            ..RunModuleCommandMessage::new()
        },
        "run_module_command_result",
        |r: &RunModuleCommandResultEvent| r.request_id.as_deref() == Some(offline_req.as_str()),
    );
    assert!(
        offline_run.success,
        "a run from an offline outpost tile settles as a refused run: {:?}",
        offline_run.error
    );
    let offline_result = offline_run.result.expect("offline run result");
    assert_eq!(
        offline_result.outcome,
        attn_protocol::ModuleCommandOutcome::Refused
    );
    assert!(
        offline_result
            .reason
            .as_deref()
            .unwrap_or_default()
            .contains("box"),
        "refused run names the disconnected outpost: {:?}",
        offline_result.reason
    );

    let remote_tile_call: Value = cli.run_in(
        &home_session,
        "tile call",
        json!({"tile": remote_folder.tile_id, "method": "ping"}),
    );
    assert_eq!(
        remote_tile_call["where"], "outpost",
        "an outpost folder tile routes commands to that outpost"
    );

    let untagged_tile_call: Value = cli.run_in(
        &home_session,
        "tile call",
        json!({"tile": "tile-untagged", "method": "ping"}),
    );
    assert_eq!(
        untagged_tile_call["where"], "home",
        "an untagged {{path, machine}} subject never routes to an outpost"
    );
}

#[test]
fn modules_open_the_file_types_their_screens_declare() {
    let mut home = World::with_fake_terminals();
    let app = home.app();
    let home_id = app
        .initial
        .home_machine_id
        .clone()
        .expect("home_machine_id");
    app.set(MODULES, "true");

    let shop = home.write_folder("shop", &[("cities.csv", "city,people\n")]);
    let cities = shop.join("cities.csv");
    let session = home.spawn(&app, CLAUDE, &shop, |_| {});
    let cli = home.client();

    home.install_module("tables", &[("module.toml", TABLES_MANIFEST)]);
    app.await_event::<SettingsUpdatedMessage>("settings_updated", |m| {
        m.settings
            .as_ref()
            .and_then(|s| s.get("file_openers.effective"))
            .is_some_and(|effective| {
                effective.starts_with(
                    r#"{"csv":{"opener":"tables/chart","default":"tables/chart","options":["tables/chart","tables/grid","notebook"]}"#,
                )
            })
    });

    let screen = |name: &str| {
        json!({
            "module": "tables",
            "screen": name,
            "subject": {
                "attn": "file",
                "machine": home_id,
                "path": cities,
            }
        })
    };

    let (_, kind, params) =
        open_file_tile(&mut home, &cli, &session, &cities).expect("default opens tables/chart");
    assert_eq!(kind, "module");
    assert_eq!(params, screen("chart"));
    assert!(
        open_file_tile(&mut home, &cli, &session, &cities).is_none(),
        "opening the same file again reuses its tile"
    );

    app.set("file_openers", r#"{"csv":"tables/grid"}"#);
    let (_, kind, params) =
        open_file_tile(&mut home, &cli, &session, &cities).expect("chosen opens tables/grid");
    assert_eq!(kind, "module");
    assert_eq!(params, screen("grid"));
    assert!(
        open_file_tile(&mut home, &cli, &session, &cities).is_none(),
        "opening again on chosen screen reuses its tile"
    );

    app.set("file_openers", "");
    assert!(
        open_file_tile(&mut home, &cli, &session, &cities).is_none(),
        "back on the default, open reuses the existing chart tile"
    );

    app.set("file_openers", r#"{"csv":"gone/screen"}"#);
    assert!(
        open_file_tile(&mut home, &cli, &session, &cities).is_none(),
        "with the chosen screen gone, open falls back to the existing default chart tile"
    );

    let bad_ext = home.write_folder(
        "tables-bad-ext",
        &[(
            "module.toml",
            &TABLES_MANIFEST.replace(r#"["csv"]"#, r#"[".CSV"]"#),
        )],
    );
    let refused = cli.refusal("module install", json!({"source": bad_ext}));
    assert_eq!(refused.code, "bad_manifest");
    assert!(
        refused.message.contains("screen.grid: opens"),
        "{refused:?}"
    );

    let bad_place = home.write_folder(
        "tables-bad-place",
        &[(
            "module.toml",
            &TABLES_MANIFEST.replacen(r#""tile""#, r#""chat""#, 1),
        )],
    );
    let refused = cli.refusal("module install", json!({"source": bad_place}));
    assert_eq!(refused.code, "bad_manifest");
    assert!(
        refused
            .message
            .contains("opens is only for a tile or sidebar screen"),
        "{refused:?}"
    );
}
