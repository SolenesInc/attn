mod bed;
mod body;
mod brief_title;
mod check;
mod edges;
mod entries;
pub mod events;
mod holdings;
mod legacy_dispatch;
mod lifecycle;
mod linked_document;
mod outline;
mod plot;
mod search;
mod wait;
mod window;

use std::collections::BTreeMap;
use std::sync::Arc;

use attn_foundation::protocol::RefusedError;
use attn_foundation::shortid;
use attn_foundation::who::{Actor, Party};
use attn_protocol::go_values::{
    ID_ALPHABET, ID_BODY_LEN, MAX_BODY_BYTES, MAX_SLUG_CHARS, MAX_SLUG_WORDS, MAX_TITLE_CHARS,
    REFUSAL_INVALID_INPUT, REFUSAL_LIMIT,
};
use attn_protocol::{SavedPath, SessionID};
use attn_rt::docstore::Schema;
use attn_rt::gojson::{self, from_json, is_default, to_json};
use attn_rt::golang::{self, quote, text::to_lower};

pub use bed::*;
pub use body::*;
pub use brief_title::title_from_brief;
pub use check::*;
pub use edges::*;
pub use entries::{link_entry_bodies, move_entry_body};
pub use holdings::{held, plots_of};
pub use legacy_dispatch::{Dispatch, decode_dispatch};
pub use lifecycle::*;
pub use linked_document::*;
pub use outline::{OutlinePart, outline, section};
pub use plot::*;
pub use search::*;
pub use wait::*;
pub use window::{live_window, window};

pub const NAMESPACE: &str = "core/garden";
pub const COLLECTION_SEEDS: &str = "seeds";
pub const COLLECTION_SEED_BODIES: &str = "seed_bodies";
pub const COLLECTION_NOTES: &str = "notes";
pub const COLLECTION_DISPATCHES: &str = "dispatches";
pub const COLLECTION_REVIEW_RUNS: &str = "review-runs";

pub const HARVEST_WHEN_PULL_REQUEST_FIELD: &str = "harvest_when_pull_request";

type Refusable<T> = Result<T, RefusedError>;

fn refuse<T>(reason: &'static str, text: impl Into<String>) -> Refusable<T> {
    Err(RefusedError::new(reason, text))
}

fn within(place: &str, err: RefusedError) -> RefusedError {
    RefusedError::new(err.refusal(), format!("{place}: {}", err.mentioned()))
}

fn chars(text: &str) -> i64 {
    text.chars().count() as i64
}

fn schema(collection: &str, fields: &[(&str, &str)], text: &[&str]) -> Schema {
    Schema::declare(NAMESPACE, collection, fields, text).expect("the garden's schemas are valid")
}

from_json! {
    #[derive(Clone, PartialEq, Eq, serde::Serialize)]
    pub struct Edge {
        pub kind: String,
        pub to: String,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Var {
        pub name: String,
        #[serde(skip_serializing_if = "is_default")]
        pub description: String,
        #[serde(skip_serializing_if = "is_default")]
        pub required: bool,
        #[serde(skip_serializing_if = "is_default")]
        pub default: String,
        #[serde(skip_serializing_if = "is_default")]
        pub pattern: String,
        #[serde(skip_serializing_if = "is_default", rename = "enum")]
        pub choices: Vec<String>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Seed {
        pub id: String,
        pub profile_id: String,
        pub title: String,
        pub status: String,
        pub step_slug: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub planter: Option<Actor> as "golang::none_if_empty",
        #[serde(skip_serializing_if = "Option::is_none")]
        pub tender: Option<Party> as "golang::none_if_empty",
        #[serde(skip_serializing_if = "is_default")]
        pub last_execution_id: SessionID,
        #[serde(skip_serializing_if = "is_default")]
        pub automation_id: i64,
        #[serde(skip_serializing_if = "is_default")]
        pub bed_id: String,
        #[serde(skip_serializing_if = "is_default")]
        pub pulse: String,
        #[serde(skip_serializing_if = "is_default")]
        pub pulse_at: String,
        #[serde(skip_serializing_if = "is_default")]
        pub state_changed_at: String,
        pub edges: Vec<Edge>,
        pub template: bool,
        pub gate: bool,
        pub vars: Vec<Var>,
        #[serde(skip_serializing_if = "is_default")]
        pub reason: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub harvest_when: Option<HarvestCondition>,
        /// Written from `harvest_when`, so that a query finds the seeds that wait on a pull request.
        pub harvest_when_pull_request: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub authorization: Option<Authorization>,
        #[serde(skip_serializing_if = "is_default")]
        pub checks: Vec<Check>,
        #[serde(skip_serializing_if = "is_default")]
        pub check_results: BTreeMap<String, CheckResult>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Authorization {
        pub text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub set_by: Option<Actor> as "golang::none_if_empty",
        pub set_at: String,
        #[serde(skip_serializing_if = "is_default")]
        pub typed_update: String,
        #[serde(skip_serializing_if = "is_default")]
        pub tender_last_received: String,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct HarvestCondition {
        #[serde(skip_serializing_if = "is_default")]
        pub reason: String,
        pub pull_request: String,
        pub url: String,
        pub set_at: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub set_by: Option<Actor> as "golang::none_if_empty",
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct Execution {
        pub session_id: SessionID,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub machine: Option<String>,
        pub crown: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub dispatcher: Option<Actor> as "golang::none_if_empty",
        #[serde(skip_serializing_if = "is_default")]
        pub cwd: SavedPath,
        #[serde(skip_serializing_if = "is_default")]
        pub agent: String,
        #[serde(skip_serializing_if = "is_default")]
        pub repository_root: SavedPath,
        #[serde(skip_serializing_if = "is_default")]
        pub repository_subdir: String,
        #[serde(skip_serializing_if = "is_default")]
        pub branch: String,
        #[serde(skip_serializing_if = "is_default")]
        pub captured_at: String,
        #[serde(skip_serializing_if = "is_default")]
        pub superseded_by: SessionID,
        #[serde(skip_serializing_if = "is_default")]
        pub operation_id: String,
        #[serde(skip_serializing_if = "is_default")]
        pub from_chief: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub prior_claim: Option<PriorClaim>,
    }

    #[derive(Clone, PartialEq, serde::Serialize)]
    pub struct PriorClaim {
        #[serde(skip_serializing_if = "Option::is_none")]
        pub tender: Option<Party> as "golang::none_if_empty",
        pub status: String,
        #[serde(skip_serializing_if = "is_default")]
        pub last_execution_id: SessionID,
        #[serde(skip_serializing_if = "is_default")]
        pub state_changed_at: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub authorization: Option<Authorization>,
    }
}
to_json!(
    Edge,
    Var,
    Seed,
    Authorization,
    HarvestCondition,
    Execution,
    PriorClaim
);

impl Seed {
    pub fn encode(&self) -> serde_json::Result<String> {
        let condition = self.harvest_when.as_ref();
        let pull_request = condition.map_or("", |condition| &condition.pull_request);
        if self.harvest_when_pull_request == pull_request {
            return golang::json(self);
        }
        golang::json(&Seed {
            harvest_when_pull_request: pull_request.into(),
            ..self.clone()
        })
    }

    pub fn decode(body: &[u8]) -> Result<Seed, String> {
        gojson::parse(body).map_err(|err| format!("this seed's stored body is not readable: {err}"))
    }

    pub fn authorization_words(&self) -> &str {
        self.authorization.as_ref().map_or("", |given| &given.text)
    }
}

pub fn validate_harvest_condition(condition: &HarvestCondition) -> Refusable<()> {
    if condition.pull_request.trim().is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            "a harvest condition needs the pull request it waits on, as host:owner/repo#number",
        );
    }
    if condition.url.trim().is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            "a harvest condition needs the pull request url, so the seed can point at what it waits on",
        );
    }
    Ok(())
}

pub fn seeds_schema() -> Schema {
    schema(
        COLLECTION_SEEDS,
        &[
            ("profile_id", "string"),
            ("status", "string"),
            ("step_slug", "string"),
            ("tender", "string"),
            (HARVEST_WHEN_PULL_REQUEST_FIELD, "string"),
            ("template", "bool"),
            ("gate", "bool"),
        ],
        &["title"],
    )
}

pub fn notes_schema() -> Schema {
    schema(
        COLLECTION_NOTES,
        &[("seed", "string"), ("kind", "string"), ("author", "string")],
        &["body"],
    )
}

pub fn dispatches_schema() -> Schema {
    schema(COLLECTION_DISPATCHES, &[("crown", "string")], &[])
}

impl PriorClaim {
    pub fn of(seed: &Seed) -> PriorClaim {
        PriorClaim {
            tender: seed.tender.clone(),
            status: seed.status.clone(),
            last_execution_id: seed.last_execution_id.clone(),
            state_changed_at: seed.state_changed_at.clone(),
            authorization: seed.authorization.clone(),
        }
    }

    pub fn restore(self, seed: Seed) -> Seed {
        Seed {
            tender: self.tender,
            status: self.status,
            last_execution_id: self.last_execution_id,
            state_changed_at: self.state_changed_at,
            ..seed
        }
    }
}

impl Execution {
    pub fn encode(&self) -> serde_json::Result<String> {
        golang::json(self)
    }

    pub fn decode(body: &[u8]) -> Result<Execution, String> {
        gojson::parse(body)
            .map_err(|err| format!("this dispatch's stored body is not readable: {err}"))
    }
}

const ID_PREFIX: &str = "s-";
const NOTE_ID_PREFIX: &str = "n-";

pub fn new_id() -> String {
    shortid::new(ID_PREFIX)
}

pub fn validate_id(id: &str) -> Refusable<()> {
    let body = id.strip_prefix(ID_PREFIX);
    let Some(body) = body.filter(|body| body.len() == ID_BODY_LEN as usize) else {
        return refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "{} is not a seed id: a seed id is {} followed by {ID_BODY_LEN} characters, like s-7k3f9m",
                quote(id),
                quote(ID_PREFIX)
            ),
        );
    };
    match body.chars().find(|c| !ID_ALPHABET.contains(*c)) {
        None => Ok(()),
        Some(wrong) => refuse(
            REFUSAL_INVALID_INPUT,
            format!(
                "{} is not a seed id: {} is not one of {ID_ALPHABET} (i, l, o and u are left out so an id never misreads)",
                quote(id),
                quote(&wrong.to_string())
            ),
        ),
    }
}

pub fn validate_plant(title: &str, body: &str) -> Refusable<()> {
    let title = title.trim();
    if title.is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            "a seed needs a title: `{attn seed plant \"what this is\"}`",
        );
    }
    let length = chars(title);
    if length > MAX_TITLE_CHARS {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "that title is {length} characters and the limit is {MAX_TITLE_CHARS}; a title names the work in a line — the detail goes in the body (`-m`, or `-m -` to read stdin)"
            ),
        );
    }
    validate_body(body)
}

pub fn validate_body(body: &str) -> Refusable<()> {
    if body.len() as i64 > MAX_BODY_BYTES {
        return refuse(
            REFUSAL_LIMIT,
            format!(
                "max_body_bytes={MAX_BODY_BYTES}, asked for {}; a seed's body is a plan, not an archive",
                body.len()
            ),
        );
    }
    Ok(())
}

const SLUG_STOP_WORDS: [&str; 19] = [
    "a", "an", "the", "of", "in", "on", "at", "to", "for", "with", "by", "from", "and", "or", "as",
    "is", "into", "its", "it",
];

pub fn step_slug(title: &str) -> String {
    let title = to_lower(title.trim());
    let words: Vec<&str> = title
        .split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit())
        .filter(|word| !word.is_empty())
        .collect();
    let telling = words.iter().filter(|word| !SLUG_STOP_WORDS.contains(word));
    let mut kept: Vec<&str> = telling.copied().collect();
    if kept.is_empty() {
        kept = words;
    }
    kept.truncate(MAX_SLUG_WORDS as usize);
    match cut_slug(kept.join("-"), MAX_SLUG_CHARS) {
        slug if slug.is_empty() => "seed".into(),
        slug => slug,
    }
}

fn cut_slug(slug: String, limit: i64) -> String {
    match slug.char_indices().nth(limit as usize) {
        Some((end, _)) => slug[..end].trim_matches('-').into(),
        None => slug,
    }
}

/// A list of seeds shares each seed with the snapshot it came from.
pub type Seeds = Vec<Arc<Seed>>;
