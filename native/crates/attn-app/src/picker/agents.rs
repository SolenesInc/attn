use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::Harness;

pub(crate) use crate::harness::catalog::{Availability, TERMINAL};

/// The launcher's Chat entry: a chat on the new chat default, which names no harness.
pub(crate) const CHAT: &str = "chat";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Agents {
    availability: BTreeMap<String, Availability>,
    order: Vec<String>,
}

impl Agents {
    pub(crate) fn from_catalog(harnesses: &[Harness]) -> Agents {
        use crate::harness::catalog::{CHAT_KIND, TERMINAL_KIND, adapter, normalize};
        let offers = |h: &Harness, kind| adapter(h, kind).is_some_and(|a| a.offered);
        let mut availability = BTreeMap::new();
        let mut order = Vec::new();
        for h in harnesses.iter().filter(|h| offers(h, TERMINAL_KIND)) {
            let id = normalize(&h.id);
            if id.is_empty() || id == TERMINAL || id == CHAT {
                continue;
            }
            if !availability.contains_key(&id) {
                order.push(id.clone());
            }
            availability.insert(id, crate::harness::catalog::availability(h));
        }
        availability.insert(TERMINAL.into(), Availability::Available);
        if harnesses.iter().any(|h| offers(h, CHAT_KIND)) {
            availability.insert(CHAT.into(), Availability::Available);
            order.push(CHAT.into());
        }
        Agents {
            availability,
            order,
        }
    }

    pub(crate) fn everywhere(agent: &str) -> bool {
        agent == TERMINAL || agent == CHAT
    }

    pub(crate) fn with_installed(mut self, installed: impl IntoIterator<Item = String>) -> Agents {
        for agent in installed {
            let id = crate::harness::catalog::normalize(&agent);
            if id.is_empty() {
                continue;
            }
            if self.of(&id) != Availability::Checking {
                self.availability.insert(id, Availability::Available);
            }
        }
        self
    }

    pub(crate) fn ids(&self) -> impl Iterator<Item = &String> {
        self.availability.keys()
    }

    pub(crate) fn installed(&self) -> BTreeSet<String> {
        self.availability
            .keys()
            .filter(|id| self.selectable(id))
            .cloned()
            .collect()
    }

    pub(crate) fn of(&self, agent: &str) -> Availability {
        self.availability
            .get(&crate::harness::catalog::normalize(agent))
            .copied()
            .unwrap_or(Availability::Unavailable)
    }

    pub(crate) fn selectable(&self, agent: &str) -> bool {
        self.of(agent) != Availability::Unavailable
    }

    pub(crate) fn listed(&self, loaded: bool) -> Vec<String> {
        let mut listed = vec![TERMINAL.to_owned()];
        if !loaded {
            return listed;
        }
        let mut rest: Vec<&String> = self
            .availability
            .keys()
            .filter(|k| *k != TERMINAL && !self.order.contains(k))
            .collect();
        rest.sort();
        let harnesses = self.order.iter().filter(|a| *a != CHAT);
        let chat = self.order.iter().filter(|a| *a == CHAT);
        for agent in harnesses.chain(rest).chain(chat) {
            if !listed.contains(agent) {
                listed.push(agent.clone());
            }
        }
        listed
    }

    pub(crate) fn resolve(&self, preferred: &str) -> String {
        let preferred = crate::harness::catalog::normalize(preferred);
        if self.selectable(&preferred) {
            preferred
        } else {
            String::new()
        }
    }
}

pub(crate) fn choose_one() -> String {
    let keys = if rune::KeyPlatform::current() == rune::KeyPlatform::Mac {
        "⌥1–⌥9"
    } else {
        "Alt+1–Alt+9"
    };
    format!("Choose a harness ({keys})")
}

pub(crate) fn named(harnesses: &[Harness], agent: &str) -> String {
    match crate::harness::catalog::normalize(agent).as_str() {
        TERMINAL => "Terminal".into(),
        CHAT => "Chat".into(),
        _ => crate::harness::catalog::name(harnesses, agent),
    }
}

pub(crate) fn no_yolo(harnesses: &[Harness], agent: &str) -> String {
    format!(
        "{} does not support yolo mode",
        crate::harness::catalog::name(harnesses, agent)
    )
}

pub(crate) fn saved_yolo(settings: &BTreeMap<String, String>) -> bool {
    ["new_session_yolo_local", "new_session_yolo"]
        .iter()
        .find_map(
            |key| match settings.get(*key)?.trim().to_lowercase().as_str() {
                "true" => Some(true),
                "false" => Some(false),
                _ => None,
            },
        )
        .unwrap_or(false)
}
