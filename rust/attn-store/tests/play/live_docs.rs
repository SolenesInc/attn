use attn_rt::golang;
use attn_store::{
    AttnDocSidecar, AttnDocSidecarOp, LiveDoc, LiveDocCollab, LiveDocOp, Result, Store,
};
use serde_json::{Value, json};

use super::{Given, told};

/// JSON is given as its text, or as a value that both sides write as Go does.
pub(super) fn raw(given: &Value) -> String {
    match given {
        Value::String(text) => text.clone(),
        value => golang::json(value).unwrap(),
    }
}

fn op(op: Option<LiveDocOp>) -> Value {
    let op = op.unwrap_or(LiveDocOp {
        rev: 0,
        entry: String::new(),
    });
    json!({"rev": op.rev, "entry": op.entry})
}

fn ops(ops: Vec<LiveDocOp>) -> Value {
    ops.into_iter().map(|found| op(Some(found))).collect()
}

fn live_doc(doc: Option<LiveDoc>) -> Value {
    let doc = doc.unwrap_or(LiveDoc {
        path: String::new(),
        written_rev: 0,
        written: String::new(),
        reconcile: String::new(),
        ops: Vec::new(),
    });
    json!({
        "path": doc.path, "written_rev": doc.written_rev, "written": doc.written,
        "reconcile": doc.reconcile, "ops": ops(doc.ops),
    })
}

fn collab(doc: Option<LiveDocCollab>) -> Value {
    let doc = doc.unwrap_or(LiveDocCollab {
        path: String::new(),
        written_collab: None,
        collab_ops: Vec::new(),
    });
    let changes: Vec<String> = doc
        .collab_ops
        .into_iter()
        .map(Option::unwrap_or_default)
        .collect();
    json!({
        "path": doc.path, "written_collab": doc.written_collab.unwrap_or_default(),
        "collab_ops": changes,
    })
}

pub(super) fn sidecar(found: Option<AttnDocSidecar>) -> Value {
    let found = found.unwrap_or(AttnDocSidecar {
        profile_id: String::new(),
        doc_key: String::new(),
        rev: 0,
        state: String::new(),
        updated_at: String::new(),
    });
    json!({
        "profile_id": found.profile_id, "doc_key": found.doc_key, "rev": found.rev,
        "state": found.state, "updated_at": found.updated_at,
    })
}

pub(super) fn sidecar_op(op: AttnDocSidecarOp) -> Value {
    json!({
        "rev": op.rev, "op_id": op.op_id, "client_id": op.client_id, "ops": op.ops,
        "author": op.author, "created_at": op.created_at,
    })
}

pub(super) fn given_sidecar_op(given: &Value) -> AttnDocSidecarOp {
    AttnDocSidecarOp {
        rev: given["rev"].as_i64().unwrap_or_default(),
        op_id: raw(&given["op_id"]),
        client_id: raw(&given["client_id"]),
        ops: raw(&given["ops"]),
        author: raw(&given["author"]),
        created_at: raw(&given["created_at"]),
    }
}

pub async fn answer(store: &Store, op: &str, given: &mut Given<'_>) -> Option<Result<Value>> {
    Some(match op {
        "HasLiveDoc"
        | "LiveDoc"
        | "LiveDocCollab"
        | "ListCollabLiveDocs"
        | "AppendLiveDocOp"
        | "WriteLiveDoc"
        | "FindLiveDocOpByID"
        | "LiveDocOpsSince"
        | "SetLiveDocReconcile"
        | "MaxLiveDocOpRev"
        | "CloseLiveDocKeepOps"
        | "DeleteLiveDoc"
        | "MoveLiveDoc"
        | "LiveDocPathsAt" => live(store, op, given).await,
        "AttnDocSidecar"
        | "SaveAttnDocSidecar"
        | "AppendAttnDocSidecarOp"
        | "AttnDocSidecarOpsSince"
        | "FindAttnDocSidecarOpByID"
        | "DeleteAttnDocSidecar" => beside_a_note(store, op, given).await,
        _ => return None,
    })
}

async fn live(store: &Store, asked: &str, given: &mut Given<'_>) -> Result<Value> {
    if asked == "ListCollabLiveDocs" {
        let docs = store.collab_live_docs().await?.into_iter();
        return Ok(docs.map(|doc| collab(Some(doc))).collect());
    }
    if asked == "LiveDocPathsAt" {
        let paths: Vec<String> = given.take();
        return told(store.live_doc_paths_at(&paths).await?);
    }
    let path = given.text();
    match asked {
        "HasLiveDoc" => told(store.has_live_doc(&path).await?),
        "LiveDoc" => {
            let found = store.live_doc(&path).await?;
            let is_there = found.is_some();
            Ok(json!([live_doc(found), is_there]))
        }
        "LiveDocCollab" => {
            let found = store.live_doc_collab(&path).await?;
            let is_there = found.is_some();
            Ok(json!([collab(found), is_there]))
        }
        "AppendLiveDocOp" => {
            let op: Value = given.take();
            let op = LiveDocOp {
                rev: op["rev"].as_i64().unwrap_or_default(),
                entry: raw(&op["entry"]),
            };
            told(
                store
                    .append_live_doc_op(&path, op, &raw(&given.take()))
                    .await?,
            )
        }
        "WriteLiveDoc" => {
            let (rev, written, reconcile) = (given.take(), raw(&given.take()), raw(&given.take()));
            told(
                store
                    .write_live_doc(&path, rev, &written, &reconcile)
                    .await?,
            )
        }
        "FindLiveDocOpByID" => {
            let found = store.find_live_doc_op(&path, &given.text()).await?;
            let is_there = found.is_some();
            Ok(json!([op(found), is_there]))
        }
        "LiveDocOpsSince" => Ok(ops(store.live_doc_ops_since(&path, given.take()).await?)),
        "SetLiveDocReconcile" => told(
            store
                .set_live_doc_reconcile(&path, &raw(&given.take()))
                .await?,
        ),
        "MaxLiveDocOpRev" => told(store.max_live_doc_op_rev(&path).await?),
        "CloseLiveDocKeepOps" => told(store.close_live_doc_keep_ops(&path).await?),
        "DeleteLiveDoc" => told(store.delete_live_doc(&path).await?),
        _ => told(store.move_live_doc(&path, &given.text()).await?),
    }
}

async fn beside_a_note(store: &Store, asked: &str, given: &mut Given<'_>) -> Result<Value> {
    let (profile, doc) = (given.text(), given.text());
    match asked {
        "AttnDocSidecar" => {
            let found = store
                .across_profiles("play")
                .attndoc_sidecar(&profile, &doc)
                .await?;
            let is_there = found.is_some();
            Ok(json!([sidecar(found), is_there]))
        }
        "SaveAttnDocSidecar" => {
            let (rev, state) = (given.take(), raw(&given.take()));
            told(
                store
                    .across_profiles("play")
                    .save_attndoc_sidecar(&profile, &doc, rev, &state)
                    .await?,
            )
        }
        "AppendAttnDocSidecarOp" => {
            let (op, state) = (given_sidecar_op(&given.take()), raw(&given.take()));
            told(
                store
                    .across_profiles("play")
                    .append_attndoc_sidecar_op(&profile, &doc, op, &state)
                    .await?,
            )
        }
        "AttnDocSidecarOpsSince" => {
            let found = store
                .across_profiles("play")
                .attndoc_sidecar_ops_since(&profile, &doc, given.take())
                .await?;
            Ok(found.into_iter().map(sidecar_op).collect())
        }
        "FindAttnDocSidecarOpByID" => {
            let found = store
                .across_profiles("play")
                .find_attndoc_sidecar_op(&profile, &doc, &given.text())
                .await?;
            let is_there = found.is_some();
            Ok(json!([sidecar_op(found.unwrap_or_default()), is_there]))
        }
        _ => told(
            store
                .across_profiles("play")
                .delete_attndoc_sidecar(&profile, &doc)
                .await?,
        ),
    }
}
