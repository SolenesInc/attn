#[cfg(test)]
use std::collections::BTreeMap;

use attn_ui::Tokens;
use attn_ui::blocks::{Block, SettingRow, Status};
use attn_ui::system::{Beside, Segment, Segmented, switch};
use rune::Tx;

use super::autosave::{self, Codec};
use super::controls;
use crate::State;

pub(super) const ROLES: &str = "phone_push.roles";
pub(super) const ASKS_ALWAYS: &str = "phone_push.asks_always";

pub(super) fn fields() -> Vec<(String, Codec)> {
    vec![
        (ROLES.into(), autosave::PLAIN),
        (ASKS_ALWAYS.into(), autosave::PLAIN),
    ]
}

const NOTIFY: &[(&str, &str)] = &[
    ("all", "All agents"),
    ("roles", "Chosen roles"),
    ("none", "None"),
];

const ROLE_NAMES: &[(&str, &str)] = &[
    ("crew", "Chief & crew"),
    ("orchestrator", "Orchestrator"),
    ("builder", "Builder"),
    ("pathfinder", "Pathfinder"),
    ("prototyper", "Prototyper"),
    ("other", "Other agents"),
];

#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Notify {
    All,
    None,
    Roles(Vec<&'static str>),
}

fn current<'a>(state: &'a State, key: &str) -> Option<&'a str> {
    state
        .window
        .settings
        .autosave
        .field(key)
        .map(|field| field.draft.text.as_str())
        .or_else(|| state.facts.settings.get(key).map(String::as_str))
}

fn notify_value(raw: Option<&str>) -> Notify {
    match raw.map(str::trim) {
        None | Some("" | "all") => Notify::All,
        Some("none") => Notify::None,
        Some(list) => Notify::Roles(
            ROLE_NAMES
                .iter()
                .map(|&(role, _)| role)
                .filter(|role| list.split(',').any(|part| part.trim() == *role))
                .collect(),
        ),
    }
}

#[cfg(test)]
pub(super) fn notify(settings: &BTreeMap<String, String>) -> Notify {
    notify_value(settings.get(ROLES).map(String::as_str))
}

fn current_notify(state: &State) -> Notify {
    notify_value(current(state, ROLES))
}

fn current_asks_always(state: &State) -> bool {
    current(state, ASKS_ALWAYS).is_none_or(|v| v != "off")
}

fn choice_of(notify: &Notify) -> &'static str {
    match notify {
        Notify::All => "all",
        Notify::None => "none",
        Notify::Roles(_) => "roles",
    }
}

fn value(notify: &Notify) -> String {
    match notify {
        Notify::All => "all".to_owned(),
        Notify::None => "none".to_owned(),
        Notify::Roles(roles) if roles.is_empty() => "none".to_owned(),
        Notify::Roles(roles) => roles.join(","),
    }
}

fn choose(state: &mut State, chosen: &'static str, tx: &mut Tx) {
    if chosen == choice_of(&current_notify(state)) {
        return;
    }
    let notify = match chosen {
        "none" => Notify::None,
        "roles" => Notify::Roles(ROLE_NAMES.iter().map(|&(role, _)| role).collect()),
        _ => Notify::All,
    };
    autosave::apply(state, ROLES, &value(&notify), tx);
}

fn toggled(roles: &[&'static str], role: &'static str) -> Notify {
    let next: Vec<&'static str> = ROLE_NAMES
        .iter()
        .map(|&(r, _)| r)
        .filter(|&r| (r == role) != roles.contains(&r))
        .collect();
    Notify::Roles(next)
}

fn toggle_role(state: &mut State, role: &'static str, tx: &mut Tx) {
    let Notify::Roles(roles) = current_notify(state) else {
        return;
    };
    let next = value(&toggled(&roles, role));
    autosave::apply(state, ROLES, &next, tx);
}

fn toggle_asks_always(state: &mut State, tx: &mut Tx) {
    let next = if current_asks_always(state) {
        "off"
    } else {
        "on"
    };
    autosave::apply(state, ASKS_ALWAYS, next, tx);
}

pub(super) fn rows(state: &State, profile_id: &str, t: &Tokens) -> Vec<Block> {
    if !state.facts.profile_settings_ready {
        return vec![
            Status::new(
                format!("settings.phones.{profile_id}.loading"),
                "Loading notification rules…",
                true,
            )
            .build(t),
        ];
    }
    let notify = current_notify(state);
    let chosen = choice_of(&notify);
    let mut rows = vec![
        SettingRow::new(
            format!("settings.phones.{profile_id}.notify"),
            "Which agents notify".to_owned(),
            "A session's own phone notification setting, from its menu, overrides this.".to_owned(),
            Segmented::new(format!("settings.choice.{ROLES}"), "Which agents notify")
                .options(NOTIFY.iter().map(|&(value, name)| {
                    Segment::new(format!("settings.choice.{ROLES}.{value}"), name)
                        .chosen(value == chosen)
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| choose(state, value, tx))
                }))
                .build(t),
        )
        .note(controls::refusal_beside(
            state,
            ROLES,
            format!("settings.choice.{ROLES}"),
            t,
        ))
        .build(t),
    ];
    if let Notify::Roles(roles) = &notify {
        rows.extend(ROLE_NAMES.iter().map(|&(role, name)| {
            let on = roles.contains(&role);
            SettingRow::new(
                format!("settings.phones.{profile_id}.role.{role}"),
                name.to_owned(),
                String::new(),
                switch(
                    format!("settings.switch.{ROLES}.{role}"),
                    name,
                    on,
                    Beside::Nothing,
                    false,
                    t,
                    move |state: &mut State, tx: &mut Tx| toggle_role(state, role, tx),
                ),
            )
            .build(t)
        }));
    }
    let asks_always = current_asks_always(state);
    let title = "Always notify asks";
    rows.push(
        SettingRow::new(
            format!("settings.phones.{profile_id}.asks_always"),
            title.to_owned(),
            "An agent's question reaches your phones even when its role is left out.".to_owned(),
            switch(
                format!("settings.switch.{ASKS_ALWAYS}"),
                title,
                asks_always,
                Beside::Nothing,
                false,
                t,
                toggle_asks_always,
            ),
        )
        .note(controls::refusal_beside(
            state,
            ASKS_ALWAYS,
            format!("settings.switch.{ASKS_ALWAYS}"),
            t,
        ))
        .build(t),
    );
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(roles: &str) -> BTreeMap<String, String> {
        BTreeMap::from([(ROLES.to_owned(), roles.to_owned())])
    }

    #[test]
    fn reads_and_writes_the_daemons_values() {
        assert_eq!(notify(&BTreeMap::new()), Notify::All);
        assert_eq!(notify(&settings("none")), Notify::None);
        assert_eq!(
            notify(&settings("builder,crew")),
            Notify::Roles(vec!["crew", "builder"])
        );
        assert_eq!(value(&toggled(&["crew", "builder"], "crew")), "builder");
        assert_eq!(value(&toggled(&["builder"], "builder")), "none");
        assert_eq!(value(&toggled(&["builder"], "other")), "builder,other");
    }
}
