use attn_foundation::who::Party;
use attn_rt::docstore::{
    self, Change, Collection, DocError, DocStore, Document, Filter, Query, Schema, Sort, TextMatch,
    Write, Written,
};
use attn_store::{Result, SeedWatch, Store};
use rusqlite::Transaction;
use serde_json::{Value, json};

use super::{Given, told};

/// Stands for Go's checkSeedProfileWrite until garden_profiles.go is converted. The calls give it seeds that Go takes, and
/// one without a profile.
pub fn check(
    _: &Transaction,
    of: &Collection,
    id: &str,
    body: &str,
) -> std::result::Result<(), DocError> {
    let seeds = of.schema.namespace == "core/garden" && of.schema.collection == "seeds";
    if seeds && !body.contains("\"profile_id\"") {
        return Err(DocError::Other(format!(
            "seed {id} needs profile_id: every seed belongs to one profile"
        )));
    }
    Ok(())
}

fn text<'a>(given: &'a Value, name: &str) -> &'a str {
    given[name].as_str().unwrap_or_default()
}

fn target(given: &mut Given<'_>) -> (String, String) {
    let schema: Value = given.take();
    let part = |name| text(&schema, name).to_string();
    (part("namespace"), part("collection"))
}

fn write(given: &Value) -> Write {
    Write {
        namespace: text(&given["schema"], "namespace").into(),
        collection: text(&given["schema"], "collection").into(),
        id: text(given, "id").into(),
        change: match given["delete"].as_bool() {
            Some(true) => Change::Delete,
            _ => Change::Put(text(given, "body").into()),
        },
        expected: given["expected"].as_i64(),
    }
}

fn writes(given: &mut Given<'_>) -> Vec<Write> {
    let commits: Vec<Value> = given.take();
    commits
        .iter()
        .map(|commit| write(&commit["write"]))
        .collect()
}

fn party(given: &str) -> Option<Party> {
    (!given.is_empty()).then(|| Party::parse(given).unwrap())
}

/// Go skips a watch without a watcher. Here there is none to give.
fn watch(given: &Value) -> Option<SeedWatch> {
    Some(SeedWatch {
        watcher: party(text(given, "watcher"))?,
        seed_id: text(given, "seed_id").into(),
    })
}

fn written(w: &Written) -> Value {
    json!({"rev": w.rev, "seq": w.seq, "changed": w.changed})
}

fn all_written(all: &[Written]) -> Value {
    all.iter().map(written).collect()
}

fn document(d: Document) -> Value {
    json!({
        "id": d.id, "body": d.body, "rev": d.rev,
        "created_at": super::time(Some(d.created_at)), "updated_at": super::time(Some(d.updated_at)),
    })
}

fn declared(of: Collection) -> Value {
    json!({"namespace": of.schema.namespace, "collection": of.schema.collection, "fields": of.schema.fields})
}

fn query(given: &Value) -> Query {
    let filters: Vec<Value> = serde_json::from_value(given["filters"].clone()).unwrap_or_default();
    Query {
        namespace: text(given, "namespace").into(),
        collection: text(given, "collection").into(),
        filters: filters
            .iter()
            .map(|filter| Filter {
                field: text(filter, "field").into(),
                op: text(filter, "op").into(),
                value: filter["value"].clone(),
            })
            .collect(),
        sort: given["sort"].is_object().then(|| Sort {
            field: text(&given["sort"], "field").into(),
            desc: given["sort"]["desc"].as_bool().unwrap_or_default(),
        }),
        limit: given["limit"].as_i64().unwrap_or_default(),
        after: text(given, "after").into(),
    }
}

/// A read of nothing has Go's empty schema.
fn read_of(of: Option<Collection>) -> Value {
    of.map_or(
        json!({"namespace": "", "collection": "", "fields": []}),
        declared,
    )
}

fn matched(found: TextMatch) -> Value {
    json!({
        "id": found.id, "key": found.key, "created_at": super::time(Some(found.created_at)),
        "score": found.score, "carries": found.carries,
    })
}

fn known<T>(found: docstore::Result<T>) -> docstore::Result<Option<T>> {
    match found {
        Err(DocError::Undeclared { .. }) => Ok(None),
        found => found.map(Some),
    }
}

async fn define(docs: &DocStore, given: &mut Given<'_>) -> Result<Value> {
    let schema: Value = given.take();
    let fields: Vec<Value> = serde_json::from_value(schema["fields"].clone()).unwrap_or_default();
    let fields: Vec<(&str, &str)> = fields
        .iter()
        .map(|field| (text(field, "name"), text(field, "type")))
        .collect();
    let searched: Vec<String> = serde_json::from_value(schema["text"].clone()).unwrap_or_default();
    let searched: Vec<&str> = searched.iter().map(String::as_str).collect();
    let (_now, _fact) = (given.time(), given.event());
    let schema = Schema::declare(
        text(&schema, "namespace"),
        text(&schema, "collection"),
        &fields,
        &searched,
    )?;
    told(docs.define(schema).await?)
}

pub async fn answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    let docs = store.documents();
    let now = |given: &mut Given<'_>| given.time().expect("a time");
    let answer = async {
        Ok(match op {
            "DefineDocumentCollection" => define(&docs, given).await?,
            "DocumentCollection" => {
                let found = known(docs.collection(&given.text(), &given.text()).await)?;
                let is_known = found.is_some();
                json!([found.map(declared), is_known])
            }
            "ListDocumentCollections" => docs
                .collections()
                .await?
                .into_iter()
                .map(declared)
                .collect(),
            "ReadDocument" => {
                let read = docs.read(&given.text(), &given.text(), &given.text()).await;
                let read = known(read)?;
                let is_known = read.is_some();
                let (document_read, seq) = read.map_or((None, 0), |r| (r.document, r.as_of_seq));
                let found = document_read.is_some();
                let read = json!({"document": document_read.map(document), "found": found, "as_of_seq": seq});
                json!([read, is_known])
            }
            "ReadAllDocuments" | "CountDocuments" | "ReadInlineSeedBodies" | "GetDocument" => {
                let (namespace, collection) = target(given);
                let of = docs.collection(&namespace, &collection).await?;
                match op {
                    "ReadAllDocuments" => docs.all(&of).await?.into_iter().map(document).collect(),
                    "CountDocuments" => json!(docs.count(&of).await?),
                    "GetDocument" => {
                        let found = docs.get(&of, &given.text()).await?;
                        let is_there = found.is_some();
                        json!([found.map(document), is_there])
                    }
                    _ => {
                        let inline = store.read_inline_seed_bodies(&of).await?;
                        let inline = inline.into_iter();
                        inline
                            .map(|seed| json!({"id": seed.id, "body": seed.body}))
                            .collect()
                    }
                }
            }
            "ReadQuery" => {
                let read = known(docs.query(query(&given.take())).await)?;
                let is_known = read.is_some();
                let (of, found, seq) = read.map_or((None, Vec::new(), 0), |read| {
                    (Some(read.collection), read.documents, read.as_of_seq)
                });
                let found: Value = found.into_iter().map(document).collect();
                json!([{"schema": read_of(of), "documents": found, "as_of_seq": seq}, is_known])
            }
            "CountQuery" => {
                let query = query(&given.take());
                let of = known(docs.collection(&query.namespace, &query.collection).await)?;
                let read = known(docs.count_query(query).await)?;
                let is_known = read.is_some();
                let (count, seq) = read.map_or((0, 0), |read| (read.count, read.as_of_seq));
                json!([{"schema": read_of(of), "count": count, "as_of_seq": seq}, is_known])
            }
            "ReadDocumentsByID" => {
                let (namespace, collection) = target(given);
                let of = docs.collection(&namespace, &collection).await?;
                let found = docs.by_id(&of, given.take()).await?.into_iter();
                found.map(|(id, found)| (id, document(found))).collect()
            }
            "MatchText" => {
                let (namespace, collection) = target(given);
                let (words, key) = (given.take(), given.text());
                let key = Some(key).filter(|key| !key.is_empty());
                let found = docs.match_text(&namespace, &collection, words, key).await?;
                found.into_iter().map(matched).collect()
            }
            "TextSpans" => {
                let (namespace, collection) = target(given);
                let (ids, words) = (given.take(), given.take());
                let quotes = docs.text_spans(&namespace, &collection, ids, words).await?;
                let quotes = quotes.into_iter();
                quotes
                    .map(|(id, q)| (id, json!({"text": q.text, "spans": q.spans})))
                    .collect()
            }
            "DeleteDocumentCollection" => {
                let (namespace, collection) = (given.text(), given.text());
                given.event();
                let removed = known(docs.undefine(&namespace, &collection).await)?;
                json!(removed.unwrap_or_default())
            }
            "CommitDocumentWrite" => {
                let (write, _fact, now) = (write(&given.take()), given.event(), now(given));
                let (one, _) = docs
                    .commit_one_with(write, Vec::new(), now, |_| Ok(false))
                    .await?;
                written(&one)
            }
            "CommitDocumentWriteWithEvents" => {
                let (write, _fact) = (write(&given.take()), given.event());
                let (events, now) = (given.events(), now(given));
                let (one, seqs) = docs
                    .commit_one_with(write, events, now, |_| Ok(false))
                    .await?;
                json!([written(&one), seqs])
            }
            "CommitDocumentWritesWithEvents" => {
                let (writes, events, now) = (writes(given), given.events(), now(given));
                let (all, seqs) = docs
                    .commit_all_with(writes, events, now, |_| Ok(false))
                    .await?;
                json!([all_written(&all), seqs])
            }
            "CommitGardenDispatchWrites" => {
                let (writes, watch) = (writes(given), watch(&given.take()));
                let all = store
                    .commit_garden_dispatch_writes(writes, watch, now(given))
                    .await?;
                all_written(&all)
            }
            "CommitGardenDispatchWritesWithEvents" => {
                let (writes, seed, tender) = (writes(given), given.text(), party(&given.text()));
                let watches: Vec<Value> = given.take();
                let watches = watches.iter().filter_map(watch).collect();
                let (events, now) = (given.events(), now(given));
                let (all, seqs) = store
                    .commit_garden_dispatch_writes_with_events(
                        writes, &seed, tender, watches, events, now,
                    )
                    .await?;
                json!([all_written(&all), seqs])
            }
            op => panic!("no call of documents is named {op}"),
        })
    };
    match op {
        "DefineDocumentCollection"
        | "DocumentCollection"
        | "ListDocumentCollections"
        | "ReadDocument"
        | "ReadAllDocuments"
        | "CountDocuments"
        | "ReadInlineSeedBodies"
        | "GetDocument"
        | "ReadQuery"
        | "CountQuery"
        | "ReadDocumentsByID"
        | "MatchText"
        | "TextSpans"
        | "DeleteDocumentCollection"
        | "CommitDocumentWrite"
        | "CommitDocumentWriteWithEvents"
        | "CommitDocumentWritesWithEvents"
        | "CommitGardenDispatchWrites"
        | "CommitGardenDispatchWritesWithEvents" => Some(answer.await),
        _ => None,
    }
}
