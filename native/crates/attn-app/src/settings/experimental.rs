use attn_protocol::go_values::{FEATURES, Feature};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, SettingGroup, SettingItem};

use super::controls::{feature_note, feature_switch};
use crate::{State, setting};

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
            SettingGroup::new(format!("settings.feature-group.{group}"), group)
                .aside(format!("{on} of {} on", features.len()))
                .rows(features.into_iter().map(|feature| flag(state, feature, t)))
                .build(t)
        })
        .collect()
}

fn flag(state: &State, feature: &Feature, t: &Tokens) -> SettingItem {
    SettingItem::new(
        format!("settings.flag.{}", feature.key),
        feature.name,
        feature_switch(state, feature.key, attn_ui::system::Beside::Nothing, t),
    )
    .copy(feature.summary)
    .note(feature_note(state, feature.key, t))
}
