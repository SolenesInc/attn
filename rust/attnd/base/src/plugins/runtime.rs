use std::collections::BTreeMap;

pub fn variables(env: &[String]) -> BTreeMap<String, String> {
    let named = env.iter().filter_map(|entry| entry.split_once('='));
    let named = named.map(|(name, value)| (name.to_string(), value.to_string()));
    named.collect()
}
