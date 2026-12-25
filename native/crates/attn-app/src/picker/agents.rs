use std::collections::{BTreeMap, BTreeSet};

use attn_protocol::Harness;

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

    fn holds(self, entry: Entry) -> bool {
        match self {
            Lists::All => true,
            Lists::ClisAndChat => entry != Entry::ChatOnlyHarness,
            Lists::Chat => entry == Entry::Chat,
            Lists::Clis => entry == Entry::Cli,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Cli,
    ChatOnlyHarness,
    Chat,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Agents {
    availability: BTreeMap<String, Availability>,
    order: Vec<String>,
    chat_only: BTreeSet<String>,
    unlisted: BTreeSet<String>,
}

impl Agents {
    pub(crate) fn from_catalog(harnesses: &[Harness]) -> Agents {
        use crate::harness::catalog::{CHAT_KIND, adapter, new_session_kind, normalize, offered};
        let mut availability = BTreeMap::new();
        let mut order = Vec::new();
        for h in offered(harnesses) {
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
        let runs_chats = |h: &Harness| adapter(h, CHAT_KIND).is_some_and(|a| a.offered);
        if harnesses.iter().any(runs_chats) {
            availability.insert(CHAT.into(), Availability::Available);
            order.push(CHAT.into());
        }
        Agents {
            availability,
            order,
            chat_only: (harnesses.iter())
                .filter(|h| new_session_kind(h) == CHAT_KIND)
                .map(|h| normalize(&h.id))
                .collect(),
            unlisted: BTreeSet::new(),
        }
    }

    pub(crate) fn listing(mut self, lists: Lists) -> Agents {
        let lists = if self.selectable(CHAT) {
            lists
        } else {
            Lists::Clis
        };
        let unlisted: BTreeSet<String> = (self.availability.keys())
            .filter(|id| *id != TERMINAL && !lists.holds(self.entry(id)))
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
        } else if self.chat_only.contains(agent) {
            Entry::ChatOnlyHarness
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
        for entry in [Entry::Cli, Entry::ChatOnlyHarness, Entry::Chat] {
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
            && (self.unlisted.contains(&preferred)
                || self.availability.keys().all(|id| Agents::everywhere(id)))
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
