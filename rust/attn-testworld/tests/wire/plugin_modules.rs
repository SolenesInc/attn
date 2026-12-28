use std::path::Path;

use attn_protocol::{
    InstallPluginMessage, ModuleDataChangedEvent, ModuleProgramsEvent, ModuleProgramsResult,
    ModulePullResult, ModulePushResult, ModuleRemovedEvent, ModuleShowResult, ModuleSourceEvent,
    ModuleSourcesEvent, PluginActionResultMessage, ReloadPluginMessage, SetPluginEnabledMessage,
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
    let pull = json!({"module": MODULE, "to": copy});
    let _: ModulePullResult = cli.run("module pull", pull);
    let _: ModulePushResult = cli.run("module push", json!({"folder": copy}));
    let shown: ModuleShowResult = cli.run("module show", json!({"module": MODULE}));
    let own = Path::new(&shown.module.folder.unwrap()).join("adapter");
    assert!(can_be_run(&own), "the module's own adapter cannot be run");
    let listed: ModuleProgramsResult = cli.run("module programs", json!({"module": MODULE}));
    let [program] = &listed.programs[..] else {
        panic!("the module lists {:?}, want its adapter", listed.programs);
    };
    assert_eq!((&*program.state, program.pid), ("stopped", None));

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
    turn_surfaces_off(&app, || ended.held().release());

    app.set("surfaces_enabled", "true");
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
    turn_surfaces_off(&app, || {});

    let starting = w.pause_at("module-programs-starting");
    app.set("surfaces_enabled", "true");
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
    app.set("surfaces_enabled", "true");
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

/// Turns surfaces off, which stops the program, and leaves no earlier news of the program unread.
fn turn_surfaces_off(app: &App, while_it_stops: impl FnOnce()) {
    app.set("surfaces_enabled", "false");
    while_it_stops();
    app.await_event("module_removed", |event: &ModuleRemovedEvent| {
        event.module == MODULE
    });
    app.take_events::<ModuleProgramsEvent>(PROGRAMS);
    app.take_events::<ModuleSourcesEvent>("module_sources");
}

fn await_program(app: &App, state: &str) {
    app.await_event(PROGRAMS, |event: &ModuleProgramsEvent| {
        event.module == MODULE && event.programs.len() == 1 && event.programs[0].state == state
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
