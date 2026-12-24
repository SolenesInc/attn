//! Go's internal/store/session_cost.go, as far as the migrations use it: what a session's cost column holds.

use std::collections::BTreeMap;

use attn_rt::golang;
use attn_transcript::sessioncost::{LedgerKey, Usage};
use serde::{Serialize, Serializer};

use crate::error::Result;
use crate::go_json::{self, Target, field};

/// Go's sessioncost.Ledger in a state: nil differs from empty while it is rekeyed, and both are left out when written.
pub(crate) type Ledger = Option<BTreeMap<LedgerKey, Usage>>;

#[derive(Clone, Default, Serialize)]
pub(crate) struct SessionCostSourceState {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cursor: String,
}

#[derive(Clone, Default, Serialize)]
pub(crate) struct SessionCostObservation {
    pub observation_id: String,
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub purpose: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fast_mode: bool,
    pub usage: Usage,
}

#[derive(Default, Serialize)]
pub(crate) struct SessionCostState {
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

pub(crate) fn no_rows(ledger: &Ledger) -> bool {
    ledger.as_ref().is_none_or(BTreeMap::is_empty)
}

pub(crate) fn write_ledger<S: Serializer>(
    ledger: &Ledger,
    to: S,
) -> std::result::Result<S::Ok, S::Error> {
    let mut rows: Vec<(String, &Usage)> = ledger
        .iter()
        .flatten()
        .map(|(key, usage)| (key.to_string(), usage))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    to.collect_map(rows)
}

fn set<T>(into: &mut T, value: Option<T>) {
    if let Some(value) = value {
        *into = value;
    }
}

pub(crate) fn decode_session_cost_state(raw: &[u8]) -> Result<SessionCostState> {
    let mut state = SessionCostState::default();
    if golang::tolerant_text(raw).trim().is_empty() {
        return Ok(state);
    }
    let value = go_json::valid(raw)?;
    let at = Target::of("");
    let Some(members) = at.object(value, "store.SessionCostState")? else {
        return Ok(state);
    };
    let at = Target::of("SessionCostState");
    let mut finalized = Vec::new();
    for (name, value) in members {
        let at = at.at(&name);
        let known = [
            "initialized",
            "cursor",
            "usage_unavailable",
            "measurement_incomplete",
            "sources",
            "ledger",
            "observations",
            "finalized",
        ];
        match field(&name, &known) {
            Some("initialized") => set(&mut state.initialized, at.boolean(value)?),
            Some("cursor") => set(&mut state.cursor, at.string(value)?),
            Some("usage_unavailable") => set(&mut state.usage_unavailable, at.boolean(value)?),
            Some("measurement_incomplete") => {
                set(&mut state.measurement_incomplete, at.boolean(value)?)
            }
            Some("sources") => {
                let go_type = "map[string]store.SessionCostSourceState";
                match at.object(value, go_type)? {
                    None => state.sources.clear(),
                    Some(sources) => {
                        for (id, value) in sources {
                            let cursor = source_cursor(&at.at(&id), value)?;
                            state.sources.insert(id, SessionCostSourceState { cursor });
                        }
                    }
                }
            }
            Some("ledger") => match at.object(value, "sessioncost.Ledger")? {
                None => state.ledger = None,
                Some(rows) => {
                    let ledger = state.ledger.get_or_insert_default();
                    for (key, value) in rows {
                        let mut usage = Usage::default();
                        decode_usage(&at.at(&key), value, &mut usage)?;
                        ledger.insert(LedgerKey::parse(&key), usage);
                    }
                }
            },
            Some("observations") => {
                let go_type = "map[string]store.SessionCostObservation";
                match at.object(value, go_type)? {
                    None => state.observations.clear(),
                    Some(observations) => {
                        for (id, value) in observations {
                            let observation = observation(&at.at(&id), value)?;
                            state.observations.insert(id, observation);
                        }
                    }
                }
            }
            Some("finalized") => match at.list(value, "[]string")? {
                None => {
                    finalized = Vec::new();
                    state.finalized.clear();
                }
                Some(items) => {
                    if items.is_empty() {
                        finalized = Vec::new();
                    }
                    finalized.resize(finalized.len().max(items.len()), String::new());
                    for (index, item) in items.iter().enumerate() {
                        set(&mut finalized[index], at.at(index).string(item)?);
                    }
                    state.finalized = finalized[..items.len()].to_vec();
                }
            },
            _ => {}
        }
    }
    Ok(state)
}

fn source_cursor(at: &Target, value: &[u8]) -> Result<String> {
    let mut cursor = String::new();
    let members = at.object(value, "store.SessionCostSourceState")?;
    for (name, value) in members.unwrap_or_default() {
        if field(&name, &["cursor"]).is_some() {
            set(&mut cursor, at.at(&name).string(value)?);
        }
    }
    Ok(cursor)
}

fn observation(at: &Target, value: &[u8]) -> Result<SessionCostObservation> {
    let mut observation = SessionCostObservation::default();
    let members = at.object(value, "store.SessionCostObservation")?;
    for (name, value) in members.unwrap_or_default() {
        let at = at.at(&name);
        let known = ["observation_id", "model", "purpose", "fast_mode", "usage"];
        match field(&name, &known) {
            Some("observation_id") => set(&mut observation.observation_id, at.string(value)?),
            Some("model") => set(&mut observation.model, at.string(value)?),
            Some("purpose") => set(&mut observation.purpose, at.string(value)?),
            Some("fast_mode") => set(&mut observation.fast_mode, at.boolean(value)?),
            Some("usage") => decode_usage(&at, value, &mut observation.usage)?,
            _ => {}
        }
    }
    Ok(observation)
}

fn decode_usage(at: &Target, value: &[u8], usage: &mut Usage) -> Result<()> {
    let members = at.object(value, "sessioncost.Usage")?;
    for (name, value) in members.unwrap_or_default() {
        let at = at.at(&name);
        let known = [
            "input_tokens",
            "output_tokens",
            "cache_read_input_tokens",
            "cache_write_5m_input_tokens",
            "cache_write_1h_input_tokens",
            "unclassified_cache_write_tokens",
            "reported_cost_usd",
        ];
        let tokens = match field(&name, &known) {
            Some("input_tokens") => &mut usage.input_tokens,
            Some("output_tokens") => &mut usage.output_tokens,
            Some("cache_read_input_tokens") => &mut usage.cache_read_input_tokens,
            Some("cache_write_5m_input_tokens") => &mut usage.cache_write_5m_input_tokens,
            Some("cache_write_1h_input_tokens") => &mut usage.cache_write_1h_input_tokens,
            Some("unclassified_cache_write_tokens") => &mut usage.unclassified_cache_write_tokens,
            Some("reported_cost_usd") => {
                set(&mut usage.reported_cost_usd, at.float64(value)?);
                continue;
            }
            _ => continue,
        };
        set(tokens, at.int64(value)?);
    }
    Ok(())
}
