use std::sync::{Arc, Mutex};

use attn_protocol::{Harness, HarnessCatalogMessage, SettingsUpdatedMessage};
use attn_testkit::{Daemon, Node, Request, Target, World};
use rune::Key;
use serde_json::json;

use super::harness_catalogs::{
    enter_model, harness, open_route, options, pick_effort, pick_model, picker_open, serve,
};
use super::{
    Settings, accepting, click, field, keeping, open, press, rest, retype, state, value, write,
    writes,
};

const LAST_PICK: (&str, &str) = ("new_session_agent", "claude");
const BOTH: &[(&str, &str)] = &[LAST_PICK];

fn default_harnesses() -> Vec<Harness> {
    vec![harness("claude", "Claude"), harness("codex", "Codex")]
}

fn on_agents_with(daemon: Daemon, stored: &Settings) -> World {
    on_agents_with_harnesses(daemon, stored, default_harnesses())
}

fn on_agents_with_harnesses(daemon: Daemon, stored: &Settings, listed: Vec<Harness>) -> World {
    serve(&daemon, stored, listed);
    let mut world = World::start(daemon);
    open(&mut world);
    click(&mut world, "settings.nav.agents");
    assert_eq!(state(&mut world)["activeSection"], "agents");
    world.settle();
    world
}

fn on_agents_catalog(settings: &[(&str, &str)], listed: Vec<Harness>) -> World {
    let (daemon, stored) = accepting(settings);
    on_agents_with_harnesses(daemon, &stored, listed)
}

fn on_agents(settings: &[(&str, &str)]) -> World {
    on_agents_catalog(settings, default_harnesses())
}

fn push_harnesses(world: &mut World, harnesses: Vec<Harness>) {
    world.daemon.emit(HarnessCatalogMessage {
        harnesses,
        ..HarnessCatalogMessage::new()
    });
    world.settle();
}

fn both<'a>(settings: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
    BOTH.iter().chain(settings).copied().collect()
}

fn saved(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn node(world: &World, key: &str) -> Node {
    world.screen().get(Target::key(key))
}

fn shows(world: &World, key: &str) -> bool {
    world.screen().find(Target::key(key)).is_some()
}

fn toggle(setting: &str) -> String {
    format!("settings.toggle.{setting}")
}

fn press_named(world: &mut World, role: &str, name: &str) {
    world
        .automate("press", json!({"target": {"role": role, "name": name}}))
        .unwrap_or_else(|why| panic!("press {role} {name}: {why}"));
}

fn resume_choice(world: &World, name: &str) -> Node {
    world
        .screen()
        .descendants(Target::key("settings.choice.garden.tender_resume"))
        .into_iter()
        .find(|n| n.role == "radio-button" && n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no {name} resume choice"))
}

/// Clicks Off in the resume choice, whose name and key the asks motion's Off shares.
fn click_resume_off(world: &mut World) {
    let [x, y, w, h] = world
        .runtime()
        .elements()
        .into_iter()
        .find(|e| {
            e.key.as_deref() == Some("segment1")
                && e.path.contains("settings.choice.garden.tender_resume")
        })
        .expect("the resume choice's Off is laid out")
        .visible;
    world.gesture(|app| app.click_at((x + w / 2.0, y + h / 2.0)));
}

fn verdicts(world: &World) -> Vec<String> {
    world
        .screen()
        .children(Target::key("settings.wait.cases"))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

/// The agent groups, by name, in the page's order.
fn groups(world: &World) -> Vec<String> {
    world
        .screen()
        .all(Target::role("group"))
        .into_iter()
        .filter(|n| {
            n.key
                .as_deref()
                .is_some_and(|k| k.starts_with("settings.agent.") && k.ends_with(".toggle.part"))
        })
        .filter_map(|n| n.name)
        .collect()
}

fn open_group(world: &mut World, agent: &str) {
    let key = format!("settings.agent.{agent}.toggle");
    if !node(world, &key).is("expanded") {
        click(world, &key);
    }
}

fn open_advanced(world: &mut World, agent: &str) {
    open_group(world, agent);
    click(world, &format!("settings.agent.{agent}.advanced"));
}

fn capabilities(world: &World, agent: &str) -> Vec<String> {
    world
        .screen()
        .children(Target::key(format!("settings.agent.{agent}.capabilities")))
        .into_iter()
        .filter_map(|n| n.name)
        .collect()
}

fn held_saves(daemon: &Daemon) -> Arc<Mutex<Vec<Request>>> {
    let held: Arc<Mutex<Vec<Request>>> = Arc::default();
    let keep = held.clone();
    daemon.on("set_setting", move |r| keep.lock().unwrap().push(r.clone()));
    held
}

fn answer(world: &mut World, stored: &Settings, request: &Request) {
    for reply in write(stored, &|_: &str, _: &str| None, request) {
        world.daemon.emit(reply);
    }
    world.settle();
}

#[test]
fn ringing_on_my_own_pr_comments_turns_on_and_back_off() {
    let mut world = on_agents(&[("pull_requests.own_comments", "quiet")]);
    let key = toggle("pull_requests.own_comments");
    assert_eq!(
        node(&world, "settings.block.waiting-seeds").name.as_deref(),
        Some("Waiting seeds")
    );
    let switch = node(&world, &key);
    assert_eq!(switch.role, "switch");
    assert_eq!(switch.name.as_deref(), Some("Ring on my own PR comments"));
    assert_eq!(
        switch.description.as_deref(),
        Some("Enable if you want to give feedback to agents by writing comments on the PR")
    );
    assert!(!switch.is("checked"));

    click(&mut world, &key);
    assert!(node(&world, &key).is("checked"));
    click(&mut world, &key);
    assert!(!node(&world, &key).is("checked"));
    assert_eq!(
        writes(&world),
        saved(&[
            ("pull_requests.own_comments", "ring"),
            ("pull_requests.own_comments", "quiet"),
        ])
    );
    rest(&mut world);
}

#[test]
fn the_resume_choice_saves_says_what_ends_a_wait_and_an_unset_or_older_value_resumes() {
    let mut world = on_agents(&[("garden.tender_resume", "off")]);
    world.resize((960.0, 1400.0));
    assert!(resume_choice(&world, "Off").is("checked"));
    let cases = [
        "Its deadline came",
        "A seed it waits on closed",
        "PR #123 got approved",
        "Another agent messaged the seed",
        "You answered its ask",
        "News came about its seed or a direct child",
    ];
    let said = |verdict: &str| -> Vec<String> {
        cases
            .iter()
            .map(|case| format!("{verdict} {case}"))
            .collect()
    };
    assert_eq!(verdicts(&world), said("Waits"));

    press_named(&mut world, "radio-button", "On");
    assert!(resume_choice(&world, "On").is("checked"));
    assert_eq!(verdicts(&world), said("Resumes"));

    click_resume_off(&mut world);
    assert!(resume_choice(&world, "Off").is("checked"));
    assert_eq!(verdicts(&world), said("Waits"));
    assert_eq!(
        writes(&world),
        saved(&[
            ("garden.tender_resume", "on"),
            ("garden.tender_resume", "off"),
        ])
    );
    let block = world
        .screen()
        .descendants(Target::key("settings.block.waiting-seeds"));
    for line in [
        "Off never resumes a closed session: the wake waits in the seed's mailbox.",
        "attn always starts a session for a crew member who tends the seed, whatever you pick.",
    ] {
        assert!(
            block.iter().any(|n| {
                [n.name.as_deref(), n.description.as_deref()]
                    .into_iter()
                    .flatten()
                    .any(|said| said.contains(line))
            }),
            "{line}"
        );
    }

    for stored in [None, Some("any"), Some("watches")] {
        world.daemon.emit(SettingsUpdatedMessage {
            settings: Some(
                stored
                    .map(|value| ("garden.tender_resume".to_owned(), value.to_owned()))
                    .into_iter()
                    .collect(),
            ),
            ..SettingsUpdatedMessage::new()
        });
        world.settle();
        assert!(resume_choice(&world, "On").is("checked"), "{stored:?}");
    }
    rest(&mut world);
}

#[test]
fn artifacts_start_on_beside_asks_with_nothing_stored_and_switch_both_ways() {
    let mut world = on_agents(BOTH);
    let key = "settings.feature.artifacts_enabled";
    assert!(
        world
            .screen()
            .descendants(Target::key("settings.block.session-defaults"))
            .iter()
            .any(|n| n.key.as_deref() == Some(key))
    );
    assert_eq!(node(&world, key).name.as_deref(), Some("Artifacts"));
    assert!(node(&world, key).is("checked"));
    click(&mut world, key);
    assert!(!node(&world, key).is("checked"));
    click(&mut world, key);
    assert!(node(&world, key).is("checked"));
    assert_eq!(
        writes(&world),
        saved(&[
            ("artifacts_enabled", "false"),
            ("artifacts_enabled", "true")
        ])
    );
    rest(&mut world);
}

#[test]
fn auto_approve_starts_on_switches_both_ways_and_says_an_unreviewed_harness_skips_review_while_offered()
 {
    let mut world = on_agents(&both(&[("auto_approve_enabled", "false")]));
    let approve = toggle("auto_approve_enabled");
    assert_eq!(node(&world, &approve).name.as_deref(), Some("Auto-approve"));
    assert!(!node(&world, &approve).is("checked"));
    click(&mut world, &approve);
    assert!(node(&world, &approve).is("checked"));
    assert_eq!(writes(&world), saved(&[("auto_approve_enabled", "true")]));
    rest(&mut world);

    let says_unreviewed = |world: &World| {
        world
            .screen()
            .descendants(Target::key("settings.row.auto-approve"))
            .iter()
            .filter_map(|node| node.name.as_deref())
            .any(|text| text.contains("approved without review"))
    };
    let mut world = on_agents(BOTH);
    assert!(node(&world, &approve).is("checked"));
    assert!(!says_unreviewed(&world));
    let mut listed = default_harnesses();
    listed.push(harness("opencode", "OpenCode"));
    push_harnesses(&mut world, listed);
    assert!(says_unreviewed(&world));
    click(&mut world, &approve);
    assert!(!node(&world, &approve).is("checked"));
    assert_eq!(writes(&world), saved(&[("auto_approve_enabled", "false")]));
    rest(&mut world);
}

#[test]
fn the_default_model_preselects_what_the_harness_runs_and_picking_a_default_follows_the_harness_again()
 {
    let mut world = on_agents(BOTH);
    assert_eq!(
        value(&world, "settings.route.default-claude"),
        "Claude › Opus 5.5 · medium",
        "an unset default names the model and effort the harness runs"
    );
    open_route(&mut world, "Claude default model");
    assert!(
        !shows(&world, "settings.route-picker.sources"),
        "a route that keeps its harness lists no sources"
    );
    let selected = |world: &World, list: &str| -> Vec<String> {
        (options(world, list).into_iter())
            .filter(|(_, selected, _)| *selected)
            .map(|(name, ..)| name)
            .collect()
    };
    assert_eq!(
        (options(&world, "models").into_iter())
            .map(|(name, ..)| name)
            .collect::<Vec<_>>(),
        ["Opus 5.5", "Sonnet 5.5", "Haiku 5.5"],
        "no row stands for the default, and the alias of a listed model is not listed"
    );
    assert_eq!(selected(&world, "models"), ["Opus 5.5"]);
    assert_eq!(selected(&world, "efforts"), ["medium"]);
    pick_model(&mut world, "Sonnet 5.5");
    assert!(!picker_open(&world), "a model picked closes the picker");
    open_route(&mut world, "Claude default model");
    pick_effort(&mut world, "high");
    assert!(!picker_open(&world));
    open_route(&mut world, "Claude default model");
    pick_effort(&mut world, "medium");
    open_route(&mut world, "Claude default model");
    pick_model(&mut world, "Opus 5.5");
    assert_eq!(
        writes(&world),
        saved(&[
            ("default_model_claude", "sonnet"),
            ("default_effort_claude", "high"),
            ("default_effort_claude", ""),
            ("default_model_claude", ""),
        ]),
        "the model's default effort and the harness's default model store nothing, so the route follows the harness"
    );
    rest(&mut world);
}

#[test]
fn opening_the_picker_asks_the_harness_again_and_the_checked_row_follows_its_new_default() {
    let (daemon, stored) = accepting(BOTH);
    let mut world = on_agents_with(daemon, &stored);
    assert_eq!(
        value(&world, "settings.route.default-claude"),
        "Claude › Opus 5.5 · medium"
    );
    world.daemon.on("harness_models", move |r| {
        let harness = r["harness"].as_str().unwrap_or_default().to_owned();
        let models = (super::harness_catalogs::catalog(&harness).into_iter())
            .map(|m| attn_protocol::HarnessModel {
                default: Some(m.id == "sonnet"),
                ..m
            })
            .collect();
        attn_testkit::message(super::harness_catalogs::reported(&harness, &stored, models))
    });
    open_route(&mut world, "Claude default model");
    world.settle();
    let asked_again = (world.daemon.sent_of("harness_models").iter())
        .filter(|r| r["harness"] == "claude" && r["refresh"] == true)
        .count();
    assert_eq!(
        asked_again, 1,
        "opening the picker asks Claude for its models again"
    );
    let chosen: Vec<String> = (options(&world, "models").into_iter())
        .filter(|(_, selected, _)| *selected)
        .map(|(name, ..)| name)
        .collect();
    assert_eq!(
        chosen,
        ["Sonnet 5.5"],
        "the checked row follows the default the harness now runs"
    );
    press(&mut world, Key::Escape);
    assert!(!picker_open(&world));
    assert_eq!(
        value(&world, "settings.route.default-claude"),
        "Claude › Sonnet 5.5 · medium"
    );
    assert!(writes(&world).is_empty());
    rest(&mut world);
}

#[test]
fn a_stored_alias_shows_as_the_model_it_runs_and_saves_unchanged() {
    let mut world = on_agents(&both(&[("default_model_claude", "default")]));
    assert_eq!(
        value(&world, "settings.route.default-claude"),
        "Claude › Sonnet 5.5 · medium"
    );
    open_route(&mut world, "Claude default model");
    let chosen: Vec<String> = (options(&world, "models").into_iter())
        .filter(|(_, selected, _)| *selected)
        .map(|(name, ..)| name)
        .collect();
    assert_eq!(chosen, ["Sonnet 5.5"]);
    pick_effort(&mut world, "high");
    assert_eq!(
        writes(&world),
        saved(&[("default_effort_claude", "high")]),
        "an effort picked under the alias keeps the stored alias"
    );
    rest(&mut world);
}

#[test]
fn a_refused_context_cap_keeps_its_group_open_and_the_dialog_with_it() {
    let reason = "context window cap must be between 10000 and 2000000";
    let (daemon, stored) = keeping(BOTH, move |key, _| {
        (key == "default_context_window_cap_claude").then(|| reason.to_owned())
    });
    let mut world = on_agents_with(daemon, &stored);
    open_advanced(&mut world, "claude");
    retype(&mut world, &field("default_context_window_cap_claude"), "1");
    click(&mut world, "settings.heading");
    let refusal = "settings.refusal.default_context_window_cap_claude";
    assert_eq!(node(&world, refusal).name.as_deref(), Some(reason));

    click(&mut world, "settings.agent.claude.toggle");
    assert!(shows(&world, refusal), "a group with a refusal stays open");
    press(&mut world, Key::Escape);
    assert_eq!(state(&mut world)["open"], true);
    assert_eq!(node(&world, refusal).name.as_deref(), Some(reason));
    rest(&mut world);
}

#[test]
fn a_stored_alias_shows_as_the_model_it_runs_once_providers_load_and_unpins_while_signed_out() {
    for status in ["ready", "signed_out"] {
        let (daemon, stored) = accepting(&[("default_model_opencode", "claude/auto")]);
        let opencode = Harness {
            chat: true,
            ..harness("opencode", "OpenCode")
        };
        daemon.on("chat_providers", move |_| {
            attn_testkit::message(attn_protocol::ChatProvidersResultMessage {
                agent: "opencode".into(),
                providers: Some(vec![attn_protocol::ChatProvider {
                    id: "claude".into(),
                    name: "Claude".into(),
                    status: status.into(),
                    ..Default::default()
                }]),
                success: true,
                ..attn_protocol::ChatProvidersResultMessage::new()
            })
        });
        let mut world = on_agents_with_harnesses(daemon, &stored, vec![opencode]);
        open_group(&mut world, "opencode");
        open_route(&mut world, "OpenCode default model");
        assert_eq!(options(&world, "sources")[0].0, "Claude");
        if status == "ready" {
            assert!(
                !(options(&world, "models").iter())
                    .any(|(name, ..)| name.starts_with("Default") || name == "Auto"),
                "a ready provider lists its models, with no row for a default or an alias"
            );
            let chosen: Vec<String> = (options(&world, "models").into_iter())
                .filter(|(_, selected, _)| *selected)
                .map(|(name, ..)| name)
                .collect();
            assert_eq!(chosen, ["Opus 5.5"]);
            assert!(writes(&world).is_empty());
        } else {
            press_named(&mut world, "button", "Use OpenCode default");
            assert_eq!(writes(&world), saved(&[("default_model_opencode", "")]));
        }
        rest(&mut world);
    }
}

#[test]
fn a_chat_harness_shows_its_executable_and_default_route_and_no_context_cap_it_cannot_apply() {
    let mut listed = default_harnesses();
    listed.push(harness("opencode", "OpenCode"));
    let mut world = on_agents_catalog(
        &both(&[("opencode_executable", "/opt/opencode/bin/opencode")]),
        listed,
    );
    assert!(groups(&world).contains(&"OpenCode".to_owned()));
    open_advanced(&mut world, "opencode");
    assert!(shows(&world, "settings.route.default-opencode"));
    assert_eq!(
        value(&world, &field("opencode_executable")),
        "/opt/opencode/bin/opencode"
    );
    assert!(!shows(
        &world,
        &field("default_context_window_cap_opencode")
    ));
    assert!(capabilities(&world, "opencode").contains(&"Context cap Unavailable".to_owned()));
    retype(
        &mut world,
        &field("opencode_executable"),
        "/usr/local/bin/opencode",
    );
    click(&mut world, "settings.heading");
    assert_eq!(
        writes(&world),
        saved(&[("opencode_executable", "/usr/local/bin/opencode")])
    );
    rest(&mut world);
}

#[test]
fn a_default_agent_reversal_made_while_the_first_choice_saves_is_kept() {
    let (daemon, stored) = accepting(&both(&[("new_session_agent", "claude")]));
    let held = held_saves(&daemon);
    let mut world = on_agents_with(daemon, &stored);
    let (codex, claude) = (
        "settings.default-agent.codex",
        "settings.default-agent.claude",
    );
    click(&mut world, codex);
    click(&mut world, claude);
    assert_eq!(writes(&world).len(), 1);

    world.daemon.emit(SettingsUpdatedMessage {
        changed_key: Some("new_session_agent".into()),
        settings: Some([("new_session_agent".to_owned(), "codex".to_owned())].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert!(node(&world, claude).is("checked"));

    let first = held.lock().unwrap().remove(0);
    answer(&mut world, &stored, &first);
    let second = held.lock().unwrap().remove(0);
    answer(&mut world, &stored, &second);
    assert_eq!(
        writes(&world),
        saved(&[
            ("new_session_agent", "codex"),
            ("new_session_agent", "claude"),
        ])
    );
    assert!(node(&world, claude).is("checked"));
    rest(&mut world);
}

#[test]
fn an_agent_missing_from_path_cannot_be_the_default_and_none_found_says_so() {
    let mut missing = default_harnesses();
    for h in &mut missing {
        h.installation = "missing".into();
    }
    let mut world = on_agents_catalog(&[], missing);
    let claude = node(&world, "settings.default-agent.claude");
    assert!(claude.is("disabled"));
    assert_eq!(
        claude.description.as_deref(),
        Some("Claude CLI not found in PATH")
    );
    assert_eq!(
        node(&world, "settings.agents.none").name.as_deref(),
        Some("No supported agent CLI found in PATH.")
    );
    rest(&mut world);
}

#[test]
fn each_default_model_save_settles_by_its_own_request_and_only_the_refused_one_shows() {
    let (daemon, stored) = accepting(BOTH);
    let held = held_saves(&daemon);
    let mut world = on_agents_with(daemon, &stored);
    open_group(&mut world, "codex");
    for (label, model) in [
        ("Claude default model", "claude-next"),
        ("Codex default model", "test-model"),
    ] {
        open_route(&mut world, label);
        enter_model(&mut world, model);
        if picker_open(&world) {
            press(&mut world, Key::Escape);
        }
    }
    let (first, second) = {
        let held = held.lock().unwrap();
        (held[0].clone(), held[1].clone())
    };
    assert_eq!(first["key"], "default_model_claude");
    assert_eq!(second["key"], "default_model_codex");

    world.daemon.emit(SettingsUpdatedMessage {
        changed_key: Some("default_model_claude".into()),
        settings: Some([("default_model_claude".to_owned(), "sonnet".to_owned())].into()),
        ..SettingsUpdatedMessage::new()
    });
    world.daemon.emit(SettingsUpdatedMessage {
        request_id: Some("another-client".into()),
        success: Some(true),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    let status = || "settings.autosave";
    assert_eq!(node(&world, status()).name.as_deref(), Some("Saving…"));
    assert!(!shows(&world, "settings.refusal.default_model_codex"));

    world.daemon.emit(SettingsUpdatedMessage {
        request_id: second["request_id"].as_str().map(str::to_owned),
        success: Some(false),
        error: Some("Storage unavailable".into()),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert_eq!(
        node(&world, "settings.refusal.default_model_codex")
            .name
            .as_deref(),
        Some("Storage unavailable")
    );
    assert_eq!(node(&world, status()).name.as_deref(), Some("Saving…"));

    world.daemon.emit(SettingsUpdatedMessage {
        request_id: first["request_id"].as_str().map(str::to_owned),
        success: Some(true),
        ..SettingsUpdatedMessage::new()
    });
    world.settle();
    assert_ne!(node(&world, status()).name.as_deref(), Some("Saving…"));
    let alerts = world
        .screen()
        .descendants(Target::key("settings.body"))
        .into_iter()
        .filter(|n| n.role == "alert")
        .count();
    assert_eq!(alerts, 1);
    rest(&mut world);
}

const RATES: &str = r#"{"input_usd_per_mtok":3,"output_usd_per_mtok":15,"cache_read_usd_per_mtok":0.3,"cache_write_5m_usd_per_mtok":3.75,"cache_write_1h_usd_per_mtok":6}"#;
const ADDED: &str = r#"{"input_usd_per_mtok":2,"output_usd_per_mtok":10,"cache_read_usd_per_mtok":0.2,"cache_write_5m_usd_per_mtok":2.5,"cache_write_1h_usd_per_mtok":4}"#;
const NEW_RATES: [(&str, &str); 5] = [
    ("input_usd_per_mtok", "2"),
    ("output_usd_per_mtok", "10"),
    ("cache_read_usd_per_mtok", "0.2"),
    ("cache_write_5m_usd_per_mtok", "2.5"),
    ("cache_write_1h_usd_per_mtok", "4"),
];
const NEW_MODEL: &str = "settings.price-new.model";

fn rate(model: &str, rate: &str) -> String {
    format!("settings.setting.session_cost.price.{model}#{rate}")
}

fn new_rate(rate: &str) -> String {
    format!("settings.price-new.{rate}")
}

fn on_pricing_with(daemon: Daemon, stored: &Settings) -> World {
    let mut world = on_agents_with(daemon, stored);
    click(&mut world, "settings.pricing");
    world
}

fn on_pricing(settings: &[(&str, &str)]) -> World {
    let (daemon, stored) = accepting(settings);
    on_pricing_with(daemon, &stored)
}

fn fill_new(world: &mut World, model: &str) {
    retype(world, NEW_MODEL, model);
    for (key, typed) in NEW_RATES {
        retype(world, &new_rate(key), typed);
    }
}

fn cards(world: &World) -> Vec<String> {
    world
        .screen()
        .descendants(Target::key("settings.prices"))
        .into_iter()
        .filter(|n| {
            n.role == "list-item"
                && n.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("settings.price."))
        })
        .filter_map(|n| n.name)
        .collect()
}

#[test]
fn a_refused_new_override_stays_in_the_form_until_retry_or_an_edit_saves_it_under_its_trimmed_id() {
    let refusals = Arc::new(Mutex::new(2));
    let (daemon, stored) = keeping(&[], move |_, _| {
        let mut left = refusals.lock().unwrap();
        (*left > 0).then(|| {
            *left -= 1;
            "Disconnected".to_owned()
        })
    });
    let mut world = on_pricing_with(daemon, &stored);
    let typed = "  new-model  ";
    fill_new(&mut world, typed);
    click(&mut world, "settings.heading");
    let refusal = "settings.refusal.session_cost.price.new-model";
    assert_eq!(node(&world, refusal).name.as_deref(), Some("Disconnected"));
    assert_eq!(value(&world, NEW_MODEL), typed);
    assert_eq!(value(&world, &new_rate("input_usd_per_mtok")), "2");

    click(&mut world, "settings.retry.session_cost.price.new-model");
    assert_eq!(node(&world, refusal).name.as_deref(), Some("Disconnected"));
    assert_eq!(value(&world, NEW_MODEL), typed);

    retype(&mut world, &new_rate("input_usd_per_mtok"), "3");
    click(&mut world, "settings.heading");
    let edited = ADDED.replace(r#""input_usd_per_mtok":2"#, r#""input_usd_per_mtok":3"#);
    assert_eq!(
        writes(&world),
        saved(&[
            ("session_cost.price.new-model", ADDED),
            ("session_cost.price.new-model", ADDED),
            ("session_cost.price.new-model", &edited),
        ])
    );
    assert_eq!(value(&world, NEW_MODEL), "");
    assert!(!shows(&world, refusal));
    assert_eq!(cards(&world), ["new-model"]);
    rest(&mut world);
}

#[test]
fn an_incomplete_negative_or_duplicate_new_override_writes_nothing() {
    let mut world = on_pricing(&[("session_cost.price.existing-model", RATES)]);
    retype(&mut world, NEW_MODEL, "new-model");
    click(&mut world, "settings.heading");
    assert_eq!(
        node(&world, "settings.price-new.incomplete")
            .name
            .as_deref(),
        Some("Complete every rate with a non-negative number.")
    );

    for (key, typed) in NEW_RATES {
        let typed = if key == "cache_read_usd_per_mtok" {
            "-1"
        } else {
            typed
        };
        retype(&mut world, &new_rate(key), typed);
    }
    click(&mut world, "settings.heading");
    assert!(shows(&world, "settings.price-new.incomplete"));

    retype(&mut world, NEW_MODEL, "existing-model");
    retype(&mut world, &new_rate("cache_read_usd_per_mtok"), "0.2");
    click(&mut world, "settings.heading");
    assert_eq!(
        node(&world, "settings.price-new.exists").name.as_deref(),
        Some("That model already has an override above.")
    );
    assert!(writes(&world).is_empty());
    rest(&mut world);
}

#[test]
fn saved_overrides_list_by_id_without_removed_ones_a_rate_saves_alone_and_remove_clears_one() {
    let a_model = RATES.replace(r#""input_usd_per_mtok":3"#, r#""input_usd_per_mtok":1"#);
    let mut world = on_pricing(&[
        ("session_cost.price.z-model", RATES),
        ("session_cost.price.a-model", &a_model),
        ("session_cost.price.removed-model", ""),
        ("session_cost.price.claude-priced", RATES),
    ]);
    assert_eq!(cards(&world), ["a-model", "claude-priced", "z-model"]);
    assert_eq!(value(&world, &rate("a-model", "input_usd_per_mtok")), "1");
    assert_eq!(
        value(&world, &rate("z-model", "cache_write_1h_usd_per_mtok")),
        "6"
    );
    retype(
        &mut world,
        &rate("claude-priced", "cache_read_usd_per_mtok"),
        "0.25",
    );
    click(&mut world, "settings.heading");
    click(&mut world, "settings.price.claude-priced.remove");
    assert_eq!(
        writes(&world),
        saved(&[
            (
                "session_cost.price.claude-priced",
                &RATES.replace("0.3", "0.25"),
            ),
            ("session_cost.price.claude-priced", ""),
        ])
    );
    assert_eq!(cards(&world), ["a-model", "z-model"]);
    rest(&mut world);
}

#[test]
fn a_saved_override_with_a_missing_rate_or_an_unknown_field_says_it_is_invalid_and_can_be_removed()
{
    for raw in [
        r#"{"input_usd_per_mtok":3}"#.to_owned(),
        RATES.replace('}', r#","currency":"USD"}"#),
    ] {
        let mut world = on_pricing(&[("session_cost.price.broken-model", &raw)]);
        assert!(
            node(&world, "settings.price.broken-model.invalid")
                .name
                .is_some_and(|n| n.contains("saved override is invalid")),
            "{raw}"
        );
        click(&mut world, "settings.price.broken-model.remove");
        assert_eq!(
            writes(&world),
            saved(&[("session_cost.price.broken-model", "")])
        );
        rest(&mut world);
    }
}

#[test]
fn the_picker_s_keys_move_through_models_and_efforts_and_return_the_keyboard_to_the_chip() {
    let mut world = on_agents(&both(&[("default_model_claude", "opus")]));
    click(&mut world, "settings.route.default-claude");
    assert!(picker_open(&world));
    let active = |world: &World| {
        world
            .screen()
            .active_option()
            .and_then(|n| n.name)
            .unwrap_or_default()
    };
    assert_eq!(
        active(&world),
        "Opus 5.5",
        "the picker opens on the stored model"
    );
    press(&mut world, Key::Down);
    assert_eq!(active(&world), "Sonnet 5.5");
    press(&mut world, Key::Right);
    assert_eq!(
        active(&world),
        "medium",
        "Right moves into the efforts of the model highlighted, on its default"
    );
    press(&mut world, Key::Down);
    assert_eq!(active(&world), "high");
    press(&mut world, Key::Left);
    assert_eq!(active(&world), "Sonnet 5.5");
    press(&mut world, Key::Right);
    assert_eq!(active(&world), "high", "the efforts keep their highlight");
    press(&mut world, Key::Enter);
    assert!(!picker_open(&world), "Return on an effort picks and closes");
    assert_eq!(
        writes(&world),
        saved(&[
            ("default_model_claude", "sonnet"),
            ("default_effort_claude", "high"),
        ])
    );
    assert_eq!(
        world.screen().focused().and_then(|n| n.key).as_deref(),
        Some("settings.route.default-claude"),
        "closing gives the keyboard back to the chip"
    );
    rest(&mut world);
}
