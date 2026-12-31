use std::collections::BTreeMap;

use attn_protocol::{
    Desktop, Harness, PluginInfo, PluginsUpdatedMessage, Profile, ProfileArrangementChangedMessage,
    ProfileID, SettingsUpdatedMessage,
};
use attn_testkit::{Target, World, message};
use rune::Key;

use super::harness_catalogs::{self, harness, harnesses, model, reported, serve};
use super::{Settings, accepting, click, named, open, press, rest, state, tab_to, writes};

const OVERRIDES: &str = "model_tier_overrides";

fn on_models(settings: &[(&str, &str)], listed: Vec<Harness>) -> (World, Settings) {
    let (daemon, stored) = accepting(settings);
    serve(&daemon, &stored, listed);
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.models");
    assert_eq!(state(&mut world)["activeSection"], "models");
    world.settle();
    (world, stored)
}

fn region(world: &World, name: &str) -> bool {
    world
        .screen()
        .find(Target::role("region").name(format!("{name} models")))
        .is_some()
}

fn row(harness: &str, model: &str) -> String {
    format!("settings.models.{harness}.model.{model}")
}

fn orphan(harness: &str, model: &str) -> String {
    format!("settings.models.{harness}.orphan.{model}")
}

fn radio(harness: &str, model: &str, tier: &str) -> String {
    format!("{}.tier.{tier}", row(harness, model))
}

fn said(world: &World, key: &str) -> String {
    named(world, key).unwrap_or_else(|| panic!("nothing shows at {key}"))
}

fn light_default(world: &World) -> String {
    said(world, "settings.models.codex.light-default")
}

fn last_write(world: &World) -> (String, String) {
    writes(world).pop().expect("a setting was written")
}

fn overrides_written(json: &str) -> (String, String) {
    (OVERRIDES.to_owned(), json.to_owned())
}

fn change_settings(world: &mut World, settings: &[(&str, &str)]) {
    let settings: BTreeMap<String, String> = settings
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    world.daemon.emit(SettingsUpdatedMessage {
        settings: Some(settings),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
}

fn discovered(world: &World) -> Vec<String> {
    let asked = world.daemon.sent_of("harness_models");
    assert!(
        asked.iter().all(|r| r["machine_models"] == true),
        "the tier overrides every profile shares pick from the machine's own models: {asked:?}"
    );
    (asked.iter())
        .map(|r| r["harness"].as_str().unwrap_or_default().to_owned())
        .collect()
}

fn preference_reads(world: &World) -> usize {
    world.daemon.sent_of("delegation_preferences_get").len()
}

#[test]
fn shows_reported_order_flags_untiered_models_and_names_live_light_and_deep_defaults() {
    let (mut world, _) = on_models(&[], harnesses());
    let groups: Vec<String> = world
        .screen()
        .descendants(Target::key("settings.models.codex"))
        .into_iter()
        .filter(|n| n.role == "radio-group")
        .filter_map(|n| n.name)
        .collect();
    assert_eq!(
        groups,
        [
            "Tier for gpt-6.1-sol",
            "Tier for gpt-6-astra",
            "Tier for gpt-6-luna",
            "Tier for gpt-5.6-terra",
            "Tier for gpt-5.6-luna",
            "Tier for New model",
        ]
    );
    assert_eq!(light_default(&world), "Light default gpt-6-luna");
    assert_eq!(
        said(&world, "settings.models.codex.deep-default"),
        "Deep default gpt-6.1-sol"
    );
    assert_eq!(
        said(&world, &format!("{}.tier", row("codex", "new-model"))),
        "no tier"
    );
    assert_eq!(
        named(&world, &format!("{}.tier", row("codex", "gpt-6-luna"))),
        None
    );
    assert_eq!(preference_reads(&world), 0);
    assert_eq!(discovered(&world), ["claude", "codex", "plug"]);
    rest(&mut world);
}

#[test]
fn a_tier_updates_the_mapping_and_the_live_default_and_reset_returns_to_the_shipped_tier() {
    let (mut world, _) = on_models(&[], harnesses());
    click(&mut world, &radio("codex", "gpt-6-luna", "standard"));
    world.settle();
    assert_eq!(
        last_write(&world),
        overrides_written(r#"[{"harness":"codex","model":"gpt-6-luna","tier":"standard"}]"#)
    );
    assert_eq!(light_default(&world), "Light default gpt-5.6-luna");
    assert_eq!(
        said(&world, &format!("{}.detail", row("codex", "gpt-6-luna"))),
        "Your tier · attn: light"
    );
    let reset = format!("{}.reset", row("codex", "gpt-6-luna"));
    assert_eq!(
        said(&world, &reset),
        "Reset tier for gpt-6-luna",
        "Reset is announced with its model"
    );
    click(&mut world, &reset);
    world.settle();
    assert_eq!(last_write(&world), overrides_written("[]"));
    assert_eq!(light_default(&world), "Light default gpt-6-luna");
    rest(&mut world);
}

#[test]
fn changing_one_tier_keeps_every_other_saved_override() {
    let overrides = r#"[{"harness":"codex","model":"retired-model","tier":"deep"},{"harness":"codex","model":"gpt-5.6-luna","tier":"deep"}]"#;
    let (mut world, _) = on_models(&[(OVERRIDES, overrides)], harnesses());
    click(&mut world, &radio("codex", "gpt-6-luna", "standard"));
    world.settle();
    assert_eq!(
        last_write(&world),
        overrides_written(
            r#"[{"harness":"codex","model":"retired-model","tier":"deep"},{"harness":"codex","model":"gpt-5.6-luna","tier":"deep"},{"harness":"codex","model":"gpt-6-luna","tier":"standard"}]"#
        )
    );
    rest(&mut world);
}

#[test]
fn a_missing_models_override_stays_visible_and_remove_drops_only_it() {
    let overrides = r#"[{"harness":"codex","model":"retired-model","tier":"deep"},{"harness":"codex","model":"gpt-6-luna","tier":"standard"}]"#;
    let (mut world, _) = on_models(&[(OVERRIDES, overrides)], harnesses());
    assert_eq!(
        said(&world, "settings.models.codex.orphans"),
        "No longer reported"
    );
    assert!(
        world
            .screen()
            .descendants(Target::key("settings.models.codex"))
            .iter()
            .any(|n| n.key.as_deref() == Some("settings.models.codex.orphans")),
        "adapter orphan overrides stay inside the adapter's landmark region"
    );
    let retired = orphan("codex", "retired-model");
    assert_eq!(said(&world, &format!("{retired}.name")), "retired-model");
    assert_eq!(
        said(&world, &format!("{retired}.detail")),
        "Your tier: deep"
    );
    click(&mut world, &format!("{retired}.remove"));
    world.settle();
    assert_eq!(
        last_write(&world),
        overrides_written(r#"[{"harness":"codex","model":"gpt-6-luna","tier":"standard"}]"#)
    );
    rest(&mut world);
}

#[test]
fn delete_resets_a_model_without_changing_its_neighbors() {
    let (mut world, _) = on_models(
        &[(
            OVERRIDES,
            r#"[{"harness":"codex","model":"gpt-6-luna","tier":"deep"}]"#,
        )],
        harnesses(),
    );
    let deep = radio("codex", "gpt-6-luna", "deep");
    tab_to(&mut world, &deep);
    press(&mut world, Key::Delete);
    world.settle();
    assert_eq!(writes(&world), [overrides_written("[]")]);
    assert!(
        world
            .screen()
            .get(Target::key(radio("codex", "gpt-6-luna", "light")))
            .is("checked")
    );
    rest(&mut world);
}

#[test]
fn a_new_executable_rediscovers_the_harness_models() {
    let (mut world, stored) = on_models(&[], harnesses());
    let codex = |world: &World| discovered(world).iter().filter(|h| *h == "codex").count();
    let before = codex(&world);
    world.daemon.on("harness_models", move |r| {
        let harness = r["harness"].as_str().unwrap_or_default().to_owned();
        message(reported(
            &harness,
            &stored,
            vec![model(
                &harness,
                "replacement-luna",
                "Replacement Luna",
                Some("light"),
                &[],
            )],
        ))
    });
    change_settings(
        &mut world,
        &[("codex_terminal_executable", "/another/codex")],
    );
    assert_eq!(codex(&world), before + 1);
    assert_eq!(light_default(&world), "Light default Replacement Luna");
    assert!(
        world
            .screen()
            .find(Target::key(row("codex", "gpt-6-luna")))
            .is_none()
    );
    rest(&mut world);
}

#[test]
fn another_profile_shows_its_own_discovered_models_not_the_last_profile_s() {
    let (mut world, stored) = on_models(&[], harnesses());
    let codex = |world: &World| discovered(world).iter().filter(|h| *h == "codex").count();
    let before = codex(&world);
    world.daemon.on("harness_models", move |r| {
        let harness = r["harness"].as_str().unwrap_or_default().to_owned();
        message(reported(
            &harness,
            &stored,
            vec![model(
                &harness,
                "second-luna",
                "Second Luna",
                Some("light"),
                &[],
            )],
        ))
    });
    world.daemon.emit(ProfileArrangementChangedMessage {
        profile: Profile {
            id: ProfileID::new("second"),
            name: "Second".into(),
            current_desktop_id: "second-d1".into(),
            revision: 1,
            ..Profile::default()
        },
        desktops: vec![Desktop {
            id: "second-d1".into(),
            profile_id: ProfileID::new("second"),
            order_key: "k1".into(),
            ..Desktop::default()
        }],
        ..ProfileArrangementChangedMessage::new()
    });
    world.settle();
    assert_eq!(codex(&world), before + 1);
    assert_eq!(light_default(&world), "Light default Second Luna");
    assert!(
        world
            .screen()
            .find(Target::key(row("codex", "gpt-6-luna")))
            .is_none()
    );
    rest(&mut world);
}

fn push_harnesses(world: &mut World, harnesses: Vec<Harness>) {
    world.daemon.emit(attn_protocol::HarnessCatalogMessage {
        harnesses,
        ..attn_protocol::HarnessCatalogMessage::new()
    });
    world.settle();
}

fn plugins_now(world: &mut World, plugins: Vec<PluginInfo>) {
    world.daemon.emit(PluginsUpdatedMessage {
        plugins,
        issues: Some(vec![]),
        ..PluginsUpdatedMessage::new()
    });
    world.settle();
}

#[test]
fn a_catalog_push_updates_harnesses_and_a_plugin_health_timestamp_triggers_no_rediscovery() {
    let (mut world, _) = on_models(&[], harnesses());
    let plugin = PluginInfo {
        name: "demo".into(),
        dir: "/tmp/demo".into(),
        version: "1".into(),
        connected: true,
        running: true,
        runtime_state: "running".into(),
        can_uninstall: true,
        ..PluginInfo::default()
    };
    let mut listed = harnesses();
    let mut demo = harness("demo", "Demo");
    demo.terminal.as_mut().unwrap().options.discovery = false;
    listed.push(demo);
    push_harnesses(&mut world, listed);
    assert!(region(&world, "Demo"));
    let before = discovered(&world).len();
    plugins_now(&mut world, vec![plugin.clone()]);
    plugins_now(
        &mut world,
        vec![PluginInfo {
            last_health_at: Some("2026-10-09T02:00:00Z".into()),
            ..plugin
        }],
    );
    assert_eq!(discovered(&world).len(), before);
    assert_eq!(preference_reads(&world), 0);
    push_harnesses(&mut world, harnesses());
    assert!(!region(&world, "Demo"));
    rest(&mut world);
}

fn claude_in_both(chats: bool) -> Vec<Harness> {
    let mut listed = harnesses();
    let claude = &mut listed[0];
    claude.chat = claude.terminal.clone().map(|mut adapter| {
        adapter.offered = chats;
        adapter
    });
    listed
}

fn chat_catalog() -> Vec<attn_protocol::HarnessModel> {
    vec![
        model(
            "claude",
            "claude-haiku-5-5",
            "Haiku in a chat",
            Some("light"),
            &[],
        ),
        model(
            "claude",
            "claude-opus-5-5",
            "Opus in a chat",
            Some("deep"),
            &[],
        ),
    ]
}

fn on_models_with_chats(chats: bool) -> World {
    let (daemon, stored) = accepting(&[]);
    serve(&daemon, &stored, claude_in_both(chats));
    let read = stored.clone();
    daemon.on("harness_models", move |r| {
        let harness = r["harness"].as_str().unwrap_or_default().to_owned();
        let kind = r["kind"].as_str().unwrap_or("terminal").to_owned();
        let models = if harness == "claude" && kind == "chat" {
            chat_catalog()
        } else {
            harness_catalogs::catalog(&harness)
        };
        message(harness_catalogs::reported_as(
            &harness, &kind, &read, models,
        ))
    });
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.models");
    world.settle();
    world
}

fn kinds_discovered(world: &World, harness: &str) -> Vec<String> {
    (world.daemon.sent_of("harness_models").iter())
        .filter(|r| r["harness"] == harness)
        .map(|r| r["kind"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[test]
fn a_harness_s_chat_models_have_their_own_heading_and_tiers_only_while_chats_are_on() {
    let mut world = on_models_with_chats(true);
    assert!(region(&world, "Claude"), "{}", world.screen());
    assert!(region(&world, "Claude in a chat"), "{}", world.screen());
    assert_eq!(
        said(
            &world,
            &format!("{}.name", row("claude.chat", "claude-haiku-5-5"))
        ),
        "Haiku in a chat"
    );
    assert_eq!(
        said(
            &world,
            &format!("{}.name", row("claude", "claude-haiku-5-5"))
        ),
        "Haiku 5.5"
    );
    assert_eq!(
        said(&world, "settings.models.claude.chat.light-default"),
        "Light default Haiku in a chat"
    );
    assert!(kinds_discovered(&world, "claude").contains(&"chat".to_owned()));

    click(
        &mut world,
        &radio("claude.chat", "claude-haiku-5-5", "deep"),
    );
    world.settle();
    assert_eq!(
        last_write(&world),
        overrides_written(
            r#"[{"harness":"claude","kind":"chat","model":"claude-haiku-5-5","tier":"deep"}]"#
        )
    );
    assert_eq!(
        said(&world, "settings.models.claude.chat.light-default"),
        "Light default none found, Claude decides"
    );
    assert_eq!(
        said(&world, "settings.models.claude.light-default"),
        "Light default Haiku 5.5",
        "the terminal's haiku keeps its tier"
    );
    assert!(
        world
            .screen()
            .get(Target::key(radio("claude", "claude-haiku-5-5", "light")))
            .is("checked")
    );

    click(&mut world, &radio("claude", "claude-haiku-5-5", "standard"));
    world.settle();
    assert_eq!(
        last_write(&world),
        overrides_written(
            r#"[{"harness":"claude","kind":"chat","model":"claude-haiku-5-5","tier":"deep"},{"harness":"claude","model":"claude-haiku-5-5","tier":"standard"}]"#
        )
    );
    click(
        &mut world,
        &format!("{}.reset", row("claude.chat", "claude-haiku-5-5")),
    );
    world.settle();
    assert_eq!(
        last_write(&world),
        overrides_written(r#"[{"harness":"claude","model":"claude-haiku-5-5","tier":"standard"}]"#)
    );
    rest(&mut world);

    let mut world = on_models_with_chats(false);
    assert!(region(&world, "Claude"));
    assert!(!region(&world, "Claude in a chat"), "{}", world.screen());
    assert!(
        world
            .screen()
            .find(Target::key("settings.models.claude.chat"))
            .is_none()
    );
    assert!(!kinds_discovered(&world, "claude").contains(&"chat".to_owned()));
    rest(&mut world);
}

#[test]
fn a_models_changed_push_rediscovers_only_that_harness_and_refresh_clears_profile_scope() {
    let (mut world, stored) = on_models(&[], harnesses());
    let count = |world: &World, id: &str| discovered(world).into_iter().filter(|h| h == id).count();
    let codex_before = count(&world, "codex");
    let claude_before = count(&world, "claude");

    world.daemon.on("harness_models", move |r| {
        let harness = r["harness"].as_str().unwrap_or_default().to_owned();
        let next = if harness == "codex" {
            vec![model(
                "codex",
                "pushed-luna",
                "Pushed Luna",
                Some("light"),
                &[],
            )]
        } else {
            super::harness_catalogs::catalog(&harness)
        };
        message(reported(&harness, &stored, next))
    });

    world
        .daemon
        .emit(attn_protocol::HarnessModelsChangedMessage {
            harness: "codex".into(),
            kind: attn_protocol::SessionKind::Terminal,
            ..attn_protocol::HarnessModelsChangedMessage::new()
        });
    world.settle();

    assert_eq!(
        count(&world, "codex"),
        codex_before + 1,
        "codex models rediscovered after harness_models_changed"
    );
    assert_eq!(
        count(&world, "claude"),
        claude_before,
        "unrelated harnesses are not rediscovered"
    );
    assert_eq!(light_default(&world), "Light default Pushed Luna");
    rest(&mut world);

    click(&mut world, "settings.nav.agents");
    world.settle();
    let profile_reads = |world: &World| {
        world
            .daemon
            .sent_of("harness_models")
            .into_iter()
            .filter(|r| r["harness"] == "codex" && r.get("machine_models").is_none())
            .count()
    };
    let profile_before = profile_reads(&world);
    assert!(profile_before >= 1);

    click(&mut world, "settings.nav.models");
    world.settle();
    click(&mut world, "settings.models.codex.refresh");
    world.settle();

    click(&mut world, "settings.nav.agents");
    world.settle();
    assert_eq!(
        profile_reads(&world),
        profile_before + 1,
        "refreshing machine models clears the profile-scoped catalog cache too"
    );
    rest(&mut world);
}
