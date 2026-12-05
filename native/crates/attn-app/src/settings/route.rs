//! A harness route, the harness, model and effort an agent runs on, as a chip that opens the
//! model picker: a harness list, the harness's models by tier, a filter that also takes an exact
//! model id, and the effort.

use attn_protocol::HarnessModel;
use attn_ui::Frame;
use attn_ui::Tokens;
use attn_ui::blocks::{Inline, Prose, Refusal, Stack};
use attn_ui::system::{
    self, Control, FieldState, IconSize, ListRow, Look, Size, Trigger, TriggerLook, Type, line_box,
    words,
};
use rune::{Color, El, Key, KeyEvent, TextEdit, Tx, col, row};
use rune_kit::ScrollBar;
use rune_kit::popover::anchored;
use rune_kit::{Placement, TextInput};
use serde::{Deserialize, Serialize};

use super::catalogs::{self, Catalog, Discovered, TIER_OVERRIDES};
use crate::State;
use crate::accounts::{Card, Harness, Provider};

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
    pub(crate) default_effort: String,
}

impl From<&attn_protocol::Harness> for RouteHarness {
    fn from(h: &attn_protocol::Harness) -> RouteHarness {
        RouteHarness {
            id: h.id.clone(),
            name: h.name.clone(),
            available: h.offered && h.available(),
            model_pin: h.options.model_pin,
            effort_pin: h.options.effort_pin,
            discovery: h.options.discovery,
            default_effort: String::new(),
        }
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
    /// The route always runs a model, so the picker offers no harness default.
    pub(crate) model_required: bool,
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
    pub(crate) group: String,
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
    pub(crate) unset_label: String,
    pub(crate) missing: bool,
    pub(crate) above_tier: bool,
    pub(crate) effort_mode: EffortMode,
    pub(crate) effort_levels: Vec<String>,
    pub(crate) default_effort: String,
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
        catalogs::at(state, &rules.host, &h.id, h.discovery)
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
        (None, _) => None,
    };
    let runs = if !value.model.is_empty() {
        selected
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
    let unset_label = match rules.tier {
        Some(tier) => {
            let runs = if checking {
                "checking models…".to_owned()
            } else if let Some(m) = default_model {
                display_name(m)
            } else {
                format!("none found, {effective_name} decides")
            };
            format!("{} default → {runs}", tier_label(tier))
        }
        None => match inherited.filter(|i| !i.model.is_empty()) {
            Some(i) => format!(
                "Launch default → {}",
                default_model
                    .map(|m| m.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| i.model.clone())
            ),
            None => format!("{effective_name} default"),
        },
    };
    let model_label = if value.model.is_empty() {
        unset_label.clone()
    } else {
        selected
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
    } else if (value.model.is_empty() && rules.tier.is_none() && inherited_model.is_empty())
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
    let default_effort = if value.effort.is_empty()
        && (effort_levels.iter().any(|l| l == surface) || effort_mode == EffortMode::Free)
    {
        surface.to_owned()
    } else {
        String::new()
    };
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
        unset_label,
        missing,
        above_tier,
        effort_mode,
        effort_levels,
        default_effort,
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
    /// Whether the picker lists the harness default first for `query`.
    fn offers_default(&self, query: &str) -> bool {
        (query.is_empty() || !self.can_pin_model) && !self.rules.model_required
    }

    /// The models the picker lists for `query`: the harness's aliases, then each tier from the
    /// one the work needs, with a stored model the catalog lacks in its tier's place.
    pub(crate) fn options(&self, query: &str) -> Vec<ModelOption> {
        if !self.can_pin_model {
            return Vec::new();
        }
        let models: &[HarnessModel] = self.discovered.catalog.map_or(&[], |c| &c.models);
        let mut ordered: Vec<ModelOption> = models
            .iter()
            .filter(|m| m.tier_source == "alias")
            .map(|m| ModelOption {
                model: Some(m.clone()),
                label: display_name(m),
                group: String::new(),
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
                if m.tier_source != "alias" && m.tier.as_deref().unwrap_or("no tier") == group {
                    ordered.push(ModelOption {
                        model: Some(m.clone()),
                        label: display_name(m),
                        group: group.into(),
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
                    group: group.into(),
                });
            }
        }
        let query = query.to_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        ordered
            .into_iter()
            .filter(|option| {
                let words = format!(
                    "{} {} {}",
                    option.label,
                    option.model.as_ref().map_or(&self.value.model, |m| &m.id),
                    option.model.as_ref().map_or("", |m| m.provider.as_str())
                )
                .to_lowercase();
                terms.iter().all(|term| words.contains(term))
            })
            .collect()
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
    /// Shows the card of a provider the target's harness can't run yet, picked from the
    /// picker's rows for them; none offers no such rows.
    pub(crate) sign_in: Option<fn(&mut State, &str, Provider, &mut Tx)>,
}

impl Target {
    pub(crate) fn chip_key(&self) -> String {
        format!("settings.route.{}", self.id)
    }
}

/// The open picker.
pub(crate) struct Picker {
    target: Target,
    /// The layer the picker opened over; it closes when that layer goes.
    layer: Option<crate::Layer>,
    /// The harness being browsed, until a pick commits it.
    preview: Option<String>,
    query: TextEdit,
    /// The typed effort, while the effort field has it.
    effort: Option<TextEdit>,
    /// The picker fits on neither side of its chip, so it stands over the window for the rest
    /// of this open.
    over_chip: bool,
    /// The picker has just moved over the window, a new surface whose filter takes the
    /// keyboard back before the next frame.
    moved: bool,
}

const PICKER: &str = "settings.route-picker";
const FILTER: &str = "settings.route-picker.filter";
const EFFORT: &str = "settings.route-picker.effort";

fn picker(state: &State) -> Option<&Picker> {
    state.window.settings.route_picker.as_ref()
}

/// A route chip inside a row: the harness, model and effort it runs, opening the picker.
pub(crate) fn chip(state: &State, t: &Tokens, target: Target, label: &str) -> Option<Control> {
    trigger(state, t, target, label, false).map(|(chip, _)| chip)
}

/// A route chip in a form: each part labelled, and the tier it recommends when the model is
/// above it. It discovers its harness's models as it shows.
pub(crate) fn field_chip(state: &State, t: &Tokens, target: Target, label: &str) -> El {
    let Some((chip, recommended)) = trigger(state, t, target, label, true) else {
        return row();
    };
    Stack::tight()
        .w_full()
        .child(El::from(chip).w_full())
        .children(recommended)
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
    let key = target.chip_key();
    let open = picker(state).is_some_and(|p| p.target.id == target.id);
    let mut parts: Vec<(&str, String)> = Vec::new();
    if field || !rules.fixed_harness {
        parts.push(("Harness", view.harness_name.clone()));
    }
    let mark = if view.effective.is_empty() {
        String::new()
    } else {
        TierInfo::mark(view.tier.as_ref(), false)
    };
    let model = if view.effective.is_empty() {
        "Choose a model".to_owned()
    } else {
        view.model_label.clone()
    };
    let tier = (!mark.is_empty()).then(|| {
        let quiet = view.tier.as_ref().is_some_and(|t| t.tier.is_some());
        (
            mark.clone(),
            if quiet { t.text_tertiary } else { t.warning },
        )
    });
    parts.push((
        "Model",
        if mark.is_empty() || field {
            model
        } else {
            format!("{model} {mark}")
        },
    ));
    if let Some(effort) = view.effort_shown() {
        parts.push(("Effort", effort));
    }
    let summary = parts
        .iter()
        .map(|(name, v)| match (*name, &tier) {
            ("Model", Some((mark, _))) if field => format!("{v} {mark}"),
            _ => v.clone(),
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let warning = view.missing.then_some(t.warning);
    let opener = target.clone();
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
    let press = move |state: &mut State, tx: &mut Tx| toggle(state, opener.clone(), tx);
    if field {
        let trigger = Trigger::new(key, label, route_field(parts, tier, warning, t))
            .look(TriggerLook::Field)
            .value(summary)
            .open(open)
            .build(t, press);
        return Some((trigger, recommended));
    }
    let unset = view.effective.is_empty();
    let effort_ink = if view.effort_missing {
        t.warning
    } else {
        t.accent
    };
    let content = Inline::loose()
        .min_w(0.0)
        .children(parts.into_iter().map(|(name, v)| {
            let part = match name {
                "Harness" => words(
                    v,
                    Type::Small,
                    if unset {
                        t.text_tertiary
                    } else {
                        t.text_secondary
                    },
                ),
                "Model" => words(
                    v,
                    Type::Body,
                    if unset || view.missing {
                        t.warning
                    } else {
                        t.text_primary
                    },
                )
                .min_w(0.0)
                .shrink(),
                _ => words(v, Type::Body, effort_ink),
            };
            part.a11y_hidden()
        }));
    let trigger = Trigger::new(key, label, content)
        .look(TriggerLook::Quiet)
        .value(summary)
        .open(open)
        .unset(unset)
        .build(t, press);
    Some((trigger, None))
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

/// A route in a form: the harness and the model under their labels, side by side as fields are
/// with the model given the most room, and the effort under them.
fn route_field(
    parts: Vec<(&str, String)>,
    tier: Option<(String, Color)>,
    warning: Option<Color>,
    t: &Tokens,
) -> El {
    let part = |name: &str, value: String| {
        let ink = match (name, warning) {
            ("Model", Some(warning)) => warning,
            ("Harness", _) => t.text_secondary,
            ("Effort", _) => t.accent,
            _ => t.text_primary,
        };
        let kind = if name == "Harness" {
            Type::Small
        } else {
            Type::Body
        };
        let mut shown = Inline::tight()
            .min_w(0.0)
            .items_end()
            .child(words(value, kind, ink).wrap_anywhere().shrink());
        if let ("Model", Some((mark, mark_ink))) = (name, &tier) {
            shown = shown.child(words(mark.clone(), Type::Small, *mark_ink));
        }
        Stack::tight()
            .child(words(name.to_owned(), Type::Label, t.text_tertiary))
            .child(shown)
    };
    let (effort, line): (Vec<_>, Vec<_>) =
        parts.into_iter().partition(|(name, _)| *name == "Effort");
    Stack::loose()
        .w_full()
        .child(
            Inline::fields()
                .w_full()
                .children(line.into_iter().map(|(name, v)| {
                    let grow = if name == "Model" { 2.0 } else { 1.0 };
                    part(name, v).grow(grow)
                })),
        )
        .children(effort.into_iter().map(|(name, v)| part(name, v)))
}

/// The harnesses whose models the page's chips and the open picker want discovered.
pub(crate) fn discover_wanted(state: &mut State, wanted: Vec<(String, bool)>, tx: &mut Tx) -> bool {
    let mut asked = false;
    let harnesses = wanted;
    if let Some(p) = picker(state)
        && let Some((value, rules)) = (p.target.read)(state, &p.target.id)
    {
        let shown = shown_harness(p, &value, &rules);
        if let Some(h) = rules
            .harnesses
            .iter()
            .find(|h| h.id == shown && h.discovery)
        {
            let id = h.id.clone();
            asked |= catalogs::discover_at(state, &rules.host, &id, false, tx);
        }
    }
    for (id, discovery) in harnesses {
        if discovery {
            asked |= catalogs::discover(state, &id, false, tx);
        }
    }
    asked
}

/// The machine and harness whose models a field chip of `target` discovers.
pub(crate) fn wanted_at(state: &State, target: &Target) -> Option<(String, String)> {
    let (value, rules) = (target.read)(state, &target.id)?;
    let h = rules
        .harnesses
        .iter()
        .find(|h| h.id == value.harness && h.discovery)?;
    Some((rules.host, h.id.clone()))
}

/// The harnesses a field chip of `target` discovers.
pub(crate) fn wanted(state: &State, target: &Target) -> Option<(String, bool)> {
    let (value, rules) = (target.read)(state, &target.id)?;
    let h = rules.harnesses.iter().find(|h| h.id == value.harness)?;
    Some((h.id.clone(), h.discovery))
}

fn shown_harness(p: &Picker, value: &Route, rules: &Rules) -> String {
    p.preview.clone().unwrap_or_else(|| {
        if !value.harness.is_empty() || rules.allow_none {
            value.harness.clone()
        } else {
            rules
                .harnesses
                .first()
                .map(|h| h.id.clone())
                .unwrap_or_default()
        }
    })
}

/// The route the picker shows: the stored one, or a bare route on the harness being browsed.
fn shown_route(p: &Picker, value: &Route, rules: &Rules) -> Route {
    let harness = shown_harness(p, value, rules);
    if harness == value.harness {
        value.clone()
    } else {
        Route {
            harness,
            ..Route::default()
        }
    }
}

pub(super) fn toggle(state: &mut State, target: Target, tx: &mut Tx) {
    if picker(state).is_some_and(|p| p.target.id == target.id) {
        close(state, tx);
        return;
    }
    open(state, target, "", tx);
}

pub(super) fn open(state: &mut State, target: Target, query: &str, tx: &mut Tx) {
    state.window.settings.route_picker = Some(Picker {
        target,
        layer: state.window.layer,
        preview: None,
        query: TextEdit::new(query),
        effort: None,
        over_chip: false,
        moved: false,
    });
    tx.focus(FILTER.to_owned(), true);
    super::invalidate(state);
}

/// Closes the picker, keeping an effort typed into its field.
pub(crate) fn close(state: &mut State, tx: &mut Tx) {
    commit_effort(state, tx);
    state.window.settings.route_picker = None;
}

/// Closes a picker whose layer another has replaced.
pub(super) fn follow_layer(state: &mut State, tx: &mut Tx) {
    if picker(state).is_some_and(|p| p.layer != state.window.layer) {
        close(state, tx);
    }
}

fn finish(state: &mut State, tx: &mut Tx) {
    close(state, tx);
}

fn current(state: &State) -> Option<(Open, Route, Rules)> {
    let p = picker(state)?;
    let (value, rules) = (p.target.read)(state, &p.target.id)?;
    let shown = shown_route(p, &value, &rules);
    Some((
        Open {
            query: p.query.text.clone(),
        },
        shown,
        rules,
    ))
}

/// What a handler needs of the open picker, out of the borrow of the state.
struct Open {
    query: String,
}

fn change(state: &mut State, route: Route, tx: &mut Tx) {
    let Some(p) = picker(state) else { return };
    let target = p.target.clone();
    (target.write)(state, &target.id, route, tx);
}

fn commit_effort(state: &mut State, tx: &mut Tx) {
    let Some(draft) = state
        .window
        .settings
        .route_picker
        .as_mut()
        .and_then(|p| p.effort.take())
    else {
        return;
    };
    let Some((_, shown, _)) = current(state) else {
        return;
    };
    let effort = draft.text.trim().to_owned();
    if effort != shown.effort {
        change(state, Route { effort, ..shown }, tx);
    }
}

/// Picks a model, then moves to its effort, or closes when the model takes none.
fn pick_model(state: &mut State, next: Route, tx: &mut Tx) {
    commit_effort(state, tx);
    let Some(p) = picker(state) else { return };
    let Some((value, _)) = (p.target.read)(state, &p.target.id) else {
        return;
    };
    if next != value {
        if let Some(p) = state.window.settings.route_picker.as_mut() {
            p.preview = None;
            p.query = TextEdit::default();
        }
        change(state, next, tx);
    }
    focus_effort(state, tx);
}

fn focus_effort(state: &mut State, tx: &mut Tx) {
    let Some((_, shown, rules)) = current(state) else {
        return;
    };
    let view = view(state, &shown, &rules);
    match view.effort_mode {
        EffortMode::Hidden | EffortMode::Unsupported => finish(state, tx),
        EffortMode::Levels => tx.focus(format!("{EFFORT}.0"), true),
        EffortMode::Pending => {}
        EffortMode::Free => tx.focus(EFFORT, true),
    }
}

fn pick_harness(state: &mut State, id: String, tx: &mut Tx) {
    commit_effort(state, tx);
    if let Some(p) = state.window.settings.route_picker.as_mut() {
        p.preview = Some(id);
        p.query = TextEdit::default();
        p.effort = None;
    }
    super::invalidate(state);
}

/// The model id typed into the filter, and whether the catalog refuses it.
fn manual(state: &State) -> Option<(String, bool)> {
    let (p, shown, rules) = current(state)?;
    let model = p.query.trim().to_owned();
    let view = view(state, &shown, &rules);
    let unsupported = view
        .discovered
        .catalog
        .is_some_and(|c| c.models.iter().any(|m| m.id == model && rules.refuses(m)));
    Some((model, unsupported))
}

fn use_manual(state: &mut State, tx: &mut Tx) {
    let Some((model, unsupported)) = manual(state) else {
        return;
    };
    if model.is_empty() || unsupported {
        return;
    }
    let Some((_, shown, _)) = current(state) else {
        return;
    };
    pick_model(
        state,
        Route {
            model,
            effort: String::new(),
            ..shown
        },
        tx,
    );
}

fn submit_filter(state: &mut State, tx: &mut Tx) {
    let Some((p, shown, rules)) = current(state) else {
        return;
    };
    if p.query.trim().is_empty() {
        return;
    }
    let Some((_, unsupported)) = manual(state) else {
        return;
    };
    if unsupported {
        return;
    }
    let view = view(state, &shown, &rules);
    let first = view
        .options(&p.query)
        .into_iter()
        .find_map(|o| o.model.filter(|m| !rules.refuses(m)));
    let sign_in = (picker(state)
        .map(|p| sign_ins(state, p, &view))
        .into_iter()
        .flatten())
    .next();
    match (first, sign_in) {
        (Some(model), _) => {
            let next = view.with_model(Some(&model));
            pick_model(state, next, tx);
        }
        (None, Some(sign_in)) => pick_sign_in(state, sign_in.provider, tx),
        (None, None) => use_manual(state, tx),
    }
}

/// The picker's width, as main draws it: the harness column beside the model column.
const PICKER_WIDTH: f32 = 560.0;
/// The harness column's width, as main draws it: "Claude Code" and its unavailable mark.
const HARNESS_COLUMN: f32 = 160.0;
/// The model list's tallest before it scrolls, as main draws it: about seven two-line rows.
const MODELS_TALLEST: f32 = 280.0;

/// The picker over the page, when one is open.
pub(crate) fn overlay(state: &State, t: &Tokens, layers: &mut Vec<El>) {
    let Some(p) = picker(state) else { return };
    let Some((value, rules)) = (p.target.read)(state, &p.target.id) else {
        return;
    };
    let shown = shown_route(p, &value, &rules);
    let view = view(state, &shown, &rules);
    let mut body = Inline::top().items_stretch().min_h(0.0).shrink();
    if !rules.fixed_harness {
        body = body.child(harness_list(&shown, &rules, t));
    }
    body = body.child(
        system::ring_scroll_beside_bar(main(state, p, &view, t).key("settings.route-picker.main"))
            .scroll(rune::ScrollSpec {
                stick_bottom: false,
            })
            .on_at_bottom(stand_over_chip_unless_whole)
            .scroll_bar_styled(attn_ui::page_scroll_bar(t)),
    );
    let surface = Frame::menu(t).draw_holding(
        col()
            .key(PICKER)
            .role("dialog")
            .label("Choose a model")
            .w(PICKER_WIDTH)
            .child(body)
            .on_key(on_key)
            .modal_tx(true, close)
            .modal_press_through(true)
            .focus_return(p.target.chip_key()),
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

/// A picker that does not show its end as it stands beside its chip moves over the window,
/// where it has the window's whole height.
fn stand_over_chip_unless_whole(state: &mut State, whole: bool) {
    if let Some(p) = state.window.settings.route_picker.as_mut()
        && !whole
        && !p.over_chip
    {
        p.over_chip = true;
        p.moved = true;
    }
}

/// Puts the keyboard back in the filter of a picker that has just moved over the window.
pub(super) fn follow_move(state: &mut State, tx: &mut Tx) {
    if let Some(p) = state.window.settings.route_picker.as_mut()
        && std::mem::take(&mut p.moved)
    {
        tx.focus(FILTER.to_owned(), true);
    }
}

fn kicker(label: &str, t: &Tokens) -> El {
    ListRow::note(
        format!("settings.route-picker.head.{}", label.to_lowercase()),
        label.to_owned(),
        Type::Label,
        t.text_tertiary,
        None,
        t,
    )
}

/// One choice of a list box, its name wrapping, read as `name`.
fn option(key: String, name: String, selected: bool, disabled: bool) -> ListRow {
    ListRow::new(key, name.clone())
        .role("option")
        .wrap()
        .title(name)
        .chosen(selected)
        .disabled(disabled)
}

fn harness_list(shown: &Route, rules: &Rules, t: &Tokens) -> El {
    let preview = shown.harness.clone();
    let mut rows = Vec::new();
    if rules.allow_none {
        let selected = preview.is_empty();
        rows.push(
            option(
                "settings.route-picker.harness.none".into(),
                rules.none_label().to_owned(),
                selected,
                false,
            )
            .on_press_tx(|state: &mut State, tx: &mut Tx| {
                change(state, Route::default(), tx);
                finish(state, tx);
            })
            .build(t)
            .focus_selected(selected),
        );
    }
    for h in &rules.harnesses {
        let id = h.id.clone();
        let disabled = rules.require_available && !h.available;
        let selected = preview == h.id;
        let mut item = option(
            format!("settings.route-picker.harness.{}", h.id),
            h.name.clone(),
            selected,
            disabled,
        );
        if !h.available {
            item = item.description("Unavailable on this daemon").aside(
                words("●", Type::Small, t.warning).key(format!(
                    "settings.route-picker.harness.{}.unavailable",
                    h.id
                )),
            );
        }
        if !disabled {
            item = item.on_press_tx(move |state: &mut State, tx: &mut Tx| {
                pick_harness(state, id.clone(), tx)
            });
        }
        rows.push(item.build(t).focus_selected(selected));
    }
    if !preview.is_empty() && !rules.harnesses.iter().any(|h| h.id == preview) {
        rows.push(
            option(
                "settings.route-picker.harness.missing".into(),
                format!("{preview} (not offered here)"),
                true,
                true,
            )
            .build(t)
            .focus_selected(true),
        );
    }
    Stack::tight()
        .w(HARNESS_COLUMN)
        .child(kicker("Harness", t))
        .child(
            col()
                .key("settings.route-picker.harnesses")
                .role("listbox")
                .label("Harness")
                .children(rows),
        )
}

fn main(state: &State, p: &Picker, view: &View, t: &Tokens) -> El {
    let refresh = view.harness.filter(|h| h.discovery).map(|h| {
        let id = h.id.clone();
        let host = view.rules.host.clone();
        El::from(
            system::Button::new("Refresh")
                .look(Look::Quiet)
                .size(Size::Compact)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    catalogs::discover_at(state, &host, &id, true, tx);
                })
                .build(t)
                .key("settings.route-picker.refresh"),
        )
        .busy(view.discovered.loading)
    });
    let mut main = Stack::loose().grow(1.0).min_w(0.0).min_h(0.0).child(
        Inline::joined()
            .w_full()
            .child(kicker("Model", t).grow(1.0))
            .children(refresh),
    );
    if view.effective.is_empty() {
        return main.child(
            Prose::hint(
                "settings.route-picker.empty",
                "Choose a harness to see its models.",
            )
            .el(t),
        );
    }
    if view.can_pin_model {
        main = main.child(El::from(line_box(
            TextInput::new(&p.query)
                .key(FILTER)
                .label("Filter models or enter an ID")
                .placeholder("Filter or enter a model ID")
                .on_edit(|state: &mut State| {
                    &mut state
                        .window
                        .settings
                        .route_picker
                        .as_mut()
                        .expect("the picker is open while its filter shows")
                        .query
                })
                .on_submit(submit_filter)
                .on_key(down_into_models),
            FieldState::Ready,
            t,
        )));
    }
    main = main.child(model_list(p, view, &sign_ins(state, p, view), t));
    let query = p.query.text.trim().to_owned();
    if view.can_pin_model && !query.is_empty() {
        let unsupported = manual(state).is_some_and(|(_, u)| u);
        main = main.child(
            Inline::loose().child(El::from(
                system::Button::new(format!("Use “{query}”"))
                    .disabled(unsupported)
                    .on_press_tx(use_manual)
                    .build(t)
                    .key("settings.route-picker.manual"),
            )),
        );
    }
    main = main.children(effort_control(p, view, t));
    if let Some(detail) = view
        .discovered
        .catalog
        .map(|c| c.detail.clone())
        .filter(|d| !d.is_empty())
    {
        main = main.child(Prose::hint("settings.route-picker.detail", detail).el(t));
    }
    if view.harness.is_some_and(|h| !h.discovery) {
        let note = if view.can_pin_model {
            "Enter an exact model ID or use the harness default."
        } else {
            "The harness chooses its model."
        };
        main = main.child(Prose::hint("settings.route-picker.note", note).el(t));
    }
    if let Some(error) = view.discovered.error {
        main = main.child(Refusal::new("settings.route-picker.error", error.to_owned()).build(t));
    }
    main
}

const EFFORT_PLACEHOLDER: &str = "As the harness names it";
/// How many models the list shows before it scrolls, however little room the window leaves.
const ROWS_AT_LEAST: usize = 3;

/// A provider of the shown harness that has no account yet, offered under the models: picking
/// it shows its card.
struct SignIn {
    provider: Provider,
    label: String,
    mark: rune::IconSource,
}

fn sign_ins(state: &State, p: &Picker, view: &View) -> Vec<SignIn> {
    if p.target.sign_in.is_none() || !view.can_pin_model {
        return Vec::new();
    }
    let harness = Harness {
        host: view.rules.host.clone(),
        agent: view.effective.clone(),
    };
    let accounts = &state.window.accounts;
    let query = p.query.text.to_lowercase();
    let terms: Vec<&str> = query.split_whitespace().collect();
    (accounts.listed(&harness).into_iter().flatten())
        .filter_map(|listed| {
            let provider = Provider {
                host: harness.host.clone(),
                agent: harness.agent.clone(),
                id: listed.id.clone(),
            };
            let label = match accounts.card(&provider)? {
                Card::NotInstalled {
                    can_install: false, ..
                } => return None,
                Card::NotInstalled { .. } | Card::Installing { .. } | Card::InstallFailed(_) => {
                    format!("Download {}", listed.name)
                }
                _ => format!("Sign in to {}", listed.name),
            };
            let words = format!("{label} {}", listed.id).to_lowercase();
            (terms.iter().all(|term| words.contains(term))).then(|| SignIn {
                provider,
                label,
                mark: crate::harness::logo::provider(state, listed),
            })
        })
        .collect()
}

fn sign_in_key(sign_in: &SignIn) -> String {
    format!("settings.route-picker.sign-in.{}", sign_in.provider.id)
}

fn pick_sign_in(state: &mut State, provider: Provider, tx: &mut Tx) {
    let Some(p) = picker(state) else { return };
    let (id, sign_in) = (p.target.id.clone(), p.target.sign_in);
    close(state, tx);
    if let Some(sign_in) = sign_in {
        sign_in(state, &id, provider, tx);
    }
}

fn model_list(p: &Picker, view: &View, sign_ins: &[SignIn], t: &Tokens) -> El {
    let query = p.query.text.clone();
    let mut rows = Vec::new();
    let mut index = 0;
    let mut floor = 0.0;
    let mut floored = 0;
    if view.offers_default(&query) {
        let next = view.with_model(None);
        let selected = view.value.model.is_empty();
        let mut item = option(
            format!("settings.route-picker.model.{index}"),
            view.unset_label.clone(),
            selected,
            view.pins_unavailable,
        );
        if !view.pins_unavailable {
            item = item.on_press_tx(move |state: &mut State, tx: &mut Tx| {
                pick_model(state, next.clone(), tx)
            });
        }
        rows.push(item.build(t).focus_selected(selected));
        floor = ListRow::height();
        floored = 1;
        index += 1;
    }
    let mut previous = String::new();
    for option_row in view.options(&query) {
        if !option_row.group.is_empty() && option_row.group != previous {
            let header = if option_row.group == "no tier" {
                "No tier".to_owned()
            } else if Some(option_row.group.as_str()) == view.rules.tier {
                format!("{} recommended", tier_label(&option_row.group))
            } else {
                tier_label(&option_row.group)
            };
            if floored < ROWS_AT_LEAST {
                floor += ListRow::note_height(Type::Label);
            }
            rows.push(ListRow::note(
                format!("settings.route-picker.group.{}", option_row.group),
                header,
                Type::Label,
                t.text_tertiary,
                None,
                t,
            ));
        }
        previous = option_row.group.clone();
        let (selected, disabled, mark, detail, next) = match &option_row.model {
            Some(m) => {
                let mark = TierInfo::mark(
                    Some(&TierInfo {
                        tier: m.tier.clone(),
                        source: m.tier_source.clone(),
                    }),
                    true,
                );
                let what = if m.tier_source == "alias" {
                    "The harness decides".to_owned()
                } else if !m.detail.is_empty() {
                    m.detail.clone()
                } else {
                    m.description.clone()
                };
                let detail = [
                    if m.id.starts_with(&format!("{}/", m.provider)) {
                        String::new()
                    } else {
                        m.provider.clone()
                    },
                    if m.name != m.id {
                        m.id.clone()
                    } else {
                        String::new()
                    },
                    what,
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
                (
                    m.id == view.value.model,
                    view.rules.refuses(m),
                    mark,
                    detail,
                    view.with_model(Some(m)),
                )
            }
            None => (
                true,
                false,
                TierInfo::mark(
                    Some(view.tier.as_ref().unwrap_or(&TierInfo {
                        tier: None,
                        source: "none".into(),
                    })),
                    true,
                ),
                if view.discovered.loading {
                    "Stored. Checking the catalog…".into()
                } else {
                    "Not in the catalog. Kept as stored.".into()
                },
                view.value.clone(),
            ),
        };
        let name = if mark.is_empty() {
            option_row.label.clone()
        } else {
            format!("{} {mark}", option_row.label)
        };
        let mut item = option(
            format!("settings.route-picker.model.{index}"),
            name,
            selected,
            disabled,
        );
        if floored < ROWS_AT_LEAST {
            floor += if detail.is_empty() {
                ListRow::height()
            } else {
                ListRow::two_line_height()
            };
            floored += 1;
        }
        if !detail.is_empty() {
            item = item.subtitle(detail.clone(), t).description(detail);
        }
        if !disabled {
            item = item.on_press_tx(move |state: &mut State, tx: &mut Tx| {
                pick_model(state, next.clone(), tx)
            });
        }
        rows.push(item.build(t).focus_selected(selected));
        index += 1;
    }
    if !sign_ins.is_empty() {
        rows.push(ListRow::note(
            "settings.route-picker.group.sign-in".to_owned(),
            "Not signed in".to_owned(),
            Type::Label,
            t.text_tertiary,
            None,
            t,
        ));
    }
    for sign_in in sign_ins {
        let provider = sign_in.provider.clone();
        rows.push(
            option(sign_in_key(sign_in), sign_in.label.clone(), false, false)
                .lead(system::icon(
                    sign_in.mark.clone(),
                    IconSize::Regular,
                    t.text_primary,
                ))
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    pick_sign_in(state, provider.clone(), tx)
                })
                .build(t),
        );
    }
    if view.discovered.loading {
        rows.push(
            words("Discovering models…", Type::Small, t.text_tertiary)
                .key("settings.route-picker.loading")
                .role("status")
                .label("Discovering models…"),
        );
    }
    col()
        .key("settings.route-picker.models")
        .role("listbox")
        .label("Model")
        .max_h(MODELS_TALLEST)
        .min_h(floor)
        .shrink()
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .children(rows)
        .scroll_bar_styled(attn_ui::scroll_bar(t))
}

fn effort_control(p: &Picker, view: &View, t: &Tokens) -> Option<El> {
    let value = &view.value;
    let head = |body: El| {
        Stack::tight()
            .key("settings.route-picker.effort-control")
            .child(kicker("Effort", t))
            .child(body)
    };
    let quiet = |said: String| words(said, Type::Small, t.text_tertiary);
    match view.effort_mode {
        EffortMode::Hidden => return None,
        EffortMode::Pending if !view.pins_unavailable => {
            let said = if value.effort.is_empty() {
                "Waiting for the catalog…".to_owned()
            } else {
                value.effort.clone()
            };
            return Some(head(quiet(said)));
        }
        EffortMode::Unsupported if value.effort.is_empty() && p.effort.is_none() => {
            return Some(head(quiet("Not available for this model.".to_owned())));
        }
        _ => {}
    }
    if view.effort_mode == EffortMode::Levels && p.effort.is_none() {
        let mut levels = vec![String::new()];
        levels.extend(view.effort_levels.iter().cloned());
        if view.effort_missing {
            levels.push(value.effort.clone());
        }
        let segments = levels.into_iter().enumerate().map(|(i, level)| {
            let shown = if !level.is_empty() {
                level.clone()
            } else if !view.default_effort.is_empty() {
                format!("default ({})", view.default_effort)
            } else {
                "default".into()
            };
            let next = Route {
                effort: level.clone(),
                ..value.clone()
            };
            system::Segment::new(format!("{EFFORT}.{i}"), shown)
                .chosen(value.effort == level)
                .on_press_tx(move |state: &mut State, tx: &mut Tx| {
                    change(state, next.clone(), tx);
                    finish(state, tx);
                })
        });
        let group = El::from(
            system::Segmented::new(EFFORT, "Effort")
                .disabled(view.pins_unavailable)
                .options(segments)
                .build(t),
        );
        return Some(head(group));
    }
    let empty = TextEdit::new(value.effort.clone());
    let draft = p.effort.as_ref().unwrap_or(&empty);
    let input = TextInput::new(draft)
        .key(EFFORT)
        .label("Effort")
        .placeholder(EFFORT_PLACEHOLDER)
        .disabled(view.pins_unavailable)
        .on_edit(|state: &mut State| {
            let shown = current(state).map(|(_, r, _)| r.effort).unwrap_or_default();
            state
                .window
                .settings
                .route_picker
                .as_mut()
                .expect("the picker is open while its effort shows")
                .effort
                .get_or_insert_with(|| TextEdit::new(shown))
        })
        .on_submit(|state: &mut State, tx: &mut Tx| finish(state, tx));
    Some(head(
        El::from(line_box(
            input,
            FieldState::disabled_if(view.pins_unavailable),
            t,
        ))
        .w(system::line_box_width(EFFORT_PLACEHOLDER)),
    ))
}

/// Down in the filter moves to the first model that can be picked.
fn down_into_models(state: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
    if key.key != Key::Down {
        return false;
    }
    let Some((_, shown, rules)) = current(state) else {
        return false;
    };
    let view = view(state, &shown, &rules);
    let p = picker(state).expect("current found the picker");
    match model_keys(p, &view, &sign_ins(state, p, &view))
        .into_iter()
        .find(|(_, on)| *on)
    {
        Some((first, _)) => {
            tx.focus(first, true);
            true
        }
        None => false,
    }
}

/// Up and Down move through a list, Home and End go to its ends, and Left and Right move
/// between the harnesses, the models and the efforts.
fn on_key(state: &mut State, key: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(focused) = tx.focused().map(str::to_owned) else {
        return false;
    };
    let Some((_, shown, rules)) = current(state) else {
        return false;
    };
    let view = view(state, &shown, &rules);
    let p = picker(state).expect("current found the picker");
    let models = model_keys(p, &view, &sign_ins(state, p, &view));
    let harnesses = harness_keys(&rules);
    let efforts = effort_keys(p, &view);
    let zone = |keys: &[(String, bool)]| keys.iter().any(|(k, _)| *k == focused);
    let step = |keys: &[(String, bool)], tx: &mut Tx| -> bool {
        let enabled: Vec<&String> = keys.iter().filter(|(_, on)| *on).map(|(k, _)| k).collect();
        let at = enabled.iter().position(|k| **k == focused).unwrap_or(0);
        let next = match key.key {
            Key::Home => 0,
            Key::End => enabled.len().saturating_sub(1),
            Key::Down => (at + 1).min(enabled.len().saturating_sub(1)),
            Key::Up => at.saturating_sub(1),
            _ => return false,
        };
        match enabled.get(next) {
            Some(k) => {
                tx.focus((*k).clone(), true);
                true
            }
            None => false,
        }
    };
    let first_of = |keys: &[(String, bool)], selected: Option<String>| {
        selected
            .filter(|s| keys.iter().any(|(k, on)| k == s && *on))
            .or_else(|| keys.iter().find(|(_, on)| *on).map(|(k, _)| k.clone()))
    };
    if matches!(key.key, Key::Down | Key::Up | Key::Home | Key::End) {
        for keys in [&harnesses, &models, &efforts] {
            if zone(keys) {
                return step(keys, tx);
            }
        }
        return false;
    }
    if !matches!(key.key, Key::Left | Key::Right) || [FILTER, EFFORT].contains(&focused.as_str()) {
        return false;
    }
    let selected_model = selected_key(p, &view);
    let selected_harness = format!(
        "settings.route-picker.harness.{}",
        if shown.harness.is_empty() {
            "none"
        } else {
            &shown.harness
        }
    );
    let to = if key.key == Key::Left {
        if zone(&efforts) {
            first_of(&models, selected_model)
        } else {
            first_of(&harnesses, Some(selected_harness))
        }
    } else if zone(&harnesses) {
        first_of(&models, selected_model)
    } else {
        efforts.iter().find(|(_, on)| *on).map(|(k, _)| k.clone())
    };
    if let Some(to) = to {
        tx.focus(to, true);
    }
    true
}

fn harness_keys(rules: &Rules) -> Vec<(String, bool)> {
    let mut keys = Vec::new();
    if rules.fixed_harness {
        return keys;
    }
    if rules.allow_none {
        keys.push(("settings.route-picker.harness.none".into(), true));
    }
    for h in &rules.harnesses {
        keys.push((
            format!("settings.route-picker.harness.{}", h.id),
            !(rules.require_available && !h.available),
        ));
    }
    keys
}

fn model_keys(p: &Picker, view: &View, sign_ins: &[SignIn]) -> Vec<(String, bool)> {
    let mut keys = Vec::new();
    let mut index = 0;
    if view.offers_default(&p.query.text) {
        keys.push((
            format!("settings.route-picker.model.{index}"),
            !view.pins_unavailable,
        ));
        index += 1;
    }
    for o in view.options(&p.query.text) {
        let enabled = o.model.as_ref().is_none_or(|m| !view.rules.refuses(m));
        keys.push((format!("settings.route-picker.model.{index}"), enabled));
        index += 1;
    }
    keys.extend(sign_ins.iter().map(|sign_in| (sign_in_key(sign_in), true)));
    keys
}

fn selected_key(p: &Picker, view: &View) -> Option<String> {
    let mut index = 0;
    if view.offers_default(&p.query.text) {
        if view.value.model.is_empty() {
            return Some(format!("settings.route-picker.model.{index}"));
        }
        index += 1;
    }
    for o in view.options(&p.query.text) {
        let selected = o.model.as_ref().is_none_or(|m| m.id == view.value.model);
        if selected {
            return Some(format!("settings.route-picker.model.{index}"));
        }
        index += 1;
    }
    None
}

fn effort_keys(p: &Picker, view: &View) -> Vec<(String, bool)> {
    match view.effort_mode {
        EffortMode::Hidden | EffortMode::Pending | EffortMode::Unsupported
            if view.effort_mode != EffortMode::Unsupported || view.value.effort.is_empty() =>
        {
            Vec::new()
        }
        EffortMode::Levels if p.effort.is_none() => {
            let count = 1 + view.effort_levels.len() + usize::from(view.effort_missing);
            (0..count)
                .map(|i| (format!("{EFFORT}.{i}"), !view.pins_unavailable))
                .collect()
        }
        _ => vec![(EFFORT.into(), true)],
    }
}
