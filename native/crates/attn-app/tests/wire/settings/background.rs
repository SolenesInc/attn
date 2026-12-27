use attn_protocol::{ChatProvider, ChatProvidersResultMessage, HarnessModel};
use attn_testkit::{Daemon, Target, World, message};

use super::harness_catalogs::{
    catalog, harness, harnesses, model, open_route, options, pick_effort, pick_model, picker_open,
    preview_harness, reported, route_value, serve,
};
use super::{accepting, click, field, nav, open, press, rest, retype, state, tab_to, writes};

const ACTIVITY: &str = "settings.route.activity";

fn on_background(settings: &[(&str, &str)]) -> World {
    to_background(World::start(serving(settings)))
}

fn serving(settings: &[(&str, &str)]) -> Daemon {
    let (daemon, stored) = accepting(settings);
    serve(&daemon, &stored, harnesses());
    daemon
}

fn to_background(mut world: World) -> World {
    open(&mut world);
    click(&mut world, "settings.nav.backgroundAgents");
    assert_eq!(state(&mut world)["activeSection"], "backgroundAgents");
    world.settle();
    world
}

fn toggle_disabled(world: &World) -> bool {
    world
        .screen()
        .get(Target::key("settings.activity.toggle"))
        .is("disabled")
}

#[test]
fn activity_stays_off_while_browsing_and_enables_once_a_light_default_is_saved() {
    let mut world = on_background(&[]);
    assert!(toggle_disabled(&world));
    open_route(&mut world, "Session activity model");
    preview_harness(&mut world, "ChatGPT");
    assert!(writes(&world).is_empty());
    assert_eq!(
        world
            .screen()
            .active_option()
            .and_then(|n| n.name)
            .as_deref(),
        Some("gpt-6-luna"),
        "the source opens on its light tier's model"
    );
    pick_model(&mut world, "gpt-6-luna");
    assert!(!picker_open(&world));
    click(&mut world, "settings.activity.toggle");
    assert_eq!(
        writes(&world),
        [
            (
                "activity.config".to_owned(),
                r#"{"agent":"codex"}"#.to_owned()
            ),
            ("activity.enabled".to_owned(), "true".to_owned()),
        ]
    );
    assert!(!toggle_disabled(&world));
    rest(&mut world);
}

#[test]
fn the_activity_route_saves_as_one_config_and_the_refresh_fields_as_one_pair() {
    let mut world = on_background(&[]);
    open_route(&mut world, "Session activity model");
    preview_harness(&mut world, "ChatGPT");
    pick_model(&mut world, "gpt-5.6-luna");
    open_route(&mut world, "Session activity model");
    pick_effort(&mut world, "high");
    assert!(!picker_open(&world));
    retype(&mut world, &field("activity.intervals#watching"), "90");
    retype(&mut world, &field("activity.intervals#present"), "600");
    click(&mut world, "settings.heading");
    world.settle();
    assert_eq!(
        writes(&world),
        [
            (
                "activity.config".to_owned(),
                r#"{"agent":"codex","model":"gpt-5.6-luna"}"#.to_owned()
            ),
            (
                "activity.config".to_owned(),
                r#"{"agent":"codex","model":"gpt-5.6-luna","effort":"high"}"#.to_owned()
            ),
            (
                "activity.intervals".to_owned(),
                r#"{"watching":90,"present":300}"#.to_owned()
            ),
            (
                "activity.intervals".to_owned(),
                r#"{"watching":90,"present":600}"#.to_owned()
            ),
        ]
    );
    rest(&mut world);
}

#[test]
fn a_refresh_outside_its_range_is_refused_beside_the_fields_without_a_write() {
    let mut world = on_background(&[]);
    retype(&mut world, &field("activity.intervals#watching"), "10");
    press(&mut world, rune::Key::Enter);
    let alert = world
        .screen()
        .get(Target::key("settings.refusal.activity.intervals"));
    assert_eq!(
        alert.name.as_deref(),
        Some("watching refresh must be a whole number from 30 to 3600 seconds; entered 10.")
    );
    assert!(writes(&world).is_empty());
    retype(&mut world, &field("activity.intervals#watching"), "45");
    press(&mut world, rune::Key::Enter);
    assert_eq!(
        writes(&world),
        [(
            "activity.intervals".to_owned(),
            r#"{"watching":45,"present":300}"#.to_owned()
        )]
    );
    assert!(
        world
            .screen()
            .find(Target::key("settings.refusal.activity.intervals"))
            .is_none()
    );
    rest(&mut world);
}

#[test]
fn activity_keeps_model_unpinned_on_effort_change_and_a_new_model_takes_its_default_effort() {
    for agent in ["codex", "claude"] {
        let stored = format!(r#"{{"agent":"{agent}"}}"#);
        let mut world = on_background(&[("activity.config", &stored)]);
        assert!(writes(&world).is_empty());
        open_route(&mut world, "Session activity model");
        pick_effort(&mut world, "high");
        assert_eq!(
            writes(&world).last().unwrap(),
            &(
                "activity.config".to_owned(),
                format!(r#"{{"agent":"{agent}","effort":"high"}}"#)
            )
        );
        rest(&mut world);
    }

    let mut world = on_background(&[(
        "activity.config",
        r#"{"agent":"codex","model":"gpt-6-luna","effort":"high"}"#,
    )]);
    open_route(&mut world, "Session activity model");
    pick_model(&mut world, "gpt-5.6-luna");
    assert_eq!(
        writes(&world).last().unwrap().1,
        r#"{"agent":"codex","model":"gpt-5.6-luna"}"#
    );
    rest(&mut world);
}

const SOURCE: &str = "settings.route-picker.source";

fn opencode_model(provider: &str, id: &str, name: &str, one_shot: &str) -> HarnessModel {
    HarnessModel {
        provider: provider.into(),
        one_shot: one_shot.into(),
        ..model(
            "opencode",
            &format!("{provider}/{id}"),
            name,
            Some("light"),
            &["low", "high"],
        )
    }
}

fn opencode_catalog() -> Vec<HarnessModel> {
    vec![
        HarnessModel {
            tier: Some("deep".into()),
            ..opencode_model("claude", "opus", "OpenCode Opus", "supported")
        },
        opencode_model("agy", "gemini-4-neon", "Gemini 4 Neon", "unsupported"),
        opencode_model("claude", "haiku", "OpenCode Haiku", "supported"),
        opencode_model("openai", "gpt-6-luna", "OpenCode Luna", "supported"),
        opencode_model("openai-work", "gpt-6-luna", "Work Luna", "supported"),
    ]
}

fn chat_provider(id: &str, name: &str, status: &str) -> ChatProvider {
    ChatProvider {
        id: id.into(),
        name: name.into(),
        kind: id.into(),
        status: status.into(),
        can_install: (status == "not_installed").then_some(true),
        sign_in: vec!["terminal".into()],
        one_shot: Some(true),
        ..ChatProvider::default()
    }
}

/// Settings → Background on a home whose OpenCode is turned on when it has `account`, and
/// whose Codex is installed when `codex` says so.
fn on_providers(settings: &[(&str, &str)], account: Option<ChatProvider>, codex: bool) -> World {
    on_accounts(settings, account, None, codex)
}

/// As [`on_providers`], with a Pi that runs in a chat on `pi`'s account when given.
fn on_accounts(
    settings: &[(&str, &str)],
    account: Option<ChatProvider>,
    pi: Option<ChatProvider>,
    codex: bool,
) -> World {
    let (daemon, stored) = accepting(settings);
    let mut listed = harnesses();
    if !codex {
        listed[1].terminal.as_mut().unwrap().installation = "missing".into();
    }
    let mut opencode = harness("opencode", "OpenCode");
    opencode.terminal.as_mut().unwrap().offered = account.is_some();
    opencode.chat = opencode.terminal.take();
    listed.push(opencode);
    if pi.is_some() {
        let mut harness = harness("pi", "Pi");
        harness.terminal.as_mut().unwrap().options.one_shot = true;
        harness.chat = harness.terminal.take();
        listed.push(harness);
    }
    serve(&daemon, &stored, listed);
    daemon.on("harness_models", move |r| {
        let harness = r["harness"].as_str().unwrap_or_default().to_owned();
        let models = if harness == "opencode" {
            opencode_catalog()
        } else {
            catalog(&harness)
        };
        message(reported(&harness, &stored, models))
    });
    daemon.on("chat_providers", move |r| {
        let agent = r["agent"].as_str().unwrap_or_default().to_owned();
        let listed = match agent.as_str() {
            "pi" => pi.clone(),
            _ => account.clone(),
        };
        message(ChatProvidersResultMessage {
            agent,
            success: true,
            provider: listed,
            ..ChatProvidersResultMessage::new()
        })
    });
    to_background(World::start(daemon))
}

/// The picker's sources as keys, which name the harness that runs each, with the setup each
/// asks for.
fn sources(world: &World) -> Vec<(String, Option<String>)> {
    let screen = world.screen();
    screen
        .descendants(Target::key("settings.route-picker.sources"))
        .into_iter()
        .filter(|n| n.role == "list-box-option")
        .filter_map(|n| n.key)
        .map(|key| {
            let setup = screen
                .find(Target::key(format!("{key}.setup")))
                .and_then(|n| n.name);
            (
                key.trim_start_matches(&format!("{SOURCE}.")).to_owned(),
                setup,
            )
        })
        .collect()
}

fn listed(rows: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
    rows.iter()
        .map(|(key, setup)| ((*key).to_owned(), setup.map(str::to_owned)))
        .collect()
}

#[test]
fn provider_rows_follow_the_chat_harnesses_and_their_sign_ins_and_the_installed_clis() {
    let mut world = on_providers(&[], None, true);
    open_route(&mut world, "Session activity model");
    assert_eq!(
        sources(&world),
        listed(&[
            ("none", None),
            ("claude.claude", None),
            ("codex.openai", None)
        ]),
        "with OpenCode off, each installed CLI serves its provider"
    );
    rest(&mut world);

    let mut world = on_providers(&[], None, false);
    open_route(&mut world, "Session activity model");
    assert_eq!(
        sources(&world),
        listed(&[("none", None), ("claude.claude", None)]),
        "no row for a provider whose only CLI is missing"
    );
    rest(&mut world);

    let opencode_on_claude = || Some(chat_provider("claude", "Claude", "ready"));
    let pi_on_chatgpt = || Some(chat_provider("openai", "ChatGPT", "signed_out"));
    let mut world = on_accounts(&[], opencode_on_claude(), pi_on_chatgpt(), true);
    open_route(&mut world, "Session activity model");
    assert_eq!(
        sources(&world),
        listed(&[
            ("none", None),
            ("opencode.claude", None),
            ("codex.openai", None),
        ]),
        "OpenCode runs the provider it is signed in to; Codex runs ChatGPT while Pi is signed out of it"
    );
    rest(&mut world);

    let mut world = on_accounts(
        &[],
        opencode_on_claude(),
        Some(ChatProvider {
            one_shot: Some(false),
            ..chat_provider("openai", "ChatGPT", "ready")
        }),
        false,
    );
    open_route(&mut world, "Session activity model");
    assert_eq!(
        sources(&world),
        listed(&[("none", None), ("opencode.claude", None)]),
        "a chat harness that answers no one-shot call has no row"
    );
    rest(&mut world);

    let mut world = on_accounts(&[], opencode_on_claude(), pi_on_chatgpt(), false);
    open_route(&mut world, "Session activity model");
    assert_eq!(
        sources(&world),
        listed(&[
            ("none", None),
            ("opencode.claude", None),
            ("pi.openai", Some("Sign in")),
        ]),
        "without Codex, Pi offers to set up ChatGPT"
    );
    click(&mut world, &format!("{SOURCE}.pi.openai"));
    assert!(
        world
            .screen()
            .find(Target::key("settings.route-picker.setup"))
            .is_some(),
        "ChatGPT's setup takes the models' place"
    );
    assert!(writes(&world).is_empty());
    rest(&mut world);
}

#[test]
fn the_light_model_is_preselected_for_a_cli_and_for_a_chat_harness_provider() {
    let active = |world: &World| world.screen().active_option().and_then(|n| n.name);
    let mut world = on_providers(&[], None, true);
    open_route(&mut world, "Session activity model");
    preview_harness(&mut world, "Claude");
    assert_eq!(active(&world).as_deref(), Some("Haiku 5.5"));
    let asked = world.daemon.sent_of("harness_models");
    assert!(
        !asked.is_empty() && asked.iter().all(|r| r["machine_models"] == true),
        "the activity model every profile shares picks from the catalog its save checks: {asked:?}"
    );
    pick_model(&mut world, "Haiku 5.5");
    assert_eq!(
        writes(&world).last().unwrap().1,
        r#"{"agent":"claude"}"#,
        "Claude Code's light model stores no model, so the light tier follows the harness"
    );
    rest(&mut world);

    let ready = Some(chat_provider("claude", "Claude", "ready"));
    let mut world = on_providers(&[], ready, true);
    open_route(&mut world, "Session activity model");
    preview_harness(&mut world, "Claude");
    assert_eq!(
        active(&world).as_deref(),
        Some("OpenCode Haiku"),
        "OpenCode's light model is Claude's, not the catalog's first light model"
    );
    assert!(
        !(options(&world, "efforts").iter()).any(|(_, selected, _)| *selected),
        "OpenCode activity has no low-effort override (s-hd06eq), so no effort is preselected"
    );
    pick_model(&mut world, "OpenCode Haiku");
    assert_eq!(
        writes(&world).last().unwrap().1,
        r#"{"agent":"opencode","model":"claude/haiku"}"#
    );
    rest(&mut world);
}

#[test]
fn a_stored_route_reads_back_as_its_providers_row_and_none_writes_no_route() {
    let ready = || Some(chat_provider("claude", "Claude", "ready"));
    for (stored, chip) in [
        (
            r#"{"agent":"claude","model":"haiku"}"#,
            "Claude › Haiku 5.5",
        ),
        (
            r#"{"agent":"opencode","model":"claude/haiku"}"#,
            "Claude › OpenCode Haiku",
        ),
    ] {
        let mut world = on_providers(&[("activity.config", stored)], ready(), true);
        assert!(
            route_value(&world, ACTIVITY).starts_with(chip),
            "{stored} reads {:?}",
            route_value(&world, ACTIVITY)
        );
        open_route(&mut world, "Session activity model");
        let chosen: Vec<String> = options(&world, "sources")
            .into_iter()
            .filter(|(_, selected, _)| *selected)
            .map(|(name, _, _)| name)
            .collect();
        assert_eq!(chosen, ["Claude"], "{stored}");
        assert!(writes(&world).is_empty());
        rest(&mut world);
    }

    let mut world = on_providers(
        &[("activity.config", r#"{"agent":"opencode"}"#)],
        ready(),
        true,
    );
    open_route(&mut world, "Session activity model");
    let opencode: Vec<(String, bool, bool)> = options(&world, "sources")
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("OpenCode"))
        .collect();
    assert_eq!(
        opencode,
        [("OpenCode".to_owned(), true, false)],
        "an OpenCode route with no model names no provider, so it reads as OpenCode, disabled"
    );
    rest(&mut world);

    let mut world = on_providers(&[("activity.config", r#"{"agent":"codex"}"#)], None, true);
    open_route(&mut world, "Session activity model");
    click(&mut world, &format!("{SOURCE}.none"));
    assert_eq!(
        writes(&world),
        [("activity.config".to_owned(), String::new())]
    );
    rest(&mut world);
}

#[test]
fn a_chat_harness_model_of_a_named_instance_saves_and_reads_back_as_its_own_row() {
    let work = || {
        Some(ChatProvider {
            kind: "openai".into(),
            ..chat_provider("openai-work", "Work", "ready")
        })
    };
    let mut world = on_providers(&[], work(), true);
    open_route(&mut world, "Session activity model");
    preview_harness(&mut world, "Work");
    pick_model(&mut world, "Work Luna");
    let saved: serde_json::Value = serde_json::from_str(&writes(&world).last().unwrap().1).unwrap();
    assert_eq!(
        (saved["agent"].as_str(), saved["model"].as_str()),
        (Some("opencode"), Some("openai-work/gpt-6-luna"))
    );
    rest(&mut world);

    let stored = r#"{"agent":"opencode","model":"openai-work/gpt-6-luna"}"#;
    let mut world = on_providers(&[("activity.config", stored)], work(), true);
    open_route(&mut world, "Session activity model");
    let selected = |list: &str| -> Vec<String> {
        options(&world, list)
            .into_iter()
            .filter(|(_, selected, _)| *selected)
            .map(|(name, _, _)| name)
            .collect()
    };
    assert_eq!(selected("sources"), ["Work"]);
    let models = selected("models");
    assert!(
        models.len() == 1 && models[0].starts_with("Work Luna"),
        "{models:?}"
    );
    assert!(writes(&world).is_empty());
    rest(&mut world);
}

#[test]
fn chat_idle_compaction_shows_with_its_three_choices_only_while_its_flag_is_on() {
    let mut world = on_background(&[]);
    assert!(
        world
            .screen()
            .find(Target::key("settings.row.chat-idle-compaction"))
            .is_none(),
        "the idle-compaction row stays hidden while chat_idle_compaction_enabled is off"
    );
    rest(&mut world);

    let mut world = on_background(&[("chat_idle_compaction_enabled", "true")]);
    assert!(
        world
            .screen()
            .find(Target::key("settings.row.chat-idle-compaction"))
            .is_some(),
        "the idle-compaction row shows while chat_idle_compaction_enabled is on"
    );
    let choice_names = |world: &World| -> Vec<(String, bool)> {
        world
            .screen()
            .descendants(Target::key("settings.choice.chat_idle_compaction"))
            .into_iter()
            .filter(|n| n.role == "radio-button")
            .map(|n| (n.name.clone().unwrap_or_default(), n.is("checked")))
            .collect()
    };
    assert_eq!(
        choice_names(&world),
        vec![
            ("Before the cache expires".to_owned(), true),
            ("When you return".to_owned(), false),
            ("Never".to_owned(), false),
        ]
    );

    for (name, expected) in [
        (
            "When you return",
            vec![
                ("Before the cache expires".to_owned(), false),
                ("When you return".to_owned(), true),
                ("Never".to_owned(), false),
            ],
        ),
        (
            "Never",
            vec![
                ("Before the cache expires".to_owned(), false),
                ("When you return".to_owned(), false),
                ("Never".to_owned(), true),
            ],
        ),
    ] {
        world
            .automate(
                "press",
                serde_json::json!({"target": {"role": "radio-button", "name": name}}),
            )
            .unwrap_or_else(|why| panic!("press {name}: {why}"));
        world.settle();
        assert_eq!(choice_names(&world), expected);
    }
    assert_eq!(
        writes(&world),
        vec![
            ("chat_idle_compaction".to_owned(), "on_return".to_owned()),
            ("chat_idle_compaction".to_owned(), "never".to_owned()),
        ]
    );
    rest(&mut world);
}

#[test]
fn keyboard_tab_and_search_reach_every_background_agents_control() {
    let mut world = World::start(serving(&[
        ("activity.config", r#"{"agent":"claude"}"#),
        ("chat_idle_compaction_enabled", "true"),
    ]));
    open(&mut world);

    for query in [
        "background agents",
        "session activity",
        "summarize",
        "compaction",
        "headless",
        "chats",
    ] {
        retype(&mut world, "settings.search.field", query);
        assert!(
            nav(&world)
                .iter()
                .any(|name| name.starts_with("Background agents")),
            "search {query:?} finds Background agents: {:?}",
            nav(&world)
        );
    }
    click(&mut world, "settings.nav.backgroundAgents");
    world.settle();

    world.gesture(|app| app.runtime.set_full_keyboard_access(true));
    for key in [
        "settings.activity.toggle",
        "settings.route.activity",
        &field("activity.intervals#watching"),
        &field("activity.intervals#present"),
        &field("headless_context_window_cap"),
    ] {
        tab_to(&mut world, key);
    }

    tab_to(&mut world, "settings.activity.toggle");
    press(&mut world, rune::Key::Text(" ".into()));
    assert_eq!(
        writes(&world).last(),
        Some(&("activity.enabled".to_owned(), "true".to_owned()))
    );

    retype(&mut world, &field("headless_context_window_cap"), "64000");
    press(&mut world, rune::Key::Enter);
    assert_eq!(
        writes(&world).last(),
        Some(&("headless_context_window_cap".to_owned(), "64000".to_owned()))
    );
    rest(&mut world);
}
