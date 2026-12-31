//! How capable a model is, by the rules that attn ships and the ones the user sets.

use std::collections::HashMap;

use attn_protocol::{HarnessModel, ModelCapabilitySupport, ModelTier, SessionKind};
use attn_rt::golang::{quote, zero_if_null};

use crate::delegationprefs;

pub const LIGHT: &str = "light";
pub const STANDARD: &str = "standard";
pub const DEEP: &str = "deep";

pub struct Rule {
    pub matches: &'static str,
    pub tier: &'static str,
}

pub const SHIPPED: [Rule; 8] = [
    rule("claude-opus-*", DEEP),
    rule("claude-fable-*", DEEP),
    rule("*-sol", DEEP),
    rule("*-astra", DEEP),
    rule("claude-sonnet-*", STANDARD),
    rule("*-terra", STANDARD),
    rule("claude-haiku-*", LIGHT),
    rule("*-luna", LIGHT),
];

const fn rule(matches: &'static str, tier: &'static str) -> Rule {
    Rule { matches, tier }
}

impl Rule {
    fn fits(&self, name: &str) -> bool {
        match self.matches.split_once('*') {
            Some((prefix, suffix)) => name.starts_with(prefix) && name.ends_with(suffix),
            None => name == self.matches,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Key {
    pub harness: String,
    pub kind: String,
    pub model: String,
}

pub type Overrides = HashMap<Key, &'static str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Assignment {
    /// Empty when no tier is known.
    pub tier: &'static str,
    pub source: &'static str,
    pub shipped: &'static str,
}

/// The tier of a model, whose tier name is its id where the harness reports none.
pub fn assign(overrides: &Overrides, key: &Key, tier_name: &str) -> Assignment {
    let tier_name = if tier_name.is_empty() {
        &key.model
    } else {
        tier_name
    };
    let of_source = |source, tier| Assignment {
        tier,
        source,
        shipped: tier,
    };
    let assignment = match SHIPPED.iter().find(|rule| rule.fits(tier_name)) {
        Some(rule) => of_source("shipped", rule.tier),
        None => of_source("none", ""),
    };
    match overrides.get(key) {
        Some(tier) => Assignment {
            tier,
            source: "override",
            ..assignment
        },
        None => assignment,
    }
}

pub fn first_of<'a>(models: &'a [HarnessModel], tier: &str) -> Option<&'a HarnessModel> {
    models.iter().find(|model| {
        model.tier.as_ref().map(ModelTier::as_str) == Some(tier)
            && model.access != ModelCapabilitySupport::Unsupported
    })
}

#[derive(Default, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Override {
    #[serde(deserialize_with = "zero_if_null")]
    harness: String,
    #[serde(deserialize_with = "zero_if_null")]
    kind: String,
    #[serde(deserialize_with = "zero_if_null")]
    model: String,
    #[serde(deserialize_with = "zero_if_null")]
    tier: String,
}

const NOT_ONE_ARRAY: &str = "model_tier_overrides must contain one JSON array";

pub fn parse_overrides(raw: &str) -> Result<Overrides, String> {
    let mut overrides = Overrides::new();
    if raw.trim().is_empty() {
        return Ok(overrides);
    }
    let mut values = serde_json::Deserializer::from_str(raw).into_iter();
    let entries: Option<Vec<Option<Override>>> = values
        .next()
        .transpose()
        .map_err(|err| format!("invalid model_tier_overrides: {err}"))?
        .flatten();
    let entries = entries.ok_or(NOT_ONE_ARRAY)?;
    if !raw[values.byte_offset()..].trim().is_empty() {
        return Err(NOT_ONE_ARRAY.into());
    }
    for entry in entries {
        let (key, tier) = entry.unwrap_or_default().read()?;
        if overrides.contains_key(&key) {
            return Err(format!(
                "model_tier_overrides repeats {} {} {}",
                key.harness, key.kind, key.model
            ));
        }
        overrides.insert(key, tier);
    }
    Ok(overrides)
}

impl Override {
    fn read(self) -> Result<(Key, &'static str), String> {
        if self.harness.is_empty() || self.model.is_empty() {
            return Err(
                "model_tier_overrides requires a harness and model for each override".into(),
            );
        }
        delegationprefs::validate_identity(&self.harness, &self.model, "")
            .map_err(|err| format!("invalid model_tier_overrides identity: {err}"))?;
        let kind = match self.kind.as_str() {
            "" => SessionKind::Terminal.as_str().to_string(),
            _ => match SessionKind::parse_known(&self.kind) {
                Some(kind) => kind.as_str().to_string(),
                None => {
                    return Err(format!(
                        "model_tier_overrides kind {} must be terminal or chat",
                        quote(&self.kind)
                    ));
                }
            },
        };
        let tier = [LIGHT, STANDARD, DEEP]
            .into_iter()
            .find(|tier| *tier == self.tier)
            .ok_or_else(|| {
                format!(
                    "model_tier_overrides tier {} must be light, standard or deep",
                    quote(&self.tier)
                )
            })?;
        let key = Key {
            harness: self.harness,
            kind,
            model: self.model,
        };
        Ok((key, tier))
    }
}
