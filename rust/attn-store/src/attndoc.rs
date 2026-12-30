use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, params};

use crate::Store;
use crate::error::Result;
use crate::files::Files;
use crate::sql::{Row, Sql};

/// Go's receipt: a tripwire above a normal burst of editing together (measured at most 50 operations in one session). A
/// client that is further behind gets a fresh snapshot.
const MAX_SIDECAR_OPS: i64 = 500;

/// What attn keeps of a note beside its file. `state` is JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttnDocSidecar {
    pub profile_id: String,
    pub doc_key: String,
    pub rev: i64,
    pub state: String,
    pub updated_at: String,
}

/// `ops` and `author` are JSON. An empty author is stored as `{}`, and an empty time as now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttnDocSidecarOp {
    pub rev: i64,
    pub op_id: String,
    pub client_id: String,
    pub ops: String,
    pub author: String,
    pub created_at: String,
}

fn or_empty_object(json: &str) -> &str {
    if json.is_empty() { "{}" } else { json }
}

fn op(row: &Row) -> rusqlite::Result<AttnDocSidecarOp> {
    Ok(AttnDocSidecarOp {
        rev: row.get(0)?,
        op_id: row.get(1)?,
        client_id: row.get(2)?,
        ops: row.unaltered(3)?,
        author: row.unaltered(4)?,
        created_at: row.get(5)?,
    })
}

fn save(
    conn: &Connection,
    profile: &str,
    doc: &str,
    rev: i64,
    state: &str,
    now: &str,
) -> Result<()> {
    conn.exec(
        "INSERT INTO attndoc_sidecar (profile_id, doc_key, rev, state, updated_at)
		 VALUES (?, ?, ?, ?, ?)
		 ON CONFLICT(profile_id, doc_key) DO UPDATE SET rev = excluded.rev, state = excluded.state, updated_at = excluded.updated_at",
        params![profile, doc, rev, or_empty_object(state), now],
    )?;
    Ok(())
}

impl Store {
    pub(crate) async fn attndoc_sidecar(
        &self,
        profile: &str,
        doc: &str,
    ) -> Result<Option<AttnDocSidecar>> {
        let asked = [profile.to_string(), doc.to_string()];
        let read = move |files: &Files| {
            let sidecar = |row: &Row| {
                Ok(AttnDocSidecar {
                    profile_id: row.get(0)?,
                    doc_key: row.get(1)?,
                    rev: row.get(2)?,
                    state: row.unaltered(3)?,
                    updated_at: row.get(4)?,
                })
            };
            let query = "SELECT profile_id, doc_key, rev, state, updated_at FROM attndoc_sidecar WHERE profile_id = ? AND doc_key = ?";
            Ok(files.home().one(query, asked, sidecar).optional()?)
        };
        self.0.read(read).await
    }

    pub(crate) async fn save_attndoc_sidecar(
        &self,
        profile: &str,
        doc: &str,
        rev: i64,
        state: &str,
    ) -> Result<()> {
        let [profile, doc, state] = [profile, doc, state].map(str::to_string);
        self.0
            .locked(move |files| {
                let now = golang::rfc3339_nano(files.store.clock.wall());
                save(files.home(), &profile, &doc, rev, &state, &now)
            })
            .await
    }

    /// Saves the state that the operation led to, and the operation for clients that are behind.
    pub(crate) async fn append_attndoc_sidecar_op(
        &self,
        profile: &str,
        doc: &str,
        op: AttnDocSidecarOp,
        state: &str,
    ) -> Result<()> {
        let [profile, doc, state] = [profile, doc, state].map(str::to_string);
        let append = move |files: &mut Files| {
            let now = golang::rfc3339_nano(files.store.clock.wall());
            let created_at = match &op.created_at[..] {
                "" => &now,
                given => given,
            };
            let tx = files.begin()?;
            save(&tx, &profile, &doc, op.rev, &state, &now)?;
            tx.exec(
                "INSERT INTO attndoc_sidecar_ops (profile_id, doc_key, rev, op_id, client_id, ops, author, created_at)
		 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                params![profile, doc, op.rev, op.op_id, op.client_id, op.ops, or_empty_object(&op.author), created_at],
            )?;
            if op.rev > MAX_SIDECAR_OPS {
                tx.exec(
                    "DELETE FROM attndoc_sidecar_ops WHERE profile_id = ? AND doc_key = ? AND rev <= ?",
                    params![profile, doc, op.rev - MAX_SIDECAR_OPS],
                )?;
            }
            Ok(tx.commit()?)
        };
        self.0.locked(append).await
    }

    pub(crate) async fn attndoc_sidecar_ops_since(
        &self,
        profile: &str,
        doc: &str,
        rev: i64,
    ) -> Result<Vec<AttnDocSidecarOp>> {
        let (profile, doc) = (profile.to_string(), doc.to_string());
        let read = move |files: &Files| {
            let query = "SELECT rev, op_id, client_id, ops, author, created_at
		 FROM attndoc_sidecar_ops
		 WHERE profile_id = ? AND doc_key = ? AND rev > ?
		 ORDER BY rev";
            Ok(files.home().all(query, params![profile, doc, rev], op)?)
        };
        self.0.read(read).await
    }

    pub(crate) async fn find_attndoc_sidecar_op(
        &self,
        profile: &str,
        doc: &str,
        op_id: &str,
    ) -> Result<Option<AttnDocSidecarOp>> {
        let asked = [profile, doc, op_id].map(str::to_string);
        let read = move |files: &Files| {
            let query = "SELECT rev, op_id, client_id, ops, author, created_at
		 FROM attndoc_sidecar_ops
		 WHERE profile_id = ? AND doc_key = ? AND op_id = ?";
            Ok(files.home().one(query, asked, op).optional()?)
        };
        self.0.read(read).await
    }

    pub(crate) async fn delete_attndoc_sidecar(&self, profile: &str, doc: &str) -> Result<()> {
        let (profile, doc) = (profile.to_string(), doc.to_string());
        let delete = move |files: &mut Files| {
            let tx = files.begin()?;
            for query in [
                "DELETE FROM attndoc_sidecar_ops WHERE profile_id = ? AND doc_key = ?",
                "DELETE FROM attndoc_sidecar WHERE profile_id = ? AND doc_key = ?",
            ] {
                tx.exec(query, [&profile, &doc])?;
            }
            Ok(tx.commit()?)
        };
        self.0.locked(delete).await
    }
}
