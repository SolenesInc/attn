use attn_protocol::{
    InstallPluginMessage, ListPluginsMessage, PluginActionResultMessage, PluginInfo,
    PluginsUpdatedMessage, SetPluginEnabledMessage, UninstallPluginMessage,
};
use attn_testworld::{App, World};

const PLUGIN: &str = "acme-notes";

const PLUGIN_MANIFEST: &str = r#"
name = "acme-notes"
version = "0.1.0"
attn_api_version = 7

[[mcp_servers]]
name = "acme-notes"
url = "https://mcp.acme-notes.example/v1"
"#;

#[test]
fn a_reinstall_after_an_uninstall_cut_off_by_a_crash_is_enabled() {
    let mut w = World::new(&[]);
    let app = w.app();
    install(&w, &app);
    disable(&app);
    w.restart_crashing_at("plugin-files-removed");
    let app = w.app();
    app.send(&UninstallPluginMessage {
        name: PLUGIN.into(),
        ..UninstallPluginMessage::new()
    });
    w.await_crash();

    w.start();
    let app = w.app();
    assert!(
        installed(&w, &app).is_empty(),
        "the uninstall left the plugin"
    );
    install(&w, &app);
    assert!(!is_disabled(&w, &app), "the reinstalled plugin is disabled");
}

#[test]
fn an_install_over_a_disabled_plugin_keeps_it_disabled() {
    let mut w = World::new(&[]);
    let app = w.app();
    install(&w, &app);
    disable(&app);
    install(&w, &app);
    assert!(
        is_disabled(&w, &app),
        "the plugin installed again is enabled"
    );
}

fn install(w: &World, app: &App) {
    let checkout = w.write_folder("checkout", &[("attn-plugin.toml", PLUGIN_MANIFEST)]);
    app.send(&InstallPluginMessage {
        source: checkout.to_str().unwrap().into(),
        ..InstallPluginMessage::new()
    });
    await_done(app, "install");
}

fn disable(app: &App) {
    app.send(&SetPluginEnabledMessage {
        name: PLUGIN.into(),
        enabled: false,
        ..SetPluginEnabledMessage::new()
    });
    await_done(app, "disable");
}

fn await_done(app: &App, action: &str) {
    let done = app.await_event(
        "plugin_action_result",
        |result: &PluginActionResultMessage| result.action == action,
    );
    assert!(done.success, "{action}: {:?}", done.error);
}

fn installed(w: &World, app: &App) -> Vec<PluginInfo> {
    w.settle();
    app.take_events::<PluginsUpdatedMessage>("plugins_updated");
    let listed: PluginsUpdatedMessage =
        app.request(&ListPluginsMessage::new(), "plugins_updated", |_| true);
    listed.plugins
}

fn is_disabled(w: &World, app: &App) -> bool {
    let plugins = installed(w, app);
    let [plugin] = &plugins[..] else {
        panic!("installed plugins: {plugins:?}");
    };
    assert_eq!(plugin.name, PLUGIN);
    plugin.disabled == Some(true)
}
