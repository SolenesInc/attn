//! Which agents of the profile shown notify its phones: all, none or chosen roles, and whether
//! asks notify from any agent.

use std::collections::BTreeMap;

use attn_ui::Tokens;
use attn_ui::blocks::{Block, SettingRow};
use attn_ui::system::{Beside, Segment, Segmented, switch};
use rune::Tx;

use super::autosave;
use crate::State;

pub(super) const ROLES: &str = "phone_push.roles";
pub(super) const ASKS_ALWAYS: &str = "phone_push.asks_always";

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

pub(super) fn notify(settings: &BTreeMap<String, String>) -> Notify {
    match settings.get(ROLES).map(|v| v.trim()) {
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

fn value(notify: &Notify) -> String {
    match notify {
        Notify::All => "all".to_owned(),
        Notify::None => "none".to_owned(),
        Notify::Roles(roles) if roles.is_empty() => "none".to_owned(),
        Notify::Roles(roles) => roles.join(","),
    }
}

fn choose(state: &mut State, chosen: &'static str, tx: &mut Tx) {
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

pub(super) fn rows(state: &State, profile_id: &str, t: &Tokens) -> Vec<Block> {
    let settings = &state.facts.settings;
    let notify = notify(settings);
    let chosen = match notify {
        Notify::All => "all",
        Notify::None => "none",
        Notify::Roles(_) => "roles",
    };
    let mut rows = vec![
        SettingRow::new(
            format!("settings.phones.{profile_id}.notify"),
            "Which agents notify".to_owned(),
            "A session's own phone notification setting, from its menu, overrides this.".to_owned(),
            Segmented::new(format!("settings.choice.{ROLES}"), "Which agents notify")
                .options(NOTIFY.iter().map(|&(value, name)| {
                    Segment::new(format!("settings.choice.{ROLES}.{value}"), name)
                        .chosen(value == chosen)
                        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                            if value != chosen {
                                choose(state, value, tx)
                            }
                        })
                }))
                .build(t),
        )
        .build(t),
    ];
    if let Notify::Roles(roles) = &notify {
        rows.extend(ROLE_NAMES.iter().map(|&(role, name)| {
            let on = roles.contains(&role);
            let next = value(&toggled(roles, role));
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
                    move |state: &mut State, tx: &mut Tx| autosave::apply(state, ROLES, &next, tx),
                ),
            )
            .build(t)
        }));
    }
    let asks_always = settings.get(ASKS_ALWAYS).is_none_or(|v| v != "off");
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
                move |state: &mut State, tx: &mut Tx| {
                    autosave::apply(
                        state,
                        ASKS_ALWAYS,
                        if asks_always { "off" } else { "on" },
                        tx,
                    )
                },
            ),
        )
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
