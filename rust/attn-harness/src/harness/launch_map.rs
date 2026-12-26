use std::collections::BTreeMap;

use attn_rt::golang::url::{Url, query_escape};

use super::AgentTools;

const MAP_PLACEMENT: &str = "map";
const MAP_AT_LAUNCH: &str = "launch";

impl AgentTools {
    /// The tools as they are served when the launch's own instructions carry the map of attn, and that map.
    pub fn map_at_launch(&self) -> (AgentTools, String) {
        let endpoint = Url::parse(&self.url).ok();
        let Some(mut endpoint) = endpoint.filter(|_| !self.instructions.is_empty()) else {
            return (self.clone(), String::new());
        };
        let mut query = query_values(&endpoint.raw_query);
        query.insert(MAP_PLACEMENT.into(), vec![MAP_AT_LAUNCH.into()]);
        let pairs = query.iter().flat_map(|(name, values)| {
            let pair = move |value: &String| [query_escape(name), query_escape(value)].join("=");
            values.iter().map(pair)
        });
        endpoint.raw_query = pairs.collect::<Vec<_>>().join("&");
        let served = AgentTools {
            url: endpoint.to_string(),
            instructions: String::new(),
            ..self.clone()
        };
        (served, self.instructions.clone())
    }
}

/// Whether the raw query of a call to attn's tools says that the launch carried the map.
pub fn launch_carries_map(query: &str) -> bool {
    launch_says(query, MAP_PLACEMENT).as_deref() == Some(MAP_AT_LAUNCH)
}

/// What the raw query of a call to attn's tools carries of the launch under the name.
pub fn launch_says(query: &str, name: &str) -> Option<String> {
    let values = query_values(query).remove(name)?;
    values.into_iter().next()
}

/// Go's URL.Query, which passes over what it cannot read.
fn query_values(query: &str) -> BTreeMap<String, Vec<String>> {
    let mut values: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let pairs = query
        .split('&')
        .filter(|pair| !pair.is_empty() && !pair.contains(';'));
    for pair in pairs {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        if let (Some(name), Some(value)) = (unescape(name), unescape(value)) {
            values.entry(name).or_default().push(value);
        }
    }
    values
}

fn unescape(text: &str) -> Option<String> {
    let mut plain = Vec::with_capacity(text.len());
    let mut bytes = text.bytes();
    let hex = |digit: Option<u8>| char::from(digit?).to_digit(16);
    while let Some(byte) = bytes.next() {
        plain.push(match byte {
            b'+' => b' ',
            b'%' => (hex(bytes.next())? << 4 | hex(bytes.next())?) as u8,
            byte => byte,
        });
    }
    Some(String::from_utf8_lossy(&plain).into_owned())
}
