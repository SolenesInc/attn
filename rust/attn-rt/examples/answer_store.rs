//! Answers the store requests of `internal/enginecompare` from a database file, one line of JSON for each.
#![allow(clippy::disallowed_methods)]

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write as _};
use std::path::Path;
use std::sync::Arc;
use std::time::SystemTime;

use attn_rt::bus::log::{Consumer, Event, EventLog};
use attn_rt::docstore::{
    Change, Collection, DocError, DocStore, Document, Filter, Options, Query, Schema, Sort, Write,
};
use attn_rt::{Database, clock, files, golang};
use serde::Deserialize;
use serde_json::{Value, json};

const READERS: usize = 2;

#[derive(Deserialize, Default)]
#[serde(default)]
struct Asked {
    op: String,
    namespace: String,
    collection: String,
    fields: Vec<AskedField>,
    text: Vec<String>,
    id: String,
    ids: Vec<String>,
    words: Vec<String>,
    key: String,
    query: AskedQuery,
    writes: Vec<AskedWrite>,
    now: String,
    cursor: i64,
    through: i64,
    limit: i64,
    name: String,
    subjects: Vec<String>,
    cutoffs: Vec<String>,
    names: Vec<String>,
    enabled: bool,
}

#[derive(Deserialize)]
struct AskedField {
    name: String,
    r#type: String,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct AskedQuery {
    filters: Vec<AskedFilter>,
    sort: Option<AskedSort>,
    limit: i64,
    after: String,
}

#[derive(Deserialize)]
struct AskedFilter {
    field: String,
    op: String,
    value: Value,
}

#[derive(Deserialize)]
struct AskedSort {
    field: String,
    desc: bool,
}

#[derive(Deserialize)]
struct AskedWrite {
    id: String,
    body: Option<String>,
    expected: Option<i64>,
}

fn at(text: &str) -> SystemTime {
    golang::parse_rfc3339(text).unwrap_or_else(|| panic!("{text:?} is not a time"))
}

fn time(at: Option<SystemTime>) -> Value {
    at.map_or(Value::Null, |at| golang::sortable(at).into())
}

fn document(d: Document) -> Value {
    json!({
        "id": d.id, "body": d.body, "rev": d.rev,
        "created_at": golang::sortable(d.created_at), "updated_at": golang::sortable(d.updated_at),
    })
}

fn event(e: Event) -> Value {
    json!([
        e.seq,
        e.name,
        e.subject,
        e.payload,
        e.source,
        time(e.created_at)
    ])
}

fn consumer(c: Consumer) -> Value {
    json!([c.name, c.cursor, c.filter, c.enabled, time(c.updated_at)])
}

fn failed(err: DocError) -> Value {
    let kind = match err {
        DocError::Conflict(_) => "conflict",
        DocError::Undeclared { .. } => "undeclared",
        DocError::InvalidQuery(_) => "invalid",
        DocError::Fenced | DocError::Other(_) => "other",
    };
    json!({"kind": kind, "error": err.to_string()})
}

struct Store {
    documents: DocStore,
    log: EventLog,
}

impl Store {
    async fn documents(&self, asked: Asked) -> Result<Value, DocError> {
        let (namespace, name) = (&asked.namespace[..], &asked.collection[..]);
        let from = async || -> Result<Collection, DocError> {
            self.documents.collection(namespace, name).await
        };
        let query = || Query {
            namespace: namespace.into(),
            collection: name.into(),
            filters: asked.query.filters.iter().map(filter).collect(),
            sort: asked.query.sort.as_ref().map(|by| Sort {
                field: by.field.clone(),
                desc: by.desc,
            }),
            limit: asked.query.limit,
            after: asked.query.after.clone(),
        };
        Ok(match &asked.op[..] {
            "define" => {
                let fields: Vec<(&str, &str)> = asked
                    .fields
                    .iter()
                    .map(|field| (&field.name[..], &field.r#type[..]))
                    .collect();
                let text: Vec<&str> = asked.text.iter().map(|field| &field[..]).collect();
                let schema = Schema::declare(namespace, name, &fields, &text)?;
                json!(self.documents.define(schema).await?)
            }
            "undefine" => json!(self.documents.undefine(namespace, name).await?),
            "collections" => {
                let listed = self.documents.collections().await?.into_iter();
                let listed = listed.map(|collection| {
                    let schema = collection.schema;
                    json!([
                        schema.namespace,
                        schema.collection,
                        schema.fields,
                        schema.text
                    ])
                });
                listed.collect()
            }
            "commit" => {
                let writes = asked.writes.iter().map(|write| Write {
                    namespace: namespace.into(),
                    collection: name.into(),
                    id: write.id.clone(),
                    change: write.body.clone().map_or(Change::Delete, Change::Put),
                    expected: write.expected,
                });
                let written = self
                    .documents
                    .commit_all(writes.collect(), at(&asked.now))
                    .await?;
                let written = written.into_iter();
                written.map(|w| json!([w.rev, w.seq, w.changed])).collect()
            }
            "all" => {
                let mut all = self.documents.all(&from().await?).await?;
                all.sort_by(|a, b| a.id.cmp(&b.id));
                all.into_iter().map(document).collect()
            }
            "count" => json!(self.documents.count(&from().await?).await?),
            "by_id" => {
                let found = self.documents.by_id(&from().await?, asked.ids).await?;
                let found = found.into_iter();
                found.map(|(id, found)| (id, document(found))).collect()
            }
            "read" => {
                let read = self.documents.read(namespace, name, &asked.id).await?;
                json!([read.document.map(document), read.as_of_seq])
            }
            "query" => {
                let read = self.documents.query(query()).await?;
                let found = read.documents.into_iter().map(document);
                json!([found.collect::<Vec<_>>(), read.as_of_seq])
            }
            "count_query" => {
                let read = self.documents.count_query(query()).await?;
                json!([read.count, read.as_of_seq])
            }
            "match" => {
                let key = Some(asked.key).filter(|key| !key.is_empty());
                let mut found = self
                    .documents
                    .match_text(namespace, name, asked.words, key)
                    .await?;
                found.sort_by(|a, b| a.id.cmp(&b.id));
                let found = found.into_iter();
                found
                    .map(|m| json!([m.id, m.key, time(Some(m.created_at)), m.score, m.carries]))
                    .collect()
            }
            "spans" => {
                let quotes = self
                    .documents
                    .text_spans(namespace, name, asked.ids, asked.words)
                    .await?;
                let quotes = quotes.into_iter();
                quotes
                    .map(|(id, q)| (id, json!([q.text, q.spans])))
                    .collect()
            }
            op => panic!("no request is called {op:?}"),
        })
    }

    async fn log(&self, asked: Asked) -> attn_rt::bus::log::Result<Value> {
        let events = |events: Vec<Event>| events.into_iter().map(event).collect();
        let (cursor, through, limit) = (asked.cursor, asked.through, asked.limit);
        Ok(match &asked.op[..] {
            "since" => events(self.log.since(cursor, limit).await?),
            "named_between" => events(
                self.log
                    .named_between(cursor, through, &asked.name, limit)
                    .await?,
            ),
            "about" => events(
                self.log
                    .about(&asked.name, asked.subjects, cursor, through)
                    .await?,
            ),
            "newest_at" => time(self.log.newest_at().await?),
            "time_at" => time(self.log.event_time_at(cursor).await?),
            "bounds" => json!(self.log.bounds().await?),
            "pending_bytes" => json!(self.log.pending_bytes(cursor).await?),
            "producers" => {
                let cutoffs = asked.cutoffs.iter().map(|cutoff| at(cutoff)).collect();
                let rows = self.log.producers(cutoffs).await?.into_iter();
                rows.map(|p| json!([p.name, p.events, p.bytes, p.subjects, p.recent]))
                    .collect()
            }
            "consumers" => {
                let listed = self.log.consumers().await?.into_iter();
                listed.map(consumer).collect()
            }
            "consumer" => json!(self.log.consumer(&asked.name).await?.map(consumer)),
            "set_cursor" => {
                let now = at(&asked.now);
                json!(self.log.set_cursor(&asked.name, cursor, now).await?)
            }
            "set_enabled" => {
                let now = at(&asked.now);
                json!(
                    self.log
                        .set_consumer_enabled(&asked.name, asked.enabled, now)
                        .await?
                )
            }
            "trim" => json!(self.log.trim(at(&asked.now)).await?),
            "compact" => {
                let names = asked.names.into_iter();
                let names: Vec<&'static str> = names.map(|name| &*name.leak()).collect();
                json!(self.log.compact(names.leak(), cursor).await?)
            }
            op => panic!("no request is called {op:?}"),
        })
    }

    async fn answer(&self, asked: Asked) -> Value {
        if asked.namespace.is_empty() && asked.op != "collections" {
            return self
                .log(asked)
                .await
                .unwrap_or_else(|err| json!({"kind": "other", "error": err.to_string()}));
        }
        self.documents(asked).await.unwrap_or_else(failed)
    }
}

fn filter(asked: &AskedFilter) -> Filter {
    Filter {
        field: asked.field.clone(),
        op: asked.op.clone(),
        value: asked.value.clone(),
    }
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let mut arg = || {
        args.next()
            .expect("answer_store <database> <requests> <answers>")
    };
    let (database, requests, answers) = (arg(), arg(), arg());
    let db = files::here(|fs| Database::open(fs, Path::new(&database), READERS, |_| Ok(false)));
    let db = Arc::new(db.expect("the database opens"));
    let store = Store {
        documents: DocStore::new(Options {
            db: db.clone(),
            clock: clock::process(),
            logf: Arc::new(|_| {}),
            check: |_, _, _, _| Ok(()),
        }),
        log: EventLog::new(db, Box::new(|_| Ok(()))),
    };
    let asked = BufReader::new(File::open(&requests).expect("the requests are there"));
    let mut out = BufWriter::new(File::create_new(&answers).expect("the answers are new"));
    for line in asked.split(b'\n') {
        let line = line.expect("a request is read");
        let asked = serde_json::from_str(&golang::tolerant_json(&line));
        let answer = store.answer(asked.expect("a request is JSON")).await;
        writeln!(out, "{answer}").expect("an answer is written");
    }
    out.flush().expect("the answers are written");
}
