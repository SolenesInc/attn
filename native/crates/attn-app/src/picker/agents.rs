use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::Harness;

use crate::State;
use crate::harness::catalog;
pub(crate) use crate::harness::catalog::{Availability, TERMINAL};

pub(crate) const LAUNCHER_LISTS: &str = "launcher_lists";
const NEW_CHAT_HARNESS: &str = "new_chat_harness";

/// What the launcher starts a harness as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Runs {
    Cli,
    Chat,
}

impl Runs {
    pub(crate) const fn kind(self) -> &'static str {
        match self {
            Runs::Cli => catalog::TERMINAL_KIND,
            Runs::Chat => catalog::CHAT_KIND,
        }
    }

    pub(crate) fn of_kind(kind: &str) -> Runs {
        match kind {
            catalog::CHAT_KIND => Runs::Chat,
            _ => Runs::Cli,
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Runs::Cli => "CLI",
            Runs::Chat => "Chat",
        }
    }

    fn offered_by(self, harness: &Harness) -> bool {
        catalog::adapter(harness, self.kind()).is_some_and(|a| a.offered)
    }

    pub(crate) fn offered(self, state: &State) -> bool {
        (state.facts.harnesses.iter()).any(|h| self.offered_by(h))
    }

    pub(crate) fn installed(self, harnesses: &[Harness]) -> impl Iterator<Item = &Harness> {
        (harnesses.iter()).filter(move |h| {
            catalog::adapter(h, self.kind()).is_some_and(attn_protocol::HarnessAdapter::available)
        })
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Lists {
    #[default]
    ClisFirst,
    ChatsFirst,
    Clis,
    Chats,
}

impl Lists {
    pub(crate) const fn value(self) -> &'static str {
        match self {
            Lists::ClisFirst => "clis_first",
            Lists::ChatsFirst => "chats_first",
            Lists::Clis => "clis",
            Lists::Chats => "chats",
        }
    }

    pub(crate) fn saved(settings: &BTreeMap<String, String>) -> Lists {
        let saved = settings.get(LAUNCHER_LISTS).map(String::as_str);
        [Lists::ChatsFirst, Lists::Clis, Lists::Chats]
            .into_iter()
            .find(|lists| Some(lists.value()) == saved)
            .unwrap_or_default()
    }

    /// What the launcher starts, the one it opens on first.
    fn runs(self) -> &'static [Runs] {
        match self {
            Lists::ClisFirst => &[Runs::Cli, Runs::Chat],
            Lists::ChatsFirst => &[Runs::Chat, Runs::Cli],
            Lists::Clis => &[Runs::Cli],
            Lists::Chats => &[Runs::Chat],
        }
    }

    /// [`Self::runs`] of the saved setting, without what no harness offers.
    pub(crate) fn shown(state: &State) -> Vec<Runs> {
        let saved = Lists::saved(&state.facts.settings).runs();
        let shown: Vec<Runs> = (saved.iter().copied())
            .filter(|runs| runs.offered(state))
            .collect();
        if shown.is_empty() {
            vec![Runs::Cli]
        } else {
            shown
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Agents {
    pub(crate) runs: Runs,
    availability: BTreeMap<String, Availability>,
    order: Vec<String>,
}

impl Agents {
    pub(crate) fn from_catalog(harnesses: &[Harness], runs: Runs) -> Agents {
        let mut availability = BTreeMap::new();
        let mut order = Vec::new();
        for h in harnesses.iter().filter(|h| runs.offered_by(h)) {
            let id = catalog::normalize(&h.id);
            if id.is_empty() || id == TERMINAL {
                continue;
            }
            if !availability.contains_key(&id) {
                order.push(id.clone());
            }
            availability.insert(id, catalog::availability_as(h, runs.kind()));
        }
        Agents {
            runs,
            availability,
            order,
        }
    }

    pub(crate) fn with_installed(mut self, installed: impl IntoIterator<Item = String>) -> Agents {
        for agent in installed {
            let id = catalog::normalize(&agent);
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
            .get(&catalog::normalize(agent))
            .copied()
            .unwrap_or(Availability::Unavailable)
    }

    pub(crate) fn selectable(&self, agent: &str) -> bool {
        self.of(agent) != Availability::Unavailable
    }

    pub(crate) fn listed(&self, loaded: bool) -> Vec<String> {
        if !loaded {
            return Vec::new();
        }
        let elsewhere = (self.availability.keys()).filter(|id| !self.order.contains(id));
        self.order.iter().chain(elsewhere).cloned().collect()
    }

    /// `picked` where it can start. With no pick, a chat takes the first harness that can.
    pub(crate) fn resolve(&self, picked: &str) -> String {
        let picked = catalog::normalize(picked);
        if self.selectable(&picked) {
            return picked;
        }
        if picked.is_empty() && self.runs == Runs::Chat {
            let first = (self.listed(true).into_iter()).find(|id| self.selectable(id));
            return first.unwrap_or_default();
        }
        String::new()
    }
}

pub(crate) fn choose_one() -> String {
    let keys = if attn_ui::platform() == rune::KeyPlatform::Mac {
        "⌥1–⌥9"
    } else {
        "Alt+1–Alt+9"
    };
    format!("Choose a harness ({keys})")
}

pub(crate) fn named(harnesses: &[Harness], agent: &str) -> String {
    match catalog::normalize(agent).as_str() {
        TERMINAL => "Terminal".into(),
        _ => catalog::name(harnesses, agent),
    }
}

/// The harness a new chat starts on when its launch names none, as the daemon reports it.
pub(crate) fn new_chat_harness(settings: &BTreeMap<String, String>) -> String {
    catalog::normalize(settings.get(NEW_CHAT_HARNESS).map_or("", String::as_str))
}

/// How the launch names `agent`: a chat on the new-chat default names no harness, so it also
/// takes the default's model and effort.
pub(crate) fn launched_as(state: &State, kind: Option<&str>, agent: &str) -> String {
    let default = new_chat_harness(&state.facts.settings);
    if kind == Some(catalog::CHAT_KIND) && catalog::normalize(agent) == default {
        String::new()
    } else {
        agent.to_owned()
    }
}

pub(crate) fn takes_yolo(state: &State, runs: Runs, agent: &str) -> bool {
    catalog::by_id(&state.facts.harnesses, agent)
        .and_then(|h| catalog::adapter(h, runs.kind()))
        .is_some_and(|a| a.options.yolo)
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
