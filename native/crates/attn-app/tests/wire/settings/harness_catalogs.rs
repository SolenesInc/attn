//! A daemon that reports harnesses and their model catalogs, and the model picker as a person
//! drives it.

use attn_protocol::{
    DelegationPreferences, DelegationPreferencesResultMessage, Harness, HarnessModel,
    HarnessModelsResultMessage, TierDefaults,
};
use attn_testkit::{Daemon, Target, World, message};
use serde_json::{Value, json};

use super::{Settings, click};

pub(crate) fn harness(id: &str, name: &str) -> Harness {
    let builtin = matches!(id, "claude" | "codex" | "opencode");
    let mut options = attn_protocol::HarnessOptions {
        resume: true,
        yolo: builtin,
        auto_approve: builtin,
        initial_prompt: true,
        launch_instructions: builtin,
        model_pin: true,
        effort_pin: true,
        discovery: true,
        executable_setting: builtin,
        one_shot: builtin,
        activity: true,
        ..attn_protocol::HarnessOptions::default()
    };
    if id == "claude" || id == "codex" {
        options.context_cap = true;
    }
    if id == "claude" || id == "opencode" {
        options.automation_executable = true;
    }
    if id == "claude" {
        options.keeps_conversations = true;
        options.advisor = true;
    }
    if id == "opencode" {
        options.auto_approve_unreviewed = true;
    }
    Harness {
        id: id.into(),
        name: name.into(),
        terminal: Some(attn_protocol::HarnessAdapter {
            installation: attn_protocol::HarnessInstallation::Installed,
            offered: true,
            activity_effort: (id == "codex").then(|| "low".into()),
            options,
        }),
        provider: match id {
            "claude" => Some(("claude", "Claude")),
            "codex" => Some(("openai", "ChatGPT")),
            _ => None,
        }
        .map(|(id, name)| attn_protocol::HarnessProvider {
            id: id.into(),
            name: name.into(),
            logo: None,
        }),
        ..Harness::default()
    }
}

/// `harness` as a chat harness: it runs only in chats.
pub(crate) fn chat_harness(id: &str, name: &str) -> Harness {
    let mut harness = harness(id, name);
    harness.chat = harness.terminal.take();
    harness
}

pub(crate) fn harnesses() -> Vec<Harness> {
    vec![
        harness("claude", "Claude"),
        harness("codex", "Codex"),
        harness("plug", "Plug"),
    ]
}

const EFFORTS: &[&str] = &["low", "medium", "high", "xhigh", "max"];

pub(crate) fn model(
    harness: &str,
    id: &str,
    name: &str,
    tier: Option<&str>,
    efforts: &[&str],
) -> HarnessModel {
    HarnessModel {
        harness: harness.into(),
        provider: String::new(),
        id: id.into(),
        name: name.into(),
        access: attn_protocol::ModelCapabilitySupport::Unknown,
        effort_support: if efforts.is_empty() {
            attn_protocol::ModelCapabilitySupport::Unsupported
        } else {
            attn_protocol::ModelCapabilitySupport::Supported
        },
        effort_levels: efforts.iter().map(|e| (*e).to_owned()).collect(),
        tier: tier.map(attn_protocol::ModelTier::from_wire),
        shipped_tier: tier.map(attn_protocol::ModelTier::from_wire),
        tier_source: if tier.is_some() {
            attn_protocol::ModelTierSource::Shipped
        } else {
            attn_protocol::ModelTierSource::None
        },
        ..HarnessModel::default()
    }
}

pub(crate) fn catalog(harness: &str) -> Vec<HarnessModel> {
    match harness {
        "claude" => [
            HarnessModel {
                default: Some(true),
                ..model(
                    "claude",
                    "claude-opus-5-5",
                    "Opus 5.5",
                    Some("deep"),
                    EFFORTS,
                )
            },
            model(
                "claude",
                "claude-sonnet-5-5",
                "Sonnet 5.5",
                Some("standard"),
                EFFORTS,
            ),
            model(
                "claude",
                "claude-haiku-5-5",
                "Haiku 5.5",
                Some("light"),
                EFFORTS,
            ),
        ]
        .map(|m| HarnessModel {
            default_effort: Some("medium".into()),
            ..m
        })
        .to_vec(),
        "codex" => [
            HarnessModel {
                default: Some(true),
                ..model(
                    "codex",
                    "gpt-6.1-sol",
                    "gpt-6.1-sol",
                    Some("deep"),
                    &["low", "medium", "high", "xhigh", "max", "ultra"],
                )
            },
            model("codex", "gpt-6-astra", "gpt-6-astra", Some("deep"), EFFORTS),
            model("codex", "gpt-6-luna", "gpt-6-luna", Some("light"), EFFORTS),
            model(
                "codex",
                "gpt-5.6-terra",
                "gpt-5.6-terra",
                Some("standard"),
                EFFORTS,
            ),
            model(
                "codex",
                "gpt-5.6-luna",
                "gpt-5.6-luna",
                Some("light"),
                EFFORTS,
            ),
            model("codex", "new-model", "New model", None, EFFORTS),
        ]
        .map(|m| HarnessModel {
            default_effort: Some("medium".into()),
            ..m
        })
        .to_vec(),
        "opencode" => vec![
            HarnessModel {
                provider: "claude".into(),
                ..model(
                    "opencode",
                    "claude/claude-opus-5-5",
                    "Opus 5.5",
                    Some("deep"),
                    EFFORTS,
                )
            },
            HarnessModel {
                provider: "openai".into(),
                ..model(
                    "opencode",
                    "openai/gpt-6.1-terra",
                    "gpt-6.1-terra",
                    Some("light"),
                    EFFORTS,
                )
            },
        ],
        _ => Vec::new(),
    }
}

/// The models a harness's terminal adapter reports, with the tiers `model_tier_overrides` gives
/// them, and the first supported model of each tier as its default.
pub(crate) fn reported(
    harness: &str,
    settings: &Settings,
    models: Vec<HarnessModel>,
) -> HarnessModelsResultMessage {
    reported_as(harness, "terminal", settings, models)
}

/// As [`reported`], for the harness's adapter of `kind`, which reads only the overrides of
/// that kind: an override with no kind is the terminal's.
pub(crate) fn reported_as(
    harness: &str,
    kind: &str,
    settings: &Settings,
    models: Vec<HarnessModel>,
) -> HarnessModelsResultMessage {
    let overrides: Vec<Value> = settings
        .lock()
        .unwrap()
        .get("model_tier_overrides")
        .and_then(|raw| serde_json::from_str(raw).ok())
        .unwrap_or_default();
    let models: Vec<HarnessModel> = models
        .into_iter()
        .map(|mut m| {
            let own = overrides.iter().find(|o| {
                o["harness"] == harness
                    && o["kind"].as_str().unwrap_or("terminal") == kind
                    && o["model"] == m.id.as_str()
            });
            if let Some(own) = own {
                m.tier = own["tier"]
                    .as_str()
                    .map(attn_protocol::ModelTier::from_wire);
                m.tier_source = attn_protocol::ModelTierSource::Override;
            }
            m
        })
        .collect();
    let first = |tier: &str| {
        models
            .iter()
            .find(|m| {
                m.tier.as_ref().map(attn_protocol::ModelTier::as_str) == Some(tier)
                    && m.access != attn_protocol::ModelCapabilitySupport::Unsupported
            })
            .map(|m| m.id.clone())
    };
    HarnessModelsResultMessage {
        success: true,
        models: models.clone(),
        tier_defaults: TierDefaults {
            light: first("light"),
            standard: first("standard"),
            deep: first("deep"),
        },
        detail: "Reported by the test harness".into(),
        ..HarnessModelsResultMessage::new()
    }
}

pub(crate) fn preferences_result() -> DelegationPreferencesResultMessage {
    DelegationPreferencesResultMessage {
        success: true,
        preferences: Some(DelegationPreferences::default()),
        templates: Some(Vec::new()),
        expanded_roles: Some(Vec::new()),
        ..DelegationPreferencesResultMessage::new()
    }
}

/// Answers the harness list with `harnesses` and each catalog read from [`catalog`].
pub(crate) fn serve(daemon: &Daemon, settings: &Settings, harnesses: Vec<Harness>) {
    daemon.set_harnesses(harnesses);
    daemon.on("delegation_preferences_get", |_| {
        message(preferences_result())
    });
    let settings = settings.clone();
    daemon.on("harness_models", move |r| {
        let harness = r["harness"].as_str().unwrap_or_default().to_owned();
        message(reported(&harness, &settings, catalog(&harness)))
    });
}

pub(crate) const PICKER: &str = "settings.route-picker";

/// Opens the picker from the route button named `label`.
pub(crate) fn open_route(world: &mut World, label: &str) {
    world
        .automate(
            "press",
            json!({"target": {"role": "button", "name": label}}),
        )
        .unwrap_or_else(|why| panic!("press {label}: {why}"));
    assert!(picker_open(world), "the picker opened from {label}");
}

pub(crate) fn picker_open(world: &World) -> bool {
    world.screen().find(Target::key(PICKER)).is_some()
}

/// The options of the picker's list keyed `list`, by name, with whether each is selected and
/// enabled.
pub(crate) fn options(world: &World, list: &str) -> Vec<(String, bool, bool)> {
    world
        .screen()
        .descendants(Target::key(format!("settings.route-picker.{list}")))
        .into_iter()
        .filter(|n| n.role == "list-box-option")
        .map(|n| {
            (
                n.name.clone().unwrap_or_default(),
                n.is("selected"),
                !n.is("disabled"),
            )
        })
        .collect()
}

fn option_key(world: &World, list: &str, prefix: &str) -> String {
    world
        .screen()
        .descendants(Target::key(format!("settings.route-picker.{list}")))
        .into_iter()
        .find(|n| {
            n.role == "list-box-option"
                && n.name
                    .as_deref()
                    .is_some_and(|name| name.starts_with(prefix))
        })
        .and_then(|n| n.key)
        .unwrap_or_else(|| {
            panic!(
                "no {list} option starts with {prefix}: {:?}",
                options(world, list)
            )
        })
}

/// Shows the models of the source whose name starts with `name`.
pub(crate) fn preview_harness(world: &mut World, name: &str) {
    let key = option_key(world, "sources", name);
    click(world, &key);
}

/// Picks the model whose name starts with `name`.
pub(crate) fn pick_model(world: &mut World, name: &str) {
    let key = option_key(world, "models", name);
    click(world, &key);
}

/// Picks the effort whose name starts with `name`, for the model the picker highlights.
pub(crate) fn pick_effort(world: &mut World, name: &str) {
    let key = option_key(world, "efforts", name);
    click(world, &key);
}

/// Types `id` into the search and uses it as the model.
pub(crate) fn enter_model(world: &mut World, id: &str) {
    world.gesture(|app| app.type_text(id));
    let key = option_key(world, "found", &format!("Use “{id}”"));
    click(world, &key);
}

/// What the route button named by `key` shows: harness, model and effort.
pub(crate) fn route_value(world: &World, key: &str) -> String {
    world
        .screen()
        .get(Target::key(key))
        .value
        .unwrap_or_default()
}
