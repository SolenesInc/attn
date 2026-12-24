//! How capable a model is, by the rules that attn ships and the ones the user sets.

use std::collections::HashMap;

use attn_protocol::HarnessModel;
use attn_rt::golang::{quote, zero_if_null};

use crate::delegationprefs;
use crate::protocol::{SESSION_KIND_CHAT, SESSION_KIND_TERMINAL};

pub const LIGHT: &str = "light";
pub const STANDARD: &str = "standard";
pub const DEEP: &str = "deep";

pub struct Rule {
    pub matches: &'static str,
    /// None for an alias, whose model decides.
    pub tier: Option<&'static str>,
}

pub const SHIPPED: [Rule; 13] = [
    rule("default", None),
    rule("opus", Some(DEEP)),
    rule("fable", Some(DEEP)),
    rule("claude-opus-*", Some(DEEP)),
    rule("claude-fable-*", Some(DEEP)),
    rule("*-sol", Some(DEEP)),
    rule("*-astra", Some(DEEP)),
    rule("sonnet", Some(STANDARD)),
    rule("claude-sonnet-*", Some(STANDARD)),
    rule("*-terra", Some(STANDARD)),
    rule("haiku", Some(LIGHT)),
    rule("claude-haiku-*", Some(LIGHT)),
    rule("*-luna", Some(LIGHT)),
];

const fn rule(matches: &'static str, tier: Option<&'static str>) -> Rule {
    Rule { matches, tier }
}

impl Rule {
    fn fits(&self, family: &str) -> bool {
        match self.matches.split_once('*') {
            Some((prefix, suffix)) => family.starts_with(prefix) && family.ends_with(suffix),
            None => family == self.matches,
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

/// The tier of a model, whose family is its id where the harness reports none.
pub fn assign(overrides: &Overrides, key: &Key, family: &str) -> Assignment {
    let family = if family.is_empty() {
        &key.model
    } else {
        family
    };
    let of_source = |source, tier| Assignment {
        tier,
        source,
        shipped: tier,
    };
    let assignment = match SHIPPED.iter().find(|rule| rule.fits(family)) {
        Some(Rule { tier: None, .. }) => return of_source("alias", ""),
        Some(Rule {
            tier: Some(tier), ..
        }) => of_source("shipped", tier),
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
        model.tier.as_deref() == Some(tier)
            && model.tier_source != "alias"
            && model.access != "unsupported"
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
        let kind = match &self.kind[..] {
            "" => SESSION_KIND_TERMINAL.to_string(),
            SESSION_KIND_TERMINAL | SESSION_KIND_CHAT => self.kind,
            kind => {
                return Err(format!(
                    "model_tier_overrides kind {} must be terminal or chat",
                    quote(kind)
                ));
            }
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
