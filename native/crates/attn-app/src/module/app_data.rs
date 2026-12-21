use std::collections::{BTreeMap, HashMap};

use attn_client::{Facts, Notifications};
use attn_protocol::Session;
use attn_tile::Data;

use crate::{Action, Keymap};

fn map<const N: usize>(fields: [(&str, Data); N]) -> Data {
    Data::Map(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

/// The agents in the current desktop's tiles on screen, and the one the person acts on.
pub(super) fn shown(on_screen: Option<&str>, tiles: &[String]) -> BTreeMap<String, Data> {
    let mut shown: BTreeMap<String, Data> = (tiles.iter())
        .map(|id| {
            (
                id.clone(),
                map([("on_screen", Data::Bool(Some(id.as_str()) == on_screen))]),
            )
        })
        .collect();
    if let Some(id) = on_screen {
        shown
            .entry(id.to_owned())
            .or_insert_with(|| map([("on_screen", Data::Bool(true))]));
    }
    shown
}

pub(super) fn app(facts: &Facts) -> BTreeMap<String, Data> {
    let release = attn_protocol::go_values::WHATS_NEW_RELEASE;
    let dismissed = facts
        .settings
        .get("whats_new.dismissed")
        .map(String::as_str)
        == Some(release);
    BTreeMap::from([
        ("name".to_owned(), Data::from("attn")),
        ("tagline".to_owned(), Data::from("attention hub")),
        ("whats_new_release".to_owned(), Data::from(release)),
        (
            "whats_new_banner".to_owned(),
            Data::from(attn_protocol::go_values::WHATS_NEW_BANNER),
        ),
        ("whats_new_dismissed".to_owned(), Data::Bool(dismissed)),
    ])
}

pub(super) fn notifications(n: &Notifications) -> BTreeMap<String, Data> {
    let mut fed = BTreeMap::from([
        ("unread".to_owned(), Data::Integer(i64::from(n.unread))),
        (
            "critical".to_owned(),
            Data::Integer(i64::from(n.unread_critical)),
        ),
    ]);
    if let Some(title) = &n.critical_title {
        fed.insert("critical_title".to_owned(), Data::from(title.as_str()));
    }
    fed
}

pub(super) fn drag(drag: Option<&(String, Option<String>)>) -> BTreeMap<String, Data> {
    let Some((from, to)) = drag else {
        return BTreeMap::new();
    };
    let mut fed = BTreeMap::from([("from".to_owned(), Data::from(from.as_str()))]);
    if let Some(to) = to {
        fed.insert("to".to_owned(), Data::from(to.as_str()));
    }
    fed
}

/// The phones paired with this profile, by device id.
pub(super) fn phones(facts: &Facts) -> BTreeMap<String, Data> {
    let Some(phones) = facts.phones.as_ref().as_ref() else {
        return BTreeMap::new();
    };
    (phones.pairings.iter())
        .filter(|p| super::in_profile(facts, &p.profile_id))
        .map(|p| {
            let fields = map([
                ("name", Data::from(p.name.as_str())),
                ("connected", Data::Bool(p.connected)),
            ]);
            (p.device_id.clone(), fields)
        })
        .collect()
}

pub(super) fn crew(facts: &Facts) -> BTreeMap<String, Data> {
    (facts.crew.iter())
        .filter(|m| super::in_profile(facts, &m.profile_id))
        .map(|m| {
            let mut fields = BTreeMap::from([
                ("name".to_owned(), Data::from(m.name.as_str())),
                ("chief".to_owned(), Data::Bool(m.chief == Some(true))),
            ]);
            if let Some(session) = m.binding_session.as_deref().filter(|s| !s.is_empty()) {
                fields.insert("session".to_owned(), Data::from(session));
            }
            (m.id.clone(), Data::Map(fields))
        })
        .collect()
}

pub(super) fn programs(facts: &Facts) -> BTreeMap<String, Data> {
    (facts.module_programs.iter())
        .flat_map(|(module, programs)| {
            programs.iter().map(move |(program, state)| {
                (
                    format!("{module}/{program}"),
                    map([
                        ("module", Data::from(module.as_str())),
                        ("program", Data::from(program.as_str())),
                        ("state", Data::from(state.as_str())),
                    ]),
                )
            })
        })
        .collect()
}

pub(super) fn harnesses(facts: &Facts) -> BTreeMap<String, Data> {
    (facts.harnesses.iter())
        .map(|h| (h.id.clone(), map([("name", Data::from(h.name.as_str()))])))
        .collect()
}

/// Each bound action's keys as attn's menus write them, by action id.
pub(super) fn keys(keymap: &Keymap) -> BTreeMap<String, Data> {
    (Action::ALL.iter())
        .filter_map(|action| {
            let binding = keymap.binding(action)?;
            Some((
                action.id().to_owned(),
                Data::from(keymap.label(binding).as_str()),
            ))
        })
        .collect()
}

/// The automation that started each agent, itself or through the agents that delegated to it.
pub(super) fn runs(facts: &Facts, mine: &[&Session]) -> BTreeMap<String, Data> {
    let by_id: HashMap<&str, &Session> =
        facts.sessions.iter().map(|s| (s.id.as_str(), s)).collect();
    (mine.iter())
        .filter_map(|s| {
            let automation = crate::automations::runs::started_by(s, &by_id)?;
            Some((
                s.id.clone(),
                map([
                    (
                        "automation",
                        Data::from(automation.definition_name.as_str()),
                    ),
                    ("definition", Data::Integer(automation.definition_id)),
                    (
                        "superseded",
                        Data::Bool(automation.superseded == Some(true)),
                    ),
                ]),
            ))
        })
        .collect()
}
