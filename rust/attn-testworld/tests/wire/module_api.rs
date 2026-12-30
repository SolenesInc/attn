#![allow(clippy::disallowed_methods)]

use std::fs;
use std::path::Path;

use attn_protocol::{
    InstallPluginMessage, ModuleDataChangeResult, ModuleDataResult, ModuleFolderEvent,
    ModuleListResult, ModuleProgramsResult, ModulePullResult, ModulePushResult, ModuleRemoveResult,
    ModuleRemovedEvent, ModuleShowResult, ModuleSourceEvent, ModuleSourcesEvent, ModuleUndoResult,
    PluginActionResultMessage, ReloadPluginMessage,
};
use attn_testworld::{App, World};
use serde_json::{Value, json};

const BASELINE_MANIFEST: &str = r#"
name = "apicheck"
title = "API Check"

[data.state]
saved = true

[data.extra]
saved = true

[screen.panel]
surface = "state"
place = "tile"

[program.worker]
run = ["./worker"]
when = "always"
"#;

const TOO_NEW_MANIFEST: &str = r#"
name = "apicheck"
title = "API Check"
api = 3

[data.state]
saved = true

[data.extra]
saved = true

[screen.panel]
script = "panel.luau"
place = "tile"

[program.worker]
run = ["./worker"]
when = "always"
"#;

const WORKER_V1: &str = r#"#!/bin/sh
echo '{"put":["extra","ran"],"value":"v1"}'
exec cat
"#;

const WORKER_V2: &str = r#"#!/bin/sh
echo '{"put":["extra","ran"],"value":"v2"}'
exec cat
"#;

#[test]
fn unsupported_api_is_refused_on_push_edit_and_plugin_while_keeping_prior_version_and_data() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let src = w.write_folder(
        "src",
        &[("module.toml", BASELINE_MANIFEST), ("worker", WORKER_V1)],
    );

    let pushed: ModulePushResult = cli.run("module push", json!({"folder": src}));
    assert_eq!(pushed.version, 1);

    app.await_event(
        "module_data_changed",
        |event: &attn_protocol::ModuleDataChangedEvent| event.module == "apicheck",
    );

    let _: ModuleDataChangeResult = cli.run(
        "module data put",
        json!({"module": "apicheck", "path": ["extra", "kept"], "value": "\"yes\""}),
    );

    let copy = w.path("copy");
    let _: ModulePullResult = cli.run("module pull", json!({"module": "apicheck", "to": copy}));
    w.write_folder(
        "copy",
        &[
            ("module.toml", TOO_NEW_MANIFEST),
            ("panel.luau", "this is invalid luau ((((("),
            ("worker", WORKER_V2),
        ],
    );

    let refused = cli.refusal("module push", json!({"folder": copy}));
    assert_eq!(refused.code, "unsupported_api");
    assert_eq!(
        refused.message,
        "module.toml:4: API Check needs module API 3, but this attn supports 1 to 2: update attn on the home's machine."
    );

    let shown: ModuleShowResult = cli.run("module show", json!({"module": "apicheck"}));
    assert_eq!(shown.module.running, 1);
    let data: ModuleDataResult = cli.run(
        "module data get",
        json!({"module": "apicheck", "path": ["extra", "kept"]}),
    );
    assert_eq!(data.value, Some(json!("yes")));
    let ran_by: ModuleDataResult = cli.run(
        "module data get",
        json!({"module": "apicheck", "path": ["extra", "ran"]}),
    );
    assert_eq!(ran_by.value, Some(json!("v1")));

    let folder = Path::new(shown.module.folder.as_deref().expect("folder"));
    w.change_watched_files(|| {
        fs::write(folder.join("panel.luau"), "this is invalid luau (((((").expect("write bad luau");
        fs::write(folder.join("module.toml"), TOO_NEW_MANIFEST).expect("edit live folder");
    });
    app.await_event("module_folder", |event: &ModuleFolderEvent| {
        event.module == "apicheck" && !event.problems.is_empty()
    });

    let shown_after_edit: ModuleShowResult = cli.run("module show", json!({"module": "apicheck"}));
    assert_eq!(shown_after_edit.module.running, 1);
    assert!(
        shown_after_edit
            .module
            .problems
            .iter()
            .any(|p| p.file.as_deref() == Some("module.toml") && p.line == Some(4))
    );

    let _: Value = cli.run("module undo", json!({"module": "apicheck", "to": 1}));
    let recovered: ModuleShowResult = cli.run("module show", json!({"module": "apicheck"}));
    assert_eq!(recovered.module.running, 1);
    assert!(recovered.module.problems.is_empty());

    let plugin_dir = w.write_folder(
        "plugin-too-new",
        &[
            (
                "attn-plugin.toml",
                "name = \"future-kit\"\nversion = \"0.1.0\"\nattn_api_version = 7\ndescription = \"Future module\"\n\n[[modules]]\nname = \"future-mod\"\npath = \"mod\"\n",
            ),
            (
                "mod/module.toml",
                "name = \"future-mod\"\ntitle = \"Future\"\napi = 3\n\n[screen.panel]\nscript = \"panel.luau\"\nplace = \"tile\"\n\n[program.worker]\nrun = [\"./worker\"]\nwhen = \"always\"\n",
            ),
            ("mod/panel.luau", "return function() return {} end\n"),
            ("mod/worker", WORKER_V2),
        ],
    );
    install_plugin(&app, &plugin_dir);

    app.await_event("module_folder", |event: &ModuleFolderEvent| {
        event.module == "future-mod"
            && event.problems.iter().any(|p| {
                p.text.contains("plugin future-kit does not load: module.toml:3: Future needs module API 3, but this attn supports 1 to 2: update attn on the home's machine.")
            })
    });

    let future_shown: ModuleShowResult = cli.run("module show", json!({"module": "future-mod"}));
    assert!(future_shown.screens.is_empty());
    assert!(future_shown.module.problems.iter().any(|p| {
        p.text.contains("plugin future-kit does not load: module.toml:3: Future needs module API 3, but this attn supports 1 to 2: update attn on the home's machine.")
    }));

    fs::write(
        plugin_dir.join("mod/module.toml"),
        "name = \"future-mod\"\ntitle = \"Future\"\napi = 1\n\n[screen.panel]\nscript = \"panel.luau\"\nplace = \"tile\"\n\n[program.worker]\nrun = [\"./worker\"]\nwhen = \"always\"\n",
    )
    .expect("fix plugin manifest");
    app.send(&ReloadPluginMessage {
        name: "future-kit".into(),
        ..ReloadPluginMessage::new()
    });
    app.await_event("plugin_action_result", |r: &PluginActionResultMessage| {
        r.action == "reload" && r.success
    });
    let fixed: ModuleShowResult = cli.run("module show", json!({"module": "future-mod"}));
    assert!(fixed.module.problems.is_empty());
    assert_eq!(fixed.screens.len(), 1);
    let programs: ModuleProgramsResult =
        cli.run("module programs", json!({"module": "future-mod"}));
    assert_eq!(programs.programs.len(), 1);
    assert_eq!(programs.programs[0].state, "stopped");

    let app2 = w.app();
    let sources = app2.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event.modules.iter().any(|m| m.module == "future-mod")
    });
    assert!(sources.modules.iter().any(|m| m.module == "apicheck"));
}

fn install_plugin(app: &App, dir: &Path) {
    app.send(&InstallPluginMessage {
        source: dir.to_str().unwrap().into(),
        link: Some(true),
        ..InstallPluginMessage::new()
    });
    let done = app.await_event("plugin_action_result", |r: &PluginActionResultMessage| {
        r.action == "link"
    });
    assert!(done.success, "link plugin: {:?}", done.error);
}

#[test]
fn a_broken_running_module_fails_alone_and_recovers_with_saved_data() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    w.push_module(
        "feed",
        &[
            (
                "module.toml",
                "name  = \"feed\"\ntitle = \"Feed\"\n\n[data.inbox]\n\n[program.adapter]\nrun  = [\"./adapter\"]\nwhen = \"always\"\n",
            ),
            ("adapter", WORKER_V1),
        ],
    );
    let notes_v1 = "name  = \"notes\"\ntitle = \"Notes\"\n\n[data.notes]\nsaved = true\n";
    let notes_src = w.write_folder("notes-src", &[("module.toml", notes_v1)]);
    let pushed: ModulePushResult = cli.run("module push", json!({"folder": notes_src}));
    assert_eq!(pushed.version, 1);
    let notes_shown: ModuleShowResult = cli.run("module show", json!({"module": "notes"}));
    let notes_folder =
        Path::new(notes_shown.module.folder.as_deref().expect("notes folder")).to_path_buf();

    let _: ModuleDataChangeResult = cli.run(
        "module data put",
        json!({"module": "notes", "path": ["notes", "k1"], "value": "\"kept value\""}),
    );

    let broken = notes_v1.replace("saved = true", "keep = true");
    change_stored_file(&notes_folder, notes_v1, &broken);
    fs::write(notes_folder.join("module.toml"), &broken).expect("write broken manifest");

    w.stop();
    w.start();
    let (app, cli) = (w.app(), w.client());

    let sources = app.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event.modules.iter().any(|m| m.module == "feed")
    });
    assert!(
        sources
            .modules
            .iter()
            .any(|m| m.module == "sessions" && m.version == 0)
    );
    assert!(
        sources
            .modules
            .iter()
            .any(|m| m.module == "feed" && m.version == 1)
    );
    assert!(!sources.modules.iter().any(|m| m.module == "notes"));

    let programs: ModuleProgramsResult = cli.run("module programs", json!({}));
    assert_eq!(programs.programs.len(), 1);
    assert_eq!(programs.programs[0].module, "feed");

    let listed: ModuleListResult = cli.run("module ls", json!({}));
    let notes_listed = listed
        .modules
        .iter()
        .find(|m| m.name == "notes")
        .expect("notes listed");
    assert!(
        notes_listed
            .problems
            .iter()
            .any(|p| p.text.contains("keep"))
    );

    let shown: ModuleShowResult = cli.run("module show", json!({"module": "notes"}));
    assert_eq!(shown.module.running, 1);
    assert!(shown.screens.is_empty());
    assert!(
        shown
            .module
            .problems
            .iter()
            .any(|p| p.text.contains("keep"))
    );

    let prog_refused = cli.refusal("module programs", json!({"module": "notes"}));
    assert_eq!(prog_refused.code, "bad_manifest");
    assert!(prog_refused.message.contains("keep"));

    let notes_v2 = notes_v1.replace("\"Notes\"", "\"Notes 2\"");
    fs::write(notes_folder.join("module.toml"), &notes_v2).expect("write v2");
    let pushed2: ModulePushResult = cli.run("module push", json!({"folder": notes_folder}));
    assert_eq!(pushed2.version, 2);
    let recovered: ModuleShowResult = cli.run("module show", json!({"module": "notes"}));
    assert_eq!(recovered.module.running, 2);
    assert!(recovered.module.problems.is_empty());
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "notes" && event.version == 2
    });
    let kept: ModuleDataResult = cli.run(
        "module data get",
        json!({"module": "notes", "path": ["notes", "k1"]}),
    );
    assert_eq!(kept.value, Some(json!("kept value")));

    let notes_v3 = notes_v1.replace("title = \"Notes\"", "title = \"Notes 3\"");
    fs::write(notes_folder.join("module.toml"), &notes_v3).expect("write v3");
    let pushed3: ModulePushResult = cli.run("module push", json!({"folder": notes_folder}));
    assert_eq!(pushed3.version, 3);
    change_stored_file(&notes_folder, &notes_v3, &broken);
    w.stop();
    w.start();
    let (app, cli) = (w.app(), w.client());
    let listed_v3: ModuleListResult = cli.run("module ls", json!({}));
    assert!(
        listed_v3
            .modules
            .iter()
            .find(|m| m.name == "notes")
            .expect("notes listed after v3 corruption")
            .problems
            .iter()
            .any(|p| p.text.contains("keep"))
    );
    let undone: ModuleUndoResult = cli.run("module undo", json!({"module": "notes"}));
    assert_eq!(undone.module.running, 2);
    assert!(undone.module.problems.is_empty());
    let kept_after_undo: ModuleDataResult = cli.run(
        "module data get",
        json!({"module": "notes", "path": ["notes", "k1"]}),
    );
    assert_eq!(kept_after_undo.value, Some(json!("kept value")));

    change_stored_file(&notes_folder, &notes_v2, &broken);
    let notes_v4 = notes_v1.replace("title = \"Notes\"", "title = \"Notes 4\"");
    fs::write(notes_folder.join("module.toml"), &notes_v4).expect("write v4");
    let pushed4: ModulePushResult = cli.run("module push", json!({"folder": notes_folder}));
    assert_eq!(pushed4.version, 4);
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "notes" && event.version == 4
    });
    let undone_broken: ModuleUndoResult = cli.run("module undo", json!({"module": "notes"}));
    assert_eq!(undone_broken.module.running, 2);
    assert!(
        undone_broken
            .module
            .problems
            .iter()
            .any(|p| p.text.contains("keep"))
    );
    app.await_event("module_removed", |event: &ModuleRemovedEvent| {
        event.module == "notes"
    });

    let _: ModuleRemoveResult = cli.run("module remove", json!({"module": "notes"}));
    let listed_final: ModuleListResult = cli.run("module ls", json!({}));
    assert!(!listed_final.modules.iter().any(|m| m.name == "notes"));
}

fn change_stored_file(folder: &Path, from: &str, to: &str) {
    let versions_dir = folder
        .parent()
        .expect("modules dir")
        .join(".versions")
        .join(folder.file_name().expect("module name"));
    let mut changed = 0;
    let mut stack = vec![versions_dir];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).expect("read versions dir") {
            let path = entry.expect("dir entry").path();
            if path.is_dir() {
                stack.push(path);
            } else if fs::read_to_string(&path).ok().as_deref() == Some(from) {
                fs::write(&path, to).expect("corrupt stored file");
                changed += 1;
            }
        }
    }
    assert_eq!(changed, 1, "changed {changed} stored files, want 1");
}
