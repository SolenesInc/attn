#![expect(
    clippy::disallowed_methods,
    reason = "test code exercises runtime and filesystem primitives directly"
)]

use std::fs;
use std::path::Path;

use attn_protocol::{
    ModuleFilesResult, ModuleInstallResult, ModuleListResult, ModuleShowResult, ModuleSourceEvent,
    ModuleSourcesEvent, ModuleUndoResult,
};
use attn_testworld::World;
use serde_json::json;

const HANDLED_MANIFEST: &str = r#"name  = "desk"
title = "Desk"

[program.worker]
run  = ["./worker"]
when = "on-call"

[command.preview]
title   = "Preview the desk"
program = "worker"
read_only = true
"#;

const HANDLED_BY: &str = "program = \"worker\"\n";

fn names_previews_missing_program(text: &str) -> bool {
    text == "module.toml:8: command.preview: set program, screen, or data. Choose one to carry the command out, or remove [command.preview]"
}

#[test]
fn a_command_without_a_program_never_replaces_the_running_module() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let copied = w.path("desk-copy");
    fs::create_dir_all(&copied).unwrap();
    let unfinished = [
        ("no program", HANDLED_MANIFEST.replacen(HANDLED_BY, "", 1)),
        (
            "an empty one",
            HANDLED_MANIFEST.replacen(HANDLED_BY, "program = \"\"\n", 1),
        ),
        (
            "a blank one",
            HANDLED_MANIFEST.replacen(HANDLED_BY, "program = \" \\t\"\n", 1),
        ),
    ];

    for (what, manifest) in &unfinished {
        fs::write(copied.join("module.toml"), manifest).unwrap();
        let refused = cli.refusal("module install", json!({"source": copied}));
        assert_eq!(refused.code, "bad_manifest", "{what}: {}", refused.message);
        assert!(
            names_previews_missing_program(&refused.message),
            "{what}: {}",
            refused.message
        );
        let listed: ModuleListResult = cli.run("module ls", json!({}));
        assert!(
            !listed.modules.iter().any(|m| m.name == "desk"),
            "{what} registered desk"
        );
    }

    fs::write(copied.join("module.toml"), HANDLED_MANIFEST).unwrap();
    let v1: ModuleInstallResult = cli.run("module install", json!({"source": copied}));
    assert_eq!(v1.version, 1);

    for (what, manifest) in &unfinished {
        fs::write(copied.join("module.toml"), manifest).unwrap();
        let refused = cli.refusal("module install", json!({"source": copied}));
        assert_eq!(refused.code, "bad_manifest", "{what}: {}", refused.message);
        assert!(
            names_previews_missing_program(&refused.message),
            "{what}: {}",
            refused.message
        );
        let shown: ModuleShowResult = cli.run("module show", json!({"module": "desk"}));
        assert_eq!(shown.module.running, 1);
        assert_eq!(shown.module.versions.len(), 1);
    }

    fs::write(
        copied.join("module.toml"),
        HANDLED_MANIFEST.replacen("Preview the desk", "Preview it", 1),
    )
    .unwrap();
    let v2: ModuleInstallResult = cli.run("module install", json!({"source": copied}));
    assert_eq!(v2.version, 2);
    let src = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "desk" && event.version == 2
    });
    assert_eq!(src.commands.len(), 1);
    assert_eq!(src.commands[0].title, "Preview it");
}

#[test]
fn a_module_running_a_command_without_a_program_stays_across_an_upgrade() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let copied = w.write_folder("desk-copy", &[("module.toml", HANDLED_MANIFEST)]);
    let _: ModuleInstallResult = cli.run("module install", json!({"source": copied}));
    let second = HANDLED_MANIFEST.replacen("\"Desk\"", "\"Desk 2\"", 1);
    fs::write(copied.join("module.toml"), &second).unwrap();
    let _: ModuleInstallResult = cli.run("module install", json!({"source": copied}));

    let files: ModuleFilesResult = cli.run("module files", json!({"module": "desk"}));
    let versions_dir = Path::new(&files.path)
        .parent()
        .unwrap()
        .with_file_name(".versions")
        .join("desk");
    let unfinished = second.replacen(HANDLED_BY, "", 1);

    w.stop();
    replace_stored_file(&versions_dir, &second, &unfinished);
    w.start();
    let (app, cli) = (w.app(), w.client());

    let sources = app.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event.modules.iter().any(|m| m.module == "desk")
    });
    let desk = sources.modules.iter().find(|m| m.module == "desk").unwrap();
    assert_eq!(desk.version, 2);
    assert!(desk.commands.is_empty(), "{:?}", desk.commands);

    let refused = cli.refusal(
        "module run",
        json!({"module": "desk", "command": "preview"}),
    );
    assert_eq!(refused.code, "not_declared", "{}", refused.message);

    let shown: ModuleShowResult = cli.run("module show", json!({"module": "desk"}));
    assert_eq!(shown.module.running, 2);
    assert!(
        shown.module.problems.is_empty(),
        "{:?}",
        shown.module.problems
    );

    let undone: ModuleUndoResult = cli.run("module undo", json!({"module": "desk"}));
    assert_eq!(undone.module.running, 1);
    let src = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "desk" && event.version == 1
    });
    assert_eq!(src.commands.len(), 1);
}

fn replace_stored_file(versions_dir: &Path, from: &str, to: &str) {
    let mut changed = 0;
    let mut stack = vec![versions_dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if fs::read_to_string(&path).ok().as_deref() == Some(from) {
                fs::write(&path, to).unwrap();
                changed += 1;
            }
        }
    }
    assert_eq!(changed, 1, "changed {changed} stored files, want 1");
}
