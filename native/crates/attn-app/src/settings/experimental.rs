use attn_protocol::go_values::{FEATURES, Feature};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, Section, SettingRow};

use super::brout;
use super::controls::{feature_note, feature_switch};
use crate::{State, setting};

pub(crate) const CHROMIUM_ENGINE: &str = "browser_chromium_engine";

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let experimental: Vec<&Feature> = FEATURES
        .iter()
        .filter(|f| f.stage == "experimental")
        .collect();
    let mut groups: Vec<&str> = Vec::new();
    for feature in &experimental {
        if !groups.contains(&feature.group) {
            groups.push(feature.group);
        }
    }
    groups
        .into_iter()
        .map(|group| {
            let features: Vec<&Feature> = experimental
                .iter()
                .copied()
                .filter(|f| f.group == group)
                .collect();
            let on = features
                .iter()
                .filter(|f| setting::on(&state.facts.settings, f.key))
                .count();
            Section::new(format!("settings.feature-group.{group}"), group)
                .aside(format!("{on} of {} on", features.len()))
                .push_all(features.into_iter().flat_map(|feature| {
                    let below = match feature.key {
                        "attention_supervisor" => brout::decides_with(state, t),
                        "browser_chromium_enabled" => chromium_engine(state, t),
                        _ => Vec::new(),
                    };
                    std::iter::once(flag(state, feature, t)).chain(below)
                }))
                .build(t)
        })
        .collect()
}

fn flag(state: &State, feature: &Feature, t: &Tokens) -> Block {
    SettingRow::new(
        format!("settings.flag.{}", feature.key),
        feature.name,
        feature.summary,
        feature_switch(state, feature.key, attn_ui::system::Beside::Nothing, t),
    )
    .note(feature_note(state, feature.key, t))
    .build(t)
}

fn chromium_engine(state: &State, t: &Tokens) -> Vec<Block> {
    if !setting::on(&state.facts.settings, "browser_chromium_enabled") {
        return Vec::new();
    }
    let settings = crate::machine::settings(&state.facts);
    let engine = settings
        .get(CHROMIUM_ENGINE)
        .map(String::as_str)
        .unwrap_or_default();
    let key = "settings.chromium.engine";
    let notice = match engine {
        "downloading" => Notice::info(key, "Downloading the Chromium engine…"),
        "ready" => Notice::info(
            key,
            "The Chromium engine is downloaded. Pages do not run on it yet.",
        ),
        "unavailable" => Notice::info(key, "attn has no Chromium engine for this machine."),
        _ => match engine.strip_prefix("failed: ") {
            Some(why) => Notice::error(
                key,
                format!(
                    "The Chromium engine did not download: {why}. Turn Chromium off and on to try again."
                ),
            ),
            None => return Vec::new(),
        },
    };
    vec![notice.build(t)]
}
