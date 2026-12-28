use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use attn_documents::attndoc;
use attn_documents::attndoc::{Doc, FallbackReason};
use attn_documents::livedoc::{Author, Collab, Edit, ThreadMessage, Time};
use attn_rt::gojson;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::daemon::websocket::WsClient;
use crate::documents::doc_backing::DocBacking;

/// The attn documents that are open, by the profile and the key of each.
#[derive(Default)]
pub struct BlockDocs(pub Mutex<Registry>);

#[derive(Default)]
pub struct Registry {
    pub by_key: HashMap<(String, String), String>,
    pub by_id: HashMap<String, Open>,
}

pub struct Open {
    pub doc: Arc<BlockDoc>,
    pub holds: usize,
    pub members: HashMap<String, Arc<WsClient>>,
}

pub struct BlockDoc {
    pub id: String,
    pub profile_id: String,
    pub backing: Mutex<DocBacking>,
    /// Held while its file and its sidecar are read and written, so that its revisions follow one another.
    pub state: tokio::sync::Mutex<BlockState>,
}

pub struct BlockState {
    pub loaded: bool,
    pub file_hash: String,
    pub rev: i64,
    pub doc: Doc,
    pub stamp: String,
    pub fallback: Option<FallbackReason>,
    pub repaired_ids: usize,
    pub sidecar: Sidecar,
}

pub fn empty_doc() -> Doc {
    Doc {
        v: attndoc::SCHEMA_VERSION,
        page: None,
        blocks: Vec::new(),
        extra: Default::default(),
    }
}

impl Default for BlockState {
    fn default() -> BlockState {
        BlockState {
            loaded: false,
            file_hash: String::new(),
            rev: 0,
            doc: empty_doc(),
            stamp: String::new(),
            fallback: None,
            repaired_ids: 0,
            sidecar: Sidecar::default(),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sidecar {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub edits: BTreeMap<String, Edit>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub spans: Vec<AttributionSpan>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<BlockThread>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    suggestions: Vec<BlockSuggestion>,
    #[serde(skip_serializing_if = "Option::is_none")]
    collab: Option<Collab>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub writing: Option<OpBeingWritten>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct OpBeingWritten {
    pub op_id: String,
    pub client_id: String,
    pub ops: String,
    pub file_hash: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AttributionSpan {
    pub block_id: String,
    pub start: i64,
    pub end: i64,
    pub edit_id: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockThread {
    pub id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub block_id: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub start: i64,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub end: i64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub quoted_text: String,
    pub kind: String,
    #[serde(skip_serializing_if = "gojson::is_default")]
    pub resolved: bool,
    pub messages: Vec<ThreadMessage>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BlockSuggestion {
    pub id: String,
    pub block_id: String,
    pub start: i64,
    pub end: i64,
    old_text: String,
    new_text: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    pub author: Author,
    pub created_at: Time,
}
