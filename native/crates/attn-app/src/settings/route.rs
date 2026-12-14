//! A harness route, the harness, model and effort an agent runs on, as a chip that opens the
//! model picker: sources, their models and the model's efforts in three columns, with a search
//! across every source.

use attn_protocol::{ChatProvider, HarnessModel};
use attn_ui::Frame;
use attn_ui::Tokens;
use attn_ui::blocks::{Inline, Refusal, Stack};
use attn_ui::finder::Hint;
use attn_ui::system::{self, Control, IconSize, ListRow, Trigger, TriggerLook, Type, words};
use rune::{El, Key, KeyEvent, TextEdit, Tx, col, row};
use rune_kit::ScrollBar;
use rune_kit::popover::anchored;
use rune_kit::{Placement, TextInput};
use serde::{Deserialize, Serialize};

use super::catalogs::{self, Catalog, Discovered, TIER_OVERRIDES};
use crate::State;
use crate::accounts::{Card, Harness, Provider};
use crate::held_shell::Owner;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Route {
    pub(crate) harness: String,
    pub(crate) model: String,
    pub(crate) effort: String,
}

impl Route {
    pub(crate) fn new(harness: &str, model: &str, effort: &str) -> Route {
        Route {
            harness: harness.into(),
            model: model.into(),
            effort: effort.into(),
        }
    }
}

/// A harness as a route offers it.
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
    /// `h` as it runs in a session of `kind`; without an adapter for it, it is unavailable and
    /// takes no pins.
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

    /// The kind of session the route runs in, whose adapter lists its models.
    pub(crate) fn kind(&self) -> &'static str {
        if self.chat {
            crate::harness::catalog::CHAT_KIND
        } else {
            crate::harness::catalog::TERMINAL_KIND
        }
    }

    /// With the model and effort attn launches this harness's terminal on when a route names none.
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

/// What a route may hold, as the surface that edits it decides.
#[derive(Clone, Default)]
pub(crate) struct Rules {
    /// The machine whose models the route picks from; empty is the home.
    pub(crate) host: String,
    pub(crate) harnesses: Vec<RouteHarness>,
    pub(crate) allow_none: bool,
    pub(crate) fixed_harness: bool,
    pub(crate) require_available: bool,
    /// The tier the work needs: the route without a model runs the harness's default for it.
    pub(crate) tier: Option<&'static str>,
    /// What the route without a harness is called, when not "None".
    pub(crate) none_label: Option<&'static str>,
    /// What the route without a harness runs, whose models it may still pin; its model and
    /// effort are what the route without them runs on that harness.
    pub(crate) inherited: Option<Route>,
    /// The route runs one-shot calls, so a model that cannot answer one is refused.
    pub(crate) one_shot: bool,
    /// The route always runs a model, as a running chat's does: the picker offers no harness
    /// default, its effort column keeps a Default row, and a model pick keeps the effort.
    pub(crate) model_required: bool,
    /// The provider the route runs on, when the target knows it apart from the catalog, as a
    /// chat does from its state.
    pub(crate) provider: Option<String>,
    /// The providers a one-shot route offers in place of its harnesses, each with the harness
    /// that runs it.
    pub(crate) served: Vec<Served>,
}

/// A provider a one-shot route runs on, and the harness that runs its calls.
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

    fn refuses(&self, m: &HarnessModel) -> bool {
        m.access == "unsupported" || (self.one_shot && m.one_shot == "unsupported")
    }
}

/// A tier the user gave a model, kept in the `model_tier_overrides` setting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TierOverride {
    pub(crate) harness: String,
    pub(crate) model: String,
    pub(crate) tier: String,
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

/// A model's tier and where it comes from, as the tier mark shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TierInfo {
    pub(crate) tier: Option<String>,
    pub(crate) source: String,
}

impl TierInfo {
    /// "· deep", or "· no tier", or nothing; a row in a list leaves out its tier.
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

/// One row of the model list.
#[derive(Clone, Debug)]
pub(crate) struct ModelOption {
    pub(crate) model: Option<HarnessModel>,
    pub(crate) label: String,
}

/// A route as its surfaces read it: what it runs, how its parts are named, and what the picker
/// offers for it.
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
        catalogs::at(state, &rules.host, &h.id, h.kind(), h.discovery)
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
            overrides
                .into_iter()
                .find(|o| o.harness == effective && o.model == value.model)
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
    /// The models the harness offers: its aliases, then each tier from the one the work needs,
    /// with a stored model the catalog lacks in its tier's place.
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

    /// The route with `model` picked, or the harness's default without one, keeping the effort
    /// where the new model takes it.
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

    /// The effort the chip shows, when it shows one.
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

/// Where a chip's route lives: `read` gives its value and rules, and `write` keeps a new one.
/// `id` tells the page which route of its own it is.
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

/// Where a route's harness and model come from, as the picker's first column lists them.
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

/// What a provider needs before its models run.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Setup {
    SignIn,
    Download,
}

impl Setup {
    fn said(self) -> &'static str {
        match self {
            Setup::SignIn => "Sign in",
            Setup::Download => "Download",
        }
    }
}

struct SourceRow {
    source: Source,
    /// The source lists no models to pick, so picking it writes the harness alone.
    alone: bool,
    name: String,
    mark: Option<rune::IconSource>,
    group: Option<String>,
    setup: Option<Setup>,
    disabled: bool,
    note: Option<&'static str>,
}

/// The rows of the picker's first column for `rules`: None, then each harness, a chat harness as
/// each provider it lists, under Terminal and Chat when a session target lists both. A chat's
/// picker lists only chat harnesses, each one's providers under its name.
fn sources(state: &State, rules: &Rules, stored: &Route) -> Vec<SourceRow> {
    let by_harness = !rules.harnesses.is_empty() && rules.harnesses.iter().all(|h| h.chat);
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
        });
    }
    if rules.one_shot {
        rows.extend(served_rows(state, rules, stored));
        return rows;
    }
    for h in &rules.harnesses {
        let unavailable = rules.require_available && !h.available;
        let listed = state.window.accounts.listed(&harness_at(rules, &h.id));
        let Some(listed) = listed else {
            let discovered = catalogs::at(state, &rules.host, &h.id, h.kind(), h.discovery);
            rows.push(SourceRow {
                alone: !rules.model_required
                    && (!h.model_pin
                        || !h.discovery
                        || discovered.error.is_some()
                        || discovered.catalog.is_some_and(|c| c.models.is_empty())),
                source: Source::Harness(h.id.clone()),
                name: h.name.clone(),
                mark: Some(crate::harness::logo::of(state, &h.id)),
                group: Some(if by_harness {
                    h.name.clone()
                } else if h.chat {
                    "Chat".to_owned()
                } else {
                    "Terminal".to_owned()
                }),
                setup: None,
                disabled: unavailable,
                note: (!h.available).then_some("Unavailable on this daemon"),
            });
            continue;
        };
        let offered: Vec<(Source, Option<Card>, &ChatProvider)> = listed
            .iter()
            .map(|provider| {
                let source = Source::Provider {
                    harness: h.id.clone(),
                    id: provider.id.clone(),
                };
                let card = state.window.accounts.card(&provider_of(rules, &source));
                (source, card, provider)
            })
            .filter(|(_, card, provider)| {
                !matches!(
                    card,
                    Some(Card::NotInstalled {
                        can_install: false,
                        ..
                    })
                ) || rules.provider.as_deref() == Some(provider.id.as_str())
            })
            .collect();
        for (source, card, provider) in offered {
            rows.push(SourceRow {
                alone: false,
                source,
                name: provider.name.clone(),
                mark: Some(crate::harness::logo::provider(
                    state,
                    provider.logo.as_deref(),
                )),
                group: Some(if by_harness { &h.name } else { "Chat" }.to_owned()),
                setup: setup_of(card),
                disabled: unavailable,
                note: None,
            });
        }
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
        });
    }
    let grouped = rows.iter().any(|r| r.group.as_deref() == Some("Terminal"))
        && rows.iter().any(|r| r.group.as_deref() == Some("Chat"));
    if !by_harness && !grouped {
        for row in &mut rows {
            row.group = None;
        }
    }
    rows
}

/// What a provider's setup asks for at its step, when it needs one.
fn setup_of(card: Option<Card>) -> Option<Setup> {
    match card? {
        Card::NotInstalled { .. } | Card::Installing { .. } | Card::InstallFailed(_) => {
            Some(Setup::Download)
        }
        _ => Some(Setup::SignIn),
    }
}

/// The rows of a one-shot route's providers, and the row of the provider the stored route runs
/// on, unavailable, when none serves it now.
fn served_rows(state: &State, rules: &Rules, stored: &Route) -> Vec<SourceRow> {
    let mut rows: Vec<SourceRow> = (rules.served.iter())
        .map(|s| {
            let source = Source::Provider {
                harness: s.runner.clone(),
                id: s.id.clone(),
            };
            SourceRow {
                alone: false,
                setup: setup_of(state.window.accounts.card(&provider_of(rules, &source))),
                source,
                name: s.name.clone(),
                mark: Some(crate::harness::logo::provider(state, s.logo.as_deref())),
                group: None,
                disabled: false,
                note: None,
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
        }),
    };
    rows.extend(row);
    rows
}

/// The provider a one-shot route runs on: the one its harness answers through, or, for a chat
/// harness, the one its model belongs to.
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
    let catalog = catalogs::at(state, &rules.host, &entry.id, kind, discovery).catalog?;
    let id = (catalog.models.iter())
        .find(|m| m.id == value.model && !m.provider.is_empty())?
        .provider
        .clone();
    let source = Source::Provider {
        harness: entry.id.clone(),
        id: id.clone(),
    };
    let listed = state
        .window
        .accounts
        .listed_provider(&provider_of(rules, &source));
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

fn provider_of(rules: &Rules, source: &Source) -> Provider {
    Provider {
        host: rules.host.clone(),
        agent: source.harness().to_owned(),
        id: match source {
            Source::Provider { id, .. } => id.clone(),
            _ => String::new(),
        },
    }
}

/// The source the stored route runs from: the provider the target names, or the catalog's for
/// the model.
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
    let providers: Vec<&Source> = rows
        .iter()
        .map(|r| &r.source)
        .filter(|s| matches!(s, Source::Provider { harness: h, .. } if *h == harness))
        .collect();
    if providers.is_empty() {
        return Source::Harness(harness);
    }
    let routed = rules.harnesses.iter().find(|h| h.id == harness);
    let provider = rules.provider.clone().or_else(|| {
        let routed = routed?;
        catalogs::at(
            state,
            &rules.host,
            &harness,
            routed.kind(),
            routed.discovery,
        )
        .catalog
        .and_then(|c| c.models.iter().find(|m| m.id == value.model))
        .map(|m| m.provider.clone())
    });
    providers
        .iter()
        .find(|s| matches!(s, Source::Provider { id, .. } if Some(id) == provider.as_ref()))
        .or(providers.first())
        .map(|s| (*s).clone())
        .unwrap_or(Source::Harness(harness))
}

/// A row of the models column: what picking it writes, and the efforts it offers.
#[derive(Clone)]
struct ModelRow {
    id: String,
    /// The model picking the row writes: its own, or for a default the model it stands for when
    /// the route pins one.
    model: String,
    label: String,
    hint: String,
    chosen: bool,
    enabled: bool,
    efforts: Vec<String>,
    default_effort: String,
    /// The harness picks the model and says nothing of its efforts, so any effort stands.
    free_effort: bool,
    /// The model the route runs when it names none.
    runs_by_default: bool,
}

/// What the picker shows for one source: its rows, and what its harness says about them.
struct Shown<'a> {
    view: View<'a>,
    rows: Vec<ModelRow>,
}

/// The rows of `source`'s models; a stored model the catalog lacks shows under `stored`, the
/// source the route runs from.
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
    let mut rows = Vec::new();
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
    let writes_default = !pins
        && !rules.model_required
        && (rules.inherited.as_ref()).is_none_or(|i| {
            if i.harness == harness {
                !i.model.is_empty()
            } else {
                view.harness.is_some_and(|h| !h.default_model.is_empty())
            }
        });
    for option in view.options() {
        let row = match &option.model {
            Some(m) if provider.is_some_and(|p| m.provider != p) => continue,
            Some(m) => {
                let (efforts, default_effort) = efforts_of(Some(m));
                let runs_by_default = default_model.is_some_and(|d| d.id == m.id);
                let stands_for_alias = !route.model.is_empty() && m.id == stored_runs;
                ModelRow {
                    id: m.id.clone(),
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

/// The efforts a model row offers, as the third column lists them: its levels, and a stored effort
/// the model no longer lists.
fn efforts(row: &ModelRow, stored: &Route) -> Vec<String> {
    let keeps_stored = row.chosen && !stored.effort.is_empty();
    let mut out = row.efforts.clone();
    if keeps_stored && !out.contains(&stored.effort) {
        out.push(stored.effort.clone());
    }
    out
}

/// The route picking `row` from `source` writes: the model's default effort, except that the
/// stored model, or any model of a chat, keeps the route's effort when it offers it.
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
    }
}

/// The route picking `effort` under `row` writes: the model as the route stores it when the row
/// is the one chosen, so an effort alone pins no model.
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

/// A model id typed into the search for a terminal harness: the route it writes, and whether the
/// harness's catalog refuses it.
#[derive(Clone)]
struct Typed {
    route: Route,
    refused: bool,
}

/// A model found by the search: the source it comes from and its row there.
struct Found {
    source: Source,
    source_name: String,
    mark: Option<rune::IconSource>,
    row: ModelRow,
}

/// The column the keyboard moves in: the setup stands in place of the models and efforts of a
/// provider that needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Sources,
    Models,
    Efforts,
    Setup,
}

/// The open picker: the target it edits, and where the keyboard stands in it.
pub(crate) struct Picker {
    target: Target,
    /// The layer the picker opened over; it closes when that layer goes.
    layer: Option<crate::Layer>,
    /// What had the keyboard when the picker opened, which takes it back when it closes.
    opener: Option<String>,
    query: TextEdit,
    column: Column,
    /// The highlighted source; none is the stored route's.
    source: Option<Source>,
    /// The highlighted model row by id; none is the chosen one, else the first.
    model: Option<String>,
    /// The highlighted effort; none is the stored one when the model offers it.
    effort: Option<String>,
    /// The highlighted search result.
    found: usize,
    /// The picker fits on neither side of its chip, so it stands over the window for the rest
    /// of this open.
    over_chip: bool,
    /// The picker has just moved over the window, a new surface whose search takes the
    /// keyboard back before the next frame.
    moved: bool,
    /// Where the picker last put the keyboard: its search, or the setup's field or shell.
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

/// Everything the open picker shows, read from the state.
struct Open<'a> {
    p: &'a Picker,
    value: Route,
    rules: &'a Rules,
    sources: Vec<SourceRow>,
    /// The source the stored route runs from.
    stored: Source,
    source: Source,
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

    fn setup(&self) -> Option<Setup> {
        self.source_row().and_then(|r| r.setup)
    }

    fn searching(&self) -> bool {
        !self.p.query.text.trim().is_empty()
    }

    fn shows_sources(&self) -> bool {
        !(self.rules.fixed_harness
            && self.sources.len() == 1
            && matches!(self.sources[0].source, Source::Harness(_)))
    }

    fn results(&self) -> usize {
        self.found.len() + usize::from(self.typed.is_some())
    }

    /// The column the keyboard stands in: the one it moved to, or the nearest one left of it
    /// that shows rows, since a source without models and a model without efforts show fewer
    /// columns.
    fn column(&self) -> Column {
        if self.setup().is_some() {
            return match self.p.column {
                Column::Sources => Column::Sources,
                _ => Column::Setup,
            };
        }
        let models = self.source != Source::None && !self.shown.rows.is_empty();
        match self.p.column {
            Column::Efforts if models && !self.efforts.is_empty() => Column::Efforts,
            Column::Efforts | Column::Models | Column::Setup if models => Column::Models,
            _ => Column::Sources,
        }
    }

    /// The provider whose setup the pane shows.
    fn setting_up(&self) -> Option<Provider> {
        (self.setup().is_some() && !self.searching()).then(|| provider_of(self.rules, &self.source))
    }

    /// Where the keyboard belongs: in the setup's shell while the setup has it, else in the
    /// search.
    fn keys_in(&self, state: &State) -> String {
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
        self.model.map(|i| &self.shown.rows[i])
    }

    /// The key of the row the keyboard stands on.
    fn active(&self) -> Option<String> {
        if self.searching() {
            return (self.results() > 0).then(|| found_key(self.p.found));
        }
        match self.column() {
            Column::Sources => Some(self.source.key()),
            Column::Models => self.model.map(model_key),
            Column::Efforts => self.effort.map(effort_key),
            Column::Setup => None,
        }
    }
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

fn read<'a>(state: &'a State, p: &'a Picker, rules: &'a Rules, value: Route) -> Open<'a> {
    let sources = sources(state, rules, &value);
    let stored = stored_source(state, rules, &value, &sources);
    let source = p
        .source
        .clone()
        .filter(|s| sources.iter().any(|r| r.source == *s))
        .unwrap_or_else(|| stored.clone());
    let (found, typed) = search(
        state,
        rules,
        &value,
        &sources,
        (&source, &stored),
        &p.query.text,
    );
    let shown = shown(state, rules, &value, (&source, &stored));
    let set_up = p.column == Column::Setup;
    let model = p
        .model
        .as_ref()
        .and_then(|id| shown.rows.iter().position(|r| r.id == *id))
        .or_else(|| {
            (!set_up)
                .then(|| shown.rows.iter().position(|r| r.chosen))
                .flatten()
        })
        .or_else(|| {
            shown
                .rows
                .iter()
                .position(|r| r.runs_by_default && r.enabled)
        })
        .or_else(|| shown.rows.iter().position(|r| r.enabled))
        .or((!shown.rows.is_empty()).then_some(0));
    let efforts = model.map_or_else(Vec::new, |i| efforts(&shown.rows[i], &value));
    let effort = model.and_then(|i| {
        let row = &shown.rows[i];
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
            .or((!efforts.is_empty()).then_some(0))
    });
    Open {
        p,
        value,
        rules,
        sources,
        stored,
        source,
        shown,
        model,
        efforts,
        effort,
        found,
        typed,
    }
}

/// The models of every ready source that `query` names, and the route a typed model id writes
/// when none does and the highlighted source is a terminal harness that takes one.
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
    for source in sources {
        if source.disabled || source.setup.is_some() || source.source == Source::None {
            continue;
        }
        let shown = shown(state, rules, value, (&source.source, stored));
        for row in shown.rows {
            if row.id.is_empty() || !row.enabled {
                continue;
            }
            let words = format!("{} {} {}", row.label, row.id, source.name).to_lowercase();
            if terms.iter().all(|term| words.contains(term)) {
                found.push(Found {
                    source: source.source.clone(),
                    source_name: source.name.clone(),
                    mark: source.mark.clone(),
                    row,
                });
            }
        }
    }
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
                    effort: String::new(),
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
    let (value, rules) = (p.target.read)(state, &p.target.id)?;
    let open = read(state, p, &rules, value);
    Some(f(&open))
}

/// A route chip inside a row: the source, model and effort it runs, opening the picker.
pub(crate) fn chip(state: &State, t: &Tokens, target: Target, label: &str) -> Option<Control> {
    trigger(state, t, target, label, false).map(|(chip, _)| chip)
}

/// A route chip in a form, with the tier it recommends when the model is above it. It
/// discovers its harness's models as it shows.
pub(crate) fn field_chip(state: &State, t: &Tokens, target: Target, label: &str) -> El {
    let Some((chip, recommended)) = trigger(state, t, target, label, true) else {
        return row();
    };
    Stack::tight()
        .w_full()
        .child(El::from(chip).w_full())
        .children(recommended)
}

/// What a chip reads: the source's mark, and the rest of its line.
pub(crate) struct ChipWords {
    mark: Option<rune::IconSource>,
    said: ChipSaid,
}

impl ChipWords {
    pub(crate) fn said(&self) -> &ChipSaid {
        &self.said
    }
}

/// Everything a chip draws but its mark: the source's name, the model, and the effort when it
/// shows one.
#[derive(Clone, PartialEq, Hash)]
pub(crate) struct ChipSaid {
    name: String,
    model: Option<String>,
    effort: Option<String>,
    setup: Option<Setup>,
    missing: bool,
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
        said
    }

    /// The model and its effort, as the chip says them after the source's name.
    pub(crate) fn model_and_effort(&self) -> Option<String> {
        let model = self.model.as_ref()?;
        Some(match &self.effort {
            Some(effort) => format!("{model} · {effort}"),
            None => model.clone(),
        })
    }
}

/// The words of the chip of `target`, for a chip drawn without the whole state.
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
    ChipWords {
        mark: row
            .filter(|_| !view.effective.is_empty())
            .and_then(|r| r.mark.clone()),
        said: ChipSaid {
            name,
            model: (!view.effective.is_empty() && !view.model_label.is_empty())
                .then(|| view.model_label.clone()),
            effort,
            setup: row.and_then(|r| r.setup),
            missing: view.missing,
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
    let content = chip_content(&said, t);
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
    let trigger = Trigger::new(key, label, content)
        .look(if field {
            TriggerLook::Field
        } else {
            TriggerLook::Quiet
        })
        .value(said.said.summary())
        .open(said.said.open)
        .unset(unset)
        .build(t, pressed(target));
    Some((trigger, recommended))
}

/// A compact quiet chip drawn from words read before, as a chat's composer draws its own.
pub(crate) fn compact_chip(said: &ChipWords, target: Target, label: &str, t: &Tokens) -> Control {
    Trigger::new(target.chip_key(), label, chip_content(said, t))
        .look(TriggerLook::Quiet)
        .size(system::Size::Compact)
        .value(said.said.summary())
        .open(said.said.open)
        .unset(said.said.model.is_none())
        .build(t, pressed(target))
}

fn pressed(target: Target) -> impl Fn(&mut State, &mut Tx) + 'static {
    move |state: &mut State, tx: &mut Tx| {
        if picker(state).is_some_and(|p| p.target.id == target.id) {
            close(state, tx);
        } else {
            let chip = target.chip_key();
            open(state, target.clone(), (None, Some(chip)), tx);
        }
    }
}

/// A chip's line: `mark Name › model · effort`, or `mark Name · Sign in` in accent for a
/// provider that needs setup.
fn chip_content(chip: &ChipWords, t: &Tokens) -> El {
    let said = &chip.said;
    let mut line = Inline::tight().min_w(0.0).items_center();
    if let Some(mark) = &chip.mark {
        line = line.child(system::icon(
            mark.clone(),
            IconSize::Regular,
            t.text_primary,
        ));
    }
    line = line.child(words(said.name.clone(), Type::Body, t.text_primary));
    if let Some(setup) = said.setup {
        return line
            .child(words("·", Type::Body, t.text_tertiary))
            .child(words(setup.said(), Type::Body, t.accent))
            .a11y_hidden();
    }
    if let Some(model) = &said.model {
        line = line.child(words("›", Type::Body, t.text_tertiary)).child(
            words(
                model.clone(),
                Type::Body,
                if said.missing {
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
    line.a11y_hidden()
}

/// What a route runs: a pill of the harness, the model with
/// its tier, and the effort when it has one.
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

/// The harnesses whose models the page's chips and the open picker want discovered, and the
/// providers of their chat harnesses, which the chips name.
pub(crate) fn discover_wanted(state: &mut State, wanted: Vec<(String, bool)>, tx: &mut Tx) -> bool {
    let mut asked = false;
    if let Some(p) = picker(state)
        && let Some((_, rules)) = (p.target.read)(state, &p.target.id)
    {
        for h in &rules.harnesses {
            if h.discovery {
                asked |= catalogs::discover_at(state, &rules.host, &h.id, h.kind(), false, tx);
            }
            let at = harness_at(&rules, &h.id);
            if h.chat && state.window.accounts.listed(&at).is_none() {
                crate::accounts::list(state, at, false, tx);
            }
        }
    }
    for (id, discovery) in wanted {
        if discovery {
            asked |= catalogs::discover(state, &id, false, tx);
        }
        let chat = crate::harness::catalog::launch_kind(&state.facts.harnesses, &id).as_deref()
            == Some(crate::harness::catalog::CHAT_KIND);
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

/// The machine and harness whose models a field chip of `target` discovers.
pub(crate) fn wanted_at(state: &State, target: &Target) -> Option<(String, String, &'static str)> {
    let (value, rules) = (target.read)(state, &target.id)?;
    let h = rules
        .harnesses
        .iter()
        .find(|h| h.id == value.harness && h.discovery)?;
    Some((rules.host, h.id.clone(), h.kind()))
}

/// The harnesses a field chip of `target` discovers.
pub(crate) fn wanted(state: &State, target: &Target) -> Option<(String, bool)> {
    let (value, rules) = (target.read)(state, &target.id)?;
    let h = rules.harnesses.iter().find(|h| h.id == value.harness)?;
    Some((h.id.clone(), h.discovery))
}

pub(super) fn toggle(state: &mut State, target: Target, opener: String, tx: &mut Tx) {
    if picker(state).is_some_and(|p| p.target.id == target.id) {
        close(state, tx);
        return;
    }
    open(state, target, (None, Some(opener)), tx);
}

/// Opens the picker of `target`, on the provider `provider` of its harness when given; closing
/// it gives the keyboard to `opener`, else to what holds it now.
pub(super) fn open(
    state: &mut State,
    target: Target,
    (provider, opener): (Option<&str>, Option<String>),
    tx: &mut Tx,
) {
    let opener = opener.or_else(|| {
        tx.focused()
            .map(str::to_owned)
            .filter(|f| !f.starts_with(PICKER))
    });
    state.window.settings.route_picker = Some(Picker {
        target,
        layer: state.window.layer,
        opener,
        query: TextEdit::default(),
        column: Column::Sources,
        source: None,
        model: None,
        effort: None,
        found: 0,
        over_chip: false,
        moved: false,
        keys_in: FILTER.to_owned(),
    });
    let landing = with_open(state, |o| {
        let source = match provider {
            Some(id) => Source::Provider {
                harness: o.source.harness().to_owned(),
                id: id.to_owned(),
            },
            None => o.source.clone(),
        };
        let row = o.sources.iter().find(|r| r.source == source);
        let column = match row {
            Some(r) if r.disabled || r.source == Source::None => Column::Sources,
            Some(r) if r.setup.is_some() => Column::Setup,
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
    tx.focus(FILTER.to_owned(), true);
    super::invalidate(state);
}

/// Asks each harness the open picker lists for its models again, so the row checked as its
/// default follows a change made outside attn. The catalog on hand shows until the answer lands.
fn refresh_catalogs(state: &mut State, tx: &mut Tx) {
    let Some((_, rules)) = picker(state).and_then(|p| (p.target.read)(state, &p.target.id)) else {
        return;
    };
    for h in rules.harnesses.iter().filter(|h| h.discovery) {
        catalogs::discover_at(
            state,
            &rules.host,
            &h.id,
            h.kind(),
            !rules.model_required,
            tx,
        );
    }
}

pub(super) fn open_effort(state: &mut State, target: Target, opener: String, tx: &mut Tx) {
    if picker(state).is_some_and(|p| p.target.id == target.id) {
        close(state, tx);
        return;
    }
    open(state, target, (None, Some(opener)), tx);
    if let Some(p) = picker_mut(state)
        && p.column == Column::Models
    {
        p.column = Column::Efforts;
    }
}

/// Closes the picker; the keyboard goes back to what opened it.
pub(crate) fn close(state: &mut State, _: &mut Tx) {
    state.window.settings.route_picker = None;
}

/// Closes a picker whose layer another has replaced.
pub(super) fn follow_layer(state: &mut State, tx: &mut Tx) {
    if picker(state).is_some_and(|p| p.layer != state.window.layer) {
        close(state, tx);
    }
}

fn write(state: &mut State, route: Route, tx: &mut Tx) {
    let Some(p) = picker(state) else { return };
    let target = p.target.clone();
    let current = (target.read)(state, &target.id).map(|(value, _)| value);
    close(state, tx);
    if current.as_ref() != Some(&route) {
        (target.write)(state, &target.id, route, tx);
    }
}

/// Takes the setup of `source`'s provider into the pane and its next step: signing in, or
/// downloading the provider's program.
fn set_up(state: &mut State, source: &Source, tx: &mut Tx) {
    let Some(p) = picker_mut(state) else { return };
    p.source = Some(source.clone());
    p.column = Column::Setup;
    let target = p.target.clone();
    let Some((_, rules)) = (target.read)(state, &target.id) else {
        return;
    };
    crate::accounts::act(state, provider_of(&rules, source), tx);
}

/// Leaves the setup for the sources, stopping what it runs.
fn leave_setup(state: &mut State, tx: &mut Tx) {
    if let Some(provider) = with_open(state, |o| o.setting_up()).flatten() {
        crate::accounts::stop(state, &provider, tx);
    }
    if let Some(p) = picker_mut(state) {
        p.column = Column::Sources;
    }
}

/// What Return does where the keyboard stands.
enum Act {
    Write(Route),
    Enter(Source),
    SetUp(Source),
    Nothing,
}

fn act_of(o: &Open) -> Act {
    if o.searching() {
        return match o.found.get(o.p.found) {
            Some(found) => Act::Write(pick_of(&found.source, &found.row, &o.value, o.rules)),
            None => match &o.typed {
                Some(typed) if !typed.refused => Act::Write(typed.route.clone()),
                _ => Act::Nothing,
            },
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
        Column::Models => match o.row() {
            Some(row) if row.enabled => Act::Write(pick_of(&o.source, row, &o.value, o.rules)),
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
        Column::Setup => Act::Nothing,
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
        Act::Enter(source) => enter(state, source),
        Act::SetUp(source) => set_up(state, &source, tx),
        Act::Nothing => {}
    }
}

fn enter(state: &mut State, source: Source) {
    if let Some(p) = picker_mut(state) {
        if p.source.as_ref() != Some(&source) {
            p.model = None;
            p.effort = None;
        }
        p.source = Some(source);
        p.column = Column::Models;
    }
}

/// Moves the highlight to `source`, from any column.
fn browse(state: &mut State, source: Source) {
    if let Some(p) = picker_mut(state) {
        p.source = Some(source);
        p.model = None;
        p.effort = None;
    }
}

/// The search's keys: arrows move in and between the columns, Return picks or acts, Command
/// with Up or Down changes the source from any column, and Escape clears the search, then
/// closes.
fn on_key(state: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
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
                p.found = 0;
            }
        }
        Step::Act(act) => run(state, act, tx),
        Step::Browse(source) => browse(state, source),
        Step::Found(i) => {
            if let Some(p) = picker_mut(state) {
                p.found = i;
            }
        }
        Step::Column(column) => {
            if let Some(p) = picker_mut(state) {
                p.column = column;
            }
        }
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
    true
}

enum Step {
    Ignore,
    Close,
    LeaveSetup,
    Clear,
    Act(Act),
    Browse(Source),
    Found(usize),
    Column(Column),
    Model(String),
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
    if key.key == Key::Enter {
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
        let last = o.results().saturating_sub(1) as isize;
        return Step::Found((o.p.found as isize + by).clamp(0, last) as usize);
    }
    match (&key.key, o.column()) {
        (Key::Up | Key::Down, Column::Sources) => {
            source_step(o, by).map_or(Step::Ignore, Step::Browse)
        }
        (Key::Up | Key::Down, Column::Models) => {
            let rows = &o.shown.rows;
            let at = o.model.unwrap_or(0) as isize;
            match rows.get((at + by).clamp(0, rows.len() as isize - 1) as usize) {
                Some(row) => Step::Model(row.id.clone()),
                None => Step::Ignore,
            }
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
        (Key::Left, Column::Models) if o.shows_sources() => Step::Column(Column::Sources),
        (Key::Right, Column::Sources) => match o.source_row() {
            Some(row) if row.disabled || row.source == Source::None => Step::Ignore,
            Some(row) if row.setup.is_some() => Step::Column(Column::Setup),
            Some(_) => Step::Column(Column::Models),
            None => Step::Ignore,
        },
        (Key::Right, Column::Models) if !o.efforts.is_empty() => Step::Column(Column::Efforts),
        _ => Step::Ignore,
    }
}

/// The picker's width, as the a3 prototype draws it: three columns beside each other.
const PICKER_WIDTH: f32 = 660.0;
/// The sources column, as the prototype draws it: "Claude Code" and its Sign in action.
const SOURCES_WIDTH: f32 = 196.0;
/// The efforts column, as the prototype draws it: "Default · medium" whole.
const EFFORTS_WIDTH: f32 = 148.0;
/// The columns' height, as the prototype draws it: eight rows before a column scrolls.
const COLUMNS_TALL: f32 = 302.0;

/// The picker over the page, when one is open.
pub(crate) fn overlay(state: &State, t: &Tokens, scale: f32, layers: &mut Vec<El>) {
    let Some(p) = picker(state) else { return };
    let Some((value, rules)) = (p.target.read)(state, &p.target.id) else {
        return;
    };
    let o = read(state, p, &rules, value);
    let surface = Frame::menu(t).draw_holding(
        col()
            .key(PICKER)
            .role("dialog")
            .label("Choose a model")
            .w(PICKER_WIDTH)
            .child(search_row(state, &o, t))
            .child(
                system::ring_scroll_beside_bar(columns(state, &o, scale, t))
                    .scroll(rune::ScrollSpec {
                        stick_bottom: false,
                    })
                    .on_at_bottom(stand_over_chip_unless_whole)
                    .scroll_bar_styled(attn_ui::page_scroll_bar(t)),
            )
            .child(footer(state, &o, t))
            .modal_tx(true, close)
            .modal_press_through(true)
            .focus_return(p.opener.clone().unwrap_or_else(|| p.target.chip_key())),
    );
    layers.push(if p.over_chip {
        system::over_window(surface)
    } else {
        anchored(
            attn_ui::kit(t),
            surface,
            &p.target.chip_key(),
            Placement::BottomStart,
            4.0,
        )
    });
}

fn search_row(state: &State, o: &Open, t: &Tokens) -> El {
    let field = attn_ui::finder::field(
        TextInput::new(&o.p.query)
            .key(FILTER)
            .plain()
            .width(None)
            .label("Search models")
            .placeholder("Search models")
            .active_descendant(o.active())
            .on_edit(|state: &mut State| {
                let p = picker_mut(state).expect("the picker is open while its search shows");
                p.found = 0;
                &mut p.query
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

fn stand_over_chip_unless_whole(state: &mut State, whole: bool) {
    if let Some(p) = picker_mut(state)
        && !whole
        && !p.over_chip
    {
        p.over_chip = true;
        p.moved = true;
    }
}

/// Puts the keyboard back in the search of a picker that has just moved over the window, and
/// where the setup wants it once that changes: in its shell or field while the setup holds it,
/// back in the search once the setup is done.
pub(super) fn follow_move(state: &mut State, tx: &mut Tx) {
    if let Some(p) = picker(state)
        && (p.target.read)(state, &p.target.id).is_none()
    {
        return close(state, tx);
    }
    if let Some(p) = picker_mut(state)
        && std::mem::take(&mut p.moved)
    {
        tx.focus(p.keys_in.clone(), true);
    }
    let Some(wanted) = with_open(state, |o| o.keys_in(state)) else {
        return;
    };
    if let Some(p) = picker_mut(state)
        && p.keys_in != wanted
    {
        p.keys_in = wanted.clone();
        tx.focus(wanted, true);
    }
}

fn columns(state: &State, o: &Open, scale: f32, t: &Tokens) -> El {
    let mut line = row().w_full().h(COLUMNS_TALL).items_stretch();
    if o.shows_sources() {
        line = line.child(
            column_box(format!("{PICKER}.sources"), "Source", source_rows(o, t))
                .w(SOURCES_WIDTH)
                .border_sides([0.0, 1.0, 0.0, 0.0], t.border_subtle),
        );
    }
    if o.searching() {
        return line.child(
            column_box(format!("{PICKER}.found"), "Models found", found_rows(o, t))
                .grow(1.0)
                .min_w(0.0),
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
    let mut models = model_rows(o, t);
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

/// Under the models of a provider that never says whether it is signed in, its sign-in, which
/// shows its setup in their place while it runs.
fn unconfirmed_sign_in(state: &State, o: &Open, t: &Tokens) -> Option<El> {
    let Source::Provider { .. } = &o.source else {
        return None;
    };
    let provider = provider_of(o.rules, &o.source);
    let listed = state.window.accounts.listed_provider(&provider)?;
    if listed.status != "unconfirmed" {
        return None;
    }
    let said = format!("{} does not say whether you are signed in", listed.name);
    let sign_in = system::Button::new("Sign in")
        .look(system::Look::Plain)
        .size(system::Size::Compact)
        .on_press_tx(move |state: &mut State, tx: &mut Tx| {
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

/// One option of a column: on the keyboard's cursor where it stands, lit where its column's
/// highlight rests, and checked when it is the stored value.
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

fn source_rows(o: &Open, t: &Tokens) -> Vec<El> {
    let focused = !o.searching() && o.column() == Column::Sources;
    let stored = (!o.value.harness.is_empty() || o.rules.allow_none).then_some(&o.stored);
    let mut previous = None;
    let mut rows = Vec::new();
    for r in &o.sources {
        if let Some(group) = r.group.as_deref()
            && r.group.as_deref() != previous
            && group != r.name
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
            stored == Some(&r.source) && r.setup.is_none(),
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
        if let Some(setup) = r.setup {
            item = item.aside(
                words(setup.said(), Type::Small, t.accent).key(format!("{}.setup", r.source.key())),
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
            item = item.on_press_tx(move |state: &mut State, tx: &mut Tx| {
                if source == Source::None {
                    write(state, Route::default(), tx);
                } else if alone {
                    write(state, self::alone(&source), tx);
                } else if setup {
                    set_up(state, &source, tx);
                } else {
                    enter(state, source.clone());
                }
            });
        }
        rows.push(item.build(t));
    }
    rows
}

fn model_rows(o: &Open, t: &Tokens) -> Vec<El> {
    let focused = o.column() == Column::Models;
    let mut rows: Vec<El> = o
        .shown
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let highlighted = o.model == Some(i);
            let mut item = option(
                model_key(i),
                &r.label,
                highlighted && focused,
                highlighted,
                r.chosen,
                t,
            )
            .disabled(!r.enabled);
            if !r.hint.is_empty() {
                item = item
                    .aside(words(r.hint.clone(), Type::Small, t.text_tertiary))
                    .description(r.hint.clone());
            }
            if r.enabled {
                let next = pick_of(&o.source, r, &o.value, o.rules);
                item = item.on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    write(state, next.clone(), tx)
                });
            }
            item.build(t)
        })
        .collect();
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
            let chosen = row.chosen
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
                item = item.on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    write(state, next.clone(), tx)
                });
            }
            item.build(t)
        })
        .collect()
}

fn found_rows(o: &Open, t: &Tokens) -> Vec<El> {
    let mut rows: Vec<El> = o
        .found
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let next = pick_of(&f.source, &f.row, &o.value, o.rules);
            let mut item = option(found_key(i), &f.row.label, o.p.found == i, false, false, t)
                .aside(words(f.source_name.clone(), Type::Small, t.text_tertiary))
                .description(f.source_name.clone());
            if let Some(mark) = &f.mark {
                item = item.lead(system::icon(
                    mark.clone(),
                    IconSize::Regular,
                    t.text_primary,
                ));
            }
            item.on_press_tx(move |state: &mut State, tx: &mut Tx| write(state, next.clone(), tx))
                .build(t)
        })
        .collect();
    if let Some(typed) = &o.typed {
        let next = typed.route.clone();
        let mut item = option(
            found_key(o.found.len()),
            &format!("Use “{}”", typed.route.model),
            o.p.found == o.found.len(),
            false,
            false,
            t,
        )
        .aside(words("model ID", Type::Small, t.text_tertiary))
        .disabled(typed.refused);
        if !typed.refused {
            item = item
                .on_press_tx(move |state: &mut State, tx: &mut Tx| write(state, next.clone(), tx));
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

/// The setup of `provider` in place of its models and efforts, and for a route that can fall back
/// to its harness's default, the button that writes the default instead.
fn setup_pane(state: &State, o: &Open, provider: &Provider, scale: f32, t: &Tokens) -> El {
    let place = crate::setup::Place {
        key: SETUP,
        draws_shell: true,
        scale,
    };
    let setup = crate::setup::view(state, &place, provider, t)
        .unwrap_or_else(|| note(SETUP, "", t))
        .grow(1.0)
        .min_w(0.0);
    if o.rules.one_shot || o.rules.model_required || o.shown.view.pins_unavailable {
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
                    .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                        write(state, route.clone(), tx)
                    })
                    .build(t),
            )
            .key(format!("{PICKER}.setup.default")),
        )
}

/// The setup shown in the open picker's pane, by its key, with its provider.
pub(crate) fn setup_shown(state: &State) -> Option<(String, Provider)> {
    with_open(state, |o| o.setting_up())
        .flatten()
        .map(|provider| (SETUP.to_owned(), provider))
}

/// The provider whose setup the picker shows while it picks a route other than a chat's.
pub(crate) fn setup_outside_chat(state: &State) -> Option<Provider> {
    let p = picker(state)?;
    if crate::chat::session_of_target(&p.target.id).is_some() {
        return None;
    }
    with_open(state, |o| o.setting_up()).flatten()
}

/// The Settings chord takes the keyboard back from the shell of `owner` to the picker's
/// sources, while the picker's setup draws it.
pub(crate) fn take_back_from_shell(state: &mut State, owner: &Owner, tx: &mut Tx) -> bool {
    let shows = setup_shown(state).is_some_and(|(_, provider)| provider.shell() == *owner);
    if let Some(p) = picker_mut(state).filter(|_| shows) {
        p.column = Column::Sources;
        p.keys_in = FILTER.to_owned();
        tx.focus(FILTER.to_owned(), true);
    }
    shows
}

/// A key in the setup's sign-in shell: the picker keeps Left, which leaves the setup, Escape,
/// and Command with Up or Down; every other key is the shell's.
pub(crate) fn shell_key(state: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(keys) = state.window.shells.holding().cloned() else {
        return false;
    };
    let shows = setup_shown(state).is_some_and(|(_, provider)| provider.shell() == keys);
    shows && picker_keeps(key) && on_key(state, key, tx)
}

fn picker_keeps(key: &KeyEvent) -> bool {
    let mods = key.mods;
    let command = (mods.cmd || mods.ctrl) && !mods.alt && !mods.shift;
    let plain = !(mods.cmd || mods.ctrl || mods.alt || mods.shift);
    command && matches!(key.key, Key::Up | Key::Down)
        || plain && matches!(key.key, Key::Escape | Key::Left)
}

fn footer(state: &State, o: &Open, t: &Tokens) -> El {
    let chat = o
        .sources
        .iter()
        .all(|r| matches!(r.source, Source::Provider { .. }));
    let in_shell = o.column() == Column::Setup
        && (o.setting_up().as_ref())
            .and_then(|p| state.window.accounts.card(p))
            .is_some_and(|card| matches!(card, Card::Shell { .. }));
    let hints = if in_shell {
        vec![
            Hint::keys("", "↑↓ ↵", " in the terminal"),
            Hint::keys("", "←", " cancel"),
            Hint::keys("", "esc", " close").at_end(),
        ]
    } else {
        vec![
            Hint::keys("", "↑↓ ←→", " move"),
            Hint::keys("", "↵", " choose"),
            Hint::keys("", "⌘↑↓", if chat { " provider" } else { " agent" }),
            Hint::keys("", "esc", " close").at_end(),
        ]
    };
    attn_ui::finder::footer(t, PICKER, hints).border_sides([1.0, 0.0, 0.0, 0.0], t.border_subtle)
}
