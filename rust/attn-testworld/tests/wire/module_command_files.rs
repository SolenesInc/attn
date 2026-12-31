#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::PathBuf;

use attn_protocol::{
    Desktop, DesktopDockTileMessage, ModuleCommandRunResult, ModuleOpenResult, OpenResult,
    ProfileActionResultMessage, RunModuleCommandMessage, RunModuleCommandResultEvent,
};
use attn_testworld::{App, CLAUDE, World};
use serde_json::{Value, json};
use uuid::Uuid;

const MODULES: &str = "modules_enabled";

const TAKES_MANIFEST: &str = r#"name  = "takes"
title = "Takes"

[screen.viewer]
surface = "shown"
place   = "tile"
subject = "file"

[screen.pair]
surface = "shown"
place   = "tile"
subject = { left = "file", right = "file" }

[data.shown]

[data.kept]
saved = true

[program.worker]
run  = ["python3", "worker.py"]
when = "on-call"

[command.inspect]
program   = "worker"
read_only = true
args      = { clip = "file", "dir?" = "folder", "clips?" = ["file"], "nested?" = { "item?" = "file" } }
result    = { where = "string", clip = "file", "dir?" = "folder", "other?" = "file" }

[command.compare]
program   = "worker"
read_only = true
args      = { left = "file", right = "file" }
result    = { where = "string" }

[command.show]
program   = "worker"
read_only = true
where     = "home"
args      = { left = "file", right = "file" }
result    = { where = "string", left = "file", right = "file" }

[command.by-subject]
program   = "worker"
read_only = true
where     = "subject"
args      = { clip = "file" }
result    = { where = "string" }

[command.by-folder]
program   = "worker"
read_only = true
where     = "args.folder"
args      = { "folder?" = "folder", "clip?" = "file" }
result    = { where = "string" }

[command.act-on]
program = "worker"
args    = { clip = "file" }
result  = { where = "string", clip = "file" }

[event.picked]
value = { clip = "file" }
"#;

const TAKES_WORKER: &str = r#"import json, os, sys

marker = os.environ.get("ATTN_MODULE_FILES")
if marker:
    with open(os.path.join(marker, "started"), "a") as f:
        f.write("started\n")

tag = "outpost" if "/.outpost/" in os.getcwd() else "home"

def say(obj):
    print(json.dumps(obj), flush=True)

for raw in sys.stdin:
    line = json.loads(raw)
    if "run" not in line:
        continue
    run = line["run"]
    cmd = line["command"]
    args = line.get("args") or {}
    tile = line.get("tile")
    if cmd == "inspect":
        clip_path = args["clip"]["path"]
        out = {"where": tag, "clip": clip_path}
        if "dir" in args:
            out["dir"] = args["dir"]["path"]
        if args.get("nested") and args["nested"].get("item"):
            out["other"] = args["nested"]["item"]
        say({"put": ["kept", "last"], "value": {"local": {"attn": "file", "path": clip_path}, "passed": args.get("nested", {}).get("item")}})
        if tile:
            say({"event": "picked", "value": {"clip": clip_path}, "tile": tile["id"]})
        say({"run": run, "outcome": "ok", "result": out})
    elif cmd == "compare":
        say({"run": run, "outcome": "ok", "result": {"where": tag}})
    elif cmd == "show":
        say({"run": run, "outcome": "ok", "result": {"where": tag, "left": args["left"], "right": args["right"]}})
    elif cmd in ("by-subject", "by-folder"):
        say({"run": run, "outcome": "ok", "result": {"where": tag}})
    elif cmd == "act-on":
        say({"run": run, "outcome": "ok", "result": {"where": tag, "clip": args["clip"]["path"]}})
    else:
        say({"run": run, "outcome": "refused", "reason": f"unknown {cmd}"})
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

fn cached_files(world: &World) -> Vec<PathBuf> {
    let dir = world.data().join("file-cache").join("files");
    if !dir.exists() {
        return Vec::new();
    }
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .collect()
}

fn examples_dir() -> PathBuf {
    for start in [
        std::env::current_dir().ok(),
        Some(PathBuf::from(
            std::env::var_os("CARGO_MANIFEST_DIR")
                .unwrap_or_else(|| env!("CARGO_MANIFEST_DIR").into()),
        )),
    ]
    .into_iter()
    .flatten()
    {
        for ancestor in start.ancestors() {
            let candidate = ancestor.join("examples").join("modules");
            if candidate.is_dir() {
                return candidate.canonicalize().expect("examples/modules");
            }
        }
    }
    panic!("examples/modules not found above current_dir or CARGO_MANIFEST_DIR");
}

fn outpost_notebook_copy(outpost: &World) -> PathBuf {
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
fn commands_resolve_files_and_folders_enforce_where_and_stamp_program_outputs() {
    let mut home = World::with_fake_terminals();
    let home_notebook = home.data().join("notebook");
    fs::create_dir_all(&home_notebook).unwrap();
    fs::write(home_notebook.join("synced.mp4"), "synced-bytes").unwrap();
    let outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let outpost_notebook = outpost_notebook_copy(&outpost);
    let outpost_synced_clip = outpost_notebook.join("synced.mp4");
    assert!(
        outpost_synced_clip.is_file(),
        "outpost synced notebook file must exist after pairing: {}",
        outpost_synced_clip.display()
    );
    let home_id = app
        .initial
        .home_machine_id
        .clone()
        .expect("home_machine_id");
    let profile_id = app.initial.selected_profile_id.clone().unwrap();
    app.set(MODULES, "true");

    let home_shop = home.write_folder("shop", &[("home.mp4", "home-bytes"), ("b.mp4", "b")]);
    let home_sub = home_shop.join("sub");
    fs::create_dir_all(&home_sub).unwrap();
    let home_clip = home_shop.join("home.mp4");
    let home_clip_b = home_shop.join("b.mp4");

    let outpost_shop = outpost.path("shop");
    let outpost_sub = outpost_shop.join("dir");
    fs::create_dir_all(&outpost_sub).unwrap();
    let outpost_clip = outpost_shop.join("remote.mp4");
    fs::write(&outpost_clip, "remote-bytes").unwrap();

    home.install_module(
        "takes",
        &[("module.toml", TAKES_MANIFEST), ("worker.py", TAKES_WORKER)],
    );

    let session = home.spawn(&app, CLAUDE, &home_shop, |_| {});
    let cli = home.client();
    let started_marker = home
        .data()
        .join("modules")
        .join(profile_id.as_str())
        .join("takes")
        .join("files")
        .join("started");

    let missing = cli.refusal_as(
        &session,
        "module run",
        json!({"module": "takes", "command": "inspect", "args": r#"{"clip":"no-such.mp4"}"#}),
    );
    assert!(
        missing.message.contains("args.clip:") && missing.message.contains("there is no file at"),
        "{missing:?}"
    );
    assert!(
        !started_marker.exists(),
        "on-call program must not start on missing path"
    );

    let folder_in_file = cli.refusal_as(
        &session,
        "module run",
        json!({"module": "takes", "command": "inspect", "args": r#"{"clip":"sub"}"#}),
    );
    assert!(
        folder_in_file.message.contains("args.clip:")
            && folder_in_file.message.contains("is not a regular file"),
        "{folder_in_file:?}"
    );

    let file_in_folder = cli.refusal_as(
        &session,
        "module run",
        json!({"module": "takes", "command": "inspect", "args": r#"{"clip":"home.mp4","dir":"home.mp4"}"#}),
    );
    assert!(
        file_in_folder.message.contains("args.dir:")
            && file_in_folder.message.contains("is not a folder"),
        "{file_in_folder:?}"
    );

    let bad_list = cli.refusal_as(
        &session,
        "module run",
        json!({"module": "takes", "command": "inspect", "args": r#"{"clip":"home.mp4","clips":"home.mp4"}"#}),
    );
    assert!(
        bad_list
            .message
            .contains("args.clips must be a list, not a string"),
        "{bad_list:?}"
    );
    assert!(
        !started_marker.exists(),
        "on-call program must not start before args check passes"
    );

    let home_ran: ModuleCommandRunResult = cli.run_in(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "inspect",
            "args": json!({
                "clip": "home.mp4",
                "dir": "sub",
                "clips": ["home.mp4", "b.mp4"],
                "nested": {"item": "b.mp4"},
            }).to_string(),
        }),
    );
    assert_eq!(home_ran.outcome, attn_protocol::ModuleCommandOutcome::Ok);
    assert_eq!(
        home_ran.result,
        Some(json!({
            "where": "home",
            "clip": {"attn": "file", "machine": home_id, "path": home_clip},
            "dir": {"attn": "folder", "machine": home_id, "path": home_sub},
            "other": {"attn": "file", "machine": home_id, "path": home_clip_b},
        }))
    );

    let outpost_ran: ModuleCommandRunResult = cli.run_in(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "inspect",
            "args": json!({
                "clip": format!("studio:{}", outpost_clip.display()),
                "dir": format!("studio:{}", outpost_sub.display()),
            }).to_string(),
        }),
    );
    assert_eq!(outpost_ran.outcome, attn_protocol::ModuleCommandOutcome::Ok);
    assert_eq!(
        outpost_ran.result,
        Some(json!({
            "where": "outpost",
            "clip": {"attn": "file", "machine": paired.id, "path": outpost_clip},
            "dir": {"attn": "folder", "machine": paired.id, "path": outpost_sub},
        }))
    );
    assert!(
        cached_files(&home).is_empty(),
        "handing an outpost file to a command must not copy it to file-cache/files"
    );

    let kept: Value = cli.run_in(
        &session,
        "module data get",
        json!({"module": "takes", "path": ["kept", "last"]}),
    );
    assert_eq!(
        kept["value"]["local"],
        json!({"attn": "file", "machine": paired.id, "path": outpost_clip}),
        "outpost untyped put stamps outpost machine id"
    );

    let home_tilde_ran: ModuleCommandRunResult = cli.run_in(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "inspect",
            "args": json!({
                "clip": "home.mp4",
                "dir": "~",
            }).to_string(),
        }),
    );
    assert_eq!(
        home_tilde_ran.outcome,
        attn_protocol::ModuleCommandOutcome::Ok
    );
    assert_eq!(
        home_tilde_ran.result,
        Some(json!({
            "where": "home",
            "clip": {"attn": "file", "machine": home_id, "path": home_clip},
            "dir": {"attn": "folder", "machine": home_id, "path": home.home()},
        }))
    );

    let outpost_tilde_ran: ModuleCommandRunResult = cli.run_in(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "inspect",
            "args": json!({
                "clip": format!("studio:{}", outpost_clip.display()),
                "dir": "studio:~",
            }).to_string(),
        }),
    );
    assert_eq!(
        outpost_tilde_ran.outcome,
        attn_protocol::ModuleCommandOutcome::Ok
    );
    assert_eq!(
        outpost_tilde_ran.result,
        Some(json!({
            "where": "outpost",
            "clip": {"attn": "file", "machine": paired.id, "path": outpost_clip},
            "dir": {"attn": "folder", "machine": paired.id, "path": outpost.home()},
        }))
    );

    let outpost_notebook_ran: ModuleCommandRunResult = cli.run_in(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "inspect",
            "args": json!({
                "clip": format!("studio:{}", outpost_synced_clip.display()),
                "dir": format!("studio:{}", outpost_notebook.display()),
                "clips": [format!("studio:{}", outpost_clip.display())],
            }).to_string(),
        }),
    );
    assert_eq!(
        outpost_notebook_ran.outcome,
        attn_protocol::ModuleCommandOutcome::Ok
    );
    assert_eq!(
        outpost_notebook_ran.result,
        Some(json!({
            "where": "outpost",
            "clip": {"attn": "file", "machine": paired.id, "path": outpost_synced_clip},
            "dir": {"attn": "folder", "machine": paired.id, "path": outpost_notebook},
        })),
        "outpost synced notebook file stays on outpost alongside outpost folder and other files"
    );

    let missing_outpost_notebook = cli.refusal_as(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "inspect",
            "args": json!({
                "clip": format!("studio:{}", outpost_notebook.join("missing.mp4").display()),
            }).to_string(),
        }),
    );
    assert!(
        missing_outpost_notebook.message.contains("args.clip:")
            && missing_outpost_notebook.message.contains("on studio"),
        "{missing_outpost_notebook:?}"
    );

    let mixed_default = cli.refusal_as(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "compare",
            "args": json!({
                "left": "home.mp4",
                "right": format!("studio:{}", outpost_clip.display()),
            }).to_string(),
        }),
    );
    assert!(
        mixed_default.message.contains("args.left is on ")
            && mixed_default.message.contains(", and args.right is on studio. Command compare needs them on one machine. If compare only stores or shows them, its author can set where = \"home\" in module.toml."),
        "{mixed_default:?}"
    );

    let where_home: ModuleCommandRunResult = cli.run_in(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "show",
            "args": json!({
                "left": "home.mp4",
                "right": format!("studio:{}", outpost_clip.display()),
            }).to_string(),
        }),
    );
    assert_eq!(where_home.outcome, attn_protocol::ModuleCommandOutcome::Ok);
    assert_eq!(
        where_home.result,
        Some(json!({
            "where": "home",
            "left": {"attn": "file", "machine": home_id, "path": home_clip},
            "right": {"attn": "file", "machine": paired.id, "path": outpost_clip},
        })),
        "where = home runs at home and preserves passed-through outpost machine id"
    );

    let outpost_tile: ModuleOpenResult = cli.run_in(
        &session,
        "module open",
        json!({
            "module": "takes",
            "screen": "viewer",
            "subject": format!("studio:{}", outpost_clip.display()),
        }),
    );
    assert!(outpost_tile.added);

    let armings = home.clock_armings();
    let wait_cli = home.client();
    let wait_tile = outpost_tile.tile_id.clone();
    let wait_session = session.clone();
    let waiter = std::thread::spawn(move || {
        let got: Value = wait_cli.run_in(
            &wait_session,
            "tile wait",
            json!({"tile": wait_tile, "event": "picked", "timeout": 10}),
        );
        got
    });
    home.await_timer_since("tile-wait", armings);

    let tile_inspect: Value = cli.run_in(
        &session,
        "tile call",
        json!({
            "tile": outpost_tile.tile_id,
            "method": "inspect",
            "args": {"clip": format!("studio:{}", outpost_clip.display())},
        }),
    );
    assert_eq!(tile_inspect["where"], "outpost");
    let event_val = waiter.join().expect("tile wait joined");
    assert_eq!(
        event_val,
        json!({"clip": {"attn": "file", "machine": paired.id, "path": outpost_clip}}),
        "outpost event stamps outpost machine id"
    );

    let by_subject: Value = cli.run_in(
        &session,
        "tile call",
        json!({
            "tile": outpost_tile.tile_id,
            "method": "by-subject",
            "args": {"clip": "home.mp4"},
        }),
    );
    assert_eq!(
        by_subject,
        json!({"where": "outpost"}),
        "where = subject routes to tile subject machine even when arg is on home"
    );

    let by_folder_arg: Value = cli.run_in(
        &session,
        "tile call",
        json!({
            "tile": outpost_tile.tile_id,
            "method": "by-folder",
            "args": {"folder": "sub"},
        }),
    );
    assert_eq!(
        by_folder_arg,
        json!({"where": "home"}),
        "where = args.folder routes to args.folder even when tile subject is on outpost"
    );

    let by_folder_fallback: Value = cli.run_in(
        &session,
        "tile call",
        json!({
            "tile": outpost_tile.tile_id,
            "method": "by-folder",
            "args": {},
        }),
    );
    assert_eq!(
        by_folder_fallback,
        json!({"where": "outpost"}),
        "where = args.folder falls back to tile subject when folder arg is omitted"
    );

    let mixed_subject: ModuleOpenResult = cli.run_in(
        &session,
        "module open",
        json!({
            "module": "takes",
            "screen": "pair",
            "subject": json!({
                "left": "home.mp4",
                "right": format!("studio:{}", outpost_clip.display()),
            }).to_string(),
        }),
    );
    let refused_explicit = cli.refusal_as(
        &session,
        "tile call",
        json!({
            "tile": mixed_subject.tile_id,
            "method": "by-subject",
            "args": {"clip": "home.mp4"},
        }),
    );
    assert!(
        refused_explicit.message.contains("subject.left is on ")
            && refused_explicit.message.contains(", and subject.right is on studio. Command by-subject has where = \"subject\", which needs them on one machine."),
        "{refused_explicit:?}"
    );

    let app = home.app();
    let desktop = desktop_of(&app);
    let untagged_params = json!({
        "module": "takes",
        "screen": "viewer",
        "subject": {"path": "/srv/remote.mp4", "machine": paired.id}
    })
    .to_string();
    dock_tile(&app, &desktop, "tile-untagged-takes", &untagged_params);
    let untagged_call: Value = cli.run_in(
        &session,
        "tile call",
        json!({
            "tile": "tile-untagged-takes",
            "method": "by-subject",
            "args": {"clip": "home.mp4"},
        }),
    );
    assert_eq!(
        untagged_call,
        json!({"where": "home"}),
        "an untagged subject never routes"
    );

    let offline_req = Uuid::new_v4().to_string();
    let offline_run: RunModuleCommandResultEvent = app.request(
        &RunModuleCommandMessage {
            command: "compare".into(),
            module: "takes".into(),
            profile_id: attn_protocol::ProfileRef::new(profile_id.as_str()),
            request_id: Some(offline_req.clone()),
            run_id: Uuid::new_v4().to_string(),
            args: Some(
                [
                    (
                        "left".into(),
                        json!({"attn": "file", "machine": "box", "path": "/srv/a.mp4"}),
                    ),
                    (
                        "right".into(),
                        json!({"attn": "file", "machine": "box", "path": "/srv/b.mp4"}),
                    ),
                ]
                .into_iter()
                .collect(),
            ),
            ..RunModuleCommandMessage::new()
        },
        "run_module_command_result",
        |r: &RunModuleCommandResultEvent| r.request_id.as_deref() == Some(offline_req.as_str()),
    );
    assert!(offline_run.success);
    let offline_res = offline_run.result.unwrap();
    assert_eq!(
        offline_res.outcome,
        attn_protocol::ModuleCommandOutcome::Refused
    );
    assert!(
        offline_res
            .reason
            .as_deref()
            .unwrap_or_default()
            .contains("box is not connected"),
        "{offline_res:?}"
    );

    let run_id = Uuid::new_v4().to_string();
    let acted: ModuleCommandRunResult = cli.run_in(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "act-on",
            "run": run_id,
            "args": r#"{"clip":"b.mp4"}"#,
        }),
    );
    assert_eq!(acted.outcome, attn_protocol::ModuleCommandOutcome::Ok);

    fs::remove_file(&home_clip_b).unwrap();

    let replayed: ModuleCommandRunResult = cli.run_in(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "act-on",
            "run": run_id,
            "args": r#"{"clip":"b.mp4"}"#,
        }),
    );
    assert_eq!(replayed.outcome, acted.outcome);
    assert_eq!(
        replayed.result, acted.result,
        "recorded run_id replays even after the file is deleted"
    );

    let tagged_deleted_and_offline: ModuleCommandRunResult = cli.run_in(
        &session,
        "module run",
        json!({
            "module": "takes",
            "command": "show",
            "args": json!({
                "left": {"attn": "file", "machine": home_id, "path": home_clip_b},
                "right": {"attn": "file", "machine": "box", "path": "/srv/offline.mp4"},
            }).to_string(),
        }),
    );
    assert_eq!(
        tagged_deleted_and_offline.outcome,
        attn_protocol::ModuleCommandOutcome::Ok,
        "already-tagged values skip re-stat and reach where = home even when deleted or offline"
    );

    let shown_module = home.attn(&["module", "show", "takes"], "");
    assert!(shown_module.accepted, "stderr: {}", shown_module.stderr);
    for expected in [
        "OPENS",
        "RUNS ON",
        "where its files are",
        "where the tile's file is",
        "where args.folder is",
        "home",
        "list of file",
    ] {
        assert!(
            shown_module.stdout.contains(expected),
            "module show takes missing {expected:?}:\n{}",
            shown_module.stdout
        );
    }

    let shown_tile = home.attn(&["tile", "show", &outpost_tile.tile_id], "");
    assert!(shown_tile.accepted, "stderr: {}", shown_tile.stderr);
    assert!(
        shown_tile
            .stdout
            .contains(r#"picked  event  {"clip":"file"}"#),
        "tile show missing event type:\n{}",
        shown_tile.stdout
    );

    let shown_method = home.attn(&["tile", "show", &outpost_tile.tile_id, "inspect"], "");
    assert!(shown_method.accepted, "stderr: {}", shown_method.stderr);
    assert!(
        shown_method.stdout.contains(r#""clip": "file""#)
            && shown_method.stdout.contains(r#""dir?": "folder""#),
        "tile show inspect missing file/folder types:\n{}",
        shown_method.stdout
    );
}

#[test]
fn examples_files_and_table_browse_home_and_outpost_folders() {
    let checker_dir = tempfile::tempdir().unwrap();
    let checker = checker_dir.path().join("checker");
    attn_test_programs::write_program(&checker, "#!/bin/sh\nexit 0\n", 0o755);
    let mut home = World::with_env(
        &[CLAUDE],
        &[("ATTN_MODULE_CHECK_BIN", checker.to_str().unwrap())],
    );
    let outpost = World::new(&[CLAUDE]);
    let app = home.app();
    let paired = home.pair_outpost(&app, "studio", &outpost);
    let home_id = app
        .initial
        .home_machine_id
        .clone()
        .expect("home_machine_id");
    app.set(MODULES, "true");

    let examples = examples_dir();
    let cli = home.client();
    for name in ["files", "table"] {
        let _: Value = cli.run("module install", json!({"source": examples.join(name)}));
    }

    let shown_files = home.attn(&["module", "show", "files"], "");
    assert!(shown_files.accepted, "stderr: {}", shown_files.stderr);
    for expected in [
        "OPENS",
        "folder",
        "RUNS ON",
        "where args.folder is",
        "file (optional)",
    ] {
        assert!(
            shown_files.stdout.contains(expected),
            "module show files missing {expected:?}:\n{}",
            shown_files.stdout
        );
    }

    let shop = home.path("shop");
    fs::create_dir_all(shop.join("maps")).unwrap();
    let folder = shop.canonicalize().unwrap();
    let cities = folder.join("städer 東京.csv");
    let words = "city,note\n\"Lund, Skåne\",\"old\nand \"\"small\"\"\"\nOslo,big";
    fs::write(&cities, words).unwrap();

    let session = home.spawn(&app, CLAUDE, &folder, |_| {});

    let browser: ModuleOpenResult = cli.run_in(
        &session,
        "module open",
        json!({"module": "files", "screen": "browser", "subject": folder}),
    );
    assert!(browser.added);

    let shown: Value = cli.run_in(
        &session,
        "tile call",
        json!({"tile": browser.tile_id, "method": "look", "args": {}}),
    );
    let entries = shown["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2, "{shown}");
    assert_eq!(entries[0]["name"], "maps");
    assert_eq!(
        entries[0]["folder"],
        json!({"attn": "folder", "machine": home_id, "path": folder.join("maps")})
    );
    assert_eq!(entries[1]["name"], "städer 東京.csv");
    assert_eq!(
        entries[1]["file"],
        json!({"attn": "file", "machine": home_id, "path": cities})
    );
    assert_eq!(entries[1]["size"], words.len());
    assert_eq!(
        shown["parent"],
        json!({"attn": "folder", "machine": home_id, "path": folder.parent().unwrap()})
    );

    let again: Value = cli.run_in(
        &session,
        "tile call",
        json!({"tile": browser.tile_id, "method": "look", "args": {"version": shown["version"]}}),
    );
    assert_eq!(again["version"], shown["version"]);
    assert!(again.get("entries").is_none());

    let relative_no_session = cli.refusal(
        "tile call",
        json!({"tile": browser.tile_id, "method": "look", "args": {"folder": "maps"}}),
    );
    assert!(
        relative_no_session.message.contains("args.folder:")
            && relative_no_session.message.contains("is relative"),
        "{relative_no_session:?}"
    );

    let no_tile: ModuleCommandRunResult = cli.run(
        "module run",
        json!({"module": "files", "command": "selected"}),
    );
    assert_eq!(
        no_tile.outcome,
        attn_protocol::ModuleCommandOutcome::Refused
    );

    let before_select = cli.refusal_as(
        &session,
        "tile call",
        json!({"tile": browser.tile_id, "method": "selected", "args": {}}),
    );
    assert!(
        before_select.message.contains("Nothing is selected."),
        "{before_select:?}"
    );

    let armings = home.clock_armings();
    let wait_cli = home.client();
    let wait_tile = browser.tile_id.clone();
    let wait_session = session.clone();
    let waiter = std::thread::spawn(move || {
        let got: Value = wait_cli.run_in(
            &wait_session,
            "tile wait",
            json!({"tile": wait_tile, "event": "selected", "timeout": 10}),
        );
        got
    });
    home.await_timer_since("tile-wait", armings);
    let _: Value = cli.run_in(
        &session,
        "tile call",
        json!({"tile": browser.tile_id, "method": "select", "args": {"file": cities}}),
    );
    let heard = waiter.join().expect("tile wait selected");
    assert_eq!(
        heard,
        json!({"file": {"attn": "file", "machine": home_id, "path": cities}})
    );

    let selected: Value = cli.run_in(
        &session,
        "tile call",
        json!({"tile": browser.tile_id, "method": "selected", "args": {}}),
    );
    assert_eq!(
        selected,
        json!({
            "file": {"attn": "file", "machine": home_id, "path": cities},
            "size": words.len(),
        })
    );

    let restart_files = || {
        let _: Value = cli.run("module stop", json!({"module": "files"}));
        let _: Value = cli.run("module start", json!({"module": "files"}));
    };
    restart_files();
    let after_restart: Value = cli.run_in(
        &session,
        "tile call",
        json!({"tile": browser.tile_id, "method": "look", "args": {}}),
    );
    assert_eq!(after_restart["version"], shown["version"]);
    let after_sel: Value = cli.run_in(
        &session,
        "tile call",
        json!({"tile": browser.tile_id, "method": "selected", "args": {}}),
    );
    assert_eq!(after_sel["file"]["path"], cities.to_str().unwrap());

    let outpost_dir = outpost.path("remote-browse");
    fs::create_dir_all(outpost_dir.join("notes")).unwrap();
    let remote_file = outpost_dir.join("readme.txt");
    fs::write(&remote_file, "hello from studio").unwrap();

    let remote_browser: ModuleOpenResult = cli.run_in(
        &session,
        "module open",
        json!({
            "module": "files",
            "screen": "browser",
            "subject": format!("studio:{}", outpost_dir.display()),
        }),
    );
    assert!(remote_browser.added);

    let remote_shown: Value = cli.run_in(
        &session,
        "tile call",
        json!({"tile": remote_browser.tile_id, "method": "look", "args": {}}),
    );
    let remote_entries = remote_shown["entries"].as_array().unwrap();
    assert_eq!(remote_entries.len(), 2, "{remote_shown}");
    assert_eq!(
        remote_entries[0]["folder"],
        json!({"attn": "folder", "machine": paired.id, "path": outpost_dir.join("notes")})
    );
    assert_eq!(
        remote_entries[1]["file"],
        json!({"attn": "file", "machine": paired.id, "path": remote_file})
    );
    assert!(
        cached_files(&home).is_empty(),
        "browsing an outpost folder must not copy files"
    );

    let _: OpenResult = cli.run_in(&session, "open", json!({"path": cities}));
    let listed: Value = cli.run_in(&session, "tile ls", json!({}));
    let viewer = listed["tiles"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["title"] == "table/viewer städer 東京.csv")
        .expect("table/viewer tile titled by its file")["tile"]
        .as_str()
        .unwrap()
        .to_owned();

    let page: Value = cli.run_in(
        &session,
        "tile call",
        json!({"tile": viewer, "method": "rows", "args": {"first": 1, "last": 200}}),
    );
    assert_eq!(page["count"], 2);
    assert_eq!(page["header"], json!(["city", "note"]));
    assert_eq!(
        page["rows"],
        json!([["Lund, Skåne", "old↵and \"small\""], ["Oslo", "big"]])
    );

    let notes: Value = cli.run_in(
        &session,
        "tile call",
        json!({"tile": viewer, "method": "rows", "args": {"first": 2, "last": 2, "left": 2, "right": 9}}),
    );
    assert_eq!(notes["columns"], 2);
    assert_eq!(notes["header"], json!(["note"]));
    assert_eq!(notes["rows"], json!([["big"]]));

    let unchanged_table: Value = cli.run_in(
        &session,
        "tile call",
        json!({"tile": viewer, "method": "rows", "args": {"first": 1, "last": 0, "version": page["version"]}}),
    );
    assert_eq!(unchanged_table["version"], page["version"]);
    assert!(unchanged_table.get("header").is_none());

    fs::remove_file(&cities).unwrap();
    for (tile, method, args) in [
        (browser.tile_id.as_str(), "selected", json!({})),
        (viewer.as_str(), "rows", json!({"first": 1, "last": 1})),
    ] {
        let gone = cli.refusal_as(
            &session,
            "tile call",
            json!({"tile": tile, "method": method, "args": args}),
        );
        assert!(
            gone.message.contains("städer 東京.csv is gone."),
            "{method} after delete: {gone:?}"
        );
    }
}
