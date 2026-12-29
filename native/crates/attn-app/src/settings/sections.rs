use std::collections::BTreeMap;

use attn_protocol::go_values::FEATURES;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Section {
    General,
    Desktop,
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
                "theme appearance app dark light system color colour scheme catppuccin mocha frappe macchiato latte tokyo night custom colors overrides reset font size text scale zoom garden documents wide blocks tables diagrams pictures code width widths points narrow medium wide full id labels hint lantern name in place layout tile look islands flush rounded gaps narrowest tile width columns sidebar width overview hold keys walk vim keys reading scroll hjkl motion lists arrows delegation chain",
            ),
            item(
                Section::Desktop,
                "Files and locations",
                "",
                "files locations projects directory projects folder worktrees roots notebook folder knowledge base journal location editor executable terminal nvim file openers file types open with default module sent files tiles open markdown worktree cleanup worktree sweep idle days cleanup reclaim merged unfinished changes keep pin agent edits collab suggestions suggest apply notes",
            ),
            item(
                Section::Browser,
                "Browser",
                "",
                "chromium browser tiles engine chrome webkit cef import from chrome import logins cookies sign-ins signed in chrome extensions web store 1password site permissions camera microphone browser history clear history address suggestions favorites",
            ),
            item(
                Section::Hygiene,
                "Attention queue",
                "",
                "muted repositories repos authors hide unmute hygiene auto-settle settle settles turn countdown sidebar attention queue quiet notifications show hidden sessions shared codex crew member members chief put the crew in the queue sound sounds desktop audio plays chime cue alert volume pack subtle crisp system focus blurred approval error ask delegate",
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
                    "chat chats new chat start on default agent agents harness machine run model effort your name user connect providers key sign in sign out download update remove account installed program executable autocompact compaction idle quiet claude cache",
                ),
            ),
            part_of(
                "chat_agents_enabled",
                item(
                    Section::Approvals,
                    "Approvals",
                    "",
                    "approvals approval rules rule allow allowed permission permissions always this session answers asking agent chat revoke pattern card",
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
                "chief model effort headless context cap session activity summarize summary refresh compaction",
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
                "What attn writes into your harnesses' skill folders (~/.claude/skills, ~/.agents/skills). Everything that depends on something else sits under it.",
                "skills attn-workflow attn stack slash commands install a- discuss align plan prototype debug correct reframe sharpen reflect catchup ketchup video",
            ),
            item(
                Section::Costs,
                "Costs",
                "What attn's own model calls cost, outside any agent session, and apart from them the runs the attention supervisor's notices started.",
                "costs cost spend spending money dollars usd price tokens model calls classifier session titles activity instructions attention supervisor paired senders notice runs",
            ),
        ],
    },
    Group {
        label: "Connectivity",
        items: &[
            item(
                Section::Connectivity,
                "GitHub hosts",
                "The GitHub hosts attn detected.",
                "github hosts",
            ),
            item(
                Section::Machines,
                "Machines",
                "Connect this home to attn on other computers.",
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
                "External MCP clients and programs outside attn that act in the active profile.",
                "clients senders paired sender mcp external pair pairing send program script remove revoke unpair attn send attn client",
            ),
        ],
    },
    Group {
        label: "Extensions",
        items: &[item(
            Section::Plugins,
            "Plugins",
            "Add plugins from a local directory or Git repository, and set provider dispatch priority.",
            "plugins extensions providers priority install healthcheck",
        )],
    },
    Group {
        label: "System",
        items: &[
            item(
                Section::Updates,
                "Updates",
                "How attn was installed and what is available.",
                "update upgrade version release install build",
            ),
            item(
                Section::Experimental,
                "Experimental",
                "Features still in development. Each applies to this home and its outposts.",
                "experimental",
            ),
            item(
                Section::BackgroundTasks,
                "Task runner",
                "Runs compaction, session summaries, desktop narration, and reconciliation. Exhausted retries raise a notification; retry the task here.",
                "background tasks runner durable compaction summarize narrate reconcile retry failed dead queue",
            ),
            item(
                Section::EventBus,
                "Event bus",
                "The durable event log: what it holds, who writes to it, and who reads it. Also available through attn bus status.",
                "event bus log durable facts producers consumers cursor lag retention compaction trim stalled disabled kill switch seq",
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
