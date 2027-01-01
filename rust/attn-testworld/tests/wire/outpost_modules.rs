#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::Path;

use attn_protocol::{
    DesktopDockTileMessage, ModuleNewResult, ProfileActionResultMessage, SeedPlantResult,
};
use attn_test_programs::write_program;
use attn_testworld::{App, CLAUDE, PairedOutpost, World};
use serde_json::{Value, json};

use super::mcp::{mcp_endpoint, mcp_script_response};

const TABLES_MANIFEST: &str = r#"name  = "tables"
title = "Tables"

[screen.grid]
surface = "shown"
place   = "tile"
opens   = ["csv"]

[data.shown]
"#;

const COUNTING_MANIFEST: &str = r#"name  = "mail"
title = "Mail"

[program.adapter]
run  = ["./adapter"]
when = "always"

[command.unread]
program = "adapter"
read_only = true
result  = { count = "integer" }

[command.send]
program = "adapter"
result  = { count = "integer" }

[screen.inbox]
surface = "inbox"
place = "tile"

[data.inbox]
"#;

const COUNTING_ADAPTER: &str = r#"#!/bin/sh
n=0
while IFS= read -r line; do
  n=$((n+1))
  id=$(printf '%s\n' "$line" | sed 's/.*"run":"\([^"]*\)".*/\1/')
  printf '{"run":"%s","outcome":"ok","result":{"count":%d}}\n' "$id" "$n"
done
"#;

fn run(world: &World, args: &[&str]) -> String {
    let ran = world.attn(args, "");
    assert!(ran.accepted, "attn {args:?}: {}", ran.stderr);
    ran.stdout
}

fn dock(app: &App, desktop: &str, tile: &str, kind: &str, params: &str) {
    let dock = DesktopDockTileMessage {
        desktop_id: desktop.into(),
        edge: attn_protocol::LayoutDockEdge::Right,
        request_id: format!("dock-{tile}"),
        tile_id: tile.into(),
        tile_kind: kind.into(),
        tile_params: Some(params.into()),
        ..DesktopDockTileMessage::new()
    };
    let docked: ProfileActionResultMessage = app.request(
        &dock,
        "profile_action_result",
        |r: &ProfileActionResultMessage| r.request_id == dock.request_id,
    );
    assert!(docked.success, "docking {tile}: {:?}", docked.error);
}

fn spawn_on(home: &World, app: &App, paired: &PairedOutpost, cwd: &Path) -> (String, String) {
    let spawned = home.try_spawn(app, CLAUDE, cwd, |spawn| {
        spawn.host = Some(paired.id.clone());
    });
    assert!(spawned.success, "spawn claude: {:?}", spawned.error);
    (
        spawned.id.into_inner(),
        spawned.desktop_id.expect("the spawn's desktop"),
    )
}

#[test]
fn a_module_screen_shows_an_outposts_file_from_there() {
    let mut home = World::new(&[]);
    let outpost = World::new(&[CLAUDE]);
    let app = home.trusted_app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    home.install_module("tables", &[("module.toml", TABLES_MANIFEST)]);

    let shop = outpost.path("shop");
    let (session, desktop) = spawn_on(&home, &app, &paired, &shop);
    let terminal = app.terminal(&session);
    outpost.launched_in(terminal.as_str());
    let cities = shop.join("cities.csv");
    fs::write(&cities, "name\nOslo\n").unwrap();
    let attn_open = |name: &str| {
        let ran = outpost.attn_in_terminal(&shop, terminal.as_str(), &["open", name]);
        assert!(ran.accepted, "attn open {name}: {}", ran.stderr);
    };

    let open = json!({
        "cmd": "file_open",
        "request_id": "by-link",
        "address": {"path": {"path": cities, "host": paired.id}},
    });
    let opened: Value = app.request(&open, "file_open_result", |r: &Value| {
        r["request_id"] == "by-link"
    });
    let place = &opened["file"]["place"];
    assert!(opened["success"] == true && place.is_object(), "{opened}");
    let subject = json!({"attn": "file", "path": place["path"], "machine": place["host"]});
    let params = json!({"module": "tables", "screen": "grid", "subject": subject});
    dock(
        &app,
        &desktop,
        "tile-by-link",
        "module",
        &params.to_string(),
    );

    let require_subjects = |home: &mut World, when: &str, want: &[&Path]| {
        let shown = home.app();
        let mut desktops = shown.initial.desktops.iter().flatten();
        let here = desktops.find(|d| d.id == desktop).expect("the desktop");
        let mut subjects = Vec::new();
        subjects_of_tables(
            &serde_json::from_str(&here.tree_json).unwrap(),
            &mut subjects,
        );
        subjects.sort_by_key(|subject| subject["path"].as_str().unwrap_or_default().to_owned());
        let want: Vec<_> = want
            .iter()
            .map(|path| json!({"attn": "file", "path": path, "machine": paired.id}))
            .collect();
        assert_eq!(subjects, want, "{when}");
    };

    require_subjects(&mut home, "by link", &[&cities]);
    attn_open("cities.csv");
    require_subjects(&mut home, "by attn open of the link's file", &[&cities]);
    let villages = shop.join("villages.csv");
    fs::write(&villages, "name\nReine\n").unwrap();
    attn_open("villages.csv");
    require_subjects(
        &mut home,
        "after attn open of another file",
        &[&cities, &villages],
    );
    for name in ["cities.csv", "villages.csv"] {
        assert_eq!(files_named(&home.data(), name), 0, "{name} was copied home");
    }
}

fn subjects_of_tables(node: &Value, into: &mut Vec<Value>) {
    if node["tile_kind"] == "module" {
        let params = node["tile_params"].as_str().unwrap_or_default();
        let tile: Value = serde_json::from_str(params).unwrap();
        if tile["module"] == "tables" {
            into.push(tile["subject"].clone());
        }
    }
    for child in node["children"].as_array().into_iter().flatten() {
        subjects_of_tables(child, into);
    }
}

fn files_named(folder: &Path, name: &str) -> usize {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .map(|entry| {
            let here = usize::from(entry.file_name() == name);
            let below = entry.file_type().is_ok_and(|kind| kind.is_dir());
            here + if below {
                files_named(&entry.path(), name)
            } else {
                0
            }
        })
        .sum()
}

#[test]
fn an_agent_on_an_outpost_calls_the_homes_tiles_by_the_effect_the_home_decides() {
    let mut home = World::new(&[]);
    let outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let planted: SeedPlantResult = home
        .client()
        .run("seed plant", json!({"title": "Work done on the outpost"}));

    let folder = home.path("mail");
    let made = run(
        &home,
        &[
            "module",
            "new",
            "mail",
            "--to",
            folder.to_str().unwrap(),
            "--json",
        ],
    );
    let made: ModuleNewResult = serde_json::from_str(&made).unwrap();
    let folder = Path::new(&made.folder);
    fs::remove_file(folder.join("mail.luau")).unwrap();
    write_program(folder.join("module.toml"), COUNTING_MANIFEST, 0o755);
    write_program(folder.join("adapter"), COUNTING_ADAPTER, 0o755);
    run(&home, &["module", "install", &made.folder]);
    run(&home, &["module", "start", "mail"]);

    let (session, desktop) = spawn_on(&home, &app, &paired, &outpost.path("shop"));
    let claude = outpost.launched_in(app.terminal(&session).as_str());
    let mail = r#"{"module":"mail","screen":"inbox"}"#;
    dock(&app, &desktop, "tile-mail", "module", mail);
    dock(&app, &desktop, "tile-seed", "seed", &planted.id);

    let (addr, auth) = mcp_endpoint(&claude);
    for (name, tool, script, want) in [
        (
            "the home's tiles",
            "attn_record",
            r#"return tile_ls().tiles.map(t => t.tile).filter(t => t.startsWith("tile-") && !t.startsWith("tile-module-")).sort().join()"#,
            "tile-mail,tile-seed",
        ),
        (
            "a module's read",
            "attn_record",
            r#"return "count " + tile_call({tile: "tile-mail", method: "unread"}).count"#,
            "count 1",
        ),
        (
            "a module's act through attn_record",
            "attn_record",
            r#"return "count " + tile_call({tile: "tile-mail", method: "send"}).count"#,
            "attn_do",
        ),
        (
            "a module's act through attn_do",
            "attn_do",
            r#"return "count " + tile_call({tile: "tile-mail", method: "send"}).count"#,
            "count 2",
        ),
        (
            "a built-in read",
            "attn_record",
            r#"return tile_call({tile: "tile-seed", method: "show"}).seed.title"#,
            "Work done on the outpost",
        ),
        (
            "a built-in act through attn_record",
            "attn_record",
            r#"return tile_call({tile: "tile-seed", method: "park", args: {reason: "Later"}})"#,
            "attn_do",
        ),
        (
            "a tile the profile lacks",
            "attn_record",
            r#"return tile_show({tile: "tile-nowhere"})"#,
            "not_found",
        ),
    ] {
        let reply = mcp_script_response(&addr, &auth, tool, script).to_string();
        assert!(
            reply.contains(want),
            "{name}: {tool} on the outpost answered {reply}, want {want}"
        );
    }
}
