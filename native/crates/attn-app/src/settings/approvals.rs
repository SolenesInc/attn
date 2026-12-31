use attn_protocol::ApprovalRule;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, Notice, SettingGroup, SettingItem, Status};
use attn_ui::system::{Button, Size};
use rune::Tx;

use crate::State;
use crate::chat::rules;
use crate::sidebar::queue::epoch_ms;

fn shown(state: &State) -> bool {
    super::is_open(state) && state.window.settings.section == super::Section::Approvals
}

pub(super) fn arrive(state: &mut State, tx: &mut Tx) {
    if shown(state) {
        rules::read(state, tx);
    }
}

pub(super) fn follow(state: &mut State, tx: &mut Tx) {
    if shown(state) {
        rules::ensure(state, tx);
    }
}

fn chat_name(state: &State, session: &attn_protocol::SessionID) -> String {
    (state.facts.sessions.iter())
        .find(|s| &s.id == session)
        .map_or_else(
            || "a closed chat".to_owned(),
            |s| crate::sidebar::model::display_name(s, &state.facts.harnesses),
        )
}

fn when(at: &str) -> String {
    epoch_ms(at).map_or_else(|| at.to_owned(), crate::calendar::date_time)
}

fn rule_row(state: &State, rule: &ApprovalRule, t: &Tokens) -> SettingItem {
    let scope = match rule.scope.as_str() {
        "always" => "Always, in every chat",
        _ => "This session",
    };
    let copy = format!(
        "{} · {scope} · made in {} · {}",
        rule.tool,
        chat_name(state, &rule.made_in),
        when(&rule.made_at)
    );
    let title = rules::pattern_words(&rule.tool, &rule.pattern);
    let key = format!("settings.approvals.rule.{}", rule.id);
    let id = rule.id.clone();
    SettingItem::item(key.clone(), title)
        .subtitle_keyed(format!("{key}.copy"), copy, t)
        .actions([Button::new("Revoke")
            .size(Size::Compact)
            .on_press(move |state: &mut State, tx: &mut Tx| {
                rules::revoke(state, None, vec![id.clone()], tx)
            })
            .build(t)
            .key(format!("{key}.revoke"))
            .into()])
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let Some(held) = rules::held(state) else {
        let block = match rules::error(state) {
            Some(error) => Notice::warn("settings.approvals.error", error.to_owned())
                .action(
                    Button::new("Try again")
                        .on_press(rules::read)
                        .build(t)
                        .key("settings.approvals.try-again"),
                )
                .build(t),
            None => Status::new("settings.approvals.loading", "Reading the rules…", true).build(t),
        };
        return vec![
            SettingGroup::new("settings.block.approvals", "Rules")
                .row(SettingItem::block("settings.approvals.state", block))
                .build(t),
        ];
    };
    let group = SettingGroup::new("settings.block.approvals", "Rules")
        .description("Matching calls run without asking. Revoked calls ask again, except on YOLO.")
        .list_keyed("settings.approvals.list", "Rules");
    let group = if held.is_empty() {
        group.row(SettingItem::empty(
            "settings.approvals.empty",
            "No approval rules.",
        ))
    } else {
        group.rows(held.iter().map(|rule| rule_row(state, rule, t)))
    };
    vec![group.build(t)]
}
