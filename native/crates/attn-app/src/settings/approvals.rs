use attn_protocol::ApprovalRule;
use attn_ui::Tokens;
use attn_ui::blocks::{Block, List, Notice, Prose, Section, Status};
use attn_ui::system::{Button, ListRow, Reveal, Size};
use rune::{El, Tx};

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

fn chat_name(state: &State, session: &str) -> String {
    (state.facts.sessions.iter())
        .find(|s| s.id == session)
        .map_or_else(
            || "a closed chat".to_owned(),
            |s| crate::sidebar::model::display_name(s, &state.facts.harnesses),
        )
}

fn when(at: &str) -> String {
    epoch_ms(at).map_or_else(|| at.to_owned(), crate::calendar::date_time)
}

fn rule_row(state: &State, rule: &ApprovalRule, t: &Tokens) -> El {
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
    ListRow::new(key.clone(), title.clone())
        .still()
        .wrap()
        .title(title)
        .subtitle_keyed(format!("{key}.copy"), copy, t)
        .controls(
            [Button::new("Revoke")
                .size(Size::Compact)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    rules::revoke(state, vec![id.clone()], tx)
                })
                .build(t)
                .key(format!("{key}.revoke"))
                .into()],
            Reveal::Always,
        )
        .build(t)
}

pub(super) fn page(state: &State, t: &Tokens) -> Vec<Block> {
    let Some(held) = rules::held(state) else {
        return vec![match rules::error(state) {
            Some(error) => Notice::warn("settings.approvals.error", error.to_owned())
                .action(
                    Button::new("Try again")
                        .on_press_tx(rules::read)
                        .build(t)
                        .key("settings.approvals.try-again"),
                )
                .build(t),
            None => Status::new("settings.approvals.loading", "Reading the rules…", true).build(t),
        }];
    };
    let section = Section::new("settings.block.approvals", "Rules").description(
        "Each rule lets a chat's agent make the calls it matches without asking. After you revoke one, those calls ask again, except in a chat on YOLO.",
    );
    let section = if held.is_empty() {
        section.push(
            Prose::empty(
                "settings.approvals.empty",
                "No rules. Answering a card with This session or Always makes one.",
            )
            .build(t),
        )
    } else {
        section.push(
            List::new("settings.approvals.list", "Rules")
                .rows(held.iter().map(|rule| rule_row(state, rule, t)))
                .build(t),
        )
    };
    vec![section.build(t)]
}
