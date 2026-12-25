mod live;
mod memo;
mod query;
mod rows;
mod schema;
mod text;
mod words;

pub use live::{Delivery, LiveQuery};
pub use memo::DocumentsMemo;
pub use query::{Filter, Query, Sort};
pub use rows::{
    CHANGED, COLLECTION_REDECLARED, COLLECTION_REMOVED, Change, Collection, CountRead, DocStore,
    DocumentRead, Options, QUERY_READING, QueryRead, Write, WriteCheck, Writing, Written,
    collection_in, create_collection_table, document_in,
};
pub use schema::{
    CREATED_AT, Field, FieldType, Schema, column as field_column, validate_body,
    validate_document_id,
};
pub use text::{TextMatch, TextQuote};
pub use words::{index_text, original_spans, words};

use std::time::SystemTime;

/// The revision of a new document, and the one a write expects of a document that must not exist yet.
pub use attn_protocol::go_values::{
    DOC_EXPECT_ABSENT as EXPECT_ABSENT, DOC_FIRST_REV as FIRST_REV,
};

use crate::db::DbError;
use crate::golang;

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub id: String,
    pub body: String,
    pub rev: i64,
    pub created_at: SystemTime,
    pub updated_at: SystemTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub namespace: String,
    pub collection: String,
    pub id: String,
    pub expected: i64,
    /// The revision that is there, or None when no document is.
    pub actual: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocError {
    Conflict(Conflict),
    Undeclared {
        namespace: String,
        collection: String,
    },
    InvalidQuery(String),
    /// The home is moving, and its database takes no writes until the move ends.
    Fenced,
    Other(String),
}

impl std::fmt::Display for DocError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DocError::Conflict(conflict) => conflict.fmt(f),
            DocError::Undeclared {
                namespace,
                collection,
            } => write!(
                f,
                "docstore: {namespace}/{collection} is not declared; declare it with `attn doc define` before reading or writing it"
            ),
            DocError::InvalidQuery(text) | DocError::Other(text) => f.write_str(text),
            DocError::Fenced => {
                f.write_str("the home is moving; this database takes no writes until the move ends")
            }
        }
    }
}

impl std::fmt::Display for Conflict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Conflict {
            namespace,
            collection,
            id,
            expected,
            actual,
        } = self;
        write!(f, "docstore: {namespace}/{collection}/{id} ")?;
        match actual {
            _ if *expected == EXPECT_ABSENT => write!(
                f,
                "already exists at rev {}, and this write expected it not to exist yet",
                actual.unwrap_or_default()
            ),
            None => write!(
                f,
                "expected rev {expected} but no document is there; it was removed since you read it"
            ),
            Some(actual) => write!(
                f,
                "expected rev {expected} but is at rev {actual}; re-read it and apply your change to that version"
            ),
        }
    }
}

impl std::error::Error for DocError {}

impl From<DbError> for DocError {
    fn from(err: DbError) -> DocError {
        DocError::Other(err.to_string())
    }
}

impl From<rusqlite::Error> for DocError {
    fn from(err: rusqlite::Error) -> DocError {
        DbError::from(err).into()
    }
}

pub type Result<T> = std::result::Result<T, DocError>;

fn failed<E: std::fmt::Display>(doing: impl std::fmt::Display) -> impl FnOnce(E) -> DocError {
    move |err| DocError::Other(format!("store: {doing}: {err}"))
}

fn stored_time(text: &str) -> SystemTime {
    golang::parse_rfc3339(text).unwrap_or_else(golang::zero_time)
}
