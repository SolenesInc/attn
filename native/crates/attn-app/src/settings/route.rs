pub(crate) use pane::{account_arriving, signed_in};
mod pane;
pub(crate) mod providers;

use attn_protocol::{ChatConnection, HarnessModel, ModelPrice};
use attn_ui::Frame;
use attn_ui::Tokens;
use attn_ui::blocks::{Inline, Refusal, Stack};
use attn_ui::finder::Hint;
use attn_ui::system::{
    self, Control, IconSize, ListRow, Segment, Segmented, TextInput, Trigger, TriggerLook, Type,
    words,
};
use rune::{El, Key, KeyEvent, TextEdit, Tx, col, row};
use rune_kit::Placement;
use rune_kit::ScrollBar;
use rune_kit::popover::anchored;
use serde::{Deserialize, Serialize};

use super::catalogs::{self, Catalog, Discovered, TIER_OVERRIDES};
use crate::State;
use crate::accounts::{Card, Harness};
use crate::harness::catalog::{CHAT_KIND, TERMINAL_KIND};
use crate::held_shell::Owner;
use providers::Availability;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Route {
    pub(crate) harness: String,
    pub(crate) model: String,
    pub(crate) effort: String,
    pub(crate) kind: Option<&'static str>,
}

impl Route {
    pub(crate) fn new(harness: &str, model: &str, effort: &str) -> Route {
        Route {
            harness: harness.into(),
            model: model.into(),
            effort: effort.into(),
            kind: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RouteHarness {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) available: bool,
    pub(crate) model_pin: bool,
    pub(crate) effort_pin: bool,
    pub(crate) discovery: bool,
    pub(crate) chat: bool,
    pub(crate) default_model: String,
    pub(crate) default_effort: String,
}

impl RouteHarness {
    pub(crate) fn through(h: &attn_protocol::Harness, kind: &str) -> RouteHarness {
        let adapter = crate::harness::catalog::adapter(h, kind);
        let options = adapter.map(|a| &a.options);
        RouteHarness {
            id: h.id.clone(),
            name: h.name.clone(),
            available: adapter.is_some_and(|a| a.offered && a.available()),
            model_pin: options.is_some_and(|o| o.model_pin),
            effort_pin: options.is_some_and(|o| o.effort_pin),
            discovery: options.is_some_and(|o| o.discovery),
            chat: kind == crate::harness::catalog::CHAT_KIND,
            default_model: String::new(),
            default_effort: String::new(),
        }
    }

    pub(crate) fn kind(&self) -> &'static str {
        if self.chat {
            crate::harness::catalog::CHAT_KIND
        } else {
            crate::harness::catalog::TERMINAL_KIND
        }
    }

    pub(crate) fn launching(self, state: &State) -> RouteHarness {
        if self.chat {
            return self;
        }
        let setting = |name: &str| {
            (state.facts.settings.get(&format!("{name}_{}", self.id)))
                .map(|v| v.trim().to_owned())
                .unwrap_or_default()
        };
        RouteHarness {
            default_model: setting("default_terminal_model"),
            default_effort: setting("default_terminal_effort"),
            ..self
        }
    }
}

impl From<&attn_protocol::Harness> for RouteHarness {
    fn from(h: &attn_protocol::Harness) -> RouteHarness {
        RouteHarness::through(h, crate::harness::catalog::new_session_kind(h))
    }
}

#[derive(Clone, Default)]
pub(crate) struct Rules {
    pub(crate) host: String,
    pub(crate) machine: bool,
    pub(crate) harnesses: Vec<RouteHarness>,
    pub(crate) allow_none: bool,
    pub(crate) fixed_harness: bool,
    pub(crate) require_available: bool,
    pub(crate) tier: Option<&'static str>,
    pub(crate) none_label: Option<&'static str>,
    pub(crate) inherited: Option<Route>,
    pub(crate) one_shot: bool,
    pub(crate) model_required: bool,
    pub(crate) served: Vec<Served>,
    pub(crate) kind: Option<&'static str>,
    pub(crate) switches_kind: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Served {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) logo: Option<String>,
    pub(crate) runner: String,
}

impl Rules {
    fn none_label(&self) -> &'static str {
        self.none_label.unwrap_or("None")
    }

    pub(crate) fn saving_kind(
        state: &State,
        stored: Route,
        kind: Option<&str>,
        rules: Rules,
    ) -> (Route, Rules) {
        let kind = crate::harness::catalog::kind_named(kind);
        let rules = Rules {
            harnesses: super::harnesses::through(state, kind, Some(&stored.harness)),
            kind: Some(kind),
            switches_kind: kind == crate::harness::catalog::CHAT_KIND
                || super::harnesses::chats_offered(state),
            ..rules
        };
        let kind = rules.kind_of(&stored.harness);
        (Route { kind, ..stored }, rules)
    }

    fn kind_of(&self, harness: &str) -> Option<&'static str> {
        self.kind?;
        (self.harnesses.iter())
            .find(|h| h.id == harness)
            .map(RouteHarness::kind)
    }

    fn unset_runs_the_default(&self, harness: &str) -> bool {
        !self.model_required
            && (self.inherited.as_ref()).is_none_or(|i| {
                if i.harness == harness {
                    !i.model.is_empty()
                } else {
                    (self.harnesses.iter()).any(|h| h.id == harness && !h.default_model.is_empty())
                }
            })
    }

    fn only(&self, h: &RouteHarness) -> Option<&'static str> {
        (self.kind.is_some_and(|kind| kind != h.kind())).then_some(if h.chat {
            "Chat only"
        } else {
            "Terminal only"
        })
    }

    fn refuses(&self, m: &HarnessModel) -> bool {
        m.access == "unsupported" || (self.one_shot && m.one_shot == "unsupported")
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TierOverride {
    pub(crate) harness: String,
    #[serde(default = "terminal_kind", skip_serializing_if = "is_terminal_kind")]
    pub(crate) kind: String,
    pub(crate) model: String,
    pub(crate) tier: String,
}

fn terminal_kind() -> String {
    crate::harness::catalog::TERMINAL_KIND.to_owned()
}

fn is_terminal_kind(kind: &str) -> bool {
    kind == crate::harness::catalog::TERMINAL_KIND
}

pub(crate) fn tier_overrides(raw: Option<&str>) -> Vec<TierOverride> {
    raw.filter(|r| !r.trim().is_empty())
        .and_then(|r| serde_json::from_str::<Option<Vec<TierOverride>>>(r).ok())
        .flatten()
        .unwrap_or_default()
}

pub(crate) fn tier_label(tier: &str) -> String {
    let mut chars = tier.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn tier_rank(tier: &str) -> Option<usize> {
    ["light", "standard", "deep"]
        .iter()
        .position(|t| *t == tier)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TierInfo {
    pub(crate) tier: Option<String>,
    pub(crate) source: String,
}

impl TierInfo {
    pub(crate) fn mark(info: Option<&TierInfo>, in_row: bool) -> String {
        match info {
            None => String::new(),
            Some(TierInfo { tier: None, .. }) if in_row => "no tier".into(),
            Some(TierInfo { tier: None, .. }) => "· no tier".into(),
            Some(_) if in_row => String::new(),
            Some(TierInfo { tier: Some(t), .. }) => format!("· {t}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EffortMode {
    Hidden,
    Free,
    Unsupported,
    Levels,
    Pending,
}

#[derive(Clone, Debug)]
pub(crate) struct ModelOption {
    pub(crate) model: Option<HarnessModel>,
    pub(crate) label: String,
}

pub(crate) struct View<'a> {
    pub(crate) value: Route,
    pub(crate) rules: &'a Rules,
    pub(crate) harness: Option<&'a RouteHarness>,
    pub(crate) discovered: Discovered<'a>,
    pub(crate) pins_unavailable: bool,
    pub(crate) can_pin_model: bool,
    pub(crate) effective: String,
    pub(crate) harness_name: String,
    pub(crate) selected: Option<&'a HarnessModel>,
    pub(crate) default_model: Option<&'a HarnessModel>,
    pub(crate) tier: Option<TierInfo>,
    pub(crate) model_label: String,
    pub(crate) missing: bool,
    pub(crate) above_tier: bool,
    pub(crate) effort_mode: EffortMode,
    pub(crate) effort_levels: Vec<String>,
    pub(crate) default_effort: String,
    surface_effort: &'a str,
    pub(crate) effort_missing: bool,
}

pub(crate) fn view<'a>(state: &'a State, input: &Route, rules: &'a Rules) -> View<'a> {
    let effective = match (&rules.inherited, input.harness.is_empty()) {
        (Some(inherited), true) => inherited.harness.clone(),
        _ => input.harness.clone(),
    };
    let inherited = rules.inherited.as_ref().filter(|i| i.harness == effective);
    let inherited_model = inherited.map_or("", |i| i.model.as_str());
    let harness = rules.harnesses.iter().find(|h| h.id == effective);
    let discovered = harness.map_or_else(Discovered::default, |h| {
        catalogs::at(
            state,
            &rules.host,
            rules.machine,
            &h.id,
            h.kind(),
            h.discovery,
        )
    });
    let catalog: Option<&Catalog> = discovered.catalog;
    let pins_unavailable = rules.require_available && !harness.is_some_and(|h| h.available);
    let can_pin_model = harness.is_none_or(|h| h.model_pin) && !pins_unavailable;
    let models: &[HarnessModel] = catalog.map_or(&[], |c| c.models.as_slice());
    let selected = models.iter().find(|m| m.id == input.model);
    let value = input.clone();
    let default_model = match (rules.tier, inherited) {
        (Some(tier), _) if rules.one_shot => models.iter().find(|m| {
            m.tier.as_deref() == Some(tier) && m.tier_source != "alias" && !rules.refuses(m)
        }),
        (Some(tier), _) => catalog.and_then(|c| c.tier_default(tier)).and_then(|id| {
            models.iter().find(|m| {
                m.id == id && m.tier.as_deref() == Some(tier) && m.access != "unsupported"
            })
        }),
        (None, Some(i)) if !i.model.is_empty() => models.iter().find(|m| m.id == i.model),
        (None, _) => match harness.map_or("", |h| h.default_model.as_str()) {
            "" => models.iter().find(|m| m.default == Some(true)),
            named => {
                let listed = models.iter().find(|m| m.id == named);
                (listed.and_then(|m| m.alias_of.as_ref()))
                    .and_then(|id| models.iter().find(|m| m.id == *id))
                    .or(listed)
            }
        },
    };
    let shown_model = selected
        .and_then(|m| m.alias_of.as_ref())
        .and_then(|id| models.iter().find(|m| m.id == *id))
        .or(selected);
    let runs = if !value.model.is_empty() {
        shown_model
    } else {
        default_model
    };
    let overrides = tier_overrides(state.facts.settings.get(TIER_OVERRIDES).map(String::as_str));
    let own = (!value.model.is_empty() && runs.is_none())
        .then(|| {
            overrides.into_iter().find(|o| {
                o.harness == effective
                    && o.kind
                        == harness.map_or(crate::harness::catalog::TERMINAL_KIND, |h| h.kind())
                    && o.model == value.model
            })
        })
        .flatten();
    let tier = match runs {
        Some(m) => Some(TierInfo {
            tier: m.tier.clone(),
            source: m.tier_source.clone(),
        }),
        None if !value.model.is_empty()
            && (own.is_some()
                || catalog.is_some()
                || discovered.error.is_some()
                || harness.is_some_and(|h| !h.discovery)) =>
        {
            Some(TierInfo {
                source: if own.is_some() { "override" } else { "none" }.into(),
                tier: own.map(|o| o.tier),
            })
        }
        None => None,
    };
    let effective_name = harness
        .map(|h| h.name.clone())
        .filter(|n| !n.is_empty())
        .or_else(|| (!effective.is_empty()).then(|| effective.clone()))
        .unwrap_or_else(|| rules.none_label().into());
    let harness_name = if input.harness.is_empty() && !effective.is_empty() {
        format!(
            "{} → {effective_name}",
            rules.none_label.unwrap_or("Default")
        )
    } else {
        effective_name.clone()
    };
    let checking = discovered.loading
        || (catalog.is_none()
            && discovered.error.is_none()
            && harness.is_some_and(|h| h.discovery));
    let unset_label = match (default_model, inherited.filter(|i| !i.model.is_empty())) {
        (Some(m), _) => display_name(m),
        (None, Some(i)) => i.model.clone(),
        (None, None) if checking && rules.tier.is_some() => "checking models…".to_owned(),
        (None, None) => String::new(),
    };
    let model_label = if value.model.is_empty() {
        unset_label
    } else {
        shown_model
            .map(|m| m.name.clone())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| value.model.clone())
    };
    let missing = !value.model.is_empty() && catalog.is_some() && selected.is_none();
    let effort_model = if value.model.is_empty() {
        default_model
    } else {
        selected
    };
    let effort_mode = if effective.is_empty() || harness.is_some_and(|h| !h.effort_pin) {
        EffortMode::Hidden
    } else if (value.model.is_empty()
        && rules.tier.is_none()
        && inherited_model.is_empty()
        && default_model.is_none())
        || harness.is_none_or(|h| !h.discovery)
        || discovered.error.is_some()
        || missing
        || (value.model.is_empty() && !inherited_model.is_empty() && default_model.is_none())
    {
        EffortMode::Free
    } else if effort_model.is_some_and(|m| m.effort_support == "unsupported") {
        EffortMode::Unsupported
    } else if effort_model.is_some_and(|m| !m.effort_levels.is_empty()) {
        EffortMode::Levels
    } else if catalog.is_some() {
        EffortMode::Free
    } else {
        EffortMode::Pending
    };
    let effort_levels = effort_model.map_or_else(Vec::new, |m| m.effort_levels.clone());
    let above_tier = match (rules.tier, tier.as_ref().and_then(|t| t.tier.as_deref())) {
        (Some(want), Some(got)) => tier_rank(got) > tier_rank(want),
        _ => false,
    };
    let surface = harness
        .map(|h| h.default_effort.as_str())
        .filter(|e| !e.is_empty())
        .or_else(|| inherited.map(|i| i.effort.as_str()))
        .unwrap_or("");
    let reported = effort_model.and_then(|m| m.default_effort.as_deref());
    let default_effort = [Some(surface), reported]
        .into_iter()
        .flatten()
        .find(|e| {
            value.effort.is_empty()
                && !e.is_empty()
                && (effort_levels.iter().any(|l| l == e) || effort_mode == EffortMode::Free)
        })
        .unwrap_or("")
        .to_owned();
    let effort_missing = !value.effort.is_empty()
        && effort_mode == EffortMode::Levels
        && !effort_levels.contains(&value.effort);
    View {
        value,
        rules,
        harness,
        discovered,
        pins_unavailable,
        can_pin_model,
        effective,
        harness_name,
        selected,
        default_model,
        tier,
        model_label,
        missing,
        above_tier,
        effort_mode,
        effort_levels,
        default_effort,
        surface_effort: surface,
        effort_missing,
    }
}

fn display_name(m: &HarnessModel) -> String {
    if m.name.is_empty() {
        m.id.clone()
    } else {
        m.name.clone()
    }
}

impl View<'_> {
    pub(crate) fn options(&self) -> Vec<ModelOption> {
        if !self.can_pin_model {
            return Vec::new();
        }
        let models: &[HarnessModel] = self.discovered.catalog.map_or(&[], |c| &c.models);
        let listed_alias = |m: &HarnessModel| {
            m.alias_of
                .as_ref()
                .is_some_and(|id| models.iter().any(|t| t.id == *id))
        };
        let mut ordered: Vec<ModelOption> = models
            .iter()
            .filter(|m| m.tier_source == "alias" && !listed_alias(m))
            .map(|m| ModelOption {
                model: Some(m.clone()),
                label: display_name(m),
            })
            .collect();
        let mut groups: Vec<&str> = Vec::new();
        for group in [
            self.rules.tier,
            Some("deep"),
            Some("standard"),
            Some("light"),
            Some("no tier"),
        ]
        .into_iter()
        .flatten()
        {
            if !groups.contains(&group) {
                groups.push(group);
            }
        }
        for group in groups {
            for m in models {
                if m.tier_source != "alias"
                    && !listed_alias(m)
                    && m.tier.as_deref().unwrap_or("no tier") == group
                {
                    ordered.push(ModelOption {
                        model: Some(m.clone()),
                        label: display_name(m),
                    });
                }
            }
            let stored_tier = self
                .tier
                .as_ref()
                .and_then(|t| t.tier.as_deref())
                .unwrap_or("no tier");
            if !self.value.model.is_empty() && self.selected.is_none() && stored_tier == group {
                ordered.push(ModelOption {
                    model: None,
                    label: self.value.model.clone(),
                });
            }
        }
        ordered
    }

    pub(crate) fn with_model(&self, model: Option<&HarnessModel>) -> Route {
        let id = model.map_or_else(String::new, |m| m.id.clone());
        let effort_pin = self.harness.is_none_or(|h| h.effort_pin);
        if id == self.value.model && effort_pin {
            return self.value.clone();
        }
        let source = model.or(self.default_model);
        let levels: &[String] = source.map_or(&[], |m| &m.effort_levels);
        let supported = source.is_none_or(|m| m.effort_support != "unsupported");
        let keeps =
            effort_pin && supported && (levels.is_empty() || levels.contains(&self.value.effort));
        Route {
            model: id,
            effort: if keeps {
                self.value.effort.clone()
            } else {
                String::new()
            },
            ..self.value.clone()
        }
    }

    fn effort_shown(&self) -> Option<String> {
        let shows = self.effort_mode != EffortMode::Hidden
            && (self.effort_mode != EffortMode::Unsupported || !self.value.effort.is_empty());
        shows.then(|| {
            [&self.value.effort, &self.default_effort]
                .into_iter()
                .find(|e| !e.is_empty())
                .cloned()
                .unwrap_or_else(|| "default".into())
        })
    }
}

#[derive(Clone)]
pub(crate) struct Target {
    pub(crate) id: String,
    pub(crate) read: fn(&State, &str) -> Option<(Route, Rules)>,
    pub(crate) write: fn(&mut State, &str, Route, &mut Tx),
}

impl Target {
    pub(crate) fn chip_key(&self) -> String {
        format!("settings.route.{}", self.id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    None,
    Harness(String),
    Provider { harness: String, id: String },
}

impl Source {
    fn harness(&self) -> &str {
        match self {
            Source::None => "",
            Source::Harness(id) | Source::Provider { harness: id, .. } => id,
        }
    }

    fn provider(&self) -> Option<&String> {
        match self {
            Source::Provider { id, .. } => Some(id),
            _ => None,
        }
    }

    fn key(&self) -> String {
        match self {
            Source::None => format!("{PICKER}.source.none"),
            Source::Harness(id) => format!("{PICKER}.source.{id}"),
            Source::Provider { harness, id } => format!("{PICKER}.source.{harness}.{id}"),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Setup {
    SignIn,
    Download,
}

impl Setup {
    fn said(self) -> &'static str {
        match self {
            Setup::SignIn => "Connect",
            Setup::Download => "Download",
        }
    }
}

struct SourceRow {
    source: Source,
    alone: bool,
    name: String,
    mark: Option<rune::IconSource>,
    group: Option<String>,
    setup: Option<Setup>,
    disabled: bool,
    note: Option<&'static str>,
    only: Option<&'static str>,
}

fn sources(state: &State, rules: &Rules, stored: &Route) -> Vec<SourceRow> {
    let mut rows = Vec::new();
    if rules.allow_none {
        rows.push(SourceRow {
            alone: false,
            source: Source::None,
            name: rules.none_label().to_owned(),
            mark: None,
            group: None,
            setup: None,
            disabled: false,
            note: None,
            only: None,
        });
    }
    if rules.one_shot {
        rows.extend(served_rows(state, rules, stored));
        return rows;
    }
    for h in &rules.harnesses {
        let card = (h.chat)
            .then(|| state.window.accounts.card(&harness_at(rules, &h.id)))
            .flatten();
        let cannot_install = matches!(
            card,
            Some(Card::NotInstalled {
                can_install: false,
                ..
            })
        );
        if cannot_install && h.id != stored.harness {
            continue;
        }
        let discovered = catalogs::at(
            state,
            &rules.host,
            rules.machine,
            &h.id,
            h.kind(),
            h.discovery,
        );
        rows.push(SourceRow {
            alone: !rules.model_required
                && !(h.chat
                    && !providers::connections(state, &harness_at(rules, &h.id)).is_empty())
                && (!h.model_pin
                    || !h.discovery
                    || discovered.error.is_some()
                    || discovered.catalog.is_some_and(|c| c.models.is_empty())),
            source: Source::Harness(h.id.clone()),
            name: h.name.clone(),
            mark: Some(crate::harness::logo::of(state, &h.id)),
            group: Some(if h.chat { "Chat" } else { "Terminal" }.to_owned()),
            setup: if h.chat
                && !matches!(
                    card,
                    Some(
                        Card::NotInstalled { .. }
                            | Card::InstallFailed(_)
                            | Card::Installing { .. }
                    )
                )
                && !providers::connections(state, &harness_at(rules, &h.id)).is_empty()
            {
                None
            } else {
                setup_of(card)
            },
            disabled: rules.require_available && !h.available,
            note: (!h.available).then_some("Unavailable on this daemon"),
            only: rules.only(h),
        });
    }
    if !stored.harness.is_empty() && !rules.harnesses.iter().any(|h| h.id == stored.harness) {
        rows.push(SourceRow {
            alone: false,
            source: Source::Harness(stored.harness.clone()),
            name: format!("{} (not offered here)", stored.harness),
            mark: None,
            group: None,
            setup: None,
            disabled: true,
            note: None,
            only: None,
        });
    }
    let grouped = rules.kind.is_none()
        && rows.iter().any(|r| r.group.as_deref() == Some("Terminal"))
        && rows.iter().any(|r| r.group.as_deref() == Some("Chat"));
    if !grouped {
        for row in &mut rows {
            row.group = None;
        }
    }
    rows
}

fn setup_of(card: Option<Card>) -> Option<Setup> {
    match card? {
        Card::NotInstalled { .. } | Card::Installing { .. } | Card::InstallFailed(_) => {
            Some(Setup::Download)
        }
        _ => Some(Setup::SignIn),
    }
}

fn served_rows(state: &State, rules: &Rules, stored: &Route) -> Vec<SourceRow> {
    let mut rows: Vec<SourceRow> = (rules.served.iter())
        .map(|s| {
            let source = Source::Provider {
                harness: s.runner.clone(),
                id: s.id.clone(),
            };
            SourceRow {
                alone: false,
                setup: setup_of(state.window.accounts.card(&harness_at(rules, &s.runner))),
                source,
                name: s.name.clone(),
                mark: Some(crate::harness::logo::provider(state, s.logo.as_deref())),
                group: None,
                disabled: false,
                note: None,
                only: None,
            }
        })
        .collect();
    if stored.harness.is_empty() {
        return rows;
    }
    let row = match stored_provider(state, rules, stored) {
        Some(provider)
            if rows
                .iter()
                .any(|r| r.source.provider() == Some(&provider.id)) =>
        {
            None
        }
        Some(provider) => Some(SourceRow {
            alone: false,
            source: Source::Provider {
                harness: provider.runner,
                id: provider.id,
            },
            name: provider.name,
            mark: Some(crate::harness::logo::provider(
                state,
                provider.logo.as_deref(),
            )),
            group: None,
            setup: None,
            disabled: true,
            note: Some("Unavailable on this daemon"),
            only: None,
        }),
        None => Some(SourceRow {
            alone: false,
            source: Source::Harness(stored.harness.clone()),
            name: crate::harness::catalog::by_id(&state.facts.harnesses, &stored.harness)
                .map_or_else(
                    || format!("{} (not offered here)", stored.harness),
                    |h| h.name.clone(),
                ),
            mark: None,
            group: None,
            setup: None,
            disabled: true,
            note: None,
            only: None,
        }),
    };
    rows.extend(row);
    rows
}

fn stored_provider(state: &State, rules: &Rules, value: &Route) -> Option<Served> {
    let entry = crate::harness::catalog::by_id(&state.facts.harnesses, &value.harness)?;
    if let Some(p) = &entry.provider {
        return Some(Served {
            id: p.id.clone(),
            name: p.name.clone(),
            logo: p.logo.clone(),
            runner: entry.id.clone(),
        });
    }
    let discovery =
        crate::harness::catalog::new_session_options(entry).is_some_and(|o| o.discovery);
    let kind = crate::harness::catalog::new_session_kind(entry);
    let catalog = catalogs::at(
        state,
        &rules.host,
        rules.machine,
        &entry.id,
        kind,
        discovery,
    )
    .catalog?;
    let id = (catalog.models.iter())
        .find(|m| m.id == value.model && !m.provider.is_empty())?
        .provider
        .clone();
    let listed = (state.window.accounts.listed(&harness_at(rules, &entry.id)))
        .filter(|account| account.id == id);
    Some(Served {
        name: listed.map_or_else(|| id.clone(), |p| p.name.clone()),
        logo: listed.and_then(|p| p.logo.clone()),
        id,
        runner: entry.id.clone(),
    })
}

fn harness_at(rules: &Rules, harness: &str) -> Harness {
    Harness {
        host: rules.host.clone(),
        agent: harness.to_owned(),
    }
}

fn stored_source(state: &State, rules: &Rules, value: &Route, rows: &[SourceRow]) -> Source {
    let harness = if !value.harness.is_empty() || rules.allow_none {
        value.harness.clone()
    } else {
        rules
            .inherited
            .as_ref()
            .map(|i| i.harness.clone())
            .filter(|h| !h.is_empty())
            .or_else(|| rules.harnesses.first().map(|h| h.id.clone()))
            .unwrap_or_default()
    };
    if harness.is_empty() {
        return Source::None;
    }
    if rules.one_shot {
        let provider = stored_provider(state, rules, value).map(|p| p.id);
        return (rows.iter())
            .find(|r| provider.is_some() && r.source.provider() == provider.as_ref())
            .map_or(Source::Harness(harness), |r| r.source.clone());
    }
    Source::Harness(harness)
}

#[derive(Clone)]
struct ModelRow {
    id: String,
    provider: String,
    more: bool,
    price: Option<ModelPrice>,
    model: String,
    label: String,
    hint: String,
    chosen: bool,
    enabled: bool,
    efforts: Vec<String>,
    default_effort: String,
    free_effort: bool,
    runs_by_default: bool,
}

struct Shown<'a> {
    view: View<'a>,
    rows: Vec<ModelRow>,
}

fn reading_connections(state: &State, rules: &Rules, harness: &str) -> bool {
    picker(state).is_some_and(|p| p.purpose == Purpose::Send)
        && state
            .window
            .accounts
            .first_read(&harness_at(rules, harness))
}

fn shown<'a>(
    state: &'a State,
    rules: &'a Rules,
    value: &Route,
    (source, stored): (&Source, &Source),
) -> Shown<'a> {
    let harness = source.harness();
    let route = if harness == value.harness {
        value.clone()
    } else {
        Route {
            harness: harness.to_owned(),
            ..Route::default()
        }
    };
    let view = view(state, &route, rules);
    let mut rows = Vec::new();
    if reading_connections(state, rules, harness) {
        return Shown { view, rows };
    }
    let effort_pin = view.harness.is_none_or(|h| h.effort_pin);
    let efforts_of = |m: Option<&HarnessModel>| -> (Vec<String>, String) {
        match m {
            Some(m) if effort_pin && m.effort_support != "unsupported" => (
                m.effort_levels.clone(),
                Some(view.surface_effort.to_owned())
                    .filter(|e| !e.is_empty())
                    .or_else(|| m.default_effort.clone())
                    .unwrap_or_default(),
            ),
            _ => (Vec::new(), String::new()),
        }
    };
    let provider = match source {
        Source::Provider { id, .. } if view.harness.is_none_or(|h| h.chat) => Some(id.as_str()),
        _ => None,
    };
    let pins = rules.one_shot && provider.is_some();
    let default_model = match (provider, view.discovered.catalog) {
        (Some(p), Some(catalog)) if pins => catalog.models.iter().find(|m| {
            m.provider == p
                && m.tier.as_deref() == rules.tier
                && m.tier_source != "alias"
                && !rules.refuses(m)
        }),
        _ if pins => None,
        _ => view.default_model,
    };
    let follows_default = route.model.is_empty()
        && (value.harness.is_empty() || harness == value.harness)
        && source == stored;
    let stored_runs = view
        .selected
        .and_then(|m| m.alias_of.clone())
        .filter(|id| {
            view.options()
                .iter()
                .any(|o| o.model.as_ref().is_some_and(|m| m.id == *id))
        })
        .unwrap_or_else(|| route.model.clone());
    let writes_default = !pins && rules.unset_runs_the_default(harness);
    for option in view.options() {
        let row = match &option.model {
            Some(m) if provider.is_some_and(|p| m.provider != p) => continue,
            Some(m) => {
                let (efforts, default_effort) = efforts_of(Some(m));
                let runs_by_default = default_model.is_some_and(|d| d.id == m.id);
                let stands_for_alias = !route.model.is_empty() && m.id == stored_runs;
                ModelRow {
                    id: m.id.clone(),
                    provider: m.provider.clone(),
                    price: m.price.clone(),
                    more: m.more == Some(true),
                    model: if runs_by_default && writes_default {
                        String::new()
                    } else if stands_for_alias {
                        route.model.clone()
                    } else {
                        m.id.clone()
                    },
                    label: option.label,
                    hint: String::new(),
                    chosen: if route.model.is_empty() {
                        follows_default && runs_by_default
                    } else {
                        m.id == stored_runs
                    },
                    enabled: !view.pins_unavailable && !rules.refuses(m),
                    efforts,
                    default_effort,
                    free_effort: false,
                    runs_by_default,
                }
            }
            None if provider.is_some() && source != stored => continue,
            None => ModelRow {
                id: route.model.clone(),
                provider: String::new(),
                price: None,
                more: false,
                model: route.model.clone(),
                label: option.label,
                hint: if view.discovered.loading {
                    "Checking the catalog…".into()
                } else {
                    "Not in the catalog".into()
                },
                chosen: true,
                enabled: true,
                efforts: Vec::new(),
                default_effort: view.surface_effort.to_owned(),
                free_effort: false,
                runs_by_default: false,
            },
        };
        rows.push(row);
    }
    Shown { view, rows }
}

fn efforts(row: &ModelRow, stored: &Route) -> Vec<String> {
    let keeps_stored = row.chosen && !stored.effort.is_empty();
    let mut out = row.efforts.clone();
    if keeps_stored && !out.contains(&stored.effort) {
        out.push(stored.effort.clone());
    }
    out
}

fn pick_of(source: &Source, row: &ModelRow, stored: &Route, rules: &Rules) -> Route {
    let keeps = stored.harness == source.harness()
        && (rules.model_required || row.model == stored.model)
        && (row.free_effort || row.efforts.contains(&stored.effort));
    Route {
        harness: source.harness().to_owned(),
        model: row.model.clone(),
        effort: if keeps {
            stored.effort.clone()
        } else {
            String::new()
        },
        kind: None,
    }
}

fn effort_pick(
    source: &Source,
    row: &ModelRow,
    stored: &Route,
    rules: &Rules,
    effort: &str,
) -> Route {
    let picked = pick_of(source, row, stored, rules);
    Route {
        model: if row.chosen {
            stored.model.clone()
        } else {
            picked.model
        },
        effort: if !rules.model_required && effort == row.default_effort {
            String::new()
        } else {
            effort.to_owned()
        },
        ..picked
    }
}

#[derive(Clone)]
struct Typed {
    route: Route,
    refused: bool,
}

#[derive(Clone, PartialEq, Eq)]
enum Mark {
    Empty,
    Model(String),
    More(String),
}

enum Choice {
    Model(usize),
    More(String, usize),
}

impl Choice {
    fn mark(&self, rows: &[ModelRow]) -> Mark {
        match self {
            Choice::Model(i) => Mark::Model(rows[*i].id.clone()),
            Choice::More(group, _) => Mark::More(group.clone()),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Hit {
    Model(Source, String, String),
    Connect(Source, String),
    Typed,
}

struct Found {
    hit: Hit,
    label: String,
    aside: String,
    mark: Option<rune::IconSource>,
    act: Act,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Sources,
    Providers,
    Pane,
    Models,
    Efforts,
    Setup,
}

#[derive(PartialEq, Eq)]
enum Purpose {
    Pick,
    Send,
    Choose { waiting: bool },
    Manage,
}

pub(crate) struct Picker {
    purpose: Purpose,
    pane: pane::Pane,
    target: Target,
    layer: Option<crate::Layer>,
    anchor: Option<String>,
    opener: Option<String>,
    query: TextEdit,
    kind: Option<&'static str>,
    column: Column,
    source: Option<Source>,
    provider: Option<String>,
    model: Option<Mark>,
    unfolded: Vec<(Source, String)>,
    effort: Option<String>,
    found: Option<Hit>,
    moved: bool,
    keys_in: String,
}

const PICKER: &str = "settings.route-picker";
const FILTER: &str = "settings.route-picker.filter";
const SETUP: &str = "settings.route-picker.setup";

fn picker(state: &State) -> Option<&Picker> {
    state.window.settings.route_picker.as_ref()
}

fn picker_mut(state: &mut State) -> Option<&mut Picker> {
    state.window.settings.route_picker.as_mut()
}

struct Open<'a> {
    p: &'a Picker,
    saved: bool,
    value: Route,
    rules: &'a Rules,
    sources: Vec<SourceRow>,
    stored: Source,
    source: Source,
    connections: &'a [ChatConnection],
    connection: Option<&'a ChatConnection>,
    choices: Vec<Choice>,
    shown: Shown<'a>,
    model: Option<usize>,
    efforts: Vec<String>,
    effort: Option<usize>,
    found: Vec<Found>,
    typed: Option<Typed>,
}

impl Open<'_> {
    fn source_row(&self) -> Option<&SourceRow> {
        self.sources.iter().find(|r| r.source == self.source)
    }

    fn harness(&self) -> Harness {
        harness_at(self.rules, self.source.harness())
    }

    fn message(&self, state: &State) -> Option<String> {
        if reading_connections(state, self.rules, self.source.harness()) {
            return Some("Reading your connections…".into());
        }
        if self.searching() || self.connections.is_empty() {
            return None;
        }
        if matches!(self.p.purpose, Purpose::Choose { .. }) {
            return Some("Choose a model.".into());
        }
        if self.p.purpose == Purpose::Manage {
            return None;
        }
        match providers::availability(
            state,
            &harness_at(self.rules, &self.value.harness),
            &self.value.model,
        ) {
            Some(Availability::NotOnKey(model)) if !model.detail.is_empty() => {
                Some(model.detail.clone())
            }
            Some(Availability::Gone) => Some(format!(
                "{} is no longer offered. Choose another model.",
                view(state, &self.value, self.rules).model_label
            )),
            _ if self.p.purpose == Purpose::Send => {
                Some("Choose a model to send your message.".into())
            }
            _ => None,
        }
    }

    fn setup(&self) -> Option<Setup> {
        self.source_row().and_then(|r| r.setup)
    }

    fn can_toggle_connection(&self) -> bool {
        self.connection.is_some() && !self.searching() && self.setup().is_none()
    }

    fn unmarked(&self) -> bool {
        self.p.purpose == Purpose::Send
            && self.shown.view.selected.is_none()
            && self.p.provider.is_none()
            && self.connection.is_some()
            && self.model.is_none()
    }

    fn searching(&self) -> bool {
        !self.p.query.text.trim().is_empty()
    }

    fn shows_sources(&self) -> bool {
        !(self.rules.fixed_harness
            && self.sources.len() == 1
            && matches!(self.sources[0].source, Source::Harness(_)))
    }

    fn hit(&self, i: usize) -> Option<Hit> {
        self.found
            .get(i)
            .map(|f| f.hit.clone())
            .or_else(|| self.typed.as_ref().map(|_| Hit::Typed))
    }

    fn result(&self) -> Option<usize> {
        let marked = self.p.found.as_ref()?;
        if *marked == Hit::Typed {
            return self.typed.as_ref().map(|_| self.found.len());
        }
        self.found.iter().position(|f| &f.hit == marked)
    }

    fn column(&self) -> Column {
        if self.setup().is_some() {
            return match self.p.column {
                Column::Sources => Column::Sources,
                _ => Column::Setup,
            };
        }
        let models = self.source != Source::None && !self.choices.is_empty();
        match self.p.column {
            Column::Sources if self.shows_sources() => Column::Sources,
            Column::Pane if self.connection.is_some() => Column::Pane,
            Column::Providers if self.connection.is_some() => Column::Providers,
            Column::Models if self.unmarked() => Column::Providers,
            Column::Efforts if models && !self.efforts.is_empty() => Column::Efforts,
            _ if models => Column::Models,
            _ if self.connection.is_some() => Column::Providers,
            _ => Column::Sources,
        }
    }

    fn setting_up(&self) -> Option<Harness> {
        (self.setup().is_some() && !self.searching())
            .then(|| harness_at(self.rules, self.source.harness()))
    }

    fn keys_in(&self, state: &State) -> String {
        if self.searching() {
            return FILTER.into();
        }
        if self.column() == Column::Pane
            && let Some(c) = self.connection
        {
            return pane::keys_in(state, self, c);
        }
        let provider = self.setting_up().filter(|_| self.column() == Column::Setup);
        match provider
            .as_ref()
            .and_then(|p| state.window.accounts.card(p))
        {
            Some(Card::Shell { .. }) => {
                provider.map_or_else(String::new, |p| p.shell().terminal_key())
            }
            _ => FILTER.to_owned(),
        }
    }

    fn row(&self) -> Option<&ModelRow> {
        match self.choices.get(self.model?)? {
            Choice::Model(i) => Some(&self.shown.rows[*i]),
            Choice::More(..) => None,
        }
    }

    fn model_pick(&self, row: &ModelRow) -> Route {
        if self.connection.is_some()
            && self.row().is_some_and(|marked| marked.id == row.id)
            && let Some(i) = self.effort
        {
            return effort_pick(&self.source, row, &self.value, self.rules, &self.efforts[i]);
        }
        pick_of(&self.source, row, &self.value, self.rules)
    }

    fn active(&self) -> Option<String> {
        if self.searching() {
            return self.result().map(found_key);
        }
        match self.column() {
            Column::Sources => Some(self.source.key()),
            Column::Providers if self.unmarked() => None,
            Column::Providers => self.connection.map(provider_key),
            Column::Models => self.model.map(model_key),
            Column::Efforts => self.effort.map(effort_key),
            Column::Setup | Column::Pane => None,
        }
    }
}

fn provider_key(c: &ChatConnection) -> String {
    format!("{PICKER}.provider.{}", c.id)
}

fn model_key(i: usize) -> String {
    format!("{PICKER}.model.{i}")
}

fn effort_key(i: usize) -> String {
    format!("{PICKER}.effort.{i}")
}

fn found_key(i: usize) -> String {
    format!("{PICKER}.found.{i}")
}

fn browsed(state: &State, p: &Picker) -> Option<(Route, Rules)> {
    let (value, rules) = (p.target.read)(state, &p.target.id)?;
    let Some(kind) = p.kind.filter(|kind| rules.kind != Some(*kind)) else {
        return Some((value, rules));
    };
    let rules = Rules {
        harnesses: super::harnesses::through(state, kind, None),
        kind: Some(kind),
        inherited: rules.inherited.map(|_| Route::default()),
        ..rules
    };
    if rules.kind_of(&value.harness) == value.kind {
        return Some((value, rules));
    }
    let at = Route {
        kind: rules.kind_of(&value.harness),
        ..value
    };
    let view = view(state, &at, &rules);
    let listed = if at.model.is_empty() {
        view.default_model
    } else {
        view.selected
    };
    let keeps_effort = listed.is_some_and(|m| m.effort_levels.contains(&at.effort));
    let route = Route {
        model: match listed {
            Some(m)
                if view.default_model.is_some_and(|d| d.id == m.id)
                    && rules.unset_runs_the_default(&at.harness) =>
            {
                String::new()
            }
            Some(m) => m.id.clone(),
            None => String::new(),
        },
        effort: if keeps_effort {
            at.effort.clone()
        } else {
            String::new()
        },
        ..at.clone()
    };
    Some((route, rules))
}

fn read<'a>(state: &'a State, p: &'a Picker, rules: &'a Rules, value: Route) -> Open<'a> {
    let saved =
        (p.target.read)(state, &p.target.id).is_some_and(|(stored, _)| stored.kind == value.kind);
    let sources = sources(state, rules, &value);
    let stored = stored_source(state, rules, &value, &sources);
    let source = p.source.clone().unwrap_or_else(|| stored.clone());
    let (found, typed) = search(
        state,
        rules,
        &value,
        &sources,
        (&source, &stored),
        &p.query.text,
    );
    let shown = shown(state, rules, &value, (&source, &stored));
    let connections = providers::for_source(state, rules, &source);
    let connection = providers::selected(connections, shown.view.selected, p.provider.as_deref());
    let choices = match connection {
        Some(c) => providers::choices(p, &source, c, &shown.rows),
        None if connections.is_empty() => (0..shown.rows.len()).map(Choice::Model).collect(),
        None => Vec::new(),
    };
    let model = if let Some(mark) = &p.model {
        choices.iter().position(|choice| match (choice, mark) {
            (Choice::Model(i), Mark::Model(id)) => {
                shown.rows[*i].enabled && shown.rows[*i].id == *id
            }
            (Choice::More(group, _), Mark::More(id)) => group == id,
            _ => false,
        })
    } else if connection.is_some() {
        choices
            .iter()
            .position(|choice| matches!(choice, Choice::Model(i) if shown.rows[*i].chosen))
    } else {
        let rows = &shown.rows;
        (p.column != Column::Setup)
            .then(|| rows.iter().position(|r| r.chosen))
            .flatten()
            .or_else(|| rows.iter().position(|r| r.runs_by_default && r.enabled))
            .or_else(|| rows.iter().position(|r| r.enabled))
            .or((!rows.is_empty()).then_some(0))
    };
    let marked = model.and_then(|i| match choices.get(i)? {
        Choice::Model(row) => Some(&shown.rows[*row]),
        _ => None,
    });
    let efforts = marked.map_or_else(Vec::new, |r| efforts(r, &value));
    let effort = marked.and_then(|row| {
        let want = p.effort.clone().unwrap_or_else(|| {
            if value.harness == source.harness() && row.efforts.contains(&value.effort)
                || row.chosen
            {
                value.effort.clone()
            } else {
                String::new()
            }
        });
        efforts
            .iter()
            .position(|e| *e == want)
            .or_else(|| efforts.iter().position(|e| *e == row.default_effort))
            .or((connection.is_none() && !efforts.is_empty()).then_some(0))
    });
    Open {
        p,
        saved,
        value,
        rules,
        sources,
        stored,
        source,
        shown,
        choices,
        connections,
        connection,
        model,
        efforts,
        effort,
        found,
        typed,
    }
}

fn search(
    state: &State,
    rules: &Rules,
    value: &Route,
    sources: &[SourceRow],
    (highlighted, stored): (&Source, &Source),
    query: &str,
) -> (Vec<Found>, Option<Typed>) {
    let typed_id = query.trim();
    let lowered = typed_id.to_lowercase();
    if lowered.is_empty() {
        return (Vec::new(), None);
    }
    let terms: Vec<&str> = lowered.split_whitespace().collect();
    let mut found = Vec::new();
    let mut connect = Vec::new();
    for source in sources {
        if source.disabled || source.setup.is_some() || source.source == Source::None {
            continue;
        }
        let shown = shown(state, rules, value, (&source.source, stored));
        let connections = providers::for_source(state, rules, &source.source);
        let mut matches = vec![0; connections.len()];
        for row in shown.rows {
            if row.id.is_empty() {
                continue;
            }
            let c = providers::serving(connections, &row.provider);
            if !connections.is_empty() && c.is_none() {
                continue;
            }
            let aside = match c {
                Some(c) if c.state != "connected" => c.name.clone(),
                Some(c) => {
                    let Some(payer) = providers::payer(c, &row.provider) else {
                        continue;
                    };
                    if payer.per_token
                        && let Some(price) = &row.price
                    {
                        format!("{} · {}", payer.label, providers::price(price))
                    } else {
                        payer.label.clone()
                    }
                }
                None => source.name.clone(),
            };
            let words = format!("{} {} {} {aside}", row.label, row.id, source.name).to_lowercase();
            if !terms.iter().all(|term| words.contains(term)) {
                continue;
            }
            if let Some(c) = c
                && c.state != "connected"
            {
                if let Some(i) = connections.iter().position(|p| p.id == c.id) {
                    matches[i] += 1;
                }
                continue;
            }
            if !row.enabled {
                continue;
            }
            found.push(Found {
                act: Act::Write(pick_of(&source.source, &row, value, rules)),
                hit: Hit::Model(source.source.clone(), row.provider, row.id),
                label: row.label,
                aside,
                mark: source.mark.clone(),
            });
        }
        for (c, count) in connections.iter().zip(matches) {
            if count == 0 {
                continue;
            }
            connect.push(Found {
                hit: Hit::Connect(source.source.clone(), c.id.clone()),
                label: format!("Connect {}", c.name),
                aside: if count == 1 {
                    "1 model matches".into()
                } else {
                    format!("{count} models match")
                },
                mark: source.mark.clone(),
                act: Act::Provider(source.source.clone(), c.id.clone()),
            });
        }
    }
    found.extend(connect);
    let typed = match highlighted {
        Source::Harness(_) | Source::Provider { .. } if found.is_empty() => rules
            .harnesses
            .iter()
            .find(|h| h.id == highlighted.harness() && !h.chat && h.model_pin)
            .filter(|h| !(rules.require_available && !h.available))
            .map(|h| Typed {
                route: Route {
                    harness: h.id.clone(),
                    model: typed_id.to_owned(),
                    ..Route::default()
                },
                refused: shown(state, rules, value, (highlighted, stored))
                    .rows
                    .iter()
                    .any(|r| r.id == typed_id && !r.enabled),
            }),
        _ => None,
    };
    (found, typed)
}

fn with_open<R>(state: &State, f: impl FnOnce(&Open) -> R) -> Option<R> {
    let p = picker(state)?;
    let (value, rules) = browsed(state, p)?;
    let open = read(state, p, &rules, value);
    Some(f(&open))
}

pub(crate) fn chip(state: &State, t: &Tokens, target: Target, label: &str) -> Option<Control> {
    trigger(state, t, target, label, false).map(|(chip, _)| chip)
}

pub(crate) fn field_chip(state: &State, t: &Tokens, target: Target, label: &str) -> El {
    let Some((chip, recommended)) = trigger(state, t, target, label, true) else {
        return row();
    };
    Stack::tight()
        .w_full()
        .child(El::from(chip).w_full())
        .children(recommended)
}

/// Width of a model picker trigger inside a setting row: fits a harness, model and effort
/// (such as "Claude › Haiku 5.5 · high") on one line, capped at 100% when the row wraps.
const ROW_CHIP_W: f32 = 260.0;

pub(crate) fn row_chip(state: &State, t: &Tokens, target: Target, label: &str) -> El {
    let Some((chip, recommended)) = trigger(state, t, target, label, true) else {
        return row();
    };
    let chip = El::from(chip)
        .w(ROW_CHIP_W)
        .max_w_frac(1.0)
        .min_w(0.0)
        .shrink();
    match recommended {
        Some(recommended) => Stack::tight()
            .items_end()
            .max_w_frac(1.0)
            .child(chip)
            .child(recommended),
        None => chip,
    }
}

pub(crate) struct ChipWords {
    mark: Option<rune::IconSource>,
    said: ChipSaid,
}

impl ChipWords {
    pub(crate) fn said(&self) -> &ChipSaid {
        &self.said
    }
}

#[derive(Clone, PartialEq, Hash)]
pub(crate) struct ChipSaid {
    name: String,
    model: Option<String>,
    effort: Option<String>,
    kind: Option<&'static str>,
    setup: Option<Setup>,
    missing: bool,
    payer: Option<String>,
    pub(crate) offer_start: Option<String>,
    open: bool,
}

impl ChipSaid {
    fn summary(&self) -> String {
        let mut said = self.name.clone();
        if let Some(setup) = self.setup {
            said.push_str(&format!(" · {}", setup.said()));
            return said;
        }
        match (self.model_and_effort(), &self.effort) {
            (Some(model), _) => said.push_str(&format!(" › {model}")),
            (None, Some(effort)) => said.push_str(&format!(" · {effort}")),
            (None, None) => {}
        }
        if let Some(payer) = &self.payer {
            said.push_str(&format!(" · {payer}"));
        }
        if let Some(kind) = self.kind {
            said.push_str(&format!(" · {}", kind_label(kind)));
        }
        said
    }

    pub(crate) fn model_and_effort(&self) -> Option<String> {
        let model = self.model.as_ref()?;
        Some(match &self.effort {
            Some(effort) => format!("{model} · {effort}"),
            None => model.clone(),
        })
    }
}

pub(crate) fn chip_words_of(state: &State, target: &Target) -> Option<ChipWords> {
    let (value, rules) = (target.read)(state, &target.id)?;
    Some(chip_words(state, &value, &rules, &target.id))
}

fn chip_words(state: &State, value: &Route, rules: &Rules, target: &str) -> ChipWords {
    let view = view(state, value, rules);
    let rows = sources(state, rules, value);
    let source = stored_source(state, rules, value, &rows);
    let row = rows.iter().find(|r| r.source == source);
    let name = match (&source, row) {
        (Source::Provider { .. }, Some(row)) => row.name.clone(),
        _ => view.harness_name.clone(),
    };
    let effort = view.effort_shown().filter(|e| e != "default");
    let start = target == super::chat::target().id;
    let payment = if (start || crate::chat::session_of_target(target).is_some())
        && row.is_some_and(|r| r.setup.is_none())
    {
        providers::availability(state, &harness_at(rules, &view.effective), &value.model)
    } else {
        None
    };
    let ask = start && value.model.is_empty() && (payment.is_some() || value.harness.is_empty());
    let mut model = (!view.effective.is_empty() && !view.model_label.is_empty())
        .then(|| view.model_label.clone());
    if ask {
        model = Some("Ask in each chat".into());
    } else if matches!(payment, Some(Availability::Choose)) {
        model = Some("Choose a model".into());
    }
    let (mut payer, warning) = payment
        .as_ref()
        .map_or_else(|| (String::new(), false), |p| p.words(state.window.now_ms));
    let mut offer_start = None;
    if let Some(Availability::Answer(_, m, home)) = payment {
        if start {
            payer.push_str(&super::chat::payers_away(
                state,
                &view.effective,
                &m.id,
                &home.label,
            ));
        } else if state
            .facts
            .settings
            .get("new_chat_model")
            .is_none_or(String::is_empty)
            && let Some(session) = crate::chat::session_of_target(target)
            && let Some(chat) = state.facts.chats.get(session)
            && chat
                .rows()
                .next_back()
                .is_some_and(|row| row.value()["event"] == "model")
        {
            offer_start = Some(display_name(m));
        }
    }
    ChipWords {
        mark: row
            .filter(|_| !view.effective.is_empty())
            .and_then(|r| r.mark.clone()),
        said: ChipSaid {
            name,
            model,
            payer: (!payer.is_empty()).then_some(payer),
            offer_start,
            effort: effort.filter(|_| !ask),
            kind: value.kind.filter(|_| rules.switches_kind),
            setup: row.and_then(|r| r.setup),
            missing: view.missing || warning,
            open: picker(state).is_some_and(|p| p.target.id == target),
        },
    }
}

fn trigger(
    state: &State,
    t: &Tokens,
    target: Target,
    label: &str,
    field: bool,
) -> Option<(Control, Option<El>)> {
    let (value, rules) = (target.read)(state, &target.id)?;
    let view = view(state, &value, &rules);
    let said = chip_words(state, &value, &rules, &target.id);
    let key = target.chip_key();
    let unset = view.effective.is_empty();
    let content = chip_content(&said, target.id == super::chat::target().id, t);
    let recommended = (field && view.above_tier)
        .then_some(rules.tier)
        .flatten()
        .map(|tier| {
            words(
                format!("{} recommended", tier_label(tier)),
                Type::Small,
                t.warning,
            )
            .key(format!("{key}.recommended"))
        });
    let opener = target.chip_key();
    let trigger = Trigger::new(key, label, content)
        .look(if field {
            TriggerLook::Field
        } else {
            TriggerLook::Quiet
        })
        .value(said.said.summary())
        .open(said.said.open)
        .unset(unset)
        .build(t, pressed(target, opener));
    Some((trigger, recommended))
}

/// The chip of a chat's model, whose picker gives the keyboard to `opener` when it closes.
pub(crate) fn chat_chip(
    said: &ChipWords,
    target: Target,
    opener: String,
    label: &str,
    t: &Tokens,
) -> Control {
    Trigger::new(target.chip_key(), label, chip_content(said, true, t))
        .look(TriggerLook::Quiet)
        .size(system::Size::Compact)
        .value(said.said.summary())
        .open(said.said.open)
        .unset(said.said.model.is_none())
        .build(t, pressed(target, opener))
}

fn pressed(target: Target, opener: String) -> impl Fn(&mut State, &mut Tx) + 'static {
    move |state: &mut State, tx: &mut Tx| {
        if picker(state).is_some_and(|p| p.target.id == target.id) {
            close(state, tx);
        } else {
            open(state, target.clone(), (None, Some(opener.clone())), tx);
        }
    }
}

fn chip_content(chip: &ChipWords, omit_harness_with_mark: bool, t: &Tokens) -> El {
    let said = &chip.said;
    let mut line = Inline::tight().min_w(0.0).items_center();
    if let Some(mark) = &chip.mark {
        line = line.child(system::icon(
            mark.clone(),
            IconSize::Regular,
            t.text_primary,
        ));
    }
    let show_harness = !(omit_harness_with_mark
        && chip.mark.is_some()
        && said.setup.is_none()
        && said.model.is_some());
    if show_harness {
        line = line.child(words(said.name.clone(), Type::Body, t.text_primary));
    }
    if let Some(setup) = said.setup {
        return line
            .child(words("·", Type::Body, t.text_tertiary))
            .child(words(setup.said(), Type::Body, t.accent))
            .a11y_hidden();
    }
    if let Some(model) = &said.model {
        if show_harness {
            line = line.child(words("›", Type::Body, t.text_tertiary));
        }
        line = line.child(
            words(
                model.clone(),
                Type::Body,
                if model == "Choose a model" {
                    t.accent
                } else if said.missing {
                    t.warning
                } else {
                    t.text_primary
                },
            )
            .min_w(0.0)
            .shrink(),
        );
    }
    if let Some(effort) = &said.effort {
        line = line
            .child(words("·", Type::Body, t.text_tertiary))
            .child(words(effort.clone(), Type::Body, t.text_secondary));
    }
    if let Some(payer) = &said.payer {
        line = line
            .child(words("·", Type::Body, t.text_tertiary))
            .child(words(
                payer.clone(),
                Type::Body,
                if said.missing {
                    t.warning
                } else {
                    t.text_secondary
                },
            ));
    }
    if let Some(kind) = said.kind {
        line = line
            .child(words("·", Type::Body, t.text_tertiary))
            .child(words(kind_label(kind), Type::Body, t.text_secondary));
    }
    line.a11y_hidden()
}

pub(crate) fn badge(state: &State, t: &Tokens, value: &Route) -> El {
    let rules = Rules {
        harnesses: state
            .facts
            .harnesses
            .iter()
            .map(RouteHarness::from)
            .collect(),
        ..Rules::default()
    };
    let view = view(state, value, &rules);
    let tier = view.tier.as_ref();
    let mark = TierInfo::mark(tier, false);
    let quiet = tier.is_some_and(|t| t.tier.is_some());
    let model_ink = if view.missing {
        t.warning
    } else {
        t.text_primary
    };
    let effort_ink = if view.effort_missing {
        t.warning
    } else {
        t.accent
    };
    attn_ui::blocks::pill(
        [
            words(view.harness_name.clone(), Type::Small, t.text_secondary)
                .wrap_anywhere()
                .shrink()
                .min_w(0.0),
            words(view.model_label.clone(), Type::Small, model_ink)
                .wrap_anywhere()
                .shrink()
                .min_w(0.0),
        ]
        .into_iter()
        .chain((!mark.is_empty()).then(|| {
            words(
                mark,
                Type::Small,
                if quiet { t.text_tertiary } else { t.warning },
            )
        }))
        .chain(
            (!value.effort.is_empty())
                .then(|| words(value.effort.clone(), Type::Small, effort_ink)),
        ),
        t,
    )
}

pub(crate) type Wanted = (String, bool, &'static str);

pub(crate) fn discover_wanted(
    state: &mut State,
    machine: bool,
    wanted: Vec<Wanted>,
    tx: &mut Tx,
) -> bool {
    let mut asked = false;
    if let Some(p) = picker(state)
        && let Some((_, rules)) = browsed(state, p)
    {
        for h in &rules.harnesses {
            if h.discovery {
                asked |= catalogs::discover_at(
                    state,
                    &rules.host,
                    rules.machine,
                    &h.id,
                    h.kind(),
                    false,
                    tx,
                );
            }
            let at = harness_at(&rules, &h.id);
            if h.chat && state.window.accounts.listed(&at).is_none() {
                crate::accounts::list(state, at, false, tx);
            }
        }
    }
    for (id, discovery, kind) in wanted {
        if discovery {
            asked |= catalogs::discover_at(state, "", machine, &id, kind, false, tx);
        }
        let chat = kind == crate::harness::catalog::CHAT_KIND;
        let at = Harness {
            host: String::new(),
            agent: id,
        };
        if chat && state.window.accounts.listed(&at).is_none() {
            crate::accounts::list(state, at, false, tx);
        }
    }
    asked
}

pub(crate) fn wanted_at(
    state: &State,
    target: &Target,
) -> Option<(String, bool, String, &'static str)> {
    let (value, rules) = (target.read)(state, &target.id)?;
    let h = rules
        .harnesses
        .iter()
        .find(|h| h.id == value.harness && h.discovery)?;
    Some((rules.host, rules.machine, h.id.clone(), h.kind()))
}

pub(crate) fn wanted(state: &State, target: &Target) -> Option<Wanted> {
    let (value, rules) = (target.read)(state, &target.id)?;
    let h = rules.harnesses.iter().find(|h| h.id == value.harness)?;
    Some((h.id.clone(), h.discovery, h.kind()))
}

pub(super) fn toggle(state: &mut State, target: Target, opener: String, tx: &mut Tx) {
    let anchor = Some(target.chip_key());
    toggle_at(state, target, anchor, Some(opener), tx);
}

pub(super) fn toggle_at(
    state: &mut State,
    target: Target,
    anchor: Option<String>,
    opener: Option<String>,
    tx: &mut Tx,
) {
    if picker(state).is_some_and(|p| p.target.id == target.id) {
        close(state, tx);
        return;
    }
    open_at(state, target, anchor, (None, opener), tx);
}

pub(super) fn open(
    state: &mut State,
    target: Target,
    (harness, opener): (Option<&str>, Option<String>),
    tx: &mut Tx,
) {
    let anchor = Some(target.chip_key());
    open_at(state, target, anchor, (harness, opener), tx);
}

fn open_at(
    state: &mut State,
    target: Target,
    anchor: Option<String>,
    (harness, opener): (Option<&str>, Option<String>),
    tx: &mut Tx,
) {
    let opener = opener.or_else(|| {
        tx.focused()
            .map(str::to_owned)
            .filter(|f| !f.starts_with(PICKER))
    });
    let ret = opener
        .clone()
        .map(|key| crate::focus::FocusReturn::Control { key, ring: true })
        .unwrap_or_else(|| crate::focus::FocusReturn::from_tx(tx));
    let waiting = harness.is_some() && crate::chat::session_of_target(&target.id).is_some();
    state.window.settings.route_picker = Some(Picker {
        pane: pane::Pane::default(),
        purpose: if waiting {
            Purpose::Send
        } else {
            Purpose::Pick
        },
        target,
        layer: state.window.layer(),
        anchor,
        opener,
        query: TextEdit::default(),
        kind: None,
        column: Column::Sources,
        source: None,
        model: None,
        effort: None,
        found: None,
        provider: None,
        unfolded: Vec::new(),
        moved: false,
        keys_in: FILTER.to_owned(),
    });
    let landing = with_open(state, |o| {
        let source = harness.map_or_else(|| o.source.clone(), |id| Source::Harness(id.to_owned()));
        let row = o.sources.iter().find(|r| r.source == source);
        let column = match row {
            Some(r) if r.disabled || r.source == Source::None => Column::Sources,
            Some(r) if r.setup.is_some() => Column::Setup,
            Some(_) if let Some(c) = o.connection => match o.shown.view.selected {
                Some(_) if c.state != "connected" => Column::Pane,
                None if o.model.is_none() => Column::Providers,
                _ => Column::Models,
            },
            Some(_) => Column::Models,
            None => Column::Sources,
        };
        (source, column)
    });
    if let (Some((source, column)), Some(p)) = (landing, picker_mut(state)) {
        p.source = Some(source);
        p.column = column;
    }
    refresh_catalogs(state, tx);
    state
        .window
        .open_overlay_focus(crate::focus::Overlay::RoutePicker, FILTER, true, ret, tx);
    follow_choices(state, tx);
    super::invalidate(state);
}

pub(super) fn manage(state: &mut State, h: Harness, tx: &mut Tx) {
    let opener = super::chat::providers_key(&h);
    let target = Target {
        id: format!("{}:{}", h.agent, h.host),
        read: |state, id| {
            let (agent, host) = id.split_once(':')?;
            let harness = state.facts.harnesses.iter().find(|h| h.id == agent)?;
            Some((
                Route::new(agent, "", ""),
                Rules {
                    host: host.into(),
                    fixed_harness: true,
                    harnesses: vec![RouteHarness::through(harness, CHAT_KIND)],
                    ..Rules::default()
                },
            ))
        },
        write: |_, _, _, _| {},
    };
    open_at(
        state,
        target,
        Some(opener.clone()),
        (None, Some(opener)),
        tx,
    );
    if let Some(p) = picker_mut(state) {
        p.purpose = Purpose::Manage;
        p.column = Column::Providers;
    }
    sync_focus(state, tx);
}

fn refresh_catalogs(state: &mut State, tx: &mut Tx) {
    let Some((_, rules)) = picker(state).and_then(|p| browsed(state, p)) else {
        return;
    };
    for h in &rules.harnesses {
        if h.discovery {
            if h.chat {
                catalogs::renew(state, &rules.host, rules.machine, &h.id, h.kind(), tx);
            } else {
                catalogs::discover_at(state, &rules.host, rules.machine, &h.id, h.kind(), true, tx);
            }
        }
        let at = harness_at(&rules, &h.id);
        if h.chat && state.window.accounts.listed(&at).is_none() {
            crate::accounts::list(state, at, false, tx);
        }
    }
}

pub(super) fn open_effort(state: &mut State, target: Target, opener: String, tx: &mut Tx) {
    if picker(state).is_some_and(|p| p.target.id == target.id) {
        close(state, tx);
        return;
    }
    open(state, target, (None, Some(opener)), tx);
    enter_efforts(state);
    sync_focus(state, tx);
}

fn enter_efforts(state: &mut State) {
    let level = with_open(state, |o| {
        o.efforts.get(o.effort.unwrap_or_default()).cloned()
    })
    .flatten();
    if let Some(p) = picker_mut(state)
        && p.column == Column::Models
        && let Some(level) = level
    {
        p.column = Column::Efforts;
        p.effort = Some(level);
    }
}

pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    pane::leave(state);
    state.window.settings.route_picker = None;
    state
        .window
        .pop_overlay(crate::focus::Overlay::RoutePicker, tx);
}

pub(crate) fn on_layer_changed(
    settings: &mut super::Dialog,
    focus: &mut crate::focus::FocusStack,
    layer: Option<crate::shell::Layer>,
) {
    if settings
        .route_picker
        .as_ref()
        .is_some_and(|p| p.layer != layer)
    {
        settings.route_picker = None;
        focus.leave_overlay(crate::focus::Overlay::RoutePicker);
    }
}

pub(crate) fn follow_choices(state: &mut State, tx: &mut Tx) {
    let Some(p) = picker(state) else { return };
    if matches!(p.purpose, Purpose::Send | Purpose::Choose { waiting: true })
        && let Some(id) = crate::chat::session_of_target(&p.target.id)
    {
        if crate::chat::active_chat_session(state).as_deref() != Some(id) {
            pane::leave(state);
            state.window.settings.route_picker = None;
            state
                .window
                .leave_overlay(crate::focus::Overlay::RoutePicker);
            return;
        }
        if !with_open(state, |o| {
            pane::signing(state, o) && o.column() == Column::Pane
        })
        .unwrap_or_default()
            && let Some((value, rules)) = (p.target.read)(state, &p.target.id)
            && matches!(
                providers::availability(state, &harness_at(&rules, &value.harness), &value.model),
                Some(Availability::Answer(..))
            )
        {
            close(state, tx);
            return;
        }
    }
    let Some((provider, mark, effort, expand, active, missing_hit)) = with_open(state, |o| {
        let c = o.connection;
        let mark = o.model.map(|i| o.choices[i].mark(&o.shown.rows));
        let effort = o.effort.map(|i| o.efforts[i].clone());
        let expand = o.row().filter(|r| c.is_some() && r.more).and_then(|_| {
            let group = providers::choice_group(o, &o.choices[o.model?]);
            Some((o.source.clone(), group.to_owned()))
        });
        let known = c.is_some()
            && (o.shown.view.selected.is_some()
                || o.value.model.is_empty()
                || o.shown.view.discovered.catalog.is_some());
        (
            c.filter(|_| known && !o.unmarked()).map(|c| c.id.clone()),
            mark,
            effort,
            expand,
            o.active(),
            o.searching() && o.result().is_none(),
        )
    }) else {
        return;
    };
    if let Some(p) = picker_mut(state) {
        if let Some(provider) = provider {
            p.provider = Some(provider);
            p.model = Some(mark.unwrap_or(Mark::Empty));
            p.effort = effort;
        }
        if let Some(group) = expand
            && !p.unfolded.contains(&group)
        {
            p.unfolded.push(group);
        }
        if missing_hit {
            p.found = None;
        }
    }
    if let Some(active) = active {
        tx.scroll_into_view(active);
    }
    sync_focus(state, tx);
}

pub(crate) fn sync_focus(state: &mut State, tx: &mut Tx) {
    let Some(wanted) = with_open(state, |o| o.keys_in(state)) else {
        return;
    };
    if let Some(p) = picker_mut(state)
        && p.keys_in != wanted
    {
        p.keys_in = wanted.clone();
        tx.focus_and_reveal(wanted, true);
    }
}

pub(crate) fn follow_target(state: &mut State, tx: &mut Tx) {
    if let Some(p) = picker(state)
        && (p.target.read)(state, &p.target.id).is_none()
    {
        close(state, tx);
        return;
    }
    sync_focus(state, tx);
}

fn write(state: &mut State, route: Route, tx: &mut Tx) {
    let Some(p) = picker(state) else { return };
    let kind = browsed(state, p).and_then(|(_, rules)| rules.kind_of(&route.harness));
    let route = Route { kind, ..route };
    let target = p.target.clone();
    let current = (target.read)(state, &target.id).map(|(value, _)| value);
    close(state, tx);
    if current.as_ref() != Some(&route) {
        (target.write)(state, &target.id, route, tx);
    }
}

fn set_up(state: &mut State, source: &Source, tx: &mut Tx) {
    let Some(p) = picker_mut(state) else { return };
    p.source = Some(source.clone());
    p.column = Column::Setup;
    follow_kind(state, tx);
    let Some((_, rules)) = picker(state).and_then(|p| browsed(state, p)) else {
        return;
    };
    crate::accounts::act(state, harness_at(&rules, source.harness()), tx);
    sync_focus(state, tx);
}

fn leave_setup(state: &mut State, tx: &mut Tx) {
    if let Some(provider) = with_open(state, |o| o.setting_up()).flatten() {
        crate::accounts::stop(state, &provider, tx);
    }
    if let Some(p) = picker_mut(state) {
        p.column = Column::Sources;
    }
    sync_focus(state, tx);
}

#[derive(Clone)]
enum Act {
    Provider(Source, String),
    Expand(String),
    Write(Route),
    Enter(Source),
    SetUp(Source),
    Nothing,
}

fn act_of(o: &Open) -> Act {
    if o.searching() {
        return match o.result() {
            Some(i) if i < o.found.len() => o.found[i].act.clone(),
            Some(_) => match &o.typed {
                Some(typed) if !typed.refused => Act::Write(typed.route.clone()),
                _ => Act::Nothing,
            },
            None => Act::Nothing,
        };
    }
    if o.setup().is_some() {
        return Act::SetUp(o.source.clone());
    }
    match o.column() {
        Column::Sources => match o.source_row() {
            None => Act::Nothing,
            Some(row) if row.disabled => Act::Nothing,
            Some(row) if row.source == Source::None => Act::Write(Route::default()),
            Some(row) if row.setup.is_some() => Act::SetUp(row.source.clone()),
            Some(row) if row.alone => Act::Write(alone(&row.source)),
            Some(row) => Act::Enter(row.source.clone()),
        },
        Column::Providers => match o.connection {
            Some(c) => Act::Provider(o.source.clone(), c.id.clone()),
            None => Act::Nothing,
        },
        Column::Models
            if let Some(Choice::More(group, _)) = o.model.and_then(|i| o.choices.get(i)) =>
        {
            Act::Expand(group.clone())
        }
        Column::Models => match o.row() {
            Some(row) if row.enabled => Act::Write(o.model_pick(row)),
            _ => Act::Nothing,
        },
        Column::Efforts => match (o.row(), o.effort) {
            (Some(row), Some(i)) if row.enabled => Act::Write(effort_pick(
                &o.source,
                row,
                &o.value,
                o.rules,
                &o.efforts[i],
            )),
            _ => Act::Nothing,
        },
        Column::Setup | Column::Pane => Act::Nothing,
    }
}

fn alone(source: &Source) -> Route {
    Route {
        harness: source.harness().to_owned(),
        ..Route::default()
    }
}

fn run(state: &mut State, act: Act, tx: &mut Tx) {
    match act {
        Act::Write(route) => write(state, route, tx),
        Act::Enter(source) => enter(state, source, tx),
        Act::SetUp(source) => set_up(state, &source, tx),
        Act::Provider(source, id) => provider(state, source, id, true, tx),
        Act::Expand(group) => expand(state, group, tx),
        Act::Nothing => {}
    }
}

fn expand(state: &mut State, group: String, tx: &mut Tx) {
    let Some((source, at)) = with_open(state, |o| {
        (
            o.source.clone(),
            o.choices
                .iter()
                .position(|c| matches!(c,Choice::More(g,_) if g==&group)),
        )
    }) else {
        return;
    };
    if let Some(p) = picker_mut(state) {
        p.unfolded.push((source, group));
        p.column = Column::Models;
    }
    let next = with_open(state, |o| {
        o.choices.get(at?).map(|choice| choice.mark(&o.shown.rows))
    })
    .flatten();
    if let Some(p) = picker_mut(state) {
        p.model = next;
        p.effort = None;
    }
    sync_focus(state, tx);
}

fn provider(state: &mut State, source: Source, id: String, enter: bool, tx: &mut Tx) {
    pane::leave(state);
    if let Some(p) = picker_mut(state) {
        p.query = TextEdit::default();
        p.found = None;
        p.column = Column::Providers;
        p.source = Some(source);
        p.provider = Some(id);
        p.pane = pane::Pane::default();
        p.model = None;
        p.effort = None;
    }
    if enter
        && with_open(state, |o| {
            o.p.purpose == Purpose::Manage
                || o.connection.is_some_and(|c| c.state != "connected")
                || pane::signing(state, o)
        })
        .unwrap_or_default()
    {
        pane::toggle(state, tx);
    } else if enter {
        let mark = with_open(state, |o| {
            o.choices
                .get(o.model.unwrap_or(0))
                .map(|choice| choice.mark(&o.shown.rows))
        })
        .flatten();
        if let Some(p) = picker_mut(state) {
            p.model = mark;
            p.column = Column::Models;
        }
    }
    sync_focus(state, tx);
}

fn enter(state: &mut State, source: Source, tx: &mut Tx) {
    let multi = with_open(state, |o| {
        !providers::for_source(state, o.rules, &source).is_empty()
    })
    .unwrap_or_default();
    if let Some(p) = picker_mut(state) {
        if p.source.as_ref() != Some(&source) {
            p.provider = None;
            p.pane = pane::Pane::default();
            p.model = None;
            p.effort = None;
        }
        p.source = Some(source);
        p.column = if multi {
            Column::Providers
        } else {
            Column::Models
        };
    }
    follow_kind(state, tx);
    sync_focus(state, tx);
}

fn follow_kind(state: &mut State, tx: &mut Tx) {
    let kind = with_open(state, |o| {
        o.rules
            .kind_of(o.source.harness())
            .filter(|kind| o.rules.kind != Some(*kind))
    })
    .flatten();
    if let (Some(kind), Some(p)) = (kind, picker_mut(state)) {
        p.kind = Some(kind);
        refresh_catalogs(state, tx);
    }
}

fn switch_kind(state: &mut State, kind: &'static str, tx: &mut Tx) {
    let Some(p) = picker_mut(state) else { return };
    p.kind = Some(kind);
    p.found = None;
    let elsewhere = with_open(state, |o| {
        (o.source != Source::None && o.rules.kind_of(o.source.harness()) != Some(kind)).then(|| {
            (o.rules.harnesses.iter())
                .find(|h| h.kind() == kind)
                .map(|h| Source::Harness(h.id.clone()))
        })
    })
    .flatten()
    .flatten();
    if let (Some(source), Some(p)) = (elsewhere, picker_mut(state)) {
        p.source = Some(source);
        p.provider = None;
        p.pane = pane::Pane::default();
        p.model = None;
        p.effort = None;
        p.column = Column::Sources;
    }
    refresh_catalogs(state, tx);
    sync_focus(state, tx);
}

fn browse(state: &mut State, source: Source, tx: &mut Tx) {
    pane::leave(state);
    if let Some(p) = picker_mut(state) {
        p.source = Some(source);
        p.provider = None;
        p.pane = pane::Pane::default();
        p.model = None;
        p.effort = None;
    }
    sync_focus(state, tx);
}

fn on_key(state: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
    if key.is_command('e')
        && !key.mods.shift
        && !key.mods.alt
        && with_open(state, |o| o.can_toggle_connection()).unwrap_or_default()
    {
        pane::toggle(state, tx);
        return true;
    }
    let Some((step, column)) = with_open(state, |o| (keyed(o, key), o.column())) else {
        return false;
    };
    if let Some(p) = picker_mut(state) {
        p.column = column;
    }
    match step {
        Step::Ignore => return false,
        Step::Close => close(state, tx),
        Step::LeaveSetup => leave_setup(state, tx),
        Step::Clear => {
            if let Some(p) = picker_mut(state) {
                p.query = TextEdit::default();
                p.found = None;
            }
        }
        Step::Act(act) => run(state, act, tx),
        Step::Browse(source) => browse(state, source, tx),
        Step::Provider(source, id) => provider(state, source, id, false, tx),
        Step::Found(i) => {
            if let Some(p) = picker_mut(state) {
                p.found = Some(i);
            }
        }
        Step::Column(Column::Efforts) => enter_efforts(state),
        Step::Column(column) => {
            if let Some(p) = picker_mut(state) {
                p.column = column;
            }
            if column != Column::Sources {
                follow_kind(state, tx);
            }
        }
        Step::Kind(kind) => switch_kind(state, kind, tx),
        Step::Model(id) => {
            if let Some(p) = picker_mut(state) {
                p.model = Some(id);
                p.effort = None;
            }
        }
        Step::Effort(effort) => {
            if let Some(p) = picker_mut(state) {
                p.effort = Some(effort);
            }
        }
    }
    if let Some(active) = with_open(state, |o| o.active()).flatten() {
        tx.scroll_into_view(active);
    }
    sync_focus(state, tx);
    true
}

enum Step {
    Ignore,
    Close,
    LeaveSetup,
    Clear,
    Act(Act),
    Browse(Source),
    Provider(Source, String),
    Found(Hit),
    Column(Column),
    Kind(&'static str),
    Model(Mark),
    Effort(String),
}

fn source_step(o: &Open, by: isize) -> Option<Source> {
    let at = o.sources.iter().position(|r| r.source == o.source)? as isize;
    let next = (at + by).clamp(0, o.sources.len() as isize - 1) as usize;
    Some(o.sources[next].source.clone())
}

fn keyed(o: &Open, key: &KeyEvent) -> Step {
    let mods = key.mods;
    if (mods.cmd || mods.ctrl) && matches!(key.key, Key::Up | Key::Down) {
        let by = if key.key == Key::Down { 1 } else { -1 };
        return source_step(o, by).map_or(Step::Ignore, Step::Browse);
    }
    if mods.cmd || mods.ctrl || mods.alt || mods.shift {
        return Step::Ignore;
    }
    if key.key == Key::Escape {
        return if o.searching() {
            Step::Clear
        } else {
            Step::Close
        };
    }
    if key.key == Key::Tab && o.rules.switches_kind {
        return Step::Kind(match o.rules.kind {
            Some(CHAT_KIND) => TERMINAL_KIND,
            _ => CHAT_KIND,
        });
    }
    if key.key == Key::Enter {
        if o.unmarked() && !o.searching() && o.column() == Column::Providers {
            return Step::Act(Act::Nothing);
        }
        return Step::Act(act_of(o));
    }
    let by: isize = match key.key {
        Key::Up => -1,
        Key::Down => 1,
        _ => 0,
    };
    if o.searching() {
        if by == 0 {
            return Step::Ignore;
        }
        let last = o.found.len().saturating_sub(1) as isize;
        let next = o.result().map_or(if by > 0 { 0 } else { last }, |i| {
            (i as isize + by).clamp(0, last)
        });
        return o.hit(next as usize).map_or(Step::Ignore, Step::Found);
    }
    match (&key.key, o.column()) {
        (Key::Up | Key::Down, Column::Sources) => {
            source_step(o, by).map_or(Step::Ignore, Step::Browse)
        }
        (Key::Up | Key::Down, Column::Providers) => {
            let last = o.connections.len() - 1;
            let marked = o.connection.filter(|_| !o.unmarked());
            let at = o
                .connections
                .iter()
                .position(|c| Some(&c.id) == marked.map(|m| &m.id));
            let next = at.map_or(if by > 0 { 0 } else { last }, |i| {
                i.saturating_add_signed(by).min(last)
            });
            Step::Provider(o.source.clone(), o.connections[next].id.clone())
        }
        (Key::Up | Key::Down, Column::Models) => {
            let last = o.choices.len() - 1;
            let next = o.model.map_or(if by > 0 { 0 } else { last }, |i| {
                i.saturating_add_signed(by).min(last)
            });
            Step::Model(o.choices[next].mark(&o.shown.rows))
        }
        (Key::Up | Key::Down, Column::Efforts) => {
            let at = o.effort.unwrap_or(0) as isize;
            match o
                .efforts
                .get((at + by).clamp(0, o.efforts.len() as isize - 1) as usize)
            {
                Some(effort) => Step::Effort(effort.clone()),
                None => Step::Ignore,
            }
        }
        (Key::Left, Column::Setup) => Step::LeaveSetup,
        (Key::Left, Column::Efforts) => Step::Column(Column::Models),
        (Key::Left, Column::Models) if o.connection.is_some() => Step::Column(Column::Providers),
        (Key::Left, Column::Providers) if o.shows_sources() => Step::Column(Column::Sources),
        (Key::Right, Column::Providers) => Step::Act(act_of(o)),
        (Key::Left, Column::Models) if o.shows_sources() => Step::Column(Column::Sources),
        (Key::Right, Column::Sources) => match o.source_row() {
            Some(row) if row.disabled || row.source == Source::None => Step::Ignore,
            Some(row) if row.setup.is_some() => Step::Column(Column::Setup),
            Some(_) if o.connection.is_some() => Step::Column(Column::Providers),
            Some(_) => Step::Column(Column::Models),
            None => Step::Ignore,
        },
        (Key::Right, Column::Models) if !o.efforts.is_empty() => Step::Column(Column::Efforts),
        _ => Step::Ignore,
    }
}

/// The picker's width, as the a3 prototype draws it: three columns beside each other.
const PICKER_WIDTH: f32 = 660.0;
const WITH_PROVIDERS: f32 = 846.0;
const WITH_ICONS: f32 = 715.0;
const PROVIDERS_WIDTH: f32 = WITH_PROVIDERS - PICKER_WIDTH;
const SOURCES_WIDTH: f32 = 196.0;
/// The efforts column, as the prototype draws it: "Default · medium" whole.
const EFFORTS_WIDTH: f32 = 148.0;
/// The columns' height, as the prototype draws it: eight rows before a column scrolls.
const COLUMNS_TALL: f32 = 302.0;

pub(crate) fn overlay(state: &State, t: &Tokens, scale: f32, layers: &mut Vec<El>) {
    let Some(p) = picker(state) else { return };
    let Some((value, rules)) = browsed(state, p) else {
        return;
    };
    let o = read(state, p, &rules, value);
    let narrow = state
        .window
        .desk
        .window_w
        .is_some_and(|w| w < WITH_PROVIDERS);
    let width = if o.connections.is_empty() {
        PICKER_WIDTH
    } else if narrow {
        WITH_ICONS
    } else {
        WITH_PROVIDERS
    };
    let surface = Frame::menu(t).draw_holding(
        col()
            .key(PICKER)
            .role("dialog")
            .label(if p.purpose == Purpose::Manage {
                "Providers"
            } else {
                "Choose a model"
            })
            .w(width)
            .on_layout_tx(|state: &mut State, _, tx: &mut Tx| {
                if let Some(p) = picker_mut(state)
                    && std::mem::take(&mut p.moved)
                {
                    let key = p.keys_in.clone();
                    tx.focus_and_reveal(key, true);
                }
                sync_focus(state, tx);
            })
            .child(search_row(state, &o, t))
            .children(kind_row(&o, t))
            .children(o.message(state).map(|text| {
                attn_ui::finder::control_row(
                    words(text, Type::Body, t.text_secondary).key(format!("{PICKER}.why")),
                    row(),
                )
            }))
            .children(account_problem(state, &o, t))
            .children(pane::notice(state, &o).map(|message| {
                attn_ui::finder::control_row(
                    words(message.clone(), Type::Body, t.text_secondary)
                        .wrap()
                        .key(format!("{PICKER}.notice")),
                    row(),
                )
            }))
            .child(
                system::ring_scroll_beside_bar(columns(state, &o, scale, narrow, t))
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .on_at_bottom(stand_over_chip_unless_whole)
                    .scroll_bar_styled(attn_ui::page_scroll_bar(t)),
            )
            .child(footer(state, &o, t))
            .modal_tx(true, close)
            .modal_primary_repost(true)
            .modal_wheel_through(true)
            .focus_return(
                p.opener
                    .clone()
                    .or_else(|| p.anchor.clone())
                    .unwrap_or_else(|| p.target.chip_key()),
            ),
    );
    let above_draft = p
        .opener
        .as_ref()
        .filter(|key| {
            !o.connections.is_empty()
                && key.ends_with(".chat.composer")
                && p.anchor.as_ref() == Some(&p.target.chip_key())
        })
        .map(|key| format!("{key}.card"));
    layers.push(match &p.anchor {
        Some(anchor) => anchored(
            attn_ui::kit(t),
            surface,
            above_draft.as_ref().unwrap_or(anchor),
            Placement::BottomStart,
            4.0,
        ),
        None => system::over_window(surface),
    });
}

fn account_problem(state: &State, o: &Open, t: &Tokens) -> Option<El> {
    let listed = state
        .window
        .accounts
        .listed(&harness_at(o.rules, o.source.harness()))?;
    if listed.status != "unavailable" || o.connections.is_empty() {
        return None;
    }
    Some(Refusal::new(format!("{PICKER}.account-error"), listed.message.clone()?).build(t))
}

fn search_row(state: &State, o: &Open, t: &Tokens) -> El {
    let prompt = if o.p.purpose == Purpose::Manage {
        "Paste a key"
    } else {
        "Search models"
    };
    let field = attn_ui::finder::field(
        TextInput::new(&o.p.query)
            .key(FILTER)
            .plain()
            .width(None)
            .label(prompt)
            .placeholder(prompt)
            .active_descendant(o.active())
            .on_edit(|state: &mut State| &mut picker_mut(state).unwrap().query)
            .on_input_paste(pane::paste)
            .on_change(|state: &mut State, tx: &mut Tx| {
                let hit = with_open(state, |o| o.hit(0)).flatten();
                if let Some(p) = picker_mut(state) {
                    if p.query.text.is_empty() && p.column == Column::Pane {
                        return;
                    }
                    p.pane = pane::Pane::default();
                    if p.column == Column::Pane {
                        p.column = Column::Providers;
                    }
                    if p.purpose == Purpose::Manage {
                        p.query = TextEdit::default();
                    }
                    p.found = hit;
                }
                tx.scroll_into_view(found_key(0));
            })
            .on_key(on_key),
    )
    .build(attn_ui::kit(t));
    let machine = (!o.rules.host.is_empty()).then(|| {
        attn_ui::finder::chip(
            t,
            format!("{PICKER}.machine"),
            crate::machine::Machines::of(&state.facts).name(Some(&o.rules.host)),
        )
    });
    attn_ui::finder::input_row(
        Some(system::icon(
            &attn_ui::icon::SEARCH,
            IconSize::Small,
            t.text_tertiary,
        )),
        field,
        machine,
    )
    .border_sides([0.0, 0.0, 1.0, 0.0], t.border_subtle)
}

fn kind_label(kind: &str) -> &'static str {
    if kind == CHAT_KIND {
        "Chat"
    } else {
        "Terminal"
    }
}

fn kind_row(o: &Open, t: &Tokens) -> Option<El> {
    if !o.rules.switches_kind {
        return None;
    }
    let switch = Segmented::new(format!("{PICKER}.kind"), "Open in")
        .without_tab_stops()
        .options([TERMINAL_KIND, CHAT_KIND].map(|kind| {
            Segment::new(format!("{PICKER}.kind.{kind}"), kind_label(kind))
                .chosen(o.rules.kind == Some(kind))
                .on_press(move |state: &mut State, tx: &mut Tx| switch_kind(state, kind, tx))
        }))
        .build(t);
    Some(
        attn_ui::finder::control_row(
            words("Open in", Type::Small, t.text_tertiary),
            El::from(switch),
        )
        .border_sides([0.0, 0.0, 1.0, 0.0], t.border_subtle),
    )
}

fn stand_over_chip_unless_whole(state: &mut State, whole: bool) {
    if let Some(p) = picker_mut(state)
        && !whole
        && p.anchor.is_some()
    {
        p.anchor = None;
        p.moved = true;
    }
}

fn columns(state: &State, o: &Open, scale: f32, narrow: bool, t: &Tokens) -> El {
    let mut line = row().w_full().h(COLUMNS_TALL).items_stretch();
    if o.searching() {
        return line.child(
            column_box(format!("{PICKER}.found"), "Models found", found_rows(o, t))
                .grow(1.0)
                .min_w(0.0),
        );
    }
    if o.shows_sources() {
        let icons = narrow && !o.connections.is_empty();
        line = line.child(
            column_box(
                format!("{PICKER}.sources"),
                "Source",
                source_rows(o, icons, t),
            )
            .w(if icons {
                SOURCES_WIDTH - (WITH_PROVIDERS - WITH_ICONS)
            } else {
                SOURCES_WIDTH
            })
            .border_sides([0.0, 1.0, 0.0, 0.0], t.border_subtle),
        );
    }
    if o.source == Source::None {
        return line.child(note(
            &format!("{PICKER}.none"),
            "No agent, so this stays off",
            t,
        ));
    }
    if let Some(provider) = o.setting_up() {
        return line.child(setup_pane(state, o, &provider, scale, t));
    }
    if !o.connections.is_empty() {
        line = line.child(
            column_box(
                format!("{PICKER}.providers"),
                "Provider",
                provider_rows(state, o, t),
            )
            .w(PROVIDERS_WIDTH)
            .border_sides([0.0, 1.0, 0.0, 0.0], t.border_subtle),
        );
    }
    if let Some(c) = o.connection
        && pane::shown(o, c)
    {
        if pane::signing(state, o) {
            return line.child(setup_pane(state, o, &o.harness(), scale, t));
        }
        return line.child(pane::draw(state, o, c, t));
    }
    let mut models = model_rows(o, state.window.now_ms, t);
    models.extend(unconfirmed_sign_in(state, o, t));
    line = line.child(
        column_box(format!("{PICKER}.models"), "Model", models)
            .grow(1.0)
            .min_w(0.0),
    );
    if !o.efforts.is_empty() {
        line = line.child(
            column_box(format!("{PICKER}.efforts"), "Effort", effort_rows(o, t))
                .w(EFFORTS_WIDTH)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.border_subtle),
        );
    }
    line
}

fn unconfirmed_sign_in(state: &State, o: &Open, t: &Tokens) -> Option<El> {
    let Source::Harness(id) = &o.source else {
        return None;
    };
    let provider = harness_at(o.rules, id);
    let listed = state.window.accounts.listed(&provider)?;
    if listed.status != "unconfirmed" {
        return None;
    }
    let said = format!("{} does not say whether you are signed in", listed.name);
    let sign_in = system::Button::new("Connect")
        .look(system::Look::Plain)
        .size(system::Size::Compact)
        .on_press(move |state: &mut State, tx: &mut Tx| {
            crate::accounts::sign_in(state, provider.clone(), tx)
        })
        .build(t);
    Some(
        Inline::loose()
            .w_full()
            .child(
                words(said.clone(), Type::Small, t.text_tertiary)
                    .key(format!("{PICKER}.unconfirmed"))
                    .label(said)
                    .wrap()
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(El::from(sign_in).key(format!("{PICKER}.sign_in"))),
    )
}

fn column_box(key: String, label: &str, rows: Vec<El>) -> El {
    attn_ui::finder::list(key, rows)
        .label(label.to_owned())
        .h_full()
}

fn note(key: &str, said: &str, t: &Tokens) -> El {
    col()
        .grow(1.0)
        .items_center()
        .justify_center()
        .child(words(said.to_owned(), Type::Small, t.text_tertiary).key(key.to_owned()))
}

fn heading(label: &str, t: &Tokens) -> El {
    ListRow::note(
        format!("{PICKER}.head.{}", label.to_lowercase()),
        label.to_owned(),
        Type::Label,
        t.text_tertiary,
        None,
        t,
    )
}

fn option(key: String, name: &str, here: bool, lit: bool, chosen: bool, t: &Tokens) -> ListRow {
    let row = ListRow::new(key, name.to_owned())
        .role("option")
        .unfocusable()
        .chosen(chosen)
        .cursor(here)
        .selected(here || lit)
        .checked(chosen)
        .title(name.to_owned());
    if chosen {
        row.aside(system::glyph(
            attn_ui::glyph::CHECK,
            IconSize::Small,
            t.accent,
        ))
    } else {
        row
    }
}

fn source_rows(o: &Open, icons: bool, t: &Tokens) -> Vec<El> {
    let focused = !o.searching() && o.column() == Column::Sources;
    let stored = (!o.value.harness.is_empty() || o.rules.allow_none).then_some(&o.stored);
    let mut previous = None;
    let mut rows = Vec::new();
    for r in &o.sources {
        if let Some(group) = r.group.as_deref()
            && r.group.as_deref() != previous
            && group != r.name
            && (o.connections.is_empty() || o.rules.switches_kind)
        {
            rows.push(heading(group, t));
        }
        previous = r.group.as_deref();
        let highlighted = !o.searching() && r.source == o.source;
        let mut item = option(
            r.source.key(),
            &r.name,
            highlighted && focused,
            highlighted,
            o.saved && stored == Some(&r.source) && r.setup.is_none(),
            t,
        )
        .disabled(r.disabled);
        if let Some(mark) = &r.mark {
            item = item.lead(system::icon(
                mark.clone(),
                IconSize::Regular,
                t.text_primary,
            ));
        }
        if icons && r.mark.is_some() {
            item = ListRow::new(r.source.key(), &r.name)
                .role("option")
                .unfocusable()
                .cursor(highlighted && focused)
                .selected(highlighted)
                .disabled(r.disabled)
                .help(&r.name)
                .title_el(system::icon(
                    r.mark.clone().unwrap(),
                    IconSize::Regular,
                    t.text_primary,
                ));
        } else if let Some(setup) = r.setup {
            item = item.aside(
                words(setup.said(), Type::Small, t.accent).key(format!("{}.setup", r.source.key())),
            );
        } else if let Some(only) = r.only {
            item = item.aside(
                words(only, Type::Small, t.text_tertiary).key(format!("{}.only", r.source.key())),
            );
        }
        if let Some(note) = r.note {
            item = item.description(note).aside(
                words("●", Type::Small, t.warning).key(format!("{}.unavailable", r.source.key())),
            );
        }
        if !r.disabled {
            let source = r.source.clone();
            let setup = r.setup.is_some();
            let alone = r.alone;
            item = item.on_press(move |state: &mut State, tx: &mut Tx| {
                if source == Source::None {
                    write(state, Route::default(), tx);
                } else if alone {
                    write(state, self::alone(&source), tx);
                } else if setup {
                    set_up(state, &source, tx);
                } else {
                    enter(state, source.clone(), tx);
                }
            });
        }
        rows.push(item.build(t));
    }
    rows
}

fn provider_rows(state: &State, o: &Open, t: &Tokens) -> Vec<El> {
    let now = state.window.now_ms;
    o.connections
        .iter()
        .map(|c| {
            let (word, warning) = providers::status(c, now);
            let ink = if warning {
                t.warning
            } else if c.state == "connected" {
                t.text_secondary
            } else {
                t.accent
            };
            let selected = !o.unmarked() && o.connection.is_some_and(|here| here.id == c.id);
            let act = Act::Provider(o.source.clone(), c.id.clone());
            option(
                provider_key(c),
                &c.name,
                selected && o.column() == Column::Providers,
                selected,
                false,
                t,
            )
            .lead(system::icon(
                providers::mark(state, c),
                IconSize::Regular,
                t.text_primary,
            ))
            .aside(words(word.clone(), Type::Small, ink).key(format!("{}.status", provider_key(c))))
            .description(word)
            .on_press(move |state: &mut State, tx: &mut Tx| run(state, act.clone(), tx))
            .build(t)
        })
        .collect()
}

fn model_rows(o: &Open, now: i64, t: &Tokens) -> Vec<El> {
    let focused = o.column() == Column::Models;
    let mut rows = Vec::new();
    let mut group = None;
    for (i, choice) in o.choices.iter().enumerate() {
        if let Some(c) = o.connection {
            let next = providers::choice_group(o, choice);
            if group != Some(next)
                && let Some((name, detail)) = providers::heading(c, next, now)
            {
                rows.push(
                    Inline::joined()
                        .w_full()
                        .items_center()
                        .child(
                            words(name, Type::Small, t.text_primary)
                                .grow(1.0)
                                .key(format!("{PICKER}.group.{next}")),
                        )
                        .child(
                            words(detail, Type::Small, t.text_tertiary)
                                .key(format!("{PICKER}.group.{next}.detail"))
                                .min_w(0.0)
                                .shrink()
                                .wrap(),
                        ),
                );
            }
            group = Some(next);
        }
        let highlighted = o.model == Some(i);
        match choice {
            Choice::More(group, count) => {
                let act = Act::Expand(group.clone());
                rows.push(
                    option(
                        model_key(i),
                        &format!("More models ({count})"),
                        highlighted && focused,
                        highlighted,
                        false,
                        t,
                    )
                    .on_press(move |state: &mut State, tx: &mut Tx| run(state, act.clone(), tx))
                    .build(t),
                );
            }
            Choice::Model(at) => {
                let r = &o.shown.rows[*at];
                let mut item = option(
                    model_key(i),
                    &r.label,
                    highlighted && focused,
                    highlighted,
                    o.saved && r.chosen,
                    t,
                )
                .disabled(!r.enabled);
                if !r.hint.is_empty() {
                    item = item
                        .aside(words(r.hint.clone(), Type::Small, t.text_tertiary))
                        .description(r.hint.clone());
                } else if let Some(price) = &r.price
                    && o.connection
                        .and_then(|c| providers::payer(c, &r.provider))
                        .is_some_and(|p| p.per_token)
                {
                    let price = providers::price(price);
                    item = item
                        .aside(words(price.clone(), Type::Small, t.text_secondary))
                        .description(price);
                }
                if r.enabled {
                    let next = o.model_pick(r);
                    item = item.on_press(move |state: &mut State, tx: &mut Tx| {
                        write(state, next.clone(), tx)
                    });
                }
                rows.push(item.build(t));
            }
        }
    }
    let view = &o.shown.view;
    if view.discovered.loading && view.discovered.catalog.is_none() {
        rows.push(
            words("Discovering models…", Type::Small, t.text_tertiary)
                .key(format!("{PICKER}.loading"))
                .role("status")
                .label("Discovering models…"),
        );
    }
    if let Some(error) = view.discovered.error {
        rows.push(Refusal::new(format!("{PICKER}.error"), error.to_owned()).build(t));
    }
    rows
}

fn effort_rows(o: &Open, t: &Tokens) -> Vec<El> {
    let Some(row) = o.row() else {
        return Vec::new();
    };
    let focused = o.column() == Column::Efforts;
    o.efforts
        .iter()
        .enumerate()
        .map(|(i, effort)| {
            let highlighted = o.effort == Some(i);
            let chosen = o.saved
                && row.chosen
                && (*effort == o.value.effort
                    || (o.value.effort.is_empty() && *effort == row.default_effort));
            let next = effort_pick(&o.source, row, &o.value, o.rules, effort);
            let mut item = option(
                effort_key(i),
                effort,
                highlighted && focused,
                highlighted,
                chosen,
                t,
            )
            .disabled(!row.enabled);
            if row.enabled {
                item = item
                    .on_press(move |state: &mut State, tx: &mut Tx| write(state, next.clone(), tx));
            }
            item.build(t)
        })
        .collect()
}

fn found_rows(o: &Open, t: &Tokens) -> Vec<El> {
    let marked = o.result();
    let mut rows: Vec<El> = o
        .found
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let act = f.act.clone();
            let mut item = option(found_key(i), &f.label, marked == Some(i), false, false, t)
                .aside(words(f.aside.clone(), Type::Small, t.text_tertiary))
                .description(f.aside.clone());
            if let Some(mark) = &f.mark {
                item = item.lead(system::icon(
                    mark.clone(),
                    IconSize::Regular,
                    t.text_primary,
                ));
            }
            item.on_press(move |state: &mut State, tx: &mut Tx| run(state, act.clone(), tx))
                .build(t)
        })
        .collect();
    if let Some(typed) = &o.typed {
        let next = typed.route.clone();
        let mut item = option(
            found_key(o.found.len()),
            &format!("Use “{}”", typed.route.model),
            marked == Some(o.found.len()),
            false,
            false,
            t,
        )
        .aside(words("model ID", Type::Small, t.text_tertiary))
        .disabled(typed.refused);
        if !typed.refused {
            item =
                item.on_press(move |state: &mut State, tx: &mut Tx| write(state, next.clone(), tx));
        }
        rows.push(item.build(t));
    }
    if rows.is_empty() {
        rows.push(note(
            &format!("{PICKER}.no-match"),
            &format!("No model matches “{}”", o.p.query.text.trim()),
            t,
        ));
    }
    rows
}

fn setup_pane(state: &State, o: &Open, provider: &Harness, scale: f32, t: &Tokens) -> El {
    let place = crate::setup::Place {
        key: SETUP,
        draws_shell: true,
        scale,
    };
    let setup = crate::setup::view(state, &place, provider, t)
        .unwrap_or_else(|| note(SETUP, "", t))
        .grow(1.0)
        .min_w(0.0);
    if o.rules.one_shot
        || o.rules.model_required
        || o.shown.view.pins_unavailable
        || !o.connections.is_empty()
    {
        return setup;
    }
    let route = Route {
        harness: o.source.harness().to_owned(),
        ..Route::default()
    };
    col()
        .grow(1.0)
        .min_w(0.0)
        .items_center()
        .child(setup)
        .child(
            El::from(
                system::Button::new(format!("Use {} default", o.shown.view.harness_name))
                    .on_press(move |state: &mut State, tx: &mut Tx| write(state, route.clone(), tx))
                    .build(t),
            )
            .key(format!("{PICKER}.setup.default")),
        )
}

pub(crate) fn setup_shown(state: &State) -> Option<(String, Harness)> {
    with_open(state, |o| {
        o.setting_up().or_else(|| {
            (!o.searching() && pane::signing(state, o) && o.column() == Column::Pane)
                .then(|| o.harness())
        })
    })
    .flatten()
    .map(|provider| (SETUP.to_owned(), provider))
}

pub(crate) fn setup_outside_chat(state: &State) -> Option<Harness> {
    let p = picker(state)?;
    if crate::chat::session_of_target(&p.target.id).is_some() {
        return None;
    }
    setup_shown(state).map(|(_, h)| h)
}

pub(crate) fn take_back_from_shell(state: &mut State, owner: &Owner, tx: &mut Tx) -> bool {
    let shows = setup_shown(state).is_some_and(|(_, provider)| provider.shell() == *owner);
    if let Some(p) = picker_mut(state).filter(|_| shows) {
        p.column = Column::Sources;
        p.keys_in = FILTER.to_owned();
        tx.focus_and_reveal(FILTER.to_owned(), true);
    }
    shows
}

pub(crate) fn shell_key(state: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(keys) = crate::held_shell::holding(state).cloned() else {
        return false;
    };
    let shows = setup_shown(state).is_some_and(|(_, provider)| provider.shell() == keys);
    if shows
        && picker(state).is_some_and(|p| p.column == Column::Pane)
        && matches!(key.key, Key::Escape | Key::Left)
    {
        if let Some((_, h)) = setup_shown(state) {
            crate::accounts::stop(state, &h, tx);
        }
        sync_focus(state, tx);
        return true;
    }
    shows && picker_keeps(key) && on_key(state, key, tx)
}

fn picker_keeps(key: &KeyEvent) -> bool {
    let mods = key.mods;
    let command = (mods.cmd || mods.ctrl) && !mods.alt && !mods.shift;
    let plain = !(mods.cmd || mods.ctrl || mods.alt || mods.shift);
    command && matches!(key.key, Key::Up | Key::Down)
        || plain && matches!(key.key, Key::Escape | Key::Left)
}

fn connection_chord() -> &'static str {
    if attn_ui::platform() == rune::KeyPlatform::Mac {
        "⌘E"
    } else {
        "Ctrl+E"
    }
}

fn footer(state: &State, o: &Open, t: &Tokens) -> El {
    let searching = o.searching();
    let in_shell = o.column() == Column::Setup
        && (o.setting_up().as_ref())
            .and_then(|p| state.window.accounts.card(p))
            .is_some_and(|card| matches!(card, Card::Shell { .. }));
    let in_pane = !searching && o.column() == Column::Pane;
    let hints = if in_shell || in_pane && pane::signing(state, o) {
        vec![
            Hint::keys("", "↑↓ ↵", " in the terminal"),
            Hint::keys("", "←", " cancel"),
            Hint::keys("", "esc", if in_shell { " close" } else { " back" }).at_end(),
        ]
    } else if in_pane {
        vec![
            Hint::keys("", "⇥", " next"),
            Hint::keys("", "↵", " press"),
            Hint::keys("", "esc", " back").at_end(),
        ]
    } else {
        let mut hints = vec![
            Hint::keys("", if searching { "↑↓" } else { "↑↓ ←→" }, " move"),
            Hint::keys("", "↵", " choose"),
        ];
        if o.connection.is_none() {
            let chat = o
                .sources
                .iter()
                .all(|r| matches!(r.source, Source::Provider { .. }));
            hints.push(Hint::keys(
                "",
                "⌘↑↓",
                if chat { " provider" } else { " agent" },
            ));
        } else if o.can_toggle_connection() {
            hints.push(Hint::keys("", connection_chord(), " connection"));
        }
        if o.rules.switches_kind {
            hints.push(Hint::keys("", "⇥", " terminal or chat"));
        }
        hints.push(Hint::keys("", "esc", if searching { " back" } else { " close" }).at_end());
        hints
    };
    attn_ui::finder::footer(t, PICKER, hints).border_sides([1.0, 0.0, 0.0, 0.0], t.border_subtle)
}
