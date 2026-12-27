use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use rusqlite::types::Value;
use rusqlite::{
    Connection, OptionalExtension, Row, Transaction, TransactionBehavior, params, params_from_iter,
};
use serde::Serialize;

use super::live::LiveQueries;
use super::memo::Writes;
use super::query::Compiled;
use super::schema::{CREATED_AT, UPDATED_AT, quote_ident, validate_collection, validate_namespace};
use super::text::{create_text_index, put_text};
use super::{
    Conflict, DocError, Document, EXPECT_ABSENT, FIRST_REV, Field, Query, Result, Schema, failed,
    stored_time,
};
use crate::bus::{Event, Logf, log};
use crate::db::scan;
use crate::{Clock, Database, golang, pausepoint};

pub const QUERY_READING: &str = "document-query-reading";

pub const CHANGED: &str = "document.changed";
pub const COLLECTION_REMOVED: &str = "document.collection.removed";
pub const COLLECTION_REDECLARED: &str = "document.collection.redeclared";

const COLUMNS: &str = "id, body, rev, created_at, updated_at";
// Go's own number, unmeasured there too.
const SLOW_QUERY: Duration = Duration::from_millis(50);

/// A collection that is declared, with the table that holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub schema: Schema,
    pub table: String,
}

impl Collection {
    /// For a feature's own statement over its documents. The name can stand in SQL as it is.
    pub fn table(&self) -> &str {
        &self.table
    }
}

/// Runs in the transaction of a write, before it. A feature whose documents have rules of their own checks them here.
pub type WriteCheck = fn(&Transaction, &Collection, id: &str, body: &str) -> Result<()>;

pub struct Options {
    pub db: Arc<Database>,
    pub clock: Clock,
    pub logf: Logf,
    pub check: WriteCheck,
}

/// JSON documents in declared collections. Each write commits with its event in the log.
pub struct DocStore {
    pub(super) db: Arc<Database>,
    clock: Clock,
    pub(super) logf: Logf,
    writing: Writing,
    pub(super) live: Arc<LiveQueries>,
}

#[derive(Debug, Clone)]
pub enum Change {
    Put(String),
    Delete,
}

#[derive(Debug, Clone)]
pub struct Write {
    pub namespace: String,
    pub collection: String,
    pub id: String,
    pub change: Change,
    /// The revision that must be there: `EXPECT_ABSENT` for none, or None for any.
    pub expected: Option<i64>,
}

impl Write {
    fn address(&self) -> String {
        format!("{}/{}/{}", self.namespace, self.collection, self.id)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Written {
    pub rev: i64,
    /// The seq of the write's event, or 0 when nothing changed.
    pub seq: i64,
    pub changed: bool,
}

pub struct QueryRead {
    pub collection: Collection,
    pub documents: Vec<Document>,
    pub as_of_seq: i64,
}

pub struct DocumentRead {
    pub document: Option<Document>,
    pub as_of_seq: i64,
}

pub struct CountRead {
    pub count: i64,
    pub as_of_seq: i64,
}

#[derive(Serialize)]
struct Changed<'a> {
    namespace: &'a str,
    collection: &'a str,
    id: &'a str,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    deleted: bool,
}

#[derive(Serialize)]
struct Removed<'a> {
    namespace: &'a str,
    collection: &'a str,
    documents: i64,
}

#[derive(Serialize)]
struct Redeclared<'a> {
    namespace: &'a str,
    collection: &'a str,
}

/// Go writes a list it was given none of as null.
fn list_json<T: Serialize>(list: &[T]) -> String {
    if list.is_empty() {
        return "null".into();
    }
    golang::json(&list).unwrap_or_default()
}

fn parse_list<T: serde::de::DeserializeOwned>(json: &str) -> serde_json::Result<Vec<T>> {
    Ok(serde_json::from_str::<Option<Vec<T>>>(json)?.unwrap_or_default())
}

fn table_name(id: i64) -> String {
    format!("doc_{id}")
}

fn declared(row: &Row) -> rusqlite::Result<(i64, String, String, String, String)> {
    Ok((
        row.get(0)?,
        scan(row, 1)?,
        scan(row, 2)?,
        scan(row, 3)?,
        scan(row, 4)?,
    ))
}

fn collection(row: (i64, String, String, String, String)) -> Result<Collection> {
    let (id, namespace, collection, fields, text) = row;
    let decoding = |err| failed(format!("decoding fields for {namespace}/{collection}"))(err);
    let (fields, text) = (
        parse_list(&fields).map_err(decoding)?,
        parse_list(&text).map_err(decoding)?,
    );
    Ok(Collection {
        schema: Schema {
            namespace,
            collection,
            fields,
            text,
        },
        table: table_name(id),
    })
}

const DECLARED: &str =
    "SELECT id, namespace, collection, fields_json, text_json FROM document_collections";

/// The collection as this transaction sees it.
pub fn collection_in(conn: &Connection, namespace: &str, name: &str) -> Result<Option<Collection>> {
    let reading = || failed(format!("reading {namespace}/{name}"));
    let found = conn
        .prepare_cached(&format!(
            "{DECLARED} WHERE namespace = ? AND collection = ?"
        ))
        .map_err(reading())?
        .query_row([namespace, name], declared)
        .optional()
        .map_err(reading())?;
    found.map(collection).transpose()
}

fn require_collection(conn: &Connection, namespace: &str, name: &str) -> Result<Collection> {
    collection_in(conn, namespace, name)?.ok_or_else(|| DocError::Undeclared {
        namespace: namespace.into(),
        collection: name.into(),
    })
}

fn document(row: &Row) -> rusqlite::Result<Document> {
    let (created_at, updated_at): (String, String) = (scan(row, 3)?, scan(row, 4)?);
    Ok(Document {
        id: scan(row, 0)?,
        body: scan(row, 1)?,
        rev: row.get(2)?,
        created_at: stored_time(&created_at),
        updated_at: stored_time(&updated_at),
    })
}

/// The document as this transaction sees it.
pub fn document_in(conn: &Connection, from: &Collection, id: &str) -> Result<Option<Document>> {
    let table = &from.table;
    conn.prepare_cached(&format!("SELECT {COLUMNS} FROM {table} WHERE id = ?"))
        .and_then(|mut read| read.query_row([id], document).optional())
        .map_err(failed(format!("reading {}/{id}", from.schema.target())))
}

fn as_of_seq(conn: &Connection) -> Result<i64> {
    log::head(conn).map_err(failed("reading the log position of this answer"))
}

/// An event that a caller gives with its writes has their time.
fn append_event(tx: &Transaction, event: Event, now: SystemTime) -> Result<i64> {
    let event = Event {
        created_at: None,
        ..event
    };
    let seqs = log::append(tx, std::slice::from_ref(&event), now).map_err(failed(format!(
        "appending semantic event {} for {}",
        event.name, event.subject
    )))?;
    Ok(seqs[0])
}

fn field_index(tx: &Connection, table: &str, column: &str) -> rusqlite::Result<()> {
    tx.execute_batch(&format!(
        "CREATE INDEX {} ON {table} ({}, id)",
        quote_ident(&format!("{table}_{column}")),
        quote_ident(column)
    ))
}

/// Go's createCollectionTable: the table of a collection's documents.
pub fn create_collection_table(
    tx: &Connection,
    table: &str,
    fields: &[Field],
) -> rusqlite::Result<()> {
    let generated: String = fields
        .iter()
        .map(|field| format!(", {}", field.definition()))
        .collect();
    tx.execute_batch(&format!(
        "CREATE TABLE {table} (
    id         TEXT NOT NULL PRIMARY KEY,
    body       TEXT NOT NULL,
    rev        INTEGER NOT NULL DEFAULT {FIRST_REV},
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
{generated}) WITHOUT ROWID"
    ))?;
    field_index(tx, table, CREATED_AT)?;
    field_index(tx, table, UPDATED_AT)?;
    fields
        .iter()
        .try_for_each(|field| field_index(tx, table, &field.column()))
}

fn alter_table(
    tx: &Transaction,
    table: &str,
    before: &[Field],
    after: &[Field],
) -> rusqlite::Result<()> {
    for gone in before.iter().filter(|field| !after.contains(field)) {
        let column = gone.column();
        tx.execute_batch(&format!(
            "DROP INDEX IF EXISTS {}; ALTER TABLE {table} DROP COLUMN {}",
            quote_ident(&format!("{table}_{column}")),
            quote_ident(&column)
        ))?;
    }
    for new in after.iter().filter(|field| !before.contains(field)) {
        tx.execute_batch(&format!(
            "ALTER TABLE {table} ADD COLUMN {}",
            new.definition()
        ))?;
        field_index(tx, table, &new.column())?;
    }
    Ok(())
}

/// Writes documents inside a transaction that also writes other rows. The caller announces the events after the commit.
#[derive(Clone)]
pub struct Writing {
    pub(super) writes: Arc<Writes>,
    clock: Clock,
    check: WriteCheck,
}

impl Writing {
    /// For a transaction that changed documents by a statement of its own: every memo of the collection reads it again.
    /// Call it with the database's lock held.
    pub fn reset(&self, of: &Collection) {
        self.writes.reset(&of.table);
    }

    /// Runs on the writer's thread, so a reader that takes the lock finds the write counted only with its rows.
    pub fn commit(
        &self,
        tx: &Transaction,
        writes: &[Write],
        now: SystemTime,
    ) -> Result<Vec<Written>> {
        self.writes.check_open()?;
        let mut into: Vec<Collection> = Vec::new();
        let mut results = Vec::with_capacity(writes.len());
        for write in writes {
            let named = |c: &Collection| {
                c.schema.namespace == write.namespace && c.schema.collection == write.collection
            };
            let at = match into.iter().position(named) {
                Some(at) => at,
                None => {
                    into.push(require_collection(tx, &write.namespace, &write.collection)?);
                    into.len() - 1
                }
            };
            results.push(self.write(tx, &into[at], write, now)?);
        }
        Ok(results)
    }

    fn write(
        &self,
        tx: &Transaction,
        into: &Collection,
        write: &Write,
        now: SystemTime,
    ) -> Result<Written> {
        self.writes.count(&into.table, &write.id);
        let mut written = match &write.change {
            Change::Put(body) => Written {
                rev: self.put(tx, into, write, body, now)?,
                changed: true,
                seq: 0,
            },
            Change::Delete => Written {
                changed: delete(tx, into, write)?,
                ..Written::default()
            },
        };
        if written.changed {
            let address = format!("{}/{}", into.schema.target(), write.id);
            let changed = Changed {
                namespace: &write.namespace,
                collection: &write.collection,
                id: &write.id,
                deleted: matches!(write.change, Change::Delete),
            };
            let fact = Event::with_payload(CHANGED, &address, &changed);
            let seqs = log::append(tx, &[fact], now)
                .map_err(failed(format!("announcing the write to {address}")))?;
            written.seq = seqs[0];
        }
        Ok(written)
    }

    fn put(
        &self,
        tx: &Transaction,
        into: &Collection,
        write: &Write,
        body: &str,
        now: SystemTime,
    ) -> Result<i64> {
        let (table, id) = (&into.table, &write.id);
        (self.check)(tx, into, id, body)?;
        let writing = || failed(format!("writing {}/{id}", into.schema.target()));
        let at = golang::sortable(now);
        let row = |row: &Row| Ok((row.get::<_, i64>(0)?, scan::<String>(row, 1)?));
        let put = match write.expected {
            Some(expected) if expected != EXPECT_ABSENT => tx
                .prepare_cached(&format!("UPDATE {table} SET body = ?, rev = rev + 1, updated_at = ? WHERE id = ? AND rev = ? RETURNING rev, created_at"))
                .map_err(writing())?
                .query_row(params![body, at, id, expected], row),
            expected => {
                let on_conflict = match expected {
                    None => format!("DO UPDATE SET body = excluded.body, rev = {table}.rev + 1, updated_at = excluded.updated_at"),
                    Some(_) => "DO NOTHING".to_string(),
                };
                tx.prepare_cached(&format!("INSERT INTO {table} (id, body, rev, created_at, updated_at) VALUES (?, ?, ?, ?, ?) ON CONFLICT(id) {on_conflict} RETURNING rev, created_at"))
                    .map_err(writing())?
                    .query_row(params![id, body, FIRST_REV, at, at], row)
            }
        };
        let (rev, created_at) = match (put.optional().map_err(writing())?, write.expected) {
            (Some(put), _) => put,
            (None, expected) => return Err(conflict(tx, into, id, expected.unwrap_or_default())),
        };
        put_text(tx, into, id, body, &created_at, rev)?;
        Ok(rev)
    }
}

fn delete(tx: &Transaction, from: &Collection, write: &Write) -> Result<bool> {
    let (table, id) = (&from.table, &write.id);
    let deleting = || failed(format!("deleting {}/{id}", from.schema.target()));
    if write.expected == Some(EXPECT_ABSENT) {
        let refused = failed(format!("deleting {}/{id}", from.schema.target()));
        return Err(refused(
            "rev 0 means the document must not exist, which a delete cannot expect; pass the revision you read, or none to delete unconditionally",
        ));
    }
    let deleted = tx
        .prepare_cached(&format!(
            "DELETE FROM {table} WHERE id = ?1 AND (?2 IS NULL OR rev = ?2)"
        ))
        .map_err(deleting())?
        .execute(params![id, write.expected])
        .map_err(deleting())?;
    match write.expected {
        Some(expected) if deleted == 0 => return Err(conflict(tx, from, id, expected)),
        _ => {}
    }
    if deleted > 0 && !from.schema.text.is_empty() {
        tx.execute(&format!("DELETE FROM {table}_text WHERE id = ?"), [id])?;
    }
    Ok(deleted > 0)
}

fn conflict(tx: &Transaction, on: &Collection, id: &str, expected: i64) -> DocError {
    let read = tx
        .query_row(
            &format!("SELECT rev FROM {} WHERE id = ?", on.table),
            [id],
            |row| row.get(0),
        )
        .optional();
    match read {
        Ok(actual) => DocError::Conflict(Conflict {
            namespace: on.schema.namespace.clone(),
            collection: on.schema.collection.clone(),
            id: id.into(),
            expected,
            actual,
        }),
        Err(err) => DocError::Other(format!(
            "store: {}/{id} was refused, and re-reading it to say why also failed: {err}",
            on.schema.target()
        )),
    }
}

impl DocStore {
    pub fn new(options: Options) -> DocStore {
        DocStore {
            db: options.db,
            clock: options.clock.clone(),
            logf: options.logf,
            writing: Writing {
                writes: Arc::default(),
                clock: options.clock,
                check: options.check,
            },
            live: Arc::default(),
        }
    }

    pub fn writing(&self) -> Writing {
        self.writing.clone()
    }

    /// Refuses every write of a document until it is lifted. A declaration is refused by the commit hook of the home's
    /// database, as in Go, so one that changes nothing still passes.
    pub fn fence(&self, fenced: bool) {
        self.writing.writes.fence(fenced);
    }

    /// Declares a collection, or changes its declaration and keeps its documents. True when it changed one.
    pub async fn define(&self, schema: Schema) -> Result<bool> {
        let writing = self.writing.clone();
        let now = self.clock.wall();
        let target = schema.target();
        self.redeclare(
            format!("defining {target}"),
            format!("committing declaration of {target}"),
            move |tx| define(tx, &writing.writes, &schema, now),
        )
        .await
    }

    async fn redeclare<T: Send + 'static>(
        &self,
        beginning: String,
        committing: String,
        job: impl FnOnce(&Transaction) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        self.db
            .with_writer(move |conn| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(failed(beginning))?;
                let done = job(&tx)?;
                tx.commit().map_err(failed(committing))?;
                Ok(done)
            })
            .await
    }

    /// Removes a collection with its documents, and answers how many there were.
    pub async fn undefine(&self, namespace: &str, collection: &str) -> Result<i64> {
        validate_namespace(namespace)?;
        validate_collection(collection)?;
        let (namespace, collection) = (namespace.to_string(), collection.to_string());
        let writing = self.writing.clone();
        let target = format!("{namespace}/{collection}");
        self.redeclare(
            format!("deleting {target}"),
            format!("committing deletion of {target}"),
            move |tx| {
                let removing = require_collection(tx, &namespace, &collection)?;
                writing.writes.reset(&removing.table);
                let documents = count_in(tx, &removing)?;
                if !removing.schema.text.is_empty() {
                    tx.execute_batch(&format!("DROP TABLE {}_text", removing.table))?;
                }
                tx.execute_batch(&format!("DROP TABLE {}", removing.table))
                    .map_err(failed(format!("dropping storage for {target}")))?;
                tx.execute(
                    "DELETE FROM document_collections WHERE namespace = ? AND collection = ?",
                    [&namespace, &collection],
                )
                .map_err(failed(format!("deleting declaration for {target}")))?;
                let removed = Removed {
                    namespace: &namespace,
                    collection: &collection,
                    documents,
                };
                let fact = Event::with_payload(COLLECTION_REMOVED, &target, &removed);
                log::append(tx, &[fact], writing.clock.wall())
                    .map_err(failed(format!("recording deletion of {target}")))?;
                Ok(documents)
            },
        )
        .await
    }

    pub async fn collections(&self) -> Result<Vec<Collection>> {
        self.db
            .snapshot(|tx| {
                let mut rows =
                    tx.prepare_cached(&format!("{DECLARED} ORDER BY namespace, collection"))?;
                rows.query_map([], declared)?
                    .map(|row| collection(row?))
                    .collect()
            })
            .await
    }

    pub async fn collection(&self, namespace: &str, collection: &str) -> Result<Collection> {
        validate_namespace(namespace)?;
        validate_collection(collection)?;
        let (namespace, collection) = (namespace.to_string(), collection.to_string());
        self.db
            .snapshot(move |tx| require_collection(tx, &namespace, &collection))
            .await
    }

    pub async fn commit(&self, write: Write) -> Result<Written> {
        let now = self.clock.wall();
        let (written, _) = self
            .commit_one_with(write, Vec::new(), now, |_| Ok(false))
            .await?;
        Ok(written)
    }

    /// Commits all of the writes or none. `Writing` does the same beside other rows.
    pub async fn commit_all(&self, writes: Vec<Write>, now: SystemTime) -> Result<Vec<Written>> {
        let (written, _) = self
            .commit_all_with(writes, Vec::new(), now, |_| Ok(false))
            .await?;
        Ok(written)
    }

    /// `commit_all` together with events of the caller's, whose seqs it answers with, and with the rows that `beside`
    /// writes. `beside` runs after the documents are written, and says whether it changed something. When neither did,
    /// nothing is committed and there are no events. Without a write, `beside` does not run.
    pub async fn commit_all_with(
        &self,
        writes: Vec<Write>,
        events: Vec<Event>,
        now: SystemTime,
        beside: impl FnOnce(&Transaction) -> Result<bool> + Send + 'static,
    ) -> Result<(Vec<Written>, Vec<i64>)> {
        let committing = format!("committing {} document writes", writes.len());
        self.commit_together(writes, events, now, committing, beside)
            .await
    }

    /// `commit_all_with` for one write.
    pub async fn commit_one_with(
        &self,
        write: Write,
        events: Vec<Event>,
        now: SystemTime,
        beside: impl FnOnce(&Transaction) -> Result<bool> + Send + 'static,
    ) -> Result<(Written, Vec<i64>)> {
        let committing = format!("committing the write to {}", write.address());
        let (written, seqs) = self
            .commit_together(vec![write], events, now, committing, beside)
            .await?;
        Ok((written.into_iter().next().unwrap_or_default(), seqs))
    }

    async fn commit_together(
        &self,
        writes: Vec<Write>,
        events: Vec<Event>,
        now: SystemTime,
        committing: String,
        beside: impl FnOnce(&Transaction) -> Result<bool> + Send + 'static,
    ) -> Result<(Vec<Written>, Vec<i64>)> {
        let Some(first) = writes.first().map(Write::address) else {
            return Ok(Default::default());
        };
        let writing = self.writing.clone();
        self.db
            .with_writer(move |conn| {
                let tx = conn
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(failed(format!("writing {first}")))?;
                let written = writing.commit(&tx, &writes, now)?;
                let wrote_beside = beside(&tx)?;
                if !wrote_beside && !written.iter().any(|written| written.changed) {
                    return Ok((written, Vec::new()));
                }
                let seqs = events
                    .into_iter()
                    .map(|event| append_event(&tx, event, now));
                let seqs = seqs.collect::<Result<_>>()?;
                tx.commit().map_err(failed(committing))?;
                Ok((written, seqs))
            })
            .await
    }

    pub async fn read(&self, namespace: &str, collection: &str, id: &str) -> Result<DocumentRead> {
        validate_namespace(namespace)?;
        validate_collection(collection)?;
        let (namespace, collection) = (namespace.to_string(), collection.to_string());
        let id = id.to_string();
        self.db
            .snapshot(move |tx| {
                let from = require_collection(tx, &namespace, &collection)?;
                Ok(DocumentRead {
                    document: document_in(tx, &from, &id)?,
                    as_of_seq: as_of_seq(tx)?,
                })
            })
            .await
    }

    pub async fn get(&self, from: &Collection, id: &str) -> Result<Option<Document>> {
        let (from, id) = (from.clone(), id.to_string());
        self.db
            .snapshot(move |tx| document_in(tx, &from, &id))
            .await
    }

    pub async fn all(&self, from: &Collection) -> Result<Vec<Document>> {
        let from = from.clone();
        self.db
            .snapshot(move |tx| {
                let mut rows = tx
                    .prepare_cached(&format!("SELECT {COLUMNS} FROM {}", from.table))
                    .map_err(failed(format!("reading {}", from.schema.target())))?;
                rows.query_map([], document)?
                    .collect::<rusqlite::Result<_>>()
                    .map_err(failed(format!(
                        "scanning a {} document",
                        from.schema.target()
                    )))
            })
            .await
    }

    pub async fn by_id(
        &self,
        from: &Collection,
        ids: Vec<String>,
    ) -> Result<HashMap<String, Document>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let from = from.clone();
        self.db
            .snapshot(move |tx| {
                let mut rows = tx
                    .prepare(&format!(
                        "SELECT {COLUMNS} FROM {} WHERE id IN ({})",
                        from.table,
                        log::placeholders(ids.len())
                    ))
                    .map_err(failed(format!("reading {} by id", from.schema.target())))?;
                let found = rows.query_map(params_from_iter(ids), document)?;
                found
                    .map(|document| document.map(|document| (document.id.clone(), document)))
                    .collect::<rusqlite::Result<_>>()
                    .map_err(failed(format!(
                        "scanning a {} document",
                        from.schema.target()
                    )))
            })
            .await
    }

    pub async fn count(&self, of: &Collection) -> Result<i64> {
        let of = of.clone();
        self.db.snapshot(move |tx| count_in(tx, &of)).await
    }

    pub async fn query(&self, query: Query) -> Result<QueryRead> {
        let (read, took) = self.timed_query(query).await?;
        self.log_slow(&read.collection, took).await;
        Ok(read)
    }

    pub(super) async fn timed_query(&self, query: Query) -> Result<(QueryRead, Duration)> {
        query.validate_target()?;
        #[expect(
            clippy::disallowed_methods,
            reason = "it times a read of the database, for the log"
        )]
        let started = Instant::now();
        let read = self
            .db
            .snapshot(move |tx| {
                let (from, compiled) = compile_in(tx, &query)?;
                let documents = select(tx, &from, compiled)?;
                let as_of_seq = as_of_seq(tx)?;
                pausepoint::at_blocking(QUERY_READING);
                Ok::<_, DocError>(QueryRead {
                    collection: from,
                    documents,
                    as_of_seq,
                })
            })
            .await?;
        Ok((read, started.elapsed()))
    }

    /// Counts what the query would find without its limit.
    pub async fn count_query(&self, query: Query) -> Result<CountRead> {
        query.validate_target()?;
        #[expect(
            clippy::disallowed_methods,
            reason = "it times a read of the database, for the log"
        )]
        let started = Instant::now();
        let (from, read) = self
            .db
            .snapshot(move |tx| {
                let (from, compiled) = compile_in(tx, &query)?;
                let count = tx
                    .prepare(&format!(
                        "SELECT COUNT(*) FROM {}{}",
                        from.table,
                        condition(&compiled)
                    ))
                    .and_then(|mut count| {
                        count.query_row(params_from_iter(compiled.args), |row| row.get(0))
                    })
                    .map_err(failed(format!("counting {}", query.target())))?;
                let as_of_seq = as_of_seq(tx)?;
                Ok::<_, DocError>((from, CountRead { count, as_of_seq }))
            })
            .await?;
        self.log_slow(&from, started.elapsed()).await;
        Ok(read)
    }

    async fn log_slow(&self, of: &Collection, took: Duration) {
        if took >= SLOW_QUERY {
            (self.logf)(format!(
                "docstore: {} query took {} over {} documents (slow past {})",
                of.schema.target(),
                rounded(took),
                self.count(of).await.unwrap_or(-1),
                golang::duration_string(SLOW_QUERY)
            ));
        }
    }
}

pub(super) fn rounded(took: Duration) -> String {
    golang::duration_string(golang::round(took, Duration::from_millis(1)))
}

fn count_in(conn: &Connection, of: &Collection) -> Result<i64> {
    conn.query_row(&format!("SELECT COUNT(*) FROM {}", of.table), [], |row| {
        row.get(0)
    })
    .map_err(failed(format!("counting {}", of.schema.target())))
}

fn compile_in(conn: &Connection, query: &Query) -> Result<(Collection, Compiled)> {
    let from = require_collection(conn, &query.namespace, &query.collection)?;
    let anchor = match &query.after[..] {
        "" => None,
        after => document_in(conn, &from, after)?,
    };
    let compiled = query.compile(&from, anchor.as_ref())?;
    Ok((from, compiled))
}

fn condition(compiled: &Compiled) -> String {
    if compiled.conditions.is_empty() {
        return String::new();
    }
    format!(" WHERE {}", compiled.conditions)
}

fn select(conn: &Connection, from: &Collection, compiled: Compiled) -> Result<Vec<Document>> {
    let mut rows = conn
        .prepare_cached(&format!(
            "SELECT {COLUMNS} FROM {}{} ORDER BY {} LIMIT ?",
            from.table,
            condition(&compiled),
            compiled.order
        ))
        .map_err(failed("querying documents"))?;
    let args = compiled
        .args
        .into_iter()
        .chain([Value::from(compiled.limit)]);
    let found = rows
        .query_map(params_from_iter(args), document)
        .map_err(failed("querying documents"))?;
    found
        .collect::<rusqlite::Result<_>>()
        .map_err(failed("scanning document"))
}

fn define(tx: &Transaction, writes: &Writes, schema: &Schema, now: SystemTime) -> Result<bool> {
    let target = schema.target();
    let (namespace, name) = (&schema.namespace, &schema.collection);
    let at = golang::sortable(now);
    let (fields, text) = (list_json(&schema.fields), list_json(&schema.text));
    let Some(existing) = collection_in(tx, namespace, name)? else {
        tx.execute("INSERT INTO document_collections (namespace, collection, fields_json, text_json, updated_at) VALUES (?, ?, ?, ?, ?)", params![namespace, name, fields, text, at])
            .map_err(failed(format!("defining {target}")))?;
        let created = Collection {
            schema: schema.clone(),
            table: table_name(tx.last_insert_rowid()),
        };
        writes.reset(&created.table);
        create_collection_table(tx, &created.table, &schema.fields)
            .map_err(failed(format!("creating storage for {target}")))?;
        if !schema.text.is_empty() {
            create_text_index(tx, &created)?;
        }
        return Ok(false);
    };
    writes.reset(&existing.table);
    let (table, before) = (&existing.table, &existing.schema);
    let redeclaring = || failed(format!("redeclaring {target}"));
    let fields_differ = before.fields != schema.fields;
    if fields_differ {
        alter_table(tx, table, &before.fields, &schema.fields).map_err(redeclaring())?;
        tx.execute("UPDATE document_collections SET fields_json = ?, updated_at = ? WHERE namespace = ? AND collection = ?", params![fields, at, namespace, name])
            .map_err(redeclaring())?;
    }
    let text_differs = before.text != schema.text;
    if text_differs || fields_differ && !schema.text.is_empty() {
        if !before.text.is_empty() {
            tx.execute_batch(&format!("DROP TABLE {table}_text"))?;
        }
        if !schema.text.is_empty() {
            let redeclared = Collection {
                schema: schema.clone(),
                table: table.clone(),
            };
            create_text_index(tx, &redeclared)?;
        }
        tx.execute("UPDATE document_collections SET text_json = ?, updated_at = ? WHERE namespace = ? AND collection = ?", params![text, at, namespace, name])?;
    }
    if !fields_differ && !text_differs {
        return Ok(false);
    }
    let payload = Redeclared {
        namespace,
        collection: name,
    };
    let fact = Event::with_payload(COLLECTION_REDECLARED, &target, &payload);
    log::append(tx, &[fact], now)
        .map_err(failed(format!("recording redeclaration of {target}")))?;
    Ok(true)
}
