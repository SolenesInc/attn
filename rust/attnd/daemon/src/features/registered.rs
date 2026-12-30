use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// What other builds of a machine wrote for a command: calls, and the answers to them.
#[derive(Deserialize)]
pub struct Written {
    pub call: Vec<Value>,
    pub answer: Vec<Value>,
}

#[derive(Serialize)]
pub struct Registered {
    pub machine_commands: Vec<&'static str>,
    /// Each call and its answer, as this build writes them again.
    pub reread: BTreeMap<String, Vec<Result<(Value, Value), String>>>,
    /// Whether each step has a feature that runs it.
    pub steps: BTreeMap<String, bool>,
    /// Whether each setting that is checked has a feature that checks it.
    pub checked_settings: BTreeMap<String, bool>,
    pub catalog_problems: Option<String>,
    pub legacy_catalog_commands: Vec<&'static str>,
}
