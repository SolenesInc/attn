use attn_rt::golang;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::Store;
use crate::error::Result;
use crate::files::Files;
use crate::sql::{Row, Sql};

/// Go's receipt: the tripwire of `attndoc.rs` (measured at most 50 operations in one session). It keeps the ids of recent
/// operations, so a client that comes back sends none twice.
const MAX_LIVE_DOC_OPS: i64 = 500;

/// A document that is open for editing: as it was last written to its file, and what happened since. `written` and
/// `reconcile` are JSON. A text of a file is only here once it is a `String`: whoever opens a file that is not UTF-8
/// refuses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveDoc {
    pub path: String,
    pub written_rev: i64,
    pub written: String,
    pub reconcile: String,
    pub ops: Vec<LiveDocOp>,
}

/// `entry` is JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveDocOp {
    pub rev: i64,
    pub entry: String,
}

/// Who edits a document together, as JSON: what was written with the file, and each change since.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveDocCollab {
    pub path: String,
    pub written_collab: Option<String>,
    pub collab_ops: Vec<Option<String>>,
}

fn op(row: &Row) -> rusqlite::Result<LiveDocOp> {
    Ok(LiveDocOp {
        rev: row.get(0)?,
        entry: row.unaltered(1)?,
    })
}

fn ops_since(home: &Connection, path: &str, rev: i64) -> rusqlite::Result<Vec<LiveDocOp>> {
    home.all(
        "SELECT rev, entry FROM live_doc_ops WHERE path = ? AND rev > ? ORDER BY rev",
        params![path, rev],
        op,
    )
}

fn collab(
    home: &Connection,
    path: String,
    written_rev: i64,
    written_collab: Option<String>,
) -> rusqlite::Result<LiveDocCollab> {
    let collab_ops = home.column(
        "SELECT json_extract(entry, '$.collab') FROM live_doc_ops
		WHERE path = ? AND rev > ? AND json_extract(entry, '$.kind') = 'collab' ORDER BY rev",
        params![path, written_rev],
    )?;
    Ok(LiveDocCollab {
        path,
        written_collab,
        collab_ops,
    })
}

impl Store {
    pub async fn has_live_doc(&self, path: &str) -> Result<bool> {
        let path = path.to_string();
        let read = move |files: &Files| {
            let query = "SELECT 1 FROM live_docs WHERE path = ?";
            let found: Option<i64> = files.home().value(query, [path]).optional()?;
            Ok(found.is_some())
        };
        self.0.read(read).await
    }

    pub async fn live_doc_collab(&self, path: &str) -> Result<Option<LiveDocCollab>> {
        let path = path.to_string();
        let read = move |files: &Files| {
            let query = "SELECT written_rev, json_extract(written, '$.collab') FROM live_docs WHERE path = ?";
            let written = |row: &Row| Ok((row.get(0)?, row.get(1)?));
            let Some((rev, written)) = files.home().one(query, [&path], written).optional()? else {
                return Ok(None);
            };
            Ok(Some(collab(files.home(), path, rev, written)?))
        };
        self.0.read(read).await
    }

    /// The documents that are edited together now, or were since they were last written.
    pub async fn collab_live_docs(&self) -> Result<Vec<LiveDocCollab>> {
        let read = |files: &Files| {
            let query = "SELECT path, written_rev, json_extract(written, '$.collab') FROM live_docs
		WHERE json_extract(written, '$.collab.active') = 1
		   OR EXISTS (
		       SELECT 1 FROM live_doc_ops
		       WHERE live_doc_ops.path = live_docs.path
		         AND live_doc_ops.rev > live_docs.written_rev
		         AND json_extract(live_doc_ops.entry, '$.kind') = 'collab'
		   )";
            let written = |row: &Row| Ok((row.get(0)?, row.get(1)?, row.get(2)?));
            let found = files.home().all(query, [], written)?;
            let found = found.into_iter();
            let docs = found.map(|(path, rev, written)| collab(files.home(), path, rev, written));
            Ok(docs.collect::<rusqlite::Result<_>>()?)
        };
        self.0.read(read).await
    }

    pub async fn live_doc(&self, path: &str) -> Result<Option<LiveDoc>> {
        let path = path.to_string();
        let read = move |files: &Files| {
            let doc = |row: &Row| {
                Ok(LiveDoc {
                    path: path.clone(),
                    written_rev: row.get(0)?,
                    written: row.unaltered(1)?,
                    reconcile: row.unaltered(2)?,
                    ops: Vec::new(),
                })
            };
            let query = "SELECT written_rev, written, reconcile FROM live_docs WHERE path = ?";
            let Some(mut doc) = files.home().one(query, [&path], doc).optional()? else {
                return Ok(None);
            };
            doc.ops = ops_since(files.home(), &path, doc.written_rev)?;
            Ok(Some(doc))
        };
        self.0.read(read).await
    }

    pub async fn append_live_doc_op(
        &self,
        path: &str,
        op: LiveDocOp,
        reconcile: &str,
    ) -> Result<()> {
        let (path, reconcile) = (path.to_string(), reconcile.to_string());
        self.live_doc_tx(move |tx| {
            tx.exec(
                "INSERT INTO live_doc_ops (path, rev, entry) VALUES (?, ?, ?)",
                params![path, op.rev, op.entry],
            )?;
            tx.exec("UPDATE live_docs SET reconcile = ? WHERE path = ?", [&reconcile, &path])?;
            if op.rev > MAX_LIVE_DOC_OPS {
                tx.exec(
                    "DELETE FROM live_doc_ops WHERE path = ? AND rev <= ? AND rev <= (SELECT written_rev FROM live_docs WHERE path = ?)",
                    params![path, op.rev - MAX_LIVE_DOC_OPS, path],
                )?;
            }
            Ok(())
        })
        .await
    }

    pub async fn write_live_doc(
        &self,
        path: &str,
        rev: i64,
        written: &str,
        reconcile: &str,
    ) -> Result<()> {
        let [path, written, reconcile] = [path, written, reconcile].map(str::to_string);
        self.live_doc_tx(move |tx| {
            tx.exec(
                "INSERT INTO live_docs (path, written_rev, written, reconcile) VALUES (?, ?, ?, ?)
			ON CONFLICT(path) DO UPDATE SET written_rev = excluded.written_rev, written = excluded.written, reconcile = excluded.reconcile",
                params![path, rev, written, reconcile],
            )?;
            if rev > MAX_LIVE_DOC_OPS {
                tx.exec(
                    "DELETE FROM live_doc_ops WHERE path = ? AND rev <= ?",
                    params![path, rev - MAX_LIVE_DOC_OPS],
                )?;
            }
            Ok(())
        })
        .await
    }

    pub async fn find_live_doc_op(&self, path: &str, op_id: &str) -> Result<Option<LiveDocOp>> {
        if op_id.is_empty() {
            return Ok(None);
        }
        let asked = [path.to_string(), op_id.to_string()];
        let read = move |files: &Files| {
            let query = "SELECT rev, entry FROM live_doc_ops WHERE path = ? AND json_extract(entry, '$.op.id') = ? ORDER BY rev DESC LIMIT 1";
            Ok(files.home().one(query, asked, op).optional()?)
        };
        self.0.read(read).await
    }

    pub async fn live_doc_ops_since(&self, path: &str, rev: i64) -> Result<Vec<LiveDocOp>> {
        let path = path.to_string();
        self.0
            .read(move |files| Ok(ops_since(files.home(), &path, rev)?))
            .await
    }

    pub async fn set_live_doc_reconcile(&self, path: &str, reconcile: &str) -> Result<()> {
        let given = [reconcile.to_string(), path.to_string()];
        self.live_doc_tx(move |tx| {
            tx.exec("UPDATE live_docs SET reconcile = ? WHERE path = ?", given)?;
            Ok(())
        })
        .await
    }

    /// 0 for a document without operations.
    pub async fn max_live_doc_op_rev(&self, path: &str) -> Result<i64> {
        let path = path.to_string();
        let read = move |files: &Files| {
            let query = "SELECT MAX(rev) FROM live_doc_ops WHERE path = ?";
            let newest: Option<i64> = files.home().value(query, [path])?;
            Ok(newest.unwrap_or_default())
        };
        self.0.read(read).await
    }

    /// Forgets the document, and keeps its newest operations for clients that send one again.
    pub async fn close_live_doc_keep_ops(&self, path: &str) -> Result<()> {
        let path = path.to_string();
        self.live_doc_tx(move |tx| {
            tx.exec("DELETE FROM live_docs WHERE path = ?", [&path])?;
            tx.exec(
                "DELETE FROM live_doc_ops
			WHERE path = ?
			  AND (
				json_extract(entry, '$.op.id') IS NULL
				OR json_extract(entry, '$.op.id') = ''
				OR rev NOT IN (
					SELECT rev FROM live_doc_ops
					WHERE path = ?
					  AND json_extract(entry, '$.op.id') IS NOT NULL
					  AND json_extract(entry, '$.op.id') != ''
					ORDER BY rev DESC
					LIMIT ?
				)
			  )",
                params![path, path, MAX_LIVE_DOC_OPS],
            )?;
            Ok(())
        })
        .await
    }

    pub async fn delete_live_doc(&self, path: &str) -> Result<()> {
        let path = path.to_string();
        self.live_doc_tx(move |tx| {
            tx.exec("DELETE FROM live_doc_ops WHERE path = ?", [&path])?;
            tx.exec("DELETE FROM live_docs WHERE path = ?", [&path])?;
            Ok(())
        })
        .await
    }

    /// What was at the new path is gone.
    pub async fn move_live_doc(&self, from: &str, to: &str) -> Result<()> {
        let (from, to) = (from.to_string(), to.to_string());
        self.live_doc_tx(move |tx| {
            for query in [
                "DELETE FROM live_doc_ops WHERE path = ?",
                "DELETE FROM live_docs WHERE path = ?",
            ] {
                tx.exec(query, [&to])?;
            }
            for query in [
                "UPDATE live_docs SET path = ? WHERE path = ?",
                "UPDATE live_doc_ops SET path = ? WHERE path = ?",
            ] {
                tx.exec(query, [&to, &from])?;
            }
            Ok(())
        })
        .await
    }

    /// The live documents that are one of these paths or below one.
    pub async fn live_doc_paths_at(&self, paths: &[String]) -> Result<Vec<String>> {
        if paths.is_empty() {
            return Ok(Vec::new());
        }
        let paths = golang::json(&paths)?;
        let read = move |files: &Files| {
            let query = "SELECT DISTINCT live_docs.path FROM live_docs, json_each(?) AS changed
		WHERE live_docs.path = changed.value OR substr(live_docs.path, 1, length(changed.value) + 1) = changed.value || '/'
		ORDER BY live_docs.path";
            Ok(files.home().column(query, [paths])?)
        };
        self.0.read(read).await
    }

    async fn live_doc_tx(
        &self,
        write: impl FnOnce(&Transaction) -> Result<()> + Send + 'static,
    ) -> Result<()> {
        self.0
            .locked(move |files| {
                let tx = files.begin()?;
                write(&tx)?;
                Ok(tx.commit()?)
            })
            .await
    }
}
