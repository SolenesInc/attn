use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::Harness;

use crate::harness::catalog;
pub(crate) use crate::harness::catalog::{Availability, TERMINAL};

/// The launcher's Chat entry: a chat on the new chat default, which names no harness.
pub(crate) const CHAT: &str = "chat";

pub(crate) const LAUNCHER_LISTS: &str = "launcher_lists";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Lists {
    #[default]
    ClisAndChat,
    All,
    Chat,
    Clis,
}

impl Lists {
    pub(crate) const fn value(self) -> &'static str {
        match self {
            Lists::ClisAndChat => "clis_and_chat",
            Lists::All => "all",
            Lists::Chat => "chat",
            Lists::Clis => "clis",
        }
    }

    pub(crate) fn saved(settings: &BTreeMap<String, String>) -> Lists {
        let saved = settings.get(LAUNCHER_LISTS).map(String::as_str);
        [Lists::All, Lists::Chat, Lists::Clis]
            .into_iter()
            .find(|lists| Some(lists.value()) == saved)
            .unwrap_or_default()
    }

    pub(crate) fn in_force(state: &crate::State) -> Lists {
        let runs_a_chat =
            |h: &Harness| catalog::adapter(h, catalog::CHAT_KIND).is_some_and(|a| a.offered);
        if state.facts.harnesses.iter().any(runs_a_chat) {
            Lists::saved(&state.facts.settings)
        } else {
            Lists::Clis
        }
    }

    fn holds(self, entry: Entry) -> bool {
        match self {
            Lists::All => true,
            Lists::ClisAndChat => entry != Entry::ChatHarness,
            Lists::Chat => entry != Entry::Cli,
            Lists::Clis => entry == Entry::Cli,
        }
    }

    fn opens(self, harness: &Harness) -> &'static str {
        match self {
            Lists::Chat => catalog::CHAT_KIND,
            _ => catalog::new_session_kind(harness),
        }
    }

    pub(crate) fn installed(self, harnesses: &[Harness]) -> impl Iterator<Item = &Harness> {
        (harnesses.iter()).filter(move |h| {
            catalog::adapter(h, self.opens(h)).is_some_and(attn_protocol::HarnessAdapter::available)
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Cli,
    ChatHarness,
    Chat,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Agents {
    availability: BTreeMap<String, Availability>,
    order: Vec<String>,
    lists: Lists,
    chats: BTreeSet<String>,
    unlisted: BTreeSet<String>,
}

impl Agents {
    pub(crate) fn from_catalog(harnesses: &[Harness], lists: Lists) -> Agents {
        use crate::harness::catalog::{CHAT_KIND, adapter, normalize};
        let offers = |h: &Harness, kind| adapter(h, kind).is_some_and(|a| a.offered);
        let mut availability = BTreeMap::new();
        let mut order = Vec::new();
        for h in harnesses.iter().filter(|h| offers(h, lists.opens(h))) {
            let id = normalize(&h.id);
            if id.is_empty() || id == TERMINAL || id == CHAT {
                continue;
            }
            if !availability.contains_key(&id) {
                order.push(id.clone());
            }
            availability.insert(id, catalog::availability_as(h, lists.opens(h)));
        }
        availability.insert(TERMINAL.into(), Availability::Available);
        if harnesses.iter().any(|h| offers(h, CHAT_KIND)) {
            availability.insert(CHAT.into(), Availability::Available);
            order.push(CHAT.into());
        }
        Agents {
            availability,
            order,
            lists,
            chats: (harnesses.iter())
                .filter(|h| lists.opens(h) == CHAT_KIND)
                .map(|h| normalize(&h.id))
                .collect(),
            unlisted: BTreeSet::new(),
        }
    }

    pub(crate) fn only_listed(mut self) -> Agents {
        let unlisted: BTreeSet<String> = (self.availability.keys())
            .filter(|id| *id != TERMINAL && !self.lists.holds(self.entry(id)))
            .cloned()
            .collect();
        self.availability.retain(|id, _| !unlisted.contains(id));
        self.order.retain(|id| !unlisted.contains(id));
        self.unlisted = unlisted;
        self
    }

    pub(crate) fn entry(&self, agent: &str) -> Entry {
        if agent == CHAT {
            Entry::Chat
        } else if self.chats.contains(agent) {
            Entry::ChatHarness
        } else {
            Entry::Cli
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
        for entry in [Entry::Cli, Entry::ChatHarness, Entry::Chat] {
            for agent in self.order.iter().chain(rest.iter().copied()) {
                if self.entry(agent) == entry && !listed.contains(agent) {
                    listed.push(agent.clone());
                }
            }
        }
        listed
    }

    pub(crate) fn resolve(&self, preferred: &str) -> String {
        let preferred = crate::harness::catalog::normalize(preferred);
        if self.selectable(&preferred) {
            preferred
        } else if self.selectable(CHAT)
            && (self.unlisted.contains(&preferred) || self.lists == Lists::Chat)
        {
            CHAT.to_owned()
        } else {
            String::new()
        }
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
    match crate::harness::catalog::normalize(agent).as_str() {
        TERMINAL => "Terminal".into(),
        CHAT => "Chat".into(),
        _ => crate::harness::catalog::name(harnesses, agent),
    }
}

pub(crate) fn kind_of(state: &crate::State, agent: &str) -> Option<&'static str> {
    catalog::by_id(&state.facts.harnesses, agent).map(|h| Lists::in_force(state).opens(h))
}

pub(crate) fn takes_yolo(state: &crate::State, agent: &str) -> bool {
    catalog::by_id(&state.facts.harnesses, agent)
        .and_then(|h| catalog::adapter(h, Lists::in_force(state).opens(h)))
        .is_some_and(|a| a.options.yolo)
}

pub(crate) fn no_yolo(state: &crate::State, agent: &str) -> String {
    if agent == CHAT || kind_of(state, agent) == Some(catalog::CHAT_KIND) {
        return "Pick the permission mode in the chat".to_owned();
    }
    format!(
        "{} does not support yolo mode",
        catalog::name(&state.facts.harnesses, agent)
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
