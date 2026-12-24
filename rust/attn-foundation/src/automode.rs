use std::collections::{BTreeMap, HashSet};

use serde::ser::{Serialize, Serializer};

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Rule {
    pub pattern: Vec<PatternToken>,
    pub decision: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub justification: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PatternToken {
    pub alternatives: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct Environment {
    pub slots: BTreeMap<String, Vec<String>>,
    pub notes: Vec<String>,
}

pub const DECISION_ALLOW: &str = "allow";
pub const DECISION_FORBIDDEN: &str = "forbidden";
pub const POLICY_ON_REQUEST: &str = "on-request";
pub const SANDBOX_WORKSPACE_WRITE: &str = "workspace-write";
pub const KIND_RULE: &str = "rule";
pub const KIND_HOST: &str = "host";
pub const STATE_PENDING: &str = "pending";
pub const STATE_PROMOTED: &str = "promoted";
pub const STATE_DISCARDED: &str = "discarded";

const SHIPPED: [&[&str]; 4] = [
    &["attn", "automode", "env"],
    &["attn", "automode", "rule", "remove"],
    &["attn", "automode", "host", "remove"],
    &["attn", "automode", "policy"],
];

pub fn tokens<'a>(literals: impl IntoIterator<Item = &'a str>) -> Vec<PatternToken> {
    let literals = literals.into_iter();
    literals
        .map(|literal| PatternToken {
            alternatives: vec![literal.to_string()],
        })
        .collect()
}

impl Serialize for PatternToken {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        match &self.alternatives[..] {
            [only] => only.serialize(to),
            several => several.serialize(to),
        }
    }
}

/// None when the pattern has a wildcard that no rule can say.
pub fn convert_glob(glob: &str, decision: &str, justification: &str) -> Option<Rule> {
    let mut fields: Vec<&str> = glob.split_whitespace().collect();
    if fields.last() == Some(&"*") {
        fields.pop();
    }
    if fields.is_empty() || fields.iter().any(|field| field.contains(['*', '?'])) {
        return None;
    }
    let forbidden = decision == DECISION_FORBIDDEN;
    Some(Rule {
        pattern: tokens(fields),
        decision: decision.to_string(),
        justification: if forbidden { justification } else { "" }.to_string(),
    })
}

pub fn strip_shipped_rules(resolved: Vec<Rule>) -> Vec<Rule> {
    let shipped: HashSet<String> = SHIPPED
        .iter()
        .map(|literals| pattern_key(&tokens(literals.iter().copied())))
        .collect();
    let resolved = resolved.into_iter();
    resolved
        .filter(|rule| !shipped.contains(&pattern_key(&rule.pattern)))
        .collect()
}

fn pattern_key(pattern: &[PatternToken]) -> String {
    let parts = pattern.iter().map(|token| token.alternatives.join("\0"));
    parts.collect::<Vec<_>>().join("\x01")
}
