use std::collections::BTreeMap;

use attn_rt::golang;
use serde::Serialize;
use serde_json::value::RawValue;

use super::redact::Field::Safe;
use super::redact::{Fields, redact};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Launch {
    User,
    Delegation,
    Automation,
    Crew,
    Chief,
}

/// What attn knows about a record's session and repository, beside what the record itself carries.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Derived {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<SessionTraits>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<RepoTraits>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SessionTraits {
    pub harness: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model_requested: String,
    pub launch: Launch,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RepoTraits {
    pub agents_md: bool,
    pub claude_md: bool,
    pub worktree: bool,
    pub remote: bool,
}

pub const DERIVED_FIELDS: &Fields = &[
    ("session.harness", Safe),
    ("session.model", Safe),
    ("session.model_requested", Safe),
    ("session.launch", Safe),
    ("session.state", Safe),
];

/// The payload redacted, with the derived traits beside its own fields. A payload that is not an object ships alone.
pub fn props(payload: &str, fields: &Fields, secret: &[u8], derived: &Derived) -> Option<String> {
    let props = redact(payload, fields, secret);
    if derived.session.is_none() && derived.repo.is_none() {
        return props;
    }
    with_traits(props.as_deref(), derived).or(props)
}

fn with_traits(props: Option<&str>, derived: &Derived) -> Option<String> {
    let traits = redact(&golang::json(derived).ok()?, DERIVED_FIELDS, &[])?;
    let object = |json| serde_json::from_str::<Option<BTreeMap<String, &RawValue>>>(json).ok();
    let mut merged = object(props.unwrap_or("null"))?.unwrap_or_default();
    merged.extend(object(&traits)??);
    serde_json::to_string(&merged).ok()
}
