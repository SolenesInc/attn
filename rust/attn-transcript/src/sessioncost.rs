mod prices;
mod sources;

use std::collections::BTreeMap;
use std::fmt;
use std::ops::{Deref, DerefMut};

use attn_rt::golang::quote;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::gojson::{self, from_json, to_json};
pub use prices::{CODEX_AUTO_REVIEW_ALIAS, OPEN_AI_BILLING_MODELS, default_billed_as};
use prices::{
    OPEN_AI_LONG_CONTEXT_PROMPT_TOKENS, built_in_rate_card, fast_rate_multiplier,
    has_open_ai_long_context,
};
pub use sources::*;

pub const PRICE_PREFIX: &str = "session_cost.price.";
pub const BILLED_AS_PREFIX: &str = "session_cost.billed_as.";

pub const PURPOSE_AGENT: &str = "agent";
pub const PURPOSE_GUARDIAN: &str = "guardian";

pub type Settings = BTreeMap<String, String>;

from_json! {
    #[derive(Clone, Copy, PartialEq, Serialize)]
    pub struct Usage {
        pub input_tokens: i64,
        pub output_tokens: i64,
        pub cache_read_input_tokens: i64,
        pub cache_write_5m_input_tokens: i64,
        pub cache_write_1h_input_tokens: i64,
        pub unclassified_cache_write_tokens: i64,
        #[serde(
            skip_serializing_if = "gojson::is_default",
            serialize_with = "gojson::write_float"
        )]
        pub reported_cost_usd: f64,
    }
}

to_json!(Usage);

impl Usage {
    /// An impossible sum or difference. It stays invalid through every later one.
    const INVALID: Usage = Usage {
        input_tokens: -1,
        output_tokens: 0,
        cache_read_input_tokens: 0,
        cache_write_5m_input_tokens: 0,
        cache_write_1h_input_tokens: 0,
        unclassified_cache_write_tokens: 0,
        reported_cost_usd: 0.0,
    };

    fn tokens(&self) -> [i64; 6] {
        [
            self.input_tokens,
            self.output_tokens,
            self.cache_read_input_tokens,
            self.cache_write_5m_input_tokens,
            self.cache_write_1h_input_tokens,
            self.unclassified_cache_write_tokens,
        ]
    }

    fn of(tokens: [i64; 6], reported_cost_usd: f64) -> Usage {
        let [input, output, cache_read, write_5m, write_1h, unclassified] = tokens;
        Usage {
            input_tokens: input,
            output_tokens: output,
            cache_read_input_tokens: cache_read,
            cache_write_5m_input_tokens: write_5m,
            cache_write_1h_input_tokens: write_1h,
            unclassified_cache_write_tokens: unclassified,
            reported_cost_usd,
        }
    }

    pub fn has_usage(&self) -> bool {
        self.valid() && self.has_tokens()
    }

    #[must_use]
    pub fn add(&self, other: &Usage) -> Usage {
        self.checked_add(other).unwrap_or(Usage::INVALID)
    }

    fn checked_add(&self, other: &Usage) -> Option<Usage> {
        if !self.valid() || !other.valid() {
            return None;
        }
        let mut sums = self.tokens();
        for (sum, more) in sums.iter_mut().zip(other.tokens()) {
            *sum = sum.checked_add(more)?;
        }
        let cost = self.reported_cost_usd + other.reported_cost_usd;
        cost.is_finite().then(|| Usage::of(sums, cost))
    }

    #[must_use]
    pub fn subtract(&self, other: &Usage) -> Usage {
        let mut left = self.tokens();
        let more = left.iter().zip(other.tokens()).any(|(a, b)| b > *a);
        if !self.valid()
            || !other.valid()
            || more
            || other.reported_cost_usd > self.reported_cost_usd
        {
            return Usage::INVALID;
        }
        for (left, less) in left.iter_mut().zip(other.tokens()) {
            *left -= less;
        }
        Usage::of(left, self.reported_cost_usd - other.reported_cost_usd)
    }

    fn has_tokens(&self) -> bool {
        self.tokens().iter().any(|tokens| *tokens > 0)
    }

    fn prompt_tokens(&self) -> i64 {
        let prompt = Usage {
            output_tokens: 0,
            ..*self
        };
        prompt.tokens().into_iter().fold(0, i64::wrapping_add)
    }

    fn has_any_value(&self) -> bool {
        *self != Usage::default()
    }

    fn valid(&self) -> bool {
        self.tokens().iter().all(|tokens| *tokens >= 0)
            && self.reported_cost_usd >= 0.0
            && self.reported_cost_usd.is_finite()
    }

    fn total_tokens(&self) -> Option<i64> {
        let mut tokens = self.tokens().into_iter();
        tokens.try_fold(0i64, |total, tokens| {
            total.checked_add(tokens).filter(|_| tokens >= 0)
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LedgerKey {
    pub model: String,
    pub purpose: String,
    pub long_context: bool,
    pub fast_mode: bool,
}

const LONG_CONTEXT_KEY_SUFFIX: &str = "|long-context";
const FAST_MODE_KEY_SUFFIX: &str = "|fast";

impl LedgerKey {
    pub fn new(model: &str, purpose: &str) -> LedgerKey {
        let purpose = match purpose.trim() {
            "" => PURPOSE_AGENT,
            purpose => purpose,
        };
        LedgerKey {
            model: model.trim().into(),
            purpose: purpose.into(),
            long_context: false,
            fast_mode: false,
        }
    }

    pub fn agent(model: &str) -> LedgerKey {
        LedgerKey::new(model, PURPOSE_AGENT)
    }

    pub fn guardian(model: &str) -> LedgerKey {
        LedgerKey::new(model, PURPOSE_GUARDIAN)
    }

    pub fn for_request(model: &str, purpose: &str, request: &Usage) -> LedgerKey {
        let mut key = LedgerKey::new(model, purpose);
        let tiered =
            has_open_ai_long_context(&key.model) || default_billed_as(&key.model).is_some();
        key.long_context = tiered && request.prompt_tokens() > OPEN_AI_LONG_CONTEXT_PROMPT_TOKENS;
        key
    }

    fn normalized(&self) -> LedgerKey {
        LedgerKey {
            long_context: self.long_context,
            fast_mode: self.fast_mode,
            ..LedgerKey::new(&self.model, &self.purpose)
        }
    }

    pub fn parse(text: &str) -> LedgerKey {
        let (text, fast_mode) = cut_suffix(text, FAST_MODE_KEY_SUFFIX);
        let (text, long_context) = cut_suffix(text, LONG_CONTEXT_KEY_SUFFIX);
        let (purpose, model) = text.split_once('|').unwrap_or((PURPOSE_AGENT, text));
        LedgerKey {
            long_context,
            fast_mode,
            ..LedgerKey::new(model, purpose)
        }
    }
}

fn cut_suffix<'a>(text: &'a str, suffix: &str) -> (&'a str, bool) {
    match text.strip_suffix(suffix) {
        Some(rest) => (rest, true),
        None => (text, false),
    }
}

impl fmt::Display for LedgerKey {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        let key = self.normalized();
        write!(to, "{}|{}", key.purpose, key.model)?;
        if key.long_context {
            to.write_str(LONG_CONTEXT_KEY_SUFFIX)?;
        }
        if key.fast_mode {
            to.write_str(FAST_MODE_KEY_SUFFIX)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ledger(BTreeMap<LedgerKey, Usage>);

impl Deref for Ledger {
    type Target = BTreeMap<LedgerKey, Usage>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for Ledger {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<const N: usize> From<[(LedgerKey, Usage); N]> for Ledger {
    fn from(rows: [(LedgerKey, Usage); N]) -> Ledger {
        Ledger(rows.into())
    }
}

impl Serialize for Ledger {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        let rows = self.iter().map(|(key, usage)| (key.to_string(), usage));
        rows.collect::<BTreeMap<_, _>>().serialize(to)
    }
}

impl<'de> Deserialize<'de> for Ledger {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Ledger, D::Error> {
        let rows = BTreeMap::<String, Usage>::deserialize(from)?.into_iter();
        Ok(Ledger(
            rows.map(|(key, usage)| (LedgerKey::parse(&key), usage))
                .collect(),
        ))
    }
}

impl Ledger {
    /// Whether the usage was added. The ledger keeps no usage that is empty or impossible.
    pub fn record(&mut self, key: &LedgerKey, usage: &Usage) -> bool {
        if !usage.has_usage() {
            return false;
        }
        let key = key.normalized();
        let current = self.get(&key).copied().unwrap_or_default();
        let Some(next) = current.checked_add(usage) else {
            return false;
        };
        self.insert(key, next);
        true
    }

    /// Adds without a check, so an impossible sum marks its row invalid.
    fn merge(&mut self, key: &LedgerKey, usage: &Usage) {
        let sum = self.get(key).copied().unwrap_or_default().add(usage);
        self.insert(key.clone(), sum);
    }

    /// What was spent after an earlier copy of this ledger, or nothing when a row went down.
    pub fn since(&self, earlier: &Ledger) -> Option<Ledger> {
        let mut spent = Ledger::default();
        for (key, usage) in self.iter() {
            let difference = usage.subtract(&earlier.get(key).copied().unwrap_or_default());
            if !difference.valid() {
                return None;
            }
            if difference.has_any_value() {
                spent.insert(key.clone(), difference);
            }
        }
        Some(spent)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct RateCard {
    #[serde(serialize_with = "gojson::write_float")]
    pub input_usd_per_mtok: f64,
    #[serde(serialize_with = "gojson::write_float")]
    pub output_usd_per_mtok: f64,
    #[serde(serialize_with = "gojson::write_float")]
    pub cache_read_usd_per_mtok: f64,
    #[serde(serialize_with = "gojson::write_float")]
    pub cache_write_5m_usd_per_mtok: f64,
    #[serde(serialize_with = "gojson::write_float")]
    pub cache_write_1h_usd_per_mtok: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModelSummary {
    pub model: String,
    pub purpose: String,
    pub usage: Usage,
    pub total_tokens: i64,
    pub cost_usd: Option<f64>,
    /// Why the cost leaves out some of the usage.
    pub unpriced_reason: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub models: Vec<ModelSummary>,
    pub total_tokens: i64,
    pub cost_usd: Option<f64>,
    pub has_unpriced_usage: bool,
    pub has_usage: bool,
    pub valid: bool,
}

pub fn parse_overrides(settings: &Settings) -> Result<BTreeMap<String, RateCard>, String> {
    let mut overrides = BTreeMap::new();
    for (key, raw) in settings {
        let Some(model) = key.strip_prefix(PRICE_PREFIX) else {
            continue;
        };
        let model = model.trim();
        if model.is_empty() {
            return Err(format!(
                "session cost price setting {} has no model id",
                quote(key)
            ));
        }
        if raw.trim().is_empty() {
            continue;
        }
        let card = parse_rate_card(raw.trim())
            .map_err(|err| format!("session cost price for {model}: {err}"))?;
        overrides.insert(model.to_string(), card);
    }
    Ok(overrides)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Price {
    NoUsage,
    Unknown,
    Known(f64),
}

pub fn call_price(
    model: &str,
    usage: &Usage,
    reported: Option<f64>,
    settings: &Settings,
) -> Option<f64> {
    if let Some(usd) = reported
        && !settings
            .get(&format!("{PRICE_PREFIX}{model}"))
            .is_some_and(|price| !price.trim().is_empty())
    {
        return Some(usd);
    }
    let mut used = Ledger::default();
    used.record(&LedgerKey::for_request(model, PURPOSE_AGENT, usage), usage);
    match price(&used, settings) {
        Price::Known(usd) => Some(usd),
        Price::NoUsage | Price::Unknown => None,
    }
}

pub fn price(ledger: &Ledger, settings: &Settings) -> Price {
    let summary = summarize(ledger, settings);
    if !summary.has_usage {
        return Price::NoUsage;
    }
    match summary.cost_usd {
        Some(cost) if summary.valid && !summary.has_unpriced_usage => Price::Known(cost),
        _ => Price::Unknown,
    }
}

#[derive(Default)]
struct TieredUsage {
    standard: Usage,
    long_context: Usage,
    fast: Usage,
    fast_long_context: Usage,
}

pub fn summarize(ledger: &Ledger, settings: &Settings) -> Summary {
    let mut summary = Summary {
        valid: true,
        ..Summary::default()
    };
    let mut rows = BTreeMap::<(bool, String, String), TieredUsage>::new();
    for (key, usage) in ledger.iter() {
        if !usage.has_any_value() {
            continue;
        }
        let row = LedgerKey::new(&key.model, &key.purpose);
        let agents_first = row.purpose != PURPOSE_AGENT;
        let row = rows
            .entry((agents_first, row.purpose, row.model))
            .or_default();
        let tier = match (key.fast_mode, key.long_context) {
            (true, true) => &mut row.fast_long_context,
            (true, false) => &mut row.fast,
            (false, true) => &mut row.long_context,
            (false, false) => &mut row.standard,
        };
        *tier = tier.add(usage);
    }
    for ((_, purpose, model), tiers) in rows {
        summary.has_usage = true;
        let row = summarize_row(model, purpose, &tiers, settings);
        let total = row
            .as_ref()
            .and_then(|row| summary.total_tokens.checked_add(row.total_tokens));
        let (Some(row), Some(total)) = (row, total) else {
            summary.valid = false;
            return summary;
        };
        summary.total_tokens = total;
        if let Some(cost) = row.cost_usd {
            let sum = summary.cost_usd.unwrap_or_default() + cost;
            summary.cost_usd = Some(sum);
            if !sum.is_finite() {
                summary.valid = false;
                return summary;
            }
        }
        summary.has_unpriced_usage |= row.unpriced_reason.is_some();
        summary.models.push(row);
    }
    summary
}

fn summarize_row(
    model: String,
    purpose: String,
    tiers: &TieredUsage,
    settings: &Settings,
) -> Option<ModelSummary> {
    let usage = tiers.standard.add(&tiers.long_context);
    let usage = usage.add(&tiers.fast).add(&tiers.fast_long_context);
    if !usage.valid() {
        return None;
    }
    let total_tokens = usage.total_tokens()?;
    let priced = billed_as(&model, settings).unwrap_or(&model);
    let (card, override_is_invalid) = match rate_card_for_model(&model, settings) {
        Ok(card) => (card, false),
        Err(_) => (None, true),
    };
    let long_context = card.map(|card| match has_open_ai_long_context(priced) {
        true => card.long_context(),
        false => card,
    });
    let fast = card.and_then(|card| Some(card.fast(fast_rate_multiplier(priced)?)));
    let fast_long_context = fast.filter(|_| priced != "gpt-5.5");
    let fast_long_context = fast_long_context.map(RateCard::long_context);

    let (mut cost_usd, mut unpriced_reason) = (None, None);
    for (usage, card, no_card) in [
        (tiers.standard, card, NO_PRICE),
        (tiers.long_context, long_context, NO_PRICE),
        (tiers.fast, fast, NO_FAST_PRICE),
        (tiers.fast_long_context, fast_long_context, NO_FAST_PRICE),
    ] {
        if !usage.has_any_value() {
            continue;
        }
        let (cost, reason) = match override_is_invalid {
            true => (None, Some("Price override is invalid.")),
            false => price_tier(&usage, card, no_card)?,
        };
        if let Some(cost) = cost {
            cost_usd = Some(cost_usd.unwrap_or_default() + cost);
        }
        unpriced_reason = unpriced_reason.or(reason);
    }
    Some(ModelSummary {
        model,
        purpose,
        usage,
        total_tokens,
        cost_usd,
        unpriced_reason,
    })
}

const NO_PRICE: &str = "No price is configured for this model.";
const NO_FAST_PRICE: &str = "No fast-mode price is configured for this model and context length.";

type TierPrice = (Option<f64>, Option<&'static str>);

/// The cost, and why a part of it is not known. Nothing when the cost is no number.
fn price_tier(usage: &Usage, card: Option<RateCard>, no_card: &'static str) -> Option<TierPrice> {
    if let Some(reported) = reported_cost(usage, card.is_some()) {
        return Some((Some(reported), None));
    }
    let Some(card) = card else {
        return Some((None, Some(no_card)));
    };
    let classified = Usage {
        unclassified_cache_write_tokens: 0,
        ..*usage
    };
    let cost = classified.has_tokens().then(|| cost_of(&classified, &card));
    if cost.is_some_and(|cost| !cost.is_finite()) {
        return None;
    }
    let unclassified = usage.unclassified_cache_write_tokens > 0;
    Some((
        cost,
        unclassified.then_some("Cache write duration is unavailable."),
    ))
}

fn reported_cost(usage: &Usage, priceable: bool) -> Option<f64> {
    let cost = usage.reported_cost_usd;
    let needed = !priceable || usage.unclassified_cache_write_tokens != 0;
    (needed && cost > 0.0 && cost.is_finite()).then_some(cost)
}

fn rate_card_for_model(model: &str, settings: &Settings) -> Result<Option<RateCard>, String> {
    let overridden = |model: &str| {
        let raw = settings.get(&format!("{PRICE_PREFIX}{model}"))?.trim();
        (!raw.is_empty()).then(|| parse_rate_card(raw).map(Some))
    };
    if let Some(card) = overridden(model) {
        return card;
    }
    let Some(target) = billed_as(model, settings) else {
        return Ok(built_in_rate_card(model));
    };
    overridden(target).unwrap_or_else(|| Ok(built_in_rate_card(target)))
}

fn billed_as<'a>(model: &str, settings: &'a Settings) -> Option<&'a str> {
    let target = settings.get(&format!("{BILLED_AS_PREFIX}{model}"));
    let target = target.map(|target| target.trim());
    let target = target.filter(|target| !target.is_empty());
    target.or_else(|| default_billed_as(model))
}

pub fn validate_billed_as(key: &str, value: &str) -> Result<(), String> {
    let alias = key.strip_prefix(BILLED_AS_PREFIX).unwrap_or(key);
    if default_billed_as(alias).is_none() {
        return Err(format!(
            "{alias} is not a model attn can bill as another model"
        ));
    }
    let target = value.trim();
    if !target.is_empty() && built_in_rate_card(target).is_none() {
        return Err(format!("{target} has no built-in price"));
    }
    Ok(())
}

from_json! {
    #[serde(deny_unknown_fields)]
    struct RequiredRateCard {
        input_usd_per_mtok: Option<f64>,
        output_usd_per_mtok: Option<f64>,
        cache_read_usd_per_mtok: Option<f64>,
        cache_write_5m_usd_per_mtok: Option<f64>,
        cache_write_1h_usd_per_mtok: Option<f64>,
    }
}

impl RequiredRateCard {
    fn complete(self) -> Option<RateCard> {
        Some(RateCard {
            input_usd_per_mtok: self.input_usd_per_mtok?,
            output_usd_per_mtok: self.output_usd_per_mtok?,
            cache_read_usd_per_mtok: self.cache_read_usd_per_mtok?,
            cache_write_5m_usd_per_mtok: self.cache_write_5m_usd_per_mtok?,
            cache_write_1h_usd_per_mtok: self.cache_write_1h_usd_per_mtok?,
        })
    }
}

pub fn parse_rate_card(raw: &str) -> Result<RateCard, String> {
    let decoded = serde_json::from_str::<Option<RequiredRateCard>>(raw);
    let decoded = decoded.map_err(|err| err.to_string())?;
    let card = decoded.and_then(RequiredRateCard::complete).ok_or(
        "override requires input, output, cache-read, 5-minute cache-write, and 1-hour cache-write rates",
    )?;
    let rates = [
        card.input_usd_per_mtok,
        card.output_usd_per_mtok,
        card.cache_read_usd_per_mtok,
        card.cache_write_5m_usd_per_mtok,
        card.cache_write_1h_usd_per_mtok,
    ];
    if rates.iter().any(|rate| *rate < 0.0) {
        return Err("rates must be finite and non-negative".into());
    }
    Ok(card)
}

fn cost_of(usage: &Usage, card: &RateCard) -> f64 {
    (usage.input_tokens as f64 * card.input_usd_per_mtok
        + usage.output_tokens as f64 * card.output_usd_per_mtok
        + usage.cache_read_input_tokens as f64 * card.cache_read_usd_per_mtok
        + usage.cache_write_5m_input_tokens as f64 * card.cache_write_5m_usd_per_mtok
        + usage.cache_write_1h_input_tokens as f64 * card.cache_write_1h_usd_per_mtok)
        / 1_000_000.0
}
