use std::collections::HashMap;

/// Stands for the profile of a client that shows a whole machine.
pub const WHOLE_MACHINE: &str = "\0machine";

pub const RELAYED: &str = "\0relayed:";

pub fn once<K: std::hash::Hash + Eq + std::fmt::Debug, V>(
    map: &mut HashMap<K, V>,
    key: K,
    value: V,
) {
    let twice = format!("{key:?} is registered twice");
    assert!(map.insert(key, value).is_none(), "{twice}");
}
