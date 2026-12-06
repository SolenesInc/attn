use attn_protocol::{ChatProvider, ChatProvidersResultMessage, HarnessModel};
use attn_testkit::{Answer, Daemon, Target, World, message};

use super::super::harness_logos::{HASH_A, PROVIDER_HASH, answer_logo, painted_in};
use super::harness_catalogs::{
    catalog, enter_model, harness, harnesses, model, open_route, options, pick_effort, pick_model,
    picker_open, preview_harness, reported, route_value, serve,
};
use super::{accepting, click, field, keeping, open, press, rest, retype, state, value, writes};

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
    pick_model(&mut world, "Light default");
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
    pick_model(&mut world, "gpt-6-luna");
    open_route(&mut world, "Session activity model");
    pick_effort(&mut world, "low");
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
                r#"{"agent":"codex","model":"gpt-6-luna"}"#.to_owned()
            ),
            (
                "activity.config".to_owned(),
                r#"{"agent":"codex","model":"gpt-6-luna","effort":"low"}"#.to_owned()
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
fn at_any_window_height_the_route_picker_keeps_its_effort_within_reach() {
    for height in (400..=720).step_by(40) {
        let mut world = to_background(World::start_sized(serving(&[]), (960.0, height as f32)));
        open_route(&mut world, "Session activity model");
        preview_harness(&mut world, "ChatGPT");
        pick_model(&mut world, "gpt-6-luna");
        open_route(&mut world, "Session activity model");
        pick_effort(&mut world, "high");
        assert!(!picker_open(&world), "{height} pt");
        assert_eq!(
            writes(&world).last(),
            Some(&(
                "activity.config".to_owned(),
                r#"{"agent":"codex","model":"gpt-6-luna","effort":"high"}"#.to_owned()
            )),
            "{height} pt"
        );
        rest(&mut world);
    }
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
fn claude_activity_recommends_light_over_a_deep_pick_and_default_effort_labels_follow_the_catalog()
{
    let effort_first = |world: &World| {
        options(world, "efforts")
            .into_iter()
            .next()
            .map(|(name, _, _)| name)
    };
    let (daemon, stored) =
        accepting(&[("activity.config", r#"{"agent":"claude","model":"opus"}"#)]);
    serve(&daemon, &stored, harnesses());
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.backgroundAgents");
    world.settle();
    assert!(
        world
            .screen()
            .find(Target::key(format!("{ACTIVITY}.recommended")))
            .is_some()
    );
    open_route(&mut world, "Session activity model");
    assert_eq!(
        effort_first(&world).as_deref(),
        Some("Default"),
        "Claude activity has no shipped activity effort override"
    );
    preview_harness(&mut world, "ChatGPT");
    assert_eq!(
        effort_first(&world).as_deref(),
        Some("Default · low"),
        "Codex activity labels its low tier default"
    );
    preview_harness(&mut world, "Claude");
    pick_model(&mut world, "Haiku 5.5");
    assert!(
        world
            .screen()
            .find(Target::key(format!("{ACTIVITY}.recommended")))
            .is_none()
    );
    rest(&mut world);
}

#[test]
fn a_stored_activity_model_missing_from_discovery_stays_and_an_exact_id_saves() {
    let mut world = on_background(&[(
        "activity.config",
        r#"{"agent":"codex","model":"retired-model","effort":"minimal"}"#,
    )]);
    assert!(route_value(&world, ACTIVITY).contains("retired-model"));
    open_route(&mut world, "Session activity model");
    assert!(
        options(&world, "models")
            .iter()
            .any(|(name, selected, _)| name.starts_with("retired-model") && *selected)
    );
    assert!(writes(&world).is_empty());
    enter_model(&mut world, "custom-model");
    assert_eq!(
        writes(&world).last().unwrap(),
        &(
            "activity.config".to_owned(),
            r#"{"agent":"codex","model":"custom-model"}"#.to_owned()
        )
    );
    rest(&mut world);
}

#[test]
fn activity_keeps_model_unpinned_on_effort_change_and_clears_pins_to_defaults() {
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
    pick_model(&mut world, "Light default");
    assert_eq!(
        writes(&world).last().unwrap().1,
        r#"{"agent":"codex","effort":"high"}"#
    );
    open_route(&mut world, "Session activity model");
    pick_effort(&mut world, "Default");
    assert_eq!(writes(&world).last().unwrap().1, r#"{"agent":"codex"}"#);
    rest(&mut world);
}

#[test]
fn an_unavailable_saved_activity_harness_stays_shown_and_cannot_be_picked() {
    let mut listed = harnesses();
    listed[1].installation = "missing".into();
    let (daemon, stored) = accepting(&[(
        "activity.config",
        r#"{"agent":"codex","model":"saved-model"}"#,
    )]);
    serve(&daemon, &stored, listed);
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.backgroundAgents");
    world.settle();
    open_route(&mut world, "Session activity model");
    let chatgpt = options(&world, "sources")
        .into_iter()
        .find(|(name, _, _)| name.starts_with("ChatGPT"))
        .unwrap();
    assert!(
        !chatgpt.2,
        "ChatGPT, which only the missing Codex serves, is disabled"
    );
    assert!(
        world
            .screen()
            .find(Target::key(
                "settings.route-picker.source.codex.openai.unavailable"
            ))
            .is_some()
    );
    press(&mut world, rune::Key::Escape);
    assert!(route_value(&world, ACTIVITY).contains("saved-model"));
    assert!(writes(&world).is_empty());
    rest(&mut world);
}

#[test]
fn the_headless_context_cap_shows_its_default_and_saves_only_a_change() {
    let mut world = on_background(&[]);
    let cap = field("headless_context_window_cap");
    assert_eq!(value(&world, &cap), "128000");
    click(&mut world, &cap);
    click(&mut world, "settings.heading");
    assert!(writes(&world).is_empty());
    retype(&mut world, &cap, "64000");
    click(&mut world, "settings.heading");
    world.settle();
    assert_eq!(
        writes(&world),
        [("headless_context_window_cap".to_owned(), "64000".to_owned())]
    );
    rest(&mut world);
}

#[test]
fn background_agents_have_their_own_page_with_no_save_and_no_reviewer_model() {
    let mut world = on_background(&[("reviewer_model", "claude-opus-4-6")]);
    assert!(world.screen().find(Target::key(ACTIVITY)).is_some());
    assert!(
        world
            .screen()
            .find(Target::role("button").name("Save"))
            .is_none()
    );
    for section in ["agents", "backgroundAgents"] {
        click(&mut world, &format!("settings.nav.{section}"));
        assert!(
            world
                .screen()
                .find(Target::key(field("reviewer_model")))
                .is_none(),
            "{section} shows a reviewer model"
        );
    }
    rest(&mut world);
}

#[test]
fn a_refused_activity_pick_shows_why_and_keeps_settings_open_on_it() {
    let (daemon, stored) = keeping(&[], |key, _| {
        (key == "activity.config").then(|| "activity.config is not writable".to_owned())
    });
    serve(&daemon, &stored, harnesses());
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.backgroundAgents");
    world.settle();
    open_route(&mut world, "Session activity model");
    preview_harness(&mut world, "Claude");
    pick_model(&mut world, "Light default");
    let refusal = world
        .screen()
        .find(Target::key("settings.refusal.activity.config"))
        .expect("the refusal shows");
    assert_eq!(
        refusal.name.as_deref(),
        Some("activity.config is not writable")
    );
    press(&mut world, rune::Key::Escape);
    assert_eq!(state(&mut world)["open"], true);
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("settings.retry.activity.config"),
        "a refused close leaves the keyboard on the refusal's Retry"
    );
    rest(&mut world);
}

#[test]
fn a_refused_refresh_window_keeps_both_windows_where_they_are_on_every_frame() {
    let mut world = on_background(&[]);
    for part in ["present", "watching"] {
        let key = field(&format!("activity.intervals#{part}"));
        retype(&mut world, &key, "9999");
        let rec = world.record(60.0, 1.0, |_, app| {
            app.key(rune::KeyEvent {
                key: rune::Key::Enter,
                mods: rune::Mods::default(),
            })
        });
        assert!(
            world
                .screen()
                .find(Target::key("settings.refusal.activity.intervals"))
                .is_some(),
            "{part}: the refusal shows"
        );
        for window in ["watching", "present"] {
            let path = format!("/{}", field(&format!("activity.intervals#{window}")));
            let track = rec
                .tracks
                .iter()
                .find(|t| t.path.ends_with(&path))
                .unwrap_or_else(|| panic!("the {window} window is on screen"));
            let places: Vec<[f32; 4]> = track.frames.iter().map(|(_, s)| s.rect).collect();
            assert!(
                places.windows(2).all(|w| w[0][1] == w[1][1]),
                "refusing {part}: the {window} window moved: {places:?}"
            );
        }
    }
    rest(&mut world);
}

const SOURCE: &str = "settings.route-picker.source";

fn sigma_model(provider: &str, id: &str, name: &str, one_shot: &str) -> HarnessModel {
    HarnessModel {
        provider: provider.into(),
        one_shot: one_shot.into(),
        ..model(
            "sigma",
            &format!("{provider}/{id}"),
            name,
            Some("light"),
            &["low", "high"],
        )
    }
}

fn sigma_catalog() -> Vec<HarnessModel> {
    vec![
        HarnessModel {
            tier: Some("deep".into()),
            ..sigma_model("claude", "opus", "Sigma Opus", "supported")
        },
        sigma_model("agy", "gemini-4-neon", "Gemini 4 Neon", "unsupported"),
        sigma_model("claude", "haiku", "Sigma Haiku", "supported"),
        sigma_model("openai", "gpt-6-luna", "Sigma Luna", "supported"),
        sigma_model("openai-work", "gpt-6-luna", "Work Luna", "supported"),
    ]
}

fn chat_provider(id: &str, name: &str, status: &str) -> ChatProvider {
    ChatProvider {
        id: id.into(),
        name: name.into(),
        kind: id.into(),
        status: status.into(),
        can_install: (status == "not_installed").then_some(true),
        sign_in: vec!["browser".into()],
        ..ChatProvider::default()
    }
}

/// Settings → Background on a home whose Sigma is turned on when it lists `providers`, and
/// whose Codex is installed when `codex` says so.
fn on_providers(
    settings: &[(&str, &str)],
    providers: Option<Vec<ChatProvider>>,
    codex: bool,
) -> World {
    let (daemon, stored) = accepting(settings);
    let mut listed = harnesses();
    if !codex {
        listed[1].installation = "missing".into();
    }
    let mut sigma = harness("sigma", "Sigma");
    sigma.offered = providers.is_some();
    sigma.chat = true;
    listed.push(sigma);
    serve(&daemon, &stored, listed);
    daemon.on("harness_models", move |r| {
        let harness = r["harness"].as_str().unwrap_or_default().to_owned();
        let models = if harness == "sigma" {
            sigma_catalog()
        } else {
            catalog(&harness)
        };
        message(reported(&harness, &stored, models))
    });
    let providers = providers.unwrap_or_default();
    daemon.on("chat_providers", move |_| {
        message(ChatProvidersResultMessage {
            agent: "sigma".into(),
            success: true,
            providers: Some(providers.clone()),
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
fn provider_rows_follow_sigmas_setting_and_sign_ins_and_the_installed_clis() {
    let mut world = on_providers(&[], None, true);
    open_route(&mut world, "Session activity model");
    assert_eq!(
        sources(&world),
        listed(&[
            ("none", None),
            ("claude.claude", None),
            ("codex.openai", None)
        ]),
        "with Sigma off, each installed CLI serves its provider"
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

    let signed_in_to_claude = || {
        Some(vec![
            chat_provider("claude", "Claude", "ready"),
            chat_provider("openai", "ChatGPT", "signed_out"),
            chat_provider("agy", "agy", "not_installed"),
        ])
    };
    let mut world = on_providers(&[], signed_in_to_claude(), true);
    open_route(&mut world, "Session activity model");
    assert_eq!(
        sources(&world),
        listed(&[
            ("none", None),
            ("sigma.claude", None),
            ("codex.openai", None),
            ("sigma.agy", Some("Download")),
        ]),
        "Sigma runs what it is signed in to; Codex runs ChatGPT while Sigma is signed out of it; \
         Sigma offers to set up what no CLI serves"
    );
    rest(&mut world);

    let mut world = on_providers(&[], signed_in_to_claude(), false);
    open_route(&mut world, "Session activity model");
    assert_eq!(
        sources(&world),
        listed(&[
            ("none", None),
            ("sigma.claude", None),
            ("sigma.openai", Some("Sign in")),
            ("sigma.agy", Some("Download")),
        ]),
        "without Codex, ChatGPT waits on Sigma's sign-in"
    );
    click(&mut world, &format!("{SOURCE}.sigma.openai"));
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
fn light_default_writes_no_model_for_a_cli_and_the_providers_light_model_for_sigma() {
    let mut world = on_providers(&[], None, true);
    open_route(&mut world, "Session activity model");
    preview_harness(&mut world, "Claude");
    pick_model(&mut world, "Light default");
    assert_eq!(
        writes(&world).last().unwrap().1,
        r#"{"agent":"claude"}"#,
        "Claude Code picks its own light model"
    );
    rest(&mut world);

    let ready = Some(vec![chat_provider("claude", "Claude", "ready")]);
    let mut world = on_providers(&[], ready, true);
    open_route(&mut world, "Session activity model");
    preview_harness(&mut world, "Claude");
    let light = world
        .screen()
        .get(Target::key("settings.route-picker.model.0"));
    assert_eq!(
        (light.name.as_deref(), light.description.as_deref()),
        (Some("Light default"), Some("Sigma Haiku")),
        "Sigma's light default is Claude's, not the catalog's first light model"
    );
    assert_eq!(
        options(&world, "efforts")
            .first()
            .map(|(name, _, _)| name.as_str()),
        Some("Default"),
        "Sigma activity has no low-effort override (s-hd06eq)"
    );
    pick_model(&mut world, "Light default");
    assert_eq!(
        writes(&world).last().unwrap().1,
        r#"{"agent":"sigma","model":"claude/haiku"}"#
    );
    rest(&mut world);
}

#[test]
fn a_stored_route_reads_back_as_its_providers_row_and_none_writes_no_route() {
    let ready = || Some(vec![chat_provider("claude", "Claude", "ready")]);
    for (stored, chip) in [
        (
            r#"{"agent":"claude","model":"haiku"}"#,
            "Claude › Haiku 5.5",
        ),
        (
            r#"{"agent":"sigma","model":"claude/haiku"}"#,
            "Claude › Sigma Haiku",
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
        &[("activity.config", r#"{"agent":"sigma"}"#)],
        ready(),
        true,
    );
    open_route(&mut world, "Session activity model");
    let sigma: Vec<(String, bool, bool)> = options(&world, "sources")
        .into_iter()
        .filter(|(name, _, _)| name.starts_with("Sigma"))
        .collect();
    assert_eq!(
        sigma,
        [("Sigma".to_owned(), true, false)],
        "a Sigma route with no model names no provider, so it reads as Sigma, disabled"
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
fn the_background_route_disables_a_sigma_model_that_cannot_answer_a_one_shot_call() {
    let providers = Some(vec![chat_provider("agy", "agy", "ready")]);
    let mut world = on_providers(&[], providers, true);
    open_route(&mut world, "Session activity model");
    preview_harness(&mut world, "agy");
    let models = options(&world, "models");
    assert!(
        models
            .iter()
            .any(|(name, _, enabled)| name.starts_with("Gemini 4 Neon") && !enabled),
        "{models:?}"
    );
    assert!(
        models
            .iter()
            .any(|(name, _, enabled)| name.starts_with("Light default") && !enabled),
        "agy has no light model that answers, so its light default is off: {models:?}"
    );
    rest(&mut world);
}

#[test]
fn a_sigma_model_of_a_named_instance_saves_and_reads_back_as_its_own_row() {
    let work = || {
        Some(vec![ChatProvider {
            kind: "openai".into(),
            ..chat_provider("openai-work", "Work", "ready")
        }])
    };
    let mut world = on_providers(&[], work(), true);
    open_route(&mut world, "Session activity model");
    preview_harness(&mut world, "Work");
    pick_model(&mut world, "Work Luna");
    let saved: serde_json::Value = serde_json::from_str(&writes(&world).last().unwrap().1).unwrap();
    assert_eq!(
        (saved["agent"].as_str(), saved["model"].as_str()),
        (Some("sigma"), Some("openai-work/gpt-6-luna"))
    );
    rest(&mut world);

    let stored = r#"{"agent":"sigma","model":"openai-work/gpt-6-luna"}"#;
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
fn a_cli_providers_row_and_chip_draw_the_providers_mark() {
    let (daemon, stored) =
        accepting(&[("activity.config", r#"{"agent":"claude","model":"haiku"}"#)]);
    let mut listed = harnesses();
    if let Some(provider) = listed[0].provider.as_mut() {
        provider.logo = Some(PROVIDER_HASH.into());
    }
    serve(&daemon, &stored, listed);
    daemon.answer_in_turn("harness_logo", [Answer::Hold]);
    let mut world = to_background(World::start(daemon));
    let generic_chip = painted_in(&world, None, ACTIVITY);
    open_route(&mut world, "Session activity model");
    let row = format!("{SOURCE}.claude.claude");
    let generic_row = painted_in(&world, None, &row);

    let asked = world
        .daemon
        .sent_of("harness_logo")
        .into_iter()
        .find(|r| r["hash"] == PROVIDER_HASH)
        .expect("the app asks for Claude Code's provider mark");
    world.daemon.reply_to(&asked, answer_logo(Some(HASH_A)));
    world.settle();

    assert_ne!(
        painted_in(&world, None, &row),
        generic_row,
        "the Claude row draws Claude's mark in place of the generic one"
    );
    press(&mut world, rune::Key::Escape);
    assert!(!picker_open(&world));
    assert_ne!(
        painted_in(&world, None, ACTIVITY),
        generic_chip,
        "the chip draws Claude's mark in place of the generic one"
    );
    rest(&mut world);
}
