use attn_protocol::{
    InstallPluginMessage, ModuleDataChangeResult, ModuleDataChangedEvent, ModuleDataResult,
    ModuleForkResult, ModuleInstallResult, ModuleListResult, ModuleProgramsEvent,
    ModuleProgramsResult, ModuleRemovedEvent, ModuleSourceEvent, ModuleSourcesEvent,
    ModuleUndoResult, PluginActionResultMessage, PluginsUpdatedMessage, ReloadPluginMessage,
    SetPluginEnabledMessage,
};
use attn_testworld::{App, Client, World, can_be_run};
use serde_json::{Value, json};

const PROGRAMS: &str = "module_programs";

const PLUGIN: &str = "acme-prog-kit";

const MODULE: &str = "acme-feed";

const PLUGIN_MANIFEST: &str = r#"
name = "acme-prog-kit"
version = "0.1.0"
attn_api_version = 7
description = "Plugin with module program"

[[modules]]
name = "acme-feed"
path = "feed"
"#;

const MODULE_MANIFEST: &str = r#"
name = "acme-feed"
title = "Acme Feed"

[data.state]

[screen.status]
script = "status.luau"
place = "tile"

[program.adapter]
run = ["./adapter"]
when = "always"
"#;

#[test]
fn a_plugins_module_program_waits_for_a_start_and_stops_when_the_plugin_changes_or_is_disabled() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    link_feed_plugin(&w, &app);

    let copy = w.path("copy");
    let fork = json!({"module": MODULE, "to": copy});
    let _: ModuleForkResult = cli.run("module fork", fork);
    assert!(
        can_be_run(&copy.join("adapter")),
        "forked adapter cannot be run"
    );
    let listed: ModuleProgramsResult = cli.run("module programs", json!({"module": MODULE}));
    let [program] = &listed.programs[..] else {
        panic!("the module lists {:?}, want its adapter", listed.programs);
    };
    assert_eq!((program.state.as_str(), program.pid), ("stopped", None));

    start_adapter(&app, &cli, "v1");
    let ended = w.pause_every("module-program-ended");
    w.write_folder("checkout", &[("feed/adapter", &adapter("v2"))]);
    app.send(&ReloadPluginMessage {
        name: PLUGIN.into(),
        ..ReloadPluginMessage::new()
    });
    ended.held().release();
    await_done(&app, "reload");
    await_program(&app, "changed");

    start_adapter(&app, &cli, "v2");
    turn_modules_off(&app, || ended.held().release());

    app.set("modules_enabled", "true");
    app.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event.modules.iter().any(|module| module.module == MODULE)
    });
    await_program(&app, "started");
    app.send(&disable());
    ended.held().release();
    await_done(&app, "disable");
}

#[test]
fn a_plugin_disabled_while_its_modules_program_starts_leaves_no_program_running() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    link_feed_plugin(&w, &app);
    start_adapter(&app, &cli, "v1");
    turn_modules_off(&app, || {});

    let starting = w.pause_at("module-programs-starting");
    app.set("modules_enabled", "true");
    let start = starting.held();
    let ended = w.pause_at("module-program-ended");
    let awaits_turn = w.pause_at("module-awaits-turn");
    app.send(&disable());
    awaits_turn.held().release();
    start.release();
    ended.held().release();
    await_done(&app, "disable");
}

/// Links a plugin whose module has a program that puts its version.
fn link_feed_plugin(w: &World, app: &App) {
    app.set("modules_enabled", "true");
    let files = [
        ("attn-plugin.toml", PLUGIN_MANIFEST),
        ("feed/module.toml", MODULE_MANIFEST),
        ("feed/status.luau", "return function() return {} end\n"),
        ("feed/adapter", &adapter("v1")),
    ];
    let checkout = w.write_folder("checkout", &files);
    app.send(&InstallPluginMessage {
        source: checkout.to_str().unwrap().into(),
        link: Some(true),
        ..InstallPluginMessage::new()
    });
    await_done(app, "link");
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == MODULE && event.version == 0
    });
}

fn adapter(version: &str) -> String {
    let put = json!({"put": ["state", "ver"], "value": version});
    format!("#!/bin/sh\necho '{put}'\ncat >/dev/null\n")
}

fn start_adapter(app: &App, cli: &Client, version: &str) {
    let start = json!({"module": MODULE, "program": "adapter"});
    let _: ModuleProgramsResult = cli.run("module start", start);
    app.await_event("module_data_changed", |event: &ModuleDataChangedEvent| {
        let mut changes = event.changes.iter();
        event.module == MODULE && changes.any(|change| change.value == Some(Value::from(version)))
    });
}

/// Turns modules off, which stops the program, and leaves no earlier news of the program unread.
fn turn_modules_off(app: &App, while_it_stops: impl FnOnce()) {
    app.set("modules_enabled", "false");
    while_it_stops();
    app.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event.modules.is_empty()
    });
    app.take_events::<ModuleProgramsEvent>(PROGRAMS);
    app.take_events::<ModuleSourcesEvent>("module_sources");
}

fn await_program(app: &App, state: &str) {
    app.await_event(PROGRAMS, |event: &ModuleProgramsEvent| {
        event.module == MODULE
            && event.programs.len() == 1
            && event.programs[0].state.as_str() == state
    });
}

fn disable() -> SetPluginEnabledMessage {
    SetPluginEnabledMessage {
        name: PLUGIN.into(),
        enabled: false,
        ..SetPluginEnabledMessage::new()
    }
}

fn await_done(app: &App, action: &str) {
    let done = app.await_event(
        "plugin_action_result",
        |result: &PluginActionResultMessage| result.action == action,
    );
    assert!(done.success, "{action}: {:?}", done.error);
}

#[test]
fn declarative_plugin_manages_modules_overrides_and_gating() {
    let mut w = World::new(&[]);
    let (app, cli) = (w.app(), w.client());
    app.set("modules_enabled", "true");

    let manifest_v1 = r#"name = "acme-status"
title = "Acme Status v1"

[data.status]

[data.temp]

[screen.status]
surface = "status"
place = "tile"
"#;
    let manifest_v2 = r#"name = "acme-status"
title = "Acme Status v2"

[data.status]

[data.notes]

[screen.status]
surface = "status"
place = "tile"
"#;
    let plugin_manifest = r#"name = "acme-mod-kit"
version = "0.1.0"
attn_api_version = 7
description = "Acme module plugin"

[[modules]]
name = "acme-status"
path = "modules/acme-status"
"#;
    let checkout = w.write_folder(
        "checkouts/acme-mod-kit",
        &[
            ("attn-plugin.toml", plugin_manifest),
            ("modules/acme-status/module.toml", manifest_v1),
        ],
    );

    app.send(&InstallPluginMessage {
        source: checkout.to_str().unwrap().into(),
        link: Some(true),
        ..InstallPluginMessage::new()
    });
    await_done(&app, "link");
    app.await_event("plugins_updated", |list: &PluginsUpdatedMessage| {
        list.plugins.iter().any(|p| {
            p.name == "acme-mod-kit"
                && p.runtime_state == "loaded"
                && !p.running
                && p.surfaces.as_deref() == Some(&["modules".to_owned()])
        })
    });

    let src = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "acme-status" && event.version == 0
    });
    assert_ne!(src.built_in, Some(true));
    assert_eq!(src.title, "Acme Status v1");
    assert_eq!(src.origin.as_ref().map(|o| o.kind.as_str()), Some("plugin"));
    assert_eq!(
        src.origin.as_ref().and_then(|o| o.plugin.as_deref()),
        Some("acme-mod-kit")
    );

    let listed: ModuleListResult = cli.run("module ls", json!({}));
    let acme = listed
        .modules
        .iter()
        .find(|m| m.name == "acme-status")
        .expect("acme-status listed");
    assert!(!acme.built_in);
    assert_eq!(acme.plugin.as_deref(), Some("acme-mod-kit"));
    assert_eq!(
        acme.source.as_ref().map(|o| o.kind.as_str()),
        Some("plugin")
    );

    let refused_update = cli.refusal("module update", json!({"module": "acme-status"}));
    assert_eq!(refused_update.code, "wrong_source");
    assert!(refused_update.message.contains("acme-mod-kit"));
    let refused_reload = cli.refusal("module reload", json!({"module": "acme-status"}));
    assert_eq!(refused_reload.code, "wrong_source");
    assert!(refused_reload.message.contains("acme-mod-kit"));

    let _: ModuleDataChangeResult = cli.run(
        "module data put",
        json!({"module": "acme-status", "path": ["temp", "note"], "value": "\"ephemeral\""}),
    );
    let got_temp: ModuleDataResult = cli.run(
        "module data get",
        json!({"module": "acme-status", "path": ["temp", "note"]}),
    );
    assert_eq!(got_temp.value, Some(json!("ephemeral")));

    let folder = w.path("copies/acme-status");
    let _: ModuleForkResult = cli.run(
        "module fork",
        json!({"module": "acme-status", "to": folder}),
    );
    w.write_folder(
        "copies/acme-status",
        &[(
            "module.toml",
            &manifest_v1.replace("Acme Status v1", "Acme Override"),
        )],
    );
    let _: ModuleInstallResult = cli.run("module install", json!({"source": folder}));
    let override_src = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "acme-status" && event.version == 1
    });
    assert_eq!(override_src.title, "Acme Override");
    assert_eq!(
        override_src.origin.as_ref().map(|o| o.kind.as_str()),
        Some("folder")
    );

    let _: ModuleUndoResult = cli.run("module restore", json!({"module": "acme-status"}));
    let restored_src = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "acme-status" && event.version == 0
    });
    assert_eq!(restored_src.title, "Acme Status v1");
    assert_eq!(
        restored_src.origin.as_ref().map(|o| o.kind.as_str()),
        Some("plugin")
    );

    w.write_folder(
        "checkouts/acme-mod-kit",
        &[("modules/acme-status/module.toml", manifest_v2)],
    );
    app.send(&ReloadPluginMessage {
        name: "acme-mod-kit".into(),
        ..ReloadPluginMessage::new()
    });
    await_done(&app, "reload");
    let reloaded_src = app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "acme-status" && event.version == 0 && event.title == "Acme Status v2"
    });
    assert_eq!(reloaded_src.title, "Acme Status v2");
    if let Ok(after_drop) = cli.try_run::<ModuleDataResult>(
        "module data get",
        json!({"module": "acme-status", "path": ["temp", "note"]}),
    ) {
        assert_eq!(after_drop.value, None);
    }

    let _: ModuleDataChangeResult = cli.run(
        "module data put",
        json!({"module": "acme-status", "path": ["notes", "banner"], "value": "\"live\""}),
    );
    app.send(&SetPluginEnabledMessage {
        name: "acme-mod-kit".into(),
        enabled: false,
        ..SetPluginEnabledMessage::new()
    });
    await_done(&app, "disable");
    app.await_event("module_removed", |event: &ModuleRemovedEvent| {
        event.module == "acme-status"
    });
    let listed: ModuleListResult = cli.run("module ls", json!({}));
    assert!(
        listed
            .modules
            .iter()
            .find(|m| m.name == "acme-status")
            .is_none_or(|m| m.running == 0 && m.title.is_none() && m.plugin.is_none())
    );

    app.send(&SetPluginEnabledMessage {
        name: "acme-mod-kit".into(),
        enabled: true,
        ..SetPluginEnabledMessage::new()
    });
    await_done(&app, "enable");
    app.await_event("module_source", |event: &ModuleSourceEvent| {
        event.module == "acme-status" && event.version == 0
    });
    let after_disable: ModuleDataResult = cli.run(
        "module data get",
        json!({"module": "acme-status", "path": ["notes", "banner"]}),
    );
    assert_eq!(after_disable.value, None);

    app.set("modules_enabled", "false");
    app.await_event("module_sources", |event: &ModuleSourcesEvent| {
        event.modules.is_empty()
    });
}
