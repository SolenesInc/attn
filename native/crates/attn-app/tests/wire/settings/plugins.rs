use attn_protocol::{PluginActionResultMessage, PluginInfo, PluginsUpdatedMessage};
use attn_testkit::{Daemon, Request, Target, World, message};
use serde_json::Value;

use super::{accepting, click, named, open, rest, value};

const SOURCE: &str = "settings.plugins.source";

fn installed() -> PluginInfo {
    PluginInfo {
        name: "services-pilot-worktrees".into(),
        version: "0.1.0".into(),
        dir: "/tmp/services-pilot-worktrees".into(),
        priority: 10,
        connected: true,
        running: true,
        runtime_state: "connected".into(),
        can_uninstall: true,
        ..PluginInfo::default()
    }
}

fn listing(plugins: Vec<PluginInfo>) -> Value {
    message(PluginsUpdatedMessage {
        plugins,
        issues: Some(vec![]),
        ..PluginsUpdatedMessage::new()
    })
}

fn succeeded(action: &str, r: &Request) -> Value {
    message(PluginActionResultMessage {
        action: action.into(),
        name: r["name"].as_str().map(str::to_owned),
        success: true,
        ..PluginActionResultMessage::new()
    })
}

/// A daemon that lists `plugins` and does every plugin command it is sent.
fn serving(plugins: Vec<PluginInfo>) -> Daemon {
    let (daemon, _) = accepting(&[]);
    daemon.on("list_plugins", move |_| listing(plugins.clone()));
    daemon.on("install_plugin", |r| succeeded("install", r));
    daemon.on("remove_plugin", |r| succeeded("remove", r));
    daemon.on("reload_plugin", |r| succeeded("reload", r));
    daemon.on("update_plugin", |r| succeeded("update", r));
    daemon.on("set_plugin_priority", |r| succeeded("set_priority", r));
    daemon.on("set_plugin_enabled", |r| {
        let action = if r["enabled"].as_bool() == Some(true) {
            "enable"
        } else {
            "disable"
        };
        succeeded(action, r)
    });
    daemon
}

fn on_plugins(world: &mut World) {
    open(world);
    click(world, "settings.nav.plugins");
}

fn lists(world: &World) -> usize {
    world.daemon.sent_of("list_plugins").len()
}

fn pills(world: &World) -> Vec<String> {
    world
        .screen()
        .children(Target::key("settings.pills"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn plugin_part(name: &str, part: &str) -> String {
    format!("settings.plugin.{name}.{part}")
}

#[test]
fn installs_a_plugin_from_the_typed_source_and_reads_the_list_again() {
    let mut world = World::start(serving(vec![]));
    on_plugins(&mut world);
    let before = lists(&world);

    click(&mut world, SOURCE);
    world.gesture(|app| app.type_text("git@ghe.example.com:victora/attn-snipe.git"));
    click(&mut world, "settings.plugins.install");

    let sources: Vec<_> = world
        .daemon
        .sent_of("install_plugin")
        .iter()
        .map(|r| r["source"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(sources, ["git@ghe.example.com:victora/attn-snipe.git"]);
    assert!(lists(&world) > before);
    assert_eq!(value(&world, SOURCE), "");
    rest(&mut world);
}

#[test]
fn an_empty_source_is_refused_before_sending_and_a_refused_install_shows_the_daemon_reason() {
    let daemon = serving(vec![]);
    daemon.on("install_plugin", |_| {
        message(PluginActionResultMessage {
            action: "install".into(),
            success: false,
            error: Some("clone failed: repository not found".into()),
            ..PluginActionResultMessage::new()
        })
    });
    let mut world = World::start(daemon);
    on_plugins(&mut world);

    let rec = world.record(60.0, 0.5, |_, app| {
        app.click(Target::key("settings.plugins.install"))
    });
    crate::wire::whole_on_its_first_frame(&rec, "settings.plugins.error");
    assert!(world.daemon.sent_of("install_plugin").is_empty());
    assert_eq!(
        named(&world, "settings.plugins.error").as_deref(),
        Some("Plugin source is required")
    );

    click(&mut world, SOURCE);
    world.gesture(|app| app.type_text("git@host:team/missing.git"));
    let rec = world.record(60.0, 0.5, |_, app| {
        app.click(Target::key("settings.plugins.install"))
    });
    crate::wire::whole_on_its_first_frame(&rec, "settings.plugins.error");
    assert_eq!(
        named(&world, "settings.plugins.error").as_deref(),
        Some("clone failed: repository not found")
    );
    assert_eq!(value(&world, SOURCE), "git@host:team/missing.git");
    assert!(
        !world
            .screen()
            .get(Target::key("settings.plugins.install"))
            .is("disabled")
    );
    rest(&mut world);
}

#[test]
fn removes_a_plugin_and_reads_the_list_again() {
    let mut world = World::start(serving(vec![installed()]));
    on_plugins(&mut world);
    let before = lists(&world);

    click(
        &mut world,
        &plugin_part("services-pilot-worktrees", "remove"),
    );

    let removed: Vec<_> = world
        .daemon
        .sent_of("remove_plugin")
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(removed, ["services-pilot-worktrees"]);
    assert!(lists(&world) > before);
    rest(&mut world);
}

#[test]
fn a_priority_typed_is_saved_once_as_tab_leaves_its_field() {
    let mut world = World::start(serving(vec![installed()]));
    on_plugins(&mut world);
    click(
        &mut world,
        "settings.plugin.services-pilot-worktrees.priority",
    );
    world.gesture(|app| app.press("mod+a"));
    world.gesture(|app| app.type_text("25"));
    world.gesture(|app| app.press("tab"));
    let priorities: Vec<_> = (world.daemon.sent_of("set_plugin_priority").iter())
        .map(|r| r["priority"].as_i64())
        .collect();
    assert_eq!(priorities, [Some(25)]);
}

#[test]
fn a_plugin_follows_the_status_the_daemon_pushes() {
    let starting = PluginInfo {
        priority: 0,
        connected: false,
        runtime_phase: Some("starting".into()),
        runtime_state: "starting".into(),
        health_status: Some("unknown".into()),
        ..installed()
    };
    let mut world = World::start(serving(vec![starting.clone()]));
    on_plugins(&mut world);
    let runtime = plugin_part("services-pilot-worktrees", "runtime");
    assert_eq!(named(&world, &runtime).as_deref(), Some("starting"));

    world.daemon.emit(PluginsUpdatedMessage {
        plugins: vec![PluginInfo {
            running: false,
            runtime_phase: Some("backoff".into()),
            runtime_state: "degraded".into(),
            restart_attempt: Some(2),
            next_restart_at: Some("2026-07-15T22:20:00Z".into()),
            last_exit: Some("2026-07-15T22:19:59Z: exit code 1".into()),
            ..starting.clone()
        }],
        ..PluginsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(named(&world, &runtime).as_deref(), Some("degraded"));
    assert_eq!(
        named(
            &world,
            &plugin_part("services-pilot-worktrees", "restart-attempt")
        )
        .as_deref(),
        Some("Restart attempt 2")
    );
    assert_eq!(
        named(
            &world,
            &plugin_part("services-pilot-worktrees", "last-exit")
        )
        .as_deref(),
        Some("Last exit: 2026-07-15T22:19:59Z: exit code 1")
    );
    assert_eq!(pills(&world), ["healthy", "0/1 running"]);

    world.daemon.emit(PluginsUpdatedMessage {
        plugins: vec![PluginInfo {
            connected: true,
            runtime_phase: Some("connected".into()),
            runtime_state: "connected".into(),
            health_status: Some("healthy".into()),
            ..starting
        }],
        ..PluginsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(named(&world, &runtime).as_deref(), Some("connected"));
    assert_eq!(
        named(&world, &plugin_part("services-pilot-worktrees", "health")).as_deref(),
        Some("healthy")
    );
    assert_eq!(pills(&world), ["healthy", "1/1 running"]);
    rest(&mut world);
}

fn linked() -> PluginInfo {
    PluginInfo {
        name: "attn-snipe".into(),
        dir: "/Users/me/.attn/plugins/attn-snipe".into(),
        link_target: Some("/Users/me/src/attn-snipe".into()),
        ..installed()
    }
}

fn managed_from_git() -> PluginInfo {
    PluginInfo {
        source: Some("https://ghe.example.com/victora/attn-snipe.git".into()),
        source_kind: Some("git".into()),
        ..installed()
    }
}

fn sent_names(world: &World, cmd: &str) -> Vec<String> {
    world
        .daemon
        .sent_of(cmd)
        .iter()
        .map(|r| r["name"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn reload_on_a_linked_plugin_reloads_it_and_reads_the_list_again() {
    let mut world = World::start(serving(vec![linked()]));
    on_plugins(&mut world);
    let before = lists(&world);
    assert!(
        world
            .screen()
            .find(Target::key(plugin_part("attn-snipe", "update")))
            .is_none()
    );

    click(&mut world, &plugin_part("attn-snipe", "reload"));

    assert_eq!(sent_names(&world, "reload_plugin"), ["attn-snipe"]);
    assert!(world.daemon.sent_of("reload_plugin")[0]["skip_install"].is_null());
    assert!(lists(&world) > before);
    rest(&mut world);
}

#[test]
fn update_on_a_plugin_installed_from_a_source_updates_it_and_shows_the_source() {
    let mut world = World::start(serving(vec![managed_from_git()]));
    on_plugins(&mut world);
    let name = "services-pilot-worktrees";
    let before = lists(&world);
    assert_eq!(
        named(&world, &plugin_part(name, "source")).as_deref(),
        Some("Source https://ghe.example.com/victora/attn-snipe.git")
    );
    assert!(
        world
            .screen()
            .find(Target::key(plugin_part(name, "reload")))
            .is_none()
    );

    click(&mut world, &plugin_part(name, "update"));

    assert_eq!(sent_names(&world, "update_plugin"), [name]);
    assert!(lists(&world) > before);
    rest(&mut world);
}

#[test]
fn a_refused_reload_or_update_shows_its_reason_under_the_plugin_and_frees_the_row() {
    for (plugin, cmd, action, why) in [
        (
            linked(),
            "reload_plugin",
            "reload",
            r#"plugin "attn-snipe" exited before it connected: signal: killed"#,
        ),
        (
            managed_from_git(),
            "update_plugin",
            "update",
            "fetch failed: repository not found",
        ),
    ] {
        let name = plugin.name.clone();
        let daemon = serving(vec![plugin]);
        daemon.on(cmd, move |r| {
            message(PluginActionResultMessage {
                action: action.into(),
                name: r["name"].as_str().map(str::to_owned),
                success: false,
                error: Some(why.into()),
                ..PluginActionResultMessage::new()
            })
        });
        let mut world = World::start(daemon);
        on_plugins(&mut world);
        let pressed = plugin_part(&name, action);

        let rec = world.record(60.0, 0.5, |_, app| app.click(Target::key(&pressed)));

        crate::wire::whole_on_its_first_frame(&rec, &plugin_part(&name, "error"));
        assert_eq!(
            named(&world, &plugin_part(&name, "error")).as_deref(),
            Some(why),
            "{action}"
        );
        assert!(
            named(&world, "settings.plugins.error").is_none(),
            "{action}"
        );
        assert!(
            !world.screen().get(Target::key(&pressed)).is("disabled"),
            "{action}"
        );
        rest(&mut world);
    }
}

#[test]
fn a_declarative_plugin_shows_loaded_surfaces_and_toggles_disable_and_enable() {
    let loaded = PluginInfo {
        name: "acme-kit".into(),
        version: "0.2.0".into(),
        dir: "/tmp/acme-kit".into(),
        priority: 0,
        connected: false,
        running: false,
        runtime_phase: Some("loaded".into()),
        runtime_state: "loaded".into(),
        health_status: Some("healthy".into()),
        surfaces: Some(vec!["mcp".into(), "modules".into(), "skills".into()]),
        can_uninstall: true,
        ..PluginInfo::default()
    };
    let mut world = World::start(serving(vec![loaded.clone()]));
    on_plugins(&mut world);
    assert_eq!(pills(&world), ["healthy", "1/1 running"]);
    assert_eq!(
        named(&world, &plugin_part("acme-kit", "runtime")).as_deref(),
        Some("loaded")
    );
    assert_eq!(
        named(&world, &plugin_part("acme-kit", "surfaces")).as_deref(),
        Some("Surfaces mcp, modules, skills")
    );

    click(&mut world, &plugin_part("acme-kit", "disable"));
    let sent = world.daemon.sent_of("set_plugin_enabled");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["name"], "acme-kit");
    assert_eq!(sent[0]["enabled"], false);

    world.daemon.emit(PluginsUpdatedMessage {
        plugins: vec![PluginInfo {
            disabled: Some(true),
            runtime_phase: Some("stopped".into()),
            runtime_state: "stopped".into(),
            health_status: Some("disabled".into()),
            ..loaded
        }],
        ..PluginsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(pills(&world), ["healthy", "0/1 running"]);
    click(&mut world, &plugin_part("acme-kit", "enable"));
    let sent = world.daemon.sent_of("set_plugin_enabled");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[1]["name"], "acme-kit");
    assert_eq!(sent[1]["enabled"], true);
    rest(&mut world);
}
