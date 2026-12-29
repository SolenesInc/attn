use std::fs;
use std::path::Path;

use attn_protocol::{
    InstallPluginMessage, ModuleDataChangeResult, ModuleDataResult, ModuleFolderEvent,
    ModuleProgramsResult, ModulePullResult, ModulePushResult, ModuleShowResult, ModuleSourcesEvent,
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
api = 2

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
    make_exec(&src.join("worker"));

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
    fs::write(copy.join("module.toml"), TOO_NEW_MANIFEST).expect("write too-new manifest");
    fs::write(copy.join("panel.luau"), "this is invalid luau (((((").expect("write bad luau");
    fs::write(copy.join("worker"), WORKER_V2).expect("write worker v2");
    make_exec(&copy.join("worker"));

    let refused = cli.refusal("module push", json!({"folder": copy}));
    assert_eq!(refused.code, "unsupported_api");
    assert_eq!(
        refused.message,
        "module.toml:4: API Check needs module API 2, but this attn supports 1: update attn on the home's machine."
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
                "name = \"future-mod\"\ntitle = \"Future\"\napi = 2\n\n[screen.panel]\nscript = \"panel.luau\"\nplace = \"tile\"\n\n[program.worker]\nrun = [\"./worker\"]\nwhen = \"always\"\n",
            ),
            ("mod/panel.luau", "return function() return {} end\n"),
            ("mod/worker", WORKER_V2),
        ],
    );
    make_exec(&plugin_dir.join("mod/worker"));
    install_plugin(&app, &plugin_dir);

    app.await_event("module_folder", |event: &ModuleFolderEvent| {
        event.module == "future-mod"
            && event.problems.iter().any(|p| {
                p.text.contains("plugin future-kit does not load: module.toml:3: Future needs module API 2, but this attn supports 1: update attn on the home's machine.")
            })
    });

    let future_shown: ModuleShowResult = cli.run("module show", json!({"module": "future-mod"}));
    assert!(future_shown.screens.is_empty());
    assert!(future_shown.module.problems.iter().any(|p| {
        p.text.contains("plugin future-kit does not load: module.toml:3: Future needs module API 2, but this attn supports 1: update attn on the home's machine.")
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

fn make_exec(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mut perm = fs::metadata(path).expect("metadata").permissions();
    perm.set_mode(0o755);
    fs::set_permissions(path, perm).expect("chmod");
}
