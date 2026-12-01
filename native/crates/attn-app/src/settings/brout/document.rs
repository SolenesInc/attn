//! brout's document as the home keeps it in `brout.config`: the providers and the routing list,
//! with `true` in place of each secret that is set.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

pub(super) const CONFIG: &str = "brout.config";
pub(super) const OPENAI: &str = "openai";
pub(super) const SYSTEMONE: &str = "systemone";
pub(super) const PROTOCOLS: [&str; 2] = [OPENAI, SYSTEMONE];

/// The providers brout knows by name, with the protocol each speaks.
const BUILT_IN: [(&str, &str); 3] = [
    ("typesafe", SYSTEMONE),
    ("subq", SYSTEMONE),
    ("openai", OPENAI),
];

pub(super) fn built_in(name: &str) -> Option<&'static str> {
    BUILT_IN
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, protocol)| *protocol)
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Document {
    #[serde(default)]
    pub(super) routing: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) providers: BTreeMap<String, Provider>,
    #[serde(flatten)]
    untouched: Map<String, Value>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct Provider {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) protocol: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(super) base_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) api_key: Option<Secret>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) headers: BTreeMap<String, Secret>,
    #[serde(flatten)]
    untouched: Map<String, Value>,
}

/// A key or a header value: `true` keeps the one the home stores, a string replaces it.
#[derive(Clone)]
pub(super) enum Secret {
    Kept,
    Given(String),
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Secret::Kept => "Kept",
            Secret::Given(_) => "Given(..)",
        })
    }
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Secret::Kept => s.serialize_bool(true),
            Secret::Given(value) => s.serialize_str(value),
        }
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Secret, D::Error> {
        match Value::deserialize(d)? {
            Value::Bool(true) => Ok(Secret::Kept),
            Value::String(value) => Ok(Secret::Given(value)),
            other => Err(serde::de::Error::custom(format!(
                "a secret is true or a string, not {other}"
            ))),
        }
    }
}

impl Document {
    /// The document the home's settings hold; none yet is the empty one.
    pub(super) fn of(settings: &BTreeMap<String, String>) -> Document {
        settings
            .get(CONFIG)
            .filter(|text| !text.is_empty())
            .and_then(|text| serde_json::from_str(text).ok())
            .unwrap_or_default()
    }

    pub(super) fn parse(text: &str) -> Option<Document> {
        serde_json::from_str(text).ok()
    }

    pub(super) fn text(&self) -> String {
        serde_json::to_string(self).expect("a document serializes")
    }

    pub(super) fn is_empty(&self) -> bool {
        self.routing.is_empty() && self.providers.is_empty()
    }

    /// The routing entries that name `provider`.
    pub(super) fn routed_to(&self, provider: &str) -> Vec<String> {
        self.routing
            .iter()
            .filter(|entry| provider_of(entry) == provider)
            .cloned()
            .collect()
    }

    /// The document without `provider` and the routing entries that name it.
    pub(super) fn without(&self, provider: &str) -> Document {
        let mut doc = self.clone();
        doc.providers.remove(provider);
        doc.routing.retain(|entry| provider_of(entry) != provider);
        doc
    }

    /// The document with `provider` in place of the one named `was`, and the routing entries
    /// that named `was` naming it.
    pub(super) fn with(&self, was: Option<&str>, name: &str, provider: Provider) -> Document {
        let mut doc = self.clone();
        if let Some(was) = was.filter(|was| *was != name) {
            doc.providers.remove(was);
            for entry in &mut doc.routing {
                if let Some((_, model)) = entry.split_once('/')
                    && provider_of(entry) == was
                {
                    *entry = format!("{name}/{model}");
                }
            }
        }
        doc.providers.insert(name.to_owned(), provider);
        doc
    }

    pub(super) fn routing_with(&self, routing: Vec<String>) -> Document {
        Document {
            routing,
            ..self.clone()
        }
    }
}

fn provider_of(entry: &str) -> &str {
    entry
        .split_once('/')
        .map_or(entry, |(provider, _)| provider)
}

impl Provider {
    /// The protocol it speaks: its own, or the one brout knows it by.
    pub(super) fn speaks(&self, name: &str) -> Option<&str> {
        Some(self.protocol.as_str())
            .filter(|p| !p.is_empty())
            .or_else(|| built_in(name))
    }

    /// The provider with these parts, keeping what the page does not edit.
    pub(super) fn edited(
        stored: Option<&Provider>,
        protocol: String,
        base_url: String,
        api_key: Option<Secret>,
        headers: BTreeMap<String, Secret>,
    ) -> Provider {
        Provider {
            protocol,
            base_url,
            api_key,
            headers,
            untouched: stored.map(|p| p.untouched.clone()).unwrap_or_default(),
        }
    }
}

/// Where a refusal's field points, spelled as brout's `config.toml` does: `routing[1]`,
/// `providers.gateway.base_url`, `providers.gateway.headers."x-team-token"`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Place {
    Route(usize),
    Provider { name: String, part: Part },
    Page,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Name,
    Protocol,
    BaseUrl,
    ApiKey,
    Header(String),
}

pub(super) fn place(field: Option<&str>) -> Place {
    let Some(field) = field.filter(|f| !f.is_empty()) else {
        return Place::Page;
    };
    if let Some(index) = field
        .strip_prefix("routing[")
        .and_then(|rest| rest.strip_suffix(']'))
        .and_then(|i| i.parse().ok())
    {
        return Place::Route(index);
    }
    let Some(rest) = field.strip_prefix("providers.") else {
        return Place::Page;
    };
    let (name, sub) = rest.split_once('.').unwrap_or((rest, ""));
    let part = match sub {
        "" | "protocol" => Part::Protocol,
        "base_url" => Part::BaseUrl,
        "api_key" | "api_key_env" => Part::ApiKey,
        _ => match sub.strip_prefix("headers.") {
            Some(quoted) => Part::Header(
                serde_json::from_str::<String>(quoted).unwrap_or_else(|_| quoted.to_owned()),
            ),
            None => Part::Name,
        },
    };
    Place::Provider {
        name: name.to_owned(),
        part,
    }
}
