//! What migrations 152 and 163 need of Go's internal/store/session_cost.go.

use std::collections::BTreeMap;

use attn_rt::golang::{self, text::equal_fold};
use attn_transcript::sessioncost::{LedgerKey, Usage};
use serde::ser::{SerializeMap, Serializer};

use super::go_json::{self, Kind, Value};

#[derive(Clone, Default, serde::Serialize)]
pub struct SessionCostObservation {
    pub observation_id: String,
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub purpose: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fast_mode: bool,
    pub usage: Usage,
}

#[derive(Clone, Default, serde::Serialize)]
pub struct SessionCostSourceState {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cursor: String,
}

/// Go's sessioncost.Ledger in a state: nil differs from empty while it is rekeyed, and both are left out when written.
pub type Ledger = Option<BTreeMap<LedgerKey, Usage>>;

#[derive(Default, serde::Serialize)]
pub struct SessionCostState {
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub initialized: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cursor: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub usage_unavailable: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub measurement_incomplete: bool,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub sources: BTreeMap<String, SessionCostSourceState>,
    #[serde(skip_serializing_if = "no_rows", serialize_with = "write_ledger")]
    pub ledger: Ledger,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub observations: BTreeMap<String, SessionCostObservation>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub finalized: Vec<String>,
}

fn no_rows(ledger: &Ledger) -> bool {
    ledger.as_ref().is_none_or(BTreeMap::is_empty)
}

fn write_ledger<S: Serializer>(ledger: &Ledger, to: S) -> Result<S::Ok, S::Error> {
    let mut rows: Vec<(String, &Usage)> = ledger
        .iter()
        .flatten()
        .map(|(key, usage)| (key.to_string(), usage))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let mut map = to.serialize_map(Some(rows.len()))?;
    for (key, usage) in rows {
        map.serialize_key(&key)?;
        map.serialize_value(usage)?;
    }
    map.end()
}

type Decoded = Result<(), String>;

fn refused(value: &Value<'_>, wanted: &str) -> String {
    format!(
        "json: cannot unmarshal {} into Go value of type {wanted}",
        value.word()
    )
}

/// The members of a struct under the names that Go matches them to. A null leaves the struct as it is.
fn fields<'v, 'a>(
    value: &'v Value<'a>,
    names: &[&'static str],
    wanted: &str,
) -> Result<Vec<(&'static str, &'v Value<'a>)>, String> {
    match &value.kind {
        Kind::Null => Ok(Vec::new()),
        Kind::Object(members) => Ok(members
            .iter()
            .filter_map(|(found, value)| {
                let name = names.iter().find(|name| *name == found);
                let name = name.or_else(|| names.iter().find(|name| equal_fold(name, found)));
                name.map(|name| (*name, value))
            })
            .collect()),
        _ => Err(refused(value, wanted)),
    }
}

fn text(value: &Value<'_>, into: &mut String) -> Decoded {
    match value.kind {
        Kind::Null => Ok(()),
        _ => {
            *into = value.string().ok_or_else(|| refused(value, "string"))?;
            Ok(())
        }
    }
}

fn boolean(value: &Value<'_>, into: &mut bool) -> Decoded {
    match value.kind {
        Kind::Null => Ok(()),
        Kind::Bool(found) => {
            *into = found;
            Ok(())
        }
        _ => Err(refused(value, "bool")),
    }
}

fn int(value: &Value<'_>, into: &mut i64) -> Decoded {
    if matches!(value.kind, Kind::Null) {
        return Ok(());
    }
    let written = value.number().and_then(|number| number.parse().ok());
    *into = written.ok_or_else(|| refused(value, "int64"))?;
    Ok(())
}

fn float(value: &Value<'_>, into: &mut f64) -> Decoded {
    if matches!(value.kind, Kind::Null) {
        return Ok(());
    }
    let written = value.number().and_then(|number| number.parse::<f64>().ok());
    *into = written
        .filter(|number| number.is_finite())
        .ok_or_else(|| refused(value, "float64"))?;
    Ok(())
}

/// A map keeps what it had, and each member of the object starts from nothing.
fn map<K: Ord, T: Default>(
    value: &Value<'_>,
    into: &mut Option<BTreeMap<K, T>>,
    key: impl Fn(&str) -> K,
    read: impl Fn(&Value<'_>, &mut T) -> Decoded,
) -> Decoded {
    match &value.kind {
        Kind::Null => *into = None,
        Kind::Object(members) => {
            let into = into.get_or_insert_default();
            for (name, value) in members {
                let mut item = T::default();
                read(value, &mut item)?;
                into.insert(key(name), item);
            }
        }
        _ => return Err(refused(value, "map")),
    }
    Ok(())
}

/// A list decodes over the one before it, so a null keeps the text that stood there.
fn strings(value: &Value<'_>, into: &mut Vec<String>) -> Decoded {
    match &value.kind {
        Kind::Null => into.clear(),
        Kind::Array(items) => {
            into.resize(items.len(), String::new());
            for (item, into) in items.iter().zip(into) {
                text(item, into)?;
            }
        }
        _ => return Err(refused(value, "[]string")),
    }
    Ok(())
}

fn usage(value: &Value<'_>, into: &mut Usage) -> Decoded {
    const NAMES: &[&str] = &[
        "input_tokens",
        "output_tokens",
        "cache_read_input_tokens",
        "cache_write_5m_input_tokens",
        "cache_write_1h_input_tokens",
        "unclassified_cache_write_tokens",
        "reported_cost_usd",
    ];
    for (name, value) in fields(value, NAMES, "sessioncost.Usage")? {
        match name {
            "input_tokens" => int(value, &mut into.input_tokens)?,
            "output_tokens" => int(value, &mut into.output_tokens)?,
            "cache_read_input_tokens" => int(value, &mut into.cache_read_input_tokens)?,
            "cache_write_5m_input_tokens" => int(value, &mut into.cache_write_5m_input_tokens)?,
            "cache_write_1h_input_tokens" => int(value, &mut into.cache_write_1h_input_tokens)?,
            "unclassified_cache_write_tokens" => {
                int(value, &mut into.unclassified_cache_write_tokens)?;
            }
            _ => float(value, &mut into.reported_cost_usd)?,
        }
    }
    Ok(())
}

fn observation(value: &Value<'_>, into: &mut SessionCostObservation) -> Decoded {
    const NAMES: &[&str] = &["observation_id", "model", "purpose", "fast_mode", "usage"];
    for (name, value) in fields(value, NAMES, "store.SessionCostObservation")? {
        match name {
            "observation_id" => text(value, &mut into.observation_id)?,
            "model" => text(value, &mut into.model)?,
            "purpose" => text(value, &mut into.purpose)?,
            "fast_mode" => boolean(value, &mut into.fast_mode)?,
            _ => usage(value, &mut into.usage)?,
        }
    }
    Ok(())
}

fn source(value: &Value<'_>, into: &mut SessionCostSourceState) -> Decoded {
    for (_, value) in fields(value, &["cursor"], "store.SessionCostSourceState")? {
        text(value, &mut into.cursor)?;
    }
    Ok(())
}

fn or_empty<K: Ord, T>(
    into: &mut BTreeMap<K, T>,
    read: impl FnOnce(&mut Option<BTreeMap<K, T>>) -> Decoded,
) -> Decoded {
    let mut found = Some(std::mem::take(into));
    read(&mut found)?;
    *into = found.unwrap_or_default();
    Ok(())
}

pub fn decode_session_cost_state(raw: &[u8]) -> Result<SessionCostState, String> {
    const NAMES: &[&str] = &[
        "initialized",
        "cursor",
        "usage_unavailable",
        "measurement_incomplete",
        "sources",
        "ledger",
        "observations",
        "finalized",
    ];
    let mut state = SessionCostState::default();
    if golang::tolerant_text(raw).trim().is_empty() {
        return Ok(state);
    }
    let decoded = go_json::parse(raw)?;
    for (name, value) in fields(&decoded, NAMES, "store.SessionCostState")? {
        match name {
            "initialized" => boolean(value, &mut state.initialized)?,
            "cursor" => text(value, &mut state.cursor)?,
            "usage_unavailable" => boolean(value, &mut state.usage_unavailable)?,
            "measurement_incomplete" => boolean(value, &mut state.measurement_incomplete)?,
            "sources" => or_empty(&mut state.sources, |sources| {
                map(value, sources, str::to_string, source)
            })?,
            "ledger" => map(value, &mut state.ledger, LedgerKey::parse, usage)?,
            "observations" => or_empty(&mut state.observations, |observations| {
                map(value, observations, str::to_string, observation)
            })?,
            _ => strings(value, &mut state.finalized)?,
        }
    }
    Ok(state)
}
