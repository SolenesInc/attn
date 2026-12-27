use std::collections::HashMap;
use std::sync::Arc;

use attn_protocol::go_values::{
    ERROR_CODE_COLLECTION_REDECLARED, ERROR_CODE_COLLECTION_UNDEFINED, ERROR_CODE_CONFLICT,
    ERROR_CODE_INVALID_QUERY, ERROR_CODE_UNDECLARED_COLLECTION,
};
use attn_protocol::{
    DocCollectionsMessage, DocCollectionsResult, DocCountMessage, DocCountResult, DocDefineMessage,
    DocDefineResult, DocDeleteMessage, DocDeleteResult, DocGetMessage, DocGetResult, DocPutMessage,
    DocPutResult, DocQueryMessage, DocQueryResult, DocSubscribeMessage, DocSubscribeResult,
    DocUndefineMessage, DocUndefineResult, DocumentCollectionSchema, DocumentConflict,
    DocumentFieldSpec, DocumentQuery, StoredDocument,
};
use attn_rt::docstore::{
    Change, Delivery, DocError, Document, Filter, Query, Result, Schema, Sort, Write,
    validate_body, validate_document_id,
};
use attn_rt::golang;
use attn_rt::golang::quote;
use attn_rt::receive::{Recovery, Reply, Scope, SocketCaller, everyone};
use attn_rt::socket::Conn;
use serde::Serialize;

use crate::prelude::*;
use attnd_base::crew::awaited as crew;
use attnd_base::garden;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::features::Features;

/// Collections whose features read and write them with commands of their own, and what a caller is told to use.
const OWNED_NAMESPACES: &[(&str, &str)] = &[garden::NAMESPACE, crew::NAMESPACE];

pub fn register(f: &mut Features) {
    fn owned_refused<M>() -> Scope<Daemon, M> {
        everyone("the handler refuses the namespaces of profile items")
    }
    f.commands
        .socket(Daemon::doc_define, owned_refused(), Recovery::Served);
    f.commands
        .socket(Daemon::doc_undefine, owned_refused(), Recovery::Served);
    f.commands.socket(
        Daemon::doc_collections,
        everyone("declarations hold no profile's items"),
        Recovery::Served,
    );
    f.commands
        .socket(Daemon::doc_put, owned_refused(), Recovery::Served);
    f.commands
        .socket(Daemon::doc_get, owned_refused(), Recovery::Served);
    f.commands
        .socket(Daemon::doc_delete, owned_refused(), Recovery::Served);
    f.commands
        .socket(Daemon::doc_query, owned_refused(), Recovery::Served);
    f.commands
        .socket(Daemon::doc_count, owned_refused(), Recovery::Served);
    f.commands
        .socket_conn(Daemon::doc_subscribe, owned_refused(), Recovery::Served);
}

#[derive(Serialize)]
pub struct Refused {
    error: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_code: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error_conflict: Option<DocumentConflict>,
}

pub type Answer<T> = Reply<T, Refused>;

fn refused(err: DocError, undeclared: &'static str, invalid: &'static str) -> Refused {
    let error = err.to_string();
    let (error_code, error_conflict) = match err {
        DocError::Undeclared { .. } => (Some(undeclared), None),
        DocError::InvalidQuery(_) => (Some(invalid), None),
        DocError::Conflict(conflict) => {
            let conflict = DocumentConflict {
                namespace: conflict.namespace,
                collection: conflict.collection,
                id: conflict.id,
                expected: conflict.expected,
                found: conflict.actual.is_some(),
                actual: conflict.actual.unwrap_or_default(),
            };
            (Some(ERROR_CODE_CONFLICT), Some(conflict))
        }
        DocError::Fenced | DocError::Other(_) => (None, None),
    };
    Refused {
        error,
        error_code,
        error_conflict,
    }
}

fn answer<T>(result: Result<T>) -> Answer<T> {
    Reply(result.map_err(|err| {
        refused(
            err,
            ERROR_CODE_UNDECLARED_COLLECTION,
            ERROR_CODE_INVALID_QUERY,
        )
    }))
}

/// How a live query that has delivered ends: its collection went away or changed under it.
fn ended(err: DocError) -> Answer<DocSubscribeResult> {
    Reply(Err(refused(
        err,
        ERROR_CODE_COLLECTION_UNDEFINED,
        ERROR_CODE_COLLECTION_REDECLARED,
    )))
}

fn reject_owned(namespace: &str) -> Result<()> {
    let namespace = namespace.trim();
    let owned = OWNED_NAMESPACES.iter().find(|(name, _)| *name == namespace);
    owned.map_or(Ok(()), |(name, instead)| {
        Err(DocError::Other(format!(
            "the generic document API cannot access namespace {}; {instead}",
            quote(name)
        )))
    })
}

fn query(asked: DocumentQuery) -> Result<Query> {
    let filters = asked.filters.unwrap_or_default().into_iter().map(|filter| {
        let json = golang::tolerant_json(filter.value_json.as_bytes());
        let value = serde_json::from_str(&json).map_err(|err| {
            DocError::InvalidQuery(format!(
                "docstore: filter on {} carries {}, which is not JSON: {err}",
                quote(&filter.field),
                quote(&filter.value_json)
            ))
        })?;
        Ok(Filter {
            field: filter.field,
            op: filter.op,
            value,
        })
    });
    Ok(Query {
        filters: filters.collect::<Result<_>>()?,
        namespace: asked.namespace,
        collection: asked.collection,
        sort: asked.sort.map(|sort| Sort {
            field: sort.field,
            desc: sort.desc.unwrap_or_default(),
        }),
        limit: asked.limit.unwrap_or_default(),
        after: asked.after.unwrap_or_default(),
    })
}

fn stored(document: Document) -> StoredDocument {
    StoredDocument {
        id: document.id,
        body: document.body,
        rev: document.rev,
        created_at: golang::sortable(document.created_at),
        updated_at: golang::sortable(document.updated_at),
    }
}

fn delivered(delivery: Delivery) -> Answer<DocSubscribeResult> {
    Reply(Ok(DocSubscribeResult {
        as_of_seq: delivery.as_of_seq,
        delivery: delivery.number,
        order: delivery.order,
        upsert: delivery.upsert.into_iter().map(stored).collect(),
    }))
}

#[methods]
impl Daemon {
    pub async fn doc_define(
        self: Arc<Self>,
        _: SocketCaller,
        m: DocDefineMessage,
    ) -> Answer<DocDefineResult> {
        let define = async {
            let DocumentCollectionSchema {
                namespace,
                collection,
                fields,
            } = m.schema;
            reject_owned(&namespace)?;
            let fields: Vec<(&str, &str)> = fields
                .iter()
                .map(|field| (&field.name[..], &field.r#type[..]))
                .collect();
            let schema = Schema::declare(&namespace, &collection, &fields, &[])?;
            if self.documents.define(schema).await? {
                self.announce_committed().await;
            }
            Ok(DocDefineResult {
                namespace,
                collection,
            })
        };
        answer(define.await)
    }

    pub async fn doc_undefine(
        self: Arc<Self>,
        _: SocketCaller,
        m: DocUndefineMessage,
    ) -> Answer<DocUndefineResult> {
        let undefine = async {
            reject_owned(&m.namespace)?;
            let removed = self.documents.undefine(&m.namespace, &m.collection).await?;
            self.announce_committed().await;
            Ok(DocUndefineResult {
                namespace: m.namespace,
                collection: m.collection,
                documents_removed: removed,
            })
        };
        answer(undefine.await)
    }

    pub async fn doc_collections(
        self: Arc<Self>,
        _: SocketCaller,
        _: DocCollectionsMessage,
    ) -> Answer<DocCollectionsResult> {
        let declared = |schema: Schema| DocumentCollectionSchema {
            fields: schema
                .fields
                .into_iter()
                .map(|field| DocumentFieldSpec {
                    name: field.name,
                    r#type: field.r#type.name().into(),
                })
                .collect(),
            namespace: schema.namespace,
            collection: schema.collection,
        };
        let listed = self.documents.collections().await;
        answer(listed.map(|collections| {
            DocCollectionsResult {
                collections: collections
                    .into_iter()
                    .map(|collection| declared(collection.schema))
                    .collect(),
            }
        }))
    }

    pub async fn doc_put(
        self: Arc<Self>,
        _: SocketCaller,
        m: DocPutMessage,
    ) -> Answer<DocPutResult> {
        let put = async {
            reject_owned(&m.namespace)?;
            self.documents
                .collection(&m.namespace, &m.collection)
                .await?;
            validate_document_id(&m.id)?;
            validate_body(&m.body)?;
            let write = Write {
                namespace: m.namespace.clone(),
                collection: m.collection.clone(),
                id: m.id.clone(),
                change: Change::Put(m.body),
                expected: m.expected_rev,
            };
            let written = self.documents.commit(write).await?;
            self.announce_committed().await;
            Ok(DocPutResult {
                namespace: m.namespace,
                collection: m.collection,
                id: m.id,
                rev: written.rev,
                seq: written.seq,
            })
        };
        answer(put.await)
    }

    pub async fn doc_get(
        self: Arc<Self>,
        _: SocketCaller,
        m: DocGetMessage,
    ) -> Answer<DocGetResult> {
        let get = async {
            reject_owned(&m.namespace)?;
            let read = self
                .documents
                .read(&m.namespace, &m.collection, &m.id)
                .await?;
            Ok(DocGetResult {
                as_of_seq: read.as_of_seq,
                found: read.document.is_some(),
                document: read.document.map(stored),
            })
        };
        answer(get.await)
    }

    pub async fn doc_delete(
        self: Arc<Self>,
        _: SocketCaller,
        m: DocDeleteMessage,
    ) -> Answer<DocDeleteResult> {
        let delete = async {
            reject_owned(&m.namespace)?;
            self.documents
                .collection(&m.namespace, &m.collection)
                .await?;
            let write = Write {
                namespace: m.namespace.clone(),
                collection: m.collection.clone(),
                id: m.id.clone(),
                change: Change::Delete,
                expected: m.expected_rev,
            };
            let written = self.documents.commit(write).await?;
            if written.changed {
                self.announce_committed().await;
            }
            Ok(DocDeleteResult {
                namespace: m.namespace,
                collection: m.collection,
                id: m.id,
                existed: written.changed,
                seq: written.seq,
            })
        };
        answer(delete.await)
    }

    pub async fn doc_query(
        self: Arc<Self>,
        _: SocketCaller,
        m: DocQueryMessage,
    ) -> Answer<DocQueryResult> {
        let read = async {
            let query = query(m.query)?;
            reject_owned(&query.namespace)?;
            let read = self.documents.query(query).await?;
            Ok(DocQueryResult {
                as_of_seq: read.as_of_seq,
                documents: read.documents.into_iter().map(stored).collect(),
            })
        };
        answer(read.await)
    }

    pub async fn doc_count(
        self: Arc<Self>,
        _: SocketCaller,
        m: DocCountMessage,
    ) -> Answer<DocCountResult> {
        let count = async {
            let query = query(m.query)?;
            reject_owned(&query.namespace)?;
            let read = self.documents.count_query(query).await?;
            Ok(DocCountResult {
                as_of_seq: read.as_of_seq,
                count: read.count,
            })
        };
        answer(count.await)
    }

    /// Answers the window at once and again after each change, until the caller hangs up or the daemon stops.
    pub async fn doc_subscribe(
        self: Arc<Self>,
        _: SocketCaller,
        m: DocSubscribeMessage,
        mut conn: Conn,
    ) {
        let held: HashMap<String, i64> = m
            .have
            .unwrap_or_default()
            .into_iter()
            .map(|held| (held.id, held.rev))
            .collect();
        let watched = reject_owned(&m.query.namespace)
            .and_then(|()| query(m.query))
            .and_then(|query| self.documents.watch(query, held));
        let mut live = match watched {
            Ok(live) => live,
            Err(err) => {
                let _ = conn.send(&answer::<DocSubscribeResult>(Err(err))).await;
                return;
            }
        };
        let mut read = live.next().await;
        loop {
            let (said, over) = match read {
                Ok(delivery) => (delivered(delivery), false),
                Err(err) if live.delivered() => (ended(err), true),
                Err(err) => (answer(Err(err)), true),
            };
            if conn.send(&said).await.is_err() || over {
                return;
            }
            read = tokio::select! {
                biased;
                () = self.life.done().cancelled() => return,
                () = conn.hung_up() => return,
                read = live.next() => read,
            };
        }
    }
}
