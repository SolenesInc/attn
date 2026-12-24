use std::collections::BTreeMap;

use serde::Serialize;

use super::{Ledger, PURPOSE_AGENT, Settings, Usage, summarize};
use crate::gojson::{from_json, is_default, to_json};

from_json! {
    #[derive(Clone, PartialEq, Serialize)]
    pub struct Observation {
        pub observation_id: String,
        pub model: String,
        #[serde(skip_serializing_if = "is_default")]
        pub purpose: String,
        #[serde(skip_serializing_if = "is_default")]
        pub fast_mode: bool,
        pub usage: Usage,
        #[serde(skip)]
        pub is_final: bool,
    }
}

to_json!(Observation, Checkpoint, Source, SourceTotals);

pub const LEGACY_SOURCE: &str = "_legacy";

from_json! {
    #[derive(Clone, PartialEq, Serialize)]
    pub struct Checkpoint {
        #[serde(skip_serializing_if = "is_default")]
        pub initialized: bool,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        pub sources: BTreeMap<String, Source>,
    }
}

from_json! {
    #[derive(Clone, PartialEq, Serialize)]
    pub struct Source {
        #[serde(skip_serializing_if = "is_default")]
        pub root: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub initialized: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub cursor: String,
        #[serde(skip_serializing_if = "is_default")]
        pub usage_unavailable: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub measurement_incomplete: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub ledger: Ledger,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        pub observations: BTreeMap<String, Observation>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        pub finalized: Vec<String>,
    }
}

from_json! {
    #[derive(Clone, PartialEq, Serialize)]
    pub struct SourceTotals {
        #[serde(skip_serializing_if = "is_default")]
        pub root: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub initialized: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub usage_unavailable: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub measurement_incomplete: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub ledger: Ledger,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub usage_unavailable: bool,
    pub measurement_incomplete: bool,
    pub ledger: Ledger,
}

impl Checkpoint {
    pub fn source_totals(&self) -> BTreeMap<String, SourceTotals> {
        let totals = |source: &Source| SourceTotals {
            root: source.root,
            initialized: source.initialized,
            usage_unavailable: source.usage_unavailable,
            measurement_incomplete: source.measurement_incomplete,
            ledger: source.ledger.clone(),
        };
        let sources = self.sources.iter();
        sources
            .map(|(id, source)| (id.clone(), totals(source)))
            .collect()
    }

    pub fn from_source_totals(
        initialized: bool,
        totals: BTreeMap<String, SourceTotals>,
    ) -> Checkpoint {
        let source = |totals: SourceTotals| Source {
            root: totals.root,
            initialized: totals.initialized,
            usage_unavailable: totals.usage_unavailable,
            measurement_incomplete: totals.measurement_incomplete,
            ledger: totals.ledger,
            ..Source::default()
        };
        let totals = totals.into_iter();
        Checkpoint {
            initialized,
            sources: totals.map(|(id, totals)| (id, source(totals))).collect(),
        }
    }

    pub fn usage(&self) -> Totals {
        let mut usage = Totals::default();
        for source in self.sources.values() {
            usage.usage_unavailable |= source.usage_unavailable;
            usage.measurement_incomplete |= source.measurement_incomplete;
            for (key, value) in source.ledger.iter() {
                usage.ledger.merge(key, value);
            }
        }
        usage
    }

    /// The model that spent the most tokens in the root conversation, or nothing before it spent any.
    pub fn main_loop_model(&self) -> String {
        let mut ledger = Ledger::default();
        for source in self.sources.values().filter(|source| source.root) {
            for (key, value) in source.ledger.iter() {
                ledger.merge(key, value);
            }
        }
        let summary = summarize(&ledger, &Settings::new());
        if !summary.valid {
            return String::new();
        }
        let (mut leading, mut most) = (String::new(), -1);
        for row in summary.models {
            if row.purpose == PURPOSE_AGENT && row.total_tokens > most {
                (leading, most) = (row.model, row.total_tokens);
            }
        }
        leading
    }
}
