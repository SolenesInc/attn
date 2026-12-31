use std::collections::BTreeMap;

use attn_protocol::go_values::FEATURES;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Section {
    General,
    Desktop,
    Profiles,
    Browser,
    Hygiene,
    Agents,
    Chat,
    Approvals,
    Models,
    Decision,
    BackgroundAgents,
    Delegation,
    Skills,
    Costs,
    #[default]
    Connectivity,
    Machines,
    Phones,
    Senders,
    Plugins,
    Updates,
    Experimental,
    BackgroundTasks,
    EventBus,
    Analytics,
}

pub(crate) struct Item {
    pub(crate) section: Section,
    pub(crate) label: &'static str,
    pub(crate) description: &'static str,
    keywords: &'static str,
    pub(crate) feature: Option<&'static str>,
    shown_while: Option<&'static str>,
}

pub(crate) struct Group {
    pub(crate) label: &'static str,
    pub(crate) items: &'static [Item],
}

const fn item(
    section: Section,
    label: &'static str,
    description: &'static str,
    keywords: &'static str,
) -> Item {
    Item {
        section,
        label,
        description,
        keywords,
        feature: None,
        shown_while: None,
    }
}

const fn feature_item(
    section: Section,
    label: &'static str,
    feature: &'static str,
    keywords: &'static str,
) -> Item {
    Item {
        section,
        label,
        description: "",
        keywords,
        feature: Some(feature),
        shown_while: None,
    }
}

const fn part_of(feature: &'static str, item: Item) -> Item {
    Item {
        shown_while: Some(feature),
        ..item
    }
}

pub(crate) const GROUPS: &[Group] = &[
    Group {
        label: "attn",
        items: &[
            item(
                Section::General,
                "Appearance",
                "",
                "theme appearance app dark light system color scheme colour scheme catppuccin mocha frappe macchiato latte tokyo night custom colors overrides reset text size font size text scale zoom garden documents wide blocks tables diagrams pictures code width widths points narrow medium wide full id labels hint lantern name in place layout widths layout tile look islands flush rounded gaps narrowest tile width columns sidebar width overview hold keys walk vim keys reading scroll hjkl motion lists arrows delegation chain",
            ),
            item(
                Section::Desktop,
                "Files and locations",
                "",
                "files locations projects directory projects folder repositories worktrees roots notebook folder knowledge base journal location editor executable terminal nvim opening files file openers file types open with system app gallery player pictures videos pdf default module sent files tiles open markdown worktree cleanup worktree sweep idle worktrees idle days cleanup reclaim merged unfinished changes keep pin agent edits collab suggestions suggest apply notes",
            ),
            item(
                Section::Profiles,
                "Profiles",
                "",
                "profiles profile instructions rules directions guidance own for this profile same as every profile claude.md agents.md markdown text system prompt",
            ),
            item(
                Section::Browser,
                "Browser",
                "",
                "chromium browser tiles engine chrome webkit cef import from chrome import logins cookies sign-ins signed in chrome extensions web store 1password same as every profile own for this profile site permissions camera microphone browser history clear history address suggestions favorites",
            ),
            item(
                Section::Hygiene,
                "Attention queue",
                "",
                "muted repositories repos authors hide unmute hygiene auto-settle settle settles turn countdown sidebar attention queue quiet notifications show hidden sessions shared codex crew members crew member chief put the crew in the queue plays sounds sound sounds desktop audio chime cue alert volume pack subtle crisp system focus blurred approval error ask delegate",
            ),
        ],
    },
    Group {
        label: "Agents",
        items: &[
            item(
                Section::Agents,
                "Agents and models",
                "",
                "agents agent executables default session defaults new sessions configuration opencode terminals asks questions answer decisions drawer artifacts pages html publish web prototype mockup capabilities model effort pricing context window cap tokens compaction auto-approve unattended seeds waiting wait resume pull request pr comments ring quiet",
            ),
            part_of(
                "chat_agents_enabled",
                item(
                    Section::Chat,
                    "Chat",
                    "",
                    "chat new chats start on new chat default agent agents harness machine run model effort your name user connect providers key sign in sign out download update remove account installed program executable autocompact compaction idle quiet claude cache",
                ),
            ),
            part_of(
                "chat_agents_enabled",
                item(
                    Section::Approvals,
                    "Approvals",
                    "",
                    "approvals approval rules rule allow allowed permission permissions always this session answers without asking agent chat revoke pattern card",
                ),
            ),
            item(
                Section::Models,
                "Models",
                "",
                "harness model tier tiers intelligence task profiles daemon reset restores mapping light standard deep overrides defaults",
            ),
            feature_item(
                Section::Decision,
                "Decision",
                "attention_supervisor",
                "decision brout routing providers models typesafe openai systemone api key headers base url test config.toml import secrets keychain listen",
            ),
            item(
                Section::BackgroundAgents,
                "Background agents",
                "",
                "chief model effort headless context cap summarize session activity summary refresh compaction",
            ),
            item(
                Section::Delegation,
                "Delegation",
                "",
                "delegate roles pathfinder builder reviewer orchestrator prototyper fallback harness models effort preferences alternatives",
            ),
            item(
                Section::Skills,
                "Skills",
                "",
                "skills skill folders harnesses writes ~/.claude/skills ~/.agents/skills attn-workflow attn stack slash commands install a- discuss align plan prototype debug correct reframe sharpen reflect catchup ketchup video",
            ),
            item(
                Section::Costs,
                "Costs",
                "",
                "costs cost spend spending money dollars usd price tokens model calls classifier session titles activity instructions attention supervisor paired senders notice runs notices agent session",
            ),
        ],
    },
    Group {
        label: "Connectivity",
        items: &[
            item(
                Section::Connectivity,
                "GitHub hosts",
                "",
                "github hosts detected authenticated",
            ),
            item(
                Section::Machines,
                "Machines",
                "",
                "machines outposts this mac home move make home bridge host machine path pair re-pair remove connection build fingerprint connect other computers",
            ),
            feature_item(
                Section::Phones,
                "Phones",
                "phone_access_enabled",
                "phones phone mobile iphone pair pairing qr code revoke attn cloud relay notifications hold computer",
            ),
            item(
                Section::Senders,
                "Clients",
                "",
                "external mcp clients senders paired sender pair pairing send program programs script remove revoke unpair attn send attn client active profile",
            ),
        ],
    },
    Group {
        label: "Extensions",
        items: &[item(
            Section::Plugins,
            "Plugins",
            "",
            "add plugins extensions provider dispatch priority providers install healthcheck local directory git repository",
        )],
    },
    Group {
        label: "System",
        items: &[
            item(
                Section::Updates,
                "Updates",
                "",
                "update upgrade version release install installed build available",
            ),
            item(
                Section::Experimental,
                "Experimental",
                "Features in development.",
                "experimental home outposts",
            ),
            item(
                Section::BackgroundTasks,
                "Task runner",
                "",
                "background tasks runner durable session summaries session titles activity document conversion convert jobs exhausted retries retry notification failed dead queue",
            ),
            item(
                Section::EventBus,
                "Event bus",
                "",
                "durable event log event bus facts producers consumers cursor lag retention compaction trim stalled disabled kill switch seq writes reads attn bus status",
            ),
            feature_item(
                Section::Analytics,
                "Analytics",
                "analytics.enabled",
                "analytics usage telemetry vents vent agents outbox records recorded bus app cli sample run runs retention",
            ),
        ],
    },
];

impl Section {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Section::General => "general",
            Section::Desktop => "desktop",
            Section::Profiles => "profiles",
            Section::Browser => "browser",
            Section::Hygiene => "hygiene",
            Section::Agents => "agents",
            Section::Chat => "chat",
            Section::Approvals => "approvals",
            Section::Models => "models",
            Section::Decision => "decision",
            Section::BackgroundAgents => "backgroundAgents",
            Section::Delegation => "delegation",
            Section::Skills => "skills",
            Section::Costs => "costs",
            Section::Connectivity => "connectivity",
            Section::Machines => "machines",
            Section::Phones => "phones",
            Section::Senders => "senders",
            Section::Plugins => "plugins",
            Section::Updates => "updates",
            Section::Experimental => "experimental",
            Section::BackgroundTasks => "backgroundTasks",
            Section::EventBus => "eventBus",
            Section::Analytics => "analytics",
        }
    }

    pub(crate) fn item(self) -> &'static Item {
        GROUPS
            .iter()
            .flat_map(|g| g.items)
            .find(|i| i.section == self)
            .expect("every section has a nav item")
    }
}

impl Item {
    pub(crate) fn shown(&self, settings: &BTreeMap<String, String>) -> bool {
        self.shown_while
            .is_none_or(|key| crate::setting::on(settings, key))
    }

    fn matches(&self, query: &str, harnesses: &[attn_protocol::Harness]) -> bool {
        let extra = if self.section == Section::Experimental {
            FEATURES
                .iter()
                .filter(|f| f.stage == "experimental")
                .map(|f| format!("{} {}", f.name, f.search))
                .collect::<Vec<_>>()
                .join(" ")
        } else if self.section == Section::Agents {
            crate::harness::catalog::offered(harnesses)
                .filter(|h| h.terminal.is_some())
                .map(|h| format!("{} {}", h.id, h.name))
                .collect::<Vec<_>>()
                .join(" ")
        } else if self.section == Section::Chat {
            (harnesses.iter())
                .filter(|h| h.chat.as_ref().is_some_and(|a| a.offered))
                .map(|h| format!("{} {}", h.id, h.name))
                .collect::<Vec<_>>()
                .join(" ")
        } else if let Some(key) = self.feature {
            FEATURES
                .iter()
                .filter(|f| f.key == key)
                .map(|f| format!("{} {}", f.name, f.search))
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            String::new()
        };
        format!(
            "{} {} {} {extra}",
            self.label, self.description, self.keywords
        )
        .to_lowercase()
        .contains(query)
    }
}

pub(crate) fn filtered(
    search: &str,
    harnesses: &[attn_protocol::Harness],
    settings: &BTreeMap<String, String>,
) -> Vec<(&'static str, Vec<&'static Item>)> {
    let query = search.trim().to_lowercase();
    GROUPS
        .iter()
        .map(|group| {
            let items = group
                .items
                .iter()
                .filter(|item| item.shown(settings))
                .filter(|item| query.is_empty() || item.matches(&query, harnesses))
                .collect::<Vec<_>>();
            (group.label, items)
        })
        .filter(|(_, items)| !items.is_empty())
        .collect()
}
