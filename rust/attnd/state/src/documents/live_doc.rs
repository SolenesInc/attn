use std::collections::HashMap;
use std::pin::Pin;
use std::sync::Arc;

use attn_documents::livedoc::{
    Author, Collab, Document, Edit, Op, Splice, Suggestion, Thread, ThreadMessage,
};
use attn_rt::clock::FuncTimer;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use tokio_util::sync::{CancellationToken, DropGuard};

use crate::daemon::Daemon;
use crate::documents::doc_backing::DocBacking;
use crate::documents::refine::Refining;

pub type Borrowed<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub type Job = Box<dyn for<'a> FnOnce(&'a mut Actor) -> Borrowed<'a, ()> + Send>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Splices,
    Revert,
    Review,
    Author,
    Suggest,
    Dismiss,
    ThreadOpen,
    ThreadReply,
    ThreadResolve,
    ThreadsPublish,
    Collab,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default)]
    pub rev: i64,
    pub kind: EntryKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<Op>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<Edit>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub edit_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<Suggestion>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suggestion_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<Thread>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thread_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub thread_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub message_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<ThreadMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collab: Option<Collab>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Reconcile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Author>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub awaiting: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub absorbed: String,
    /// Turns the text of the row into the text whose hash is `absorbed`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outside: Vec<Splice>,
}

/// An open document, whose work runs one piece after the other on a task of its own.
#[derive(Clone)]
pub struct LiveDoc {
    pub id: Arc<str>,
    pub inbox: mpsc::Sender<Job>,
    pub closed: CancellationToken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadError {
    Missing(String),
    Other(String),
}

impl LoadError {
    pub fn as_str(&self) -> &str {
        match self {
            LoadError::Missing(text) | LoadError::Other(text) => text,
        }
    }

    pub fn is_missing(&self) -> bool {
        matches!(self, LoadError::Missing(_))
    }
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<String> for LoadError {
    fn from(text: String) -> LoadError {
        LoadError::Other(text)
    }
}

impl From<LoadError> for String {
    fn from(err: LoadError) -> String {
        match err {
            LoadError::Missing(text) | LoadError::Other(text) => text,
        }
    }
}

pub struct Actor {
    pub d: Arc<Daemon>,
    pub doc: LiveDoc,
    pub jobs: Option<mpsc::Receiver<Job>>,
    pub _closes: DropGuard,
    pub backing: DocBacking,
    pub load_error: Option<LoadError>,
    pub document: Document,
    pub rev: i64,
    pub written_rev: i64,
    pub text_rev: i64,
    pub file_rev: i64,
    /// What the file held when attn last wrote it or took in an outside write.
    pub file_text: String,
    /// The operations that turn `file_text` into the text of the document.
    pub unwritten: Vec<Op>,
    /// The text that the stored row holds.
    pub row_text: String,
    pub history: Vec<Entry>,
    pub floors: HashMap<String, i64>,
    pub publishing: std::collections::HashSet<String>,
    pub reconciling: Reconcile,
    pub write_out_timer: Option<FuncTimer>,
    pub refining: HashMap<String, Refining>,
    pub refine_runs: u64,
    pub ended: bool,
}
