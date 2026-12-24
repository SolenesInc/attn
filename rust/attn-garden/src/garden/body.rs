use attn_markdown::attndoc::{
    Doc, ParseOutcome, export_markdown, import_markdown, marshal_canonical, parse_strict,
    parse_tolerant,
};
use attn_protocol::go_values::REFUSAL_INVALID_INPUT;
use attn_rt::docstore::Schema;
use attn_rt::gojson::{self, Raw, from_json};
use attn_rt::golang;
use serde::Serialize;
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};

use super::{COLLECTION_SEED_BODIES, Refusable, refuse, schema, validate_body};

pub const COLLECTION_BODY_VERSIONS: &str = "body-versions";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BodyVersion {
    pub seed: String,
    pub version: i64,
    pub body: String,
    /// The version's attndoc as JSON, when it was written as one.
    pub doc: Option<String>,
}

from_json! {
    struct StoredVersion {
        seed: String,
        version: i64,
        body: String,
        | doc,
    }

    struct StoredBody {
        body: String,
        | doc,
    }
}

#[derive(Serialize)]
struct WrittenVersion<'a> {
    seed: &'a str,
    version: i64,
    body: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    doc: Option<&'a RawValue>,
}

#[derive(Serialize)]
struct WrittenBody<'a> {
    body: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    doc: Option<&'a RawValue>,
}

fn doc_of(raw: &Raw) -> Option<&str> {
    Some(raw.text()).filter(|doc| !matches!(*doc, "" | "null"))
}

fn written(doc: Option<&str>) -> serde_json::Result<Option<Box<RawValue>>> {
    let compact = doc.map(golang::compact_json);
    compact.map(RawValue::from_string).transpose()
}

impl BodyVersion {
    pub fn id(&self) -> String {
        format!("{}-v{}", self.seed, self.version)
    }

    pub fn encode(&self) -> serde_json::Result<String> {
        golang::json(&WrittenVersion {
            seed: &self.seed,
            version: self.version,
            body: &self.body,
            doc: written(self.doc.as_deref())?.as_deref(),
        })
    }

    pub fn decode(body: &[u8]) -> serde_json::Result<BodyVersion> {
        let stored: StoredVersion = gojson::parse(body)?;
        let doc = doc_of(&stored.doc).map(|raw| canonical(raw).unwrap_or_else(|| raw.into()));
        Ok(BodyVersion {
            seed: stored.seed,
            version: stored.version,
            body: stored.body,
            doc,
        })
    }
}

fn canonical(raw: &str) -> Option<String> {
    match parse_tolerant(raw) {
        ParseOutcome::Parsed { doc, .. } => marshal_canonical(&doc).ok(),
        ParseOutcome::RawFallback { .. } => None,
    }
}

pub fn same_seed_body(body: &SeedBody, version: &BodyVersion) -> bool {
    match (&body.doc, &version.doc) {
        (Some(doc), Some(version)) => doc.json == *version,
        (None, None) => body.text == version.body,
        _ => false,
    }
}

pub fn body_versions_schema() -> Schema {
    schema(
        COLLECTION_BODY_VERSIONS,
        &[("seed", "string"), ("version", "number")],
        &[],
    )
}

pub fn seed_bodies_schema() -> Schema {
    schema(COLLECTION_SEED_BODIES, &[], &["body"])
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SeedBody {
    pub text: String,
    pub doc: Option<BodyDoc>,
}

/// A body written as an attndoc, with the canonical JSON that it is stored and stamped by.
#[derive(Debug, Clone, PartialEq)]
pub struct BodyDoc {
    pub doc: Doc,
    pub json: String,
}

impl SeedBody {
    pub fn resolve_doc(&self) -> Doc {
        match &self.doc {
            Some(body) => body.doc.clone(),
            None => import_markdown(&self.text),
        }
    }

    pub fn sha256(&self) -> String {
        body_sha256(self.doc.as_ref().map_or(&self.text, |body| &body.json))
    }

    pub fn stamp(&self, id: &str) -> String {
        stamped(id, &self.sha256(), &self.text)
    }
}

pub fn encode_seed_body(body: &str) -> serde_json::Result<String> {
    golang::json(&WrittenBody { body, doc: None })
}

pub fn encode_seed_body_doc(doc: &Doc) -> Result<(String, SeedBody), String> {
    let json = marshal_canonical(doc)?;
    encode_seed_body_canonical(parse_strict(&json)?, json)
}

pub fn encode_seed_body_canonical(doc: Doc, json: String) -> Result<(String, SeedBody), String> {
    let text = export_markdown(&doc);
    let raw = written(Some(&json)).map_err(|err| err.to_string())?;
    let encoded = golang::json(&WrittenBody {
        body: &text,
        doc: raw.as_deref(),
    });
    let encoded = encoded.map_err(|err| err.to_string())?;
    let doc = Some(BodyDoc { doc, json });
    Ok((encoded, SeedBody { text, doc }))
}

pub fn decode_seed_body(data: &[u8]) -> serde_json::Result<String> {
    gojson::parse(data).map(|stored: StoredBody| stored.body)
}

/// The body with its attndoc as it is stored, which can be one that this attn cannot read.
pub fn decode_seed_body_raw(data: &[u8]) -> serde_json::Result<(String, Option<String>)> {
    let stored: StoredBody = gojson::parse(data)?;
    let doc = doc_of(&stored.doc).map(String::from);
    Ok((stored.body, doc))
}

pub fn decode_seed_body_doc(data: &[u8]) -> Result<SeedBody, String> {
    let (text, doc) = decode_seed_body_raw(data).map_err(|err| err.to_string())?;
    let doc = match doc.as_deref().map(parse_tolerant) {
        Some(ParseOutcome::Parsed { doc, .. }) => Some(BodyDoc {
            json: marshal_canonical(&doc)?,
            doc,
        }),
        _ => None,
    };
    Ok(SeedBody { text, doc })
}

pub fn body_sha256(body: &str) -> String {
    let digest = Sha256::digest(body);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn stamp(id: &str, body: &str) -> String {
    stamped(id, &body_sha256(body), body)
}

fn stamped(id: &str, sha256: &str, body: &str) -> String {
    format!("<!-- attn-seed {id} body-sha256 {sha256} -->\n{body}")
}

pub fn validate_body_edit(body: &str) -> Refusable<()> {
    if body.trim().is_empty() {
        return refuse(
            REFUSAL_INVALID_INPUT,
            "a body edit needs nonempty text; empty or whitespace-only bodies are refused",
        );
    }
    validate_body(body)
}

pub fn validate_body_edit_doc(doc: &Doc) -> Refusable<()> {
    match marshal_canonical(doc).and_then(|json| parse_strict(&json)) {
        Ok(doc) => validate_body_edit(&export_markdown(&doc)),
        Err(err) => refuse(REFUSAL_INVALID_INPUT, err),
    }
}
