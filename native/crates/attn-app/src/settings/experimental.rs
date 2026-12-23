use attn_protocol::go_values::{FEATURES, Feature};
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, Section, SettingRow};

use super::controls::{feature_note, feature_switch, number_field};
use super::{brout, chrome, extensions, history, permissions};
use crate::browser::TileEngine;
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
            Section::new(format!("settings.feature-group.{group}"), group)
                .aside(format!("{on} of {} on", features.len()))
                .push_all(features.into_iter().flat_map(|feature| {
                    let below = match feature.key {
                        "attention_supervisor" => brout::decides_with(state, t),
                        "browser_chromium_enabled" => {
                            let mut below = chromium_engine(state, t);
                            below.extend(history::blocks(state, t));
                            below
                        }
                        "idle_worktree_cleanup_enabled" => vec![idle_days(state, t)],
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

pub(super) const WORKTREE_CLEANUP_IDLE_DAYS: &str = "worktree_cleanup_idle_days";

fn idle_days(state: &State, t: &Tokens) -> Block {
    SettingRow::new(
        "settings.row.worktree-cleanup-idle-days",
        "Idle days before cleanup",
        "How many days a worktree sits unused before the hourly sweep may remove it, from 1 to 365. 14 by default. It applies to merged worktrees too, with this feature off.",
        number_field(
            state,
            WORKTREE_CLEANUP_IDLE_DAYS,
            "Idle days before cleanup",
            "14",
            1.0,
            t,
        ),
    )
    .build(t)
}

fn chromium_engine(state: &State, t: &Tokens) -> Vec<Block> {
    let key = "settings.chromium.engine";
    let tiles = crate::browser::tile_engine(&state.shared);
    if !setting::on(&state.facts.settings, crate::browser::CHROMIUM) {
        return match tiles {
            Some(TileEngine::Chromium) => vec![
                Notice::info(
                    key,
                    "Browser tiles go back to WebKit when attn next starts.",
                )
                .build(t),
            ],
            _ => Vec::new(),
        };
    }
    let notice = match tiles {
        Some(TileEngine::Chromium) => {
            let running = Notice::info(key, "Browser tiles run on Chromium.").build(t);
            return std::iter::once(running)
                .chain(chrome::blocks(state, t))
                .chain(extensions::blocks(state, t))
                .chain(permissions::blocks(state, t))
                .collect();
        }
        Some(TileEngine::WebKit) => {
            Notice::info(key, "Browser tiles run on Chromium when attn next starts.")
        }
        Some(fallen_back) => match fallen_back.why_not_chromium() {
            Some(why) if fallen_back == TileEngine::NoEngine => Notice::info(key, why),
            Some(why) => Notice::error(key, why),
            None => return Vec::new(),
        },
        None => return Vec::new(),
    };
    vec![notice.build(t)]
}
