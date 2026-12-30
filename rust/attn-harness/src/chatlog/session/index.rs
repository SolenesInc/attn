use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use attn_rt::gojson::is_default;
use attn_rt::golang::quote;
use attnx_kernel::{ConversationId, EntryId, ROOT_CONVERSATION, delta};
use rusqlite::{Connection, Transaction, TransactionBehavior, params_from_iter};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::super::{
    CallStatus, CompactTrigger, Data, Kind, NoticeEvent, Outcome, Result, StoredRequest, ToolKind,
    has_words,
};
use super::tree::SAID_CHARS;
use super::{InputDoc, InputRow, Mark, MarkDoc, Placed, RequestDoc, Row, RowDoc, Stored, Tree};
use crate::Named;

/// Chunk size for SQLite `IN (?, ...)` parameter lists, well below SQLite's variable limit (32,766).
const SQL_BATCH: usize = 500;

const CREATE_INDEX_SQL: &str = "CREATE TABLE IF NOT EXISTS chat_row_index_v1 (
    entry_id INTEGER PRIMARY KEY,
    conversation INTEGER NOT NULL,
    seq INTEGER NOT NULL,
    id TEXT NOT NULL,
    kind TEXT NOT NULL,
    changed INTEGER NOT NULL,
    added INTEGER NOT NULL,
    removed INTEGER NOT NULL,
    meta TEXT NOT NULL
) STRICT";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in super::super) struct UserMeta {
    #[serde(default, skip_serializing_if = "is_default")]
    pub taken_back: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub at: i64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub reacted: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub words: String,
    #[serde(default, skip_serializing_if = "is_default")]
    pub pictures: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in super::super) struct NoticeMeta {
    pub event: NoticeEvent,
    #[serde(default, skip_serializing_if = "is_default")]
    pub at: i64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub quiet: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub is_work: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub by_attn: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub is_stop: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub compacting: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction_trigger: Option<CompactTrigger>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub compaction_after: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands_harness: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(in super::super) struct CallExtra {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub edit_subject: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub parent: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "k")]
pub(in super::super) enum EntryMeta {
    #[serde(rename = "u")]
    User(Box<UserMeta>),
    #[serde(rename = "t")]
    Attn {
        #[serde(default, skip_serializing_if = "is_default")]
        at: i64,
        #[serde(default, skip_serializing_if = "is_default")]
        held: bool,
    },
    #[serde(rename = "a")]
    Assistant {
        #[serde(default, skip_serializing_if = "is_default")]
        at: i64,
        #[serde(default, skip_serializing_if = "is_default")]
        taken_back: bool,
        #[serde(default, skip_serializing_if = "is_default")]
        has_trim_words: bool,
        #[serde(default, skip_serializing_if = "is_default")]
        has_words: bool,
        #[serde(default, skip_serializing_if = "is_default")]
        sent: bool,
    },
    #[serde(rename = "r")]
    Reasoning {
        #[serde(default, skip_serializing_if = "is_default")]
        at: i64,
        #[serde(default, skip_serializing_if = "is_default")]
        taken_back: bool,
    },
    #[serde(rename = "c")]
    Call {
        #[serde(rename = "t")]
        tool: ToolKind,
        #[serde(rename = "s", default, skip_serializing_if = "is_default")]
        started: i64,
        #[serde(rename = "e", default, skip_serializing_if = "is_default")]
        ended: i64,
        #[serde(rename = "r", default, skip_serializing_if = "is_default")]
        running: bool,
        #[serde(rename = "w", default, skip_serializing_if = "is_default")]
        waits: bool,
        #[serde(rename = "x", default, skip_serializing_if = "Option::is_none")]
        extra: Option<Box<CallExtra>>,
    },
    #[serde(rename = "n")]
    Notice(Box<NoticeMeta>),
    #[serde(rename = "d")]
    Card {
        #[serde(default, skip_serializing_if = "is_default")]
        at: i64,
        #[serde(default, skip_serializing_if = "is_default")]
        has_run: bool,
        #[serde(default, skip_serializing_if = "is_default")]
        by_agent: bool,
    },
    #[serde(rename = "e")]
    End {
        #[serde(rename = "o")]
        outcome: Outcome,
        #[serde(default, skip_serializing_if = "is_default")]
        at: i64,
        #[serde(rename = "sp", default, skip_serializing_if = "is_default")]
        spent: i64,
        #[serde(rename = "cu", default, skip_serializing_if = "Option::is_none")]
        context_used: Option<i64>,
        #[serde(rename = "cs", default, skip_serializing_if = "Option::is_none")]
        context_size: Option<i64>,
    },
}

impl EntryMeta {
    pub(super) fn of(id: &str, data: &Data) -> EntryMeta {
        match data {
            Data::User(user) => {
                let taken_back = data.is_taken_back();
                let words = if taken_back {
                    String::new()
                } else {
                    let source = if user.shown.is_empty() {
                        &user.text
                    } else {
                        &user.shown
                    };
                    source.chars().take(SAID_CHARS).collect()
                };
                EntryMeta::User(Box::new(UserMeta {
                    taken_back,
                    at: user.at,
                    reacted: !user.reaction.is_empty(),
                    words,
                    pictures: if taken_back {
                        0
                    } else {
                        user.pictures.len() as i64
                    },
                }))
            }
            Data::Attn(attn) => EntryMeta::Attn {
                at: attn.at,
                held: attn.held,
            },
            Data::Assistant(said) => EntryMeta::Assistant {
                at: said.at,
                taken_back: said.text.is_empty(),
                has_trim_words: !said.text.trim().is_empty(),
                has_words: has_words(&said.text),
                sent: said.sent,
            },
            Data::Reasoning(thought) => EntryMeta::Reasoning {
                at: thought.at,
                taken_back: thought.text.is_empty(),
            },
            Data::Call(call) => {
                let edit_subject = if call.tool == ToolKind::EDIT {
                    call.subject.clone()
                } else {
                    String::new()
                };
                let extra = if edit_subject.is_empty() && call.parent.is_empty() {
                    None
                } else {
                    Some(Box::new(CallExtra {
                        edit_subject,
                        parent: call.parent.clone(),
                    }))
                };
                EntryMeta::Call {
                    tool: call.tool.clone(),
                    started: call.started,
                    ended: call.ended,
                    running: call.status == CallStatus::RUNNING,
                    waits: call.waits(),
                    extra,
                }
            }
            Data::Notice(notice) => {
                let compacting = notice.compacting();
                let compaction_trigger = compacting
                    .then(|| notice.compaction.as_ref().map(|c| c.trigger.clone()))
                    .flatten();
                let compaction_after = if notice.event == NoticeEvent::COMPACTED {
                    notice.compaction.as_ref().map_or(0, |c| c.after)
                } else {
                    0
                };
                let commands_harness = if notice.event == NoticeEvent::COMMANDS {
                    notice.commands.as_ref().map(|c| c.harness.clone())
                } else {
                    None
                };
                EntryMeta::Notice(Box::new(NoticeMeta {
                    event: notice.event.clone(),
                    at: notice.at,
                    quiet: notice.quiet(),
                    is_work: notice.is_work(),
                    by_attn: notice.by_attn,
                    is_stop: id.starts_with("stop/")
                        && notice.event == NoticeEvent::INTERRUPTED
                        && notice.text.is_empty(),
                    compacting,
                    compaction_trigger,
                    compaction_after,
                    commands_harness,
                }))
            }
            Data::Card(card) => EntryMeta::Card {
                at: card.at,
                has_run: !card.run.is_empty(),
                by_agent: card.by_agent,
            },
            Data::End(end) => EntryMeta::End {
                outcome: end.outcome.clone(),
                at: end.at,
                spent: end.usage.as_ref().map_or(0, |usage| {
                    usage.input + usage.output + usage.cached_read + usage.cached_write
                }),
                context_used: end.context.map(|context| context.used),
                context_size: end.context.map(|context| context.size),
            },
        }
    }
}

pub(super) struct IndexedRow {
    pub entry_id: EntryId,
    pub conversation: ConversationId,
    pub seq: i64,
    pub id: String,
    pub kind: Kind,
    pub changed: i64,
    pub lines: (i64, i64),
    pub meta: Rc<EntryMeta>,
}

#[derive(Deserialize)]
struct EntryEnvelope {
    data: Option<Row>,
}

pub(super) fn decode_entry_record(record: &str) -> Result<Option<Row>> {
    let envelope: EntryEnvelope = serde_json::from_str(record)?;
    Ok(envelope.data)
}

fn has_index_table(db: &Connection) -> Result<bool> {
    let exists: Option<i64> = db
        .prepare_cached(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'chat_row_index_v1'",
        )?
        .query_row([], |row| row.get(0))
        .ok();
    Ok(exists.is_some())
}

/// Loads all indexed entries grouped by conversation in ascending `entry_id` order, catching up any entries written past
/// the index. When `writable` is false, never mutates the database.
pub(super) fn sync_and_load(
    db: &Connection,
    tree: &Tree,
    writable: bool,
) -> Result<BTreeMap<ConversationId, Vec<(i64, Placed)>>> {
    let mut table_exists = has_index_table(db)?;
    if writable && !table_exists {
        db.execute_batch(CREATE_INDEX_SQL)?;
        table_exists = true;
    }

    let max_entry: i64 = db
        .prepare_cached("SELECT COALESCE(MAX(id), 0) FROM entries")?
        .query_row([], |row| row.get(0))?;
    let mut max_indexed: i64 = if table_exists {
        db.prepare_cached("SELECT COALESCE(MAX(entry_id), 0) FROM chat_row_index_v1")?
            .query_row([], |row| row.get(0))?
    } else {
        0
    };

    if max_indexed > max_entry {
        if writable && table_exists {
            db.execute("DELETE FROM chat_row_index_v1", [])?;
        }
        max_indexed = 0;
    }

    let mut by_branch: BTreeMap<ConversationId, Vec<(i64, Placed)>> = BTreeMap::new();
    for &conversation in tree.branches.keys() {
        by_branch.insert(conversation, Vec::new());
    }

    if table_exists && max_indexed > 0 {
        let mut stmt = db.prepare_cached(
            "SELECT entry_id, conversation, seq, id, kind, changed, added, removed, meta
             FROM chat_row_index_v1
             WHERE entry_id <= ?1
             ORDER BY entry_id ASC",
        )?;
        let mut rows = stmt.query([max_indexed])?;
        while let Some(row) = rows.next()? {
            let entry_id = EntryId(row.get::<_, i64>(0)? as u64);
            let conversation = ConversationId(row.get::<_, i64>(1)? as u64);
            let Some(bucket) = by_branch.get_mut(&conversation) else {
                continue;
            };
            let seq: i64 = row.get(2)?;
            let id: String = row.get(3)?;
            let kind_str: String = row.get(4)?;
            let kind = Kind::read(&kind_str)
                .ok_or_else(|| format!("unknown entry kind {}", quote(&kind_str)))?;
            let changed: i64 = row.get(5)?;
            let added: i64 = row.get(6)?;
            let removed: i64 = row.get(7)?;
            let meta_str: String = row.get(8)?;
            let meta: EntryMeta = serde_json::from_str(&meta_str)?;
            bucket.push((
                seq,
                Placed {
                    id: id.into(),
                    kind,
                    changed,
                    conversation,
                    stored: Stored::Entry(entry_id),
                    shown_from: Some(entry_id),
                    lines: (added, removed),
                    meta: Rc::new(meta),
                },
            ));
        }
    }

    if max_entry > max_indexed {
        let mut stmt = db.prepare_cached(
            "SELECT id, conversation, record FROM entries WHERE id > ?1 ORDER BY id ASC",
        )?;
        let mut rows = stmt.query([max_indexed])?;
        let mut newly_indexed = Vec::new();
        while let Some(row) = rows.next()? {
            let entry_id = EntryId(row.get::<_, i64>(0)? as u64);
            let conversation = ConversationId(row.get::<_, i64>(1)? as u64);
            let record: String = row.get(2)?;
            let Some(entry_row) = decode_entry_record(&record)? else {
                continue;
            };
            let kind = Kind::read(&entry_row.kind)
                .ok_or_else(|| format!("unknown entry kind {}", quote(&entry_row.kind)))?;
            let data = entry_row.data()?;
            let meta = Rc::new(EntryMeta::of(&entry_row.id, &data));
            if let Some(bucket) = by_branch.get_mut(&conversation) {
                bucket.push((
                    entry_row.seq,
                    Placed {
                        id: entry_row.id.as_str().into(),
                        kind,
                        changed: entry_row.changed,
                        conversation,
                        stored: Stored::Entry(entry_id),
                        shown_from: Some(entry_id),
                        lines: entry_row.lines,
                        meta: meta.clone(),
                    },
                ));
            }
            if writable {
                newly_indexed.push(IndexedRow {
                    entry_id,
                    conversation,
                    seq: entry_row.seq,
                    id: entry_row.id,
                    kind,
                    changed: entry_row.changed,
                    lines: entry_row.lines,
                    meta,
                });
            }
        }
        drop(rows);
        if writable && !newly_indexed.is_empty() {
            write_rows(db, &newly_indexed)?;
        }
    }

    Ok(by_branch)
}

pub(super) fn write_rows(db: &Connection, rows: &[IndexedRow]) -> Result<()> {
    if rows.is_empty() {
        return Ok(());
    }
    let tx = Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    {
        let mut stmt = tx.prepare_cached(
            "INSERT OR REPLACE INTO chat_row_index_v1
             (entry_id, conversation, seq, id, kind, changed, added, removed, meta)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        for row in rows {
            let meta = serde_json::to_string(&*row.meta)?;
            stmt.execute(rusqlite::params![
                row.entry_id.0 as i64,
                row.conversation.0 as i64,
                row.seq,
                row.id,
                row.kind.as_str(),
                row.changed,
                row.lines.0,
                row.lines.1,
                meta,
            ])?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub(super) struct LoadedDocuments {
    pub rows: Vec<(String, Row)>,
    pub marks: BTreeMap<String, Mark>,
    pub inputs: BTreeMap<String, InputRow>,
    pub requests: BTreeMap<String, StoredRequest>,
}

fn decode_doc<T: DeserializeOwned>(base: &str, deltas: &[String]) -> Result<T> {
    if deltas.is_empty() {
        return Ok(serde_json::from_str(base)?);
    }
    let mut value: serde_json::Value = serde_json::from_str(base)?;
    for raw in deltas {
        let ops: Vec<delta::Op> = serde_json::from_str(raw)?;
        delta::apply(&mut value, ops).map_err(|err| format!("document delta: {err}"))?;
    }
    Ok(serde_json::from_value(value)?)
}

/// Reads every current keyed document of `chat.row`, `chat.mark`, `chat.input`, and `chat.request` in one SQLite query.
pub(super) fn load_documents(db: &Connection) -> Result<LoadedDocuments> {
    let mut stmt = db.prepare_cached(
        "SELECT d.id, d.kind, d.key, dc.is_base, dc.content
         FROM documents d
         JOIN document_contents dc ON dc.document = d.id
         WHERE d.scope = 'conversation'
           AND d.owner = ?1
           AND d.retired_at IS NULL
           AND d.key IS NOT NULL
           AND d.kind IN ('chat.row', 'chat.mark', 'chat.input', 'chat.request')
           AND dc.seq >= (
               SELECT max(b.seq) FROM document_contents b
               WHERE b.document = d.id AND b.is_base = 1
           )
         ORDER BY d.id ASC, dc.seq ASC",
    )?;
    let mut out = LoadedDocuments {
        rows: Vec::new(),
        marks: BTreeMap::new(),
        inputs: BTreeMap::new(),
        requests: BTreeMap::new(),
    };
    let mut flush = |kind: &str, key: String, base: &str, deltas: &[String]| -> Result<()> {
        match kind {
            "chat.row" => {
                let doc: RowDoc = decode_doc(base, deltas)?;
                out.rows.push((key, doc.kept));
            }
            "chat.mark" => {
                let doc: MarkDoc = decode_doc(base, deltas)?;
                out.marks.insert(key, doc.kept);
            }
            "chat.input" => {
                let doc: InputDoc = decode_doc(base, deltas)?;
                out.inputs.insert(key, doc.kept);
            }
            "chat.request" => {
                let doc: RequestDoc = decode_doc(base, deltas)?;
                out.requests.insert(key, doc.kept);
            }
            _ => {}
        }
        Ok(())
    };

    let mut current: Option<(i64, String, String, String, Vec<String>)> = None;
    let mut query_rows = stmt.query([ROOT_CONVERSATION.0 as i64])?;
    while let Some(row) = query_rows.next()? {
        let doc_id: i64 = row.get(0)?;
        let kind: String = row.get(1)?;
        let key: String = row.get(2)?;
        let is_base: i64 = row.get(3)?;
        let content: String = row.get(4)?;
        if let Some((prev_id, prev_kind, prev_key, prev_base, prev_deltas)) = current.take() {
            if prev_id == doc_id {
                let mut deltas = prev_deltas;
                let mut base = prev_base;
                if is_base != 0 {
                    base = content;
                    deltas.clear();
                } else {
                    deltas.push(content);
                }
                current = Some((prev_id, prev_kind, prev_key, base, deltas));
                continue;
            }
            flush(&prev_kind, prev_key, &prev_base, &prev_deltas)?;
        }
        current = Some((doc_id, kind, key, content, Vec::new()));
    }
    if let Some((_, kind, key, base, deltas)) = current {
        flush(&kind, key, &base, &deltas)?;
    }
    Ok(out)
}

pub(super) fn read_entry(db: &Connection, id: EntryId) -> Result<Option<Row>> {
    let mut stmt = db.prepare_cached("SELECT record FROM entries WHERE id = ?1")?;
    let mut rows = stmt.query([id.0 as i64])?;
    match rows.next()? {
        Some(row) => {
            let record: String = row.get(0)?;
            decode_entry_record(&record)
        }
        None => Ok(None),
    }
}

pub(super) fn batch_entries(db: &Connection, ids: &[EntryId]) -> Result<HashMap<EntryId, Row>> {
    let mut found = HashMap::with_capacity(ids.len());
    if ids.is_empty() {
        return Ok(found);
    }
    for chunk in ids.chunks(SQL_BATCH) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!("SELECT id, record FROM entries WHERE id IN ({placeholders})");
        let mut stmt = db.prepare(&sql)?;
        let params = chunk.iter().map(|id| id.0 as i64);
        let mut rows = stmt.query(params_from_iter(params))?;
        while let Some(row) = rows.next()? {
            let entry_id = EntryId(row.get::<_, i64>(0)? as u64);
            let record: String = row.get(1)?;
            if let Some(entry_row) = decode_entry_record(&record)? {
                found.insert(entry_id, entry_row);
            }
        }
    }
    Ok(found)
}

pub(super) fn batch_row_docs(db: &Connection, keys: &[&str]) -> Result<HashMap<String, Row>> {
    let mut found = HashMap::with_capacity(keys.len());
    if keys.is_empty() {
        return Ok(found);
    }
    for chunk in keys.chunks(SQL_BATCH) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT d.id, d.key, dc.is_base, dc.content
             FROM documents d
             JOIN document_contents dc ON dc.document = d.id
             WHERE d.kind = 'chat.row'
               AND d.scope = 'conversation'
               AND d.owner = ?1
               AND d.retired_at IS NULL
               AND d.key IN ({placeholders})
               AND dc.seq >= (
                   SELECT max(b.seq) FROM document_contents b
                   WHERE b.document = d.id AND b.is_base = 1
               )
             ORDER BY d.id ASC, dc.seq ASC"
        );
        let mut stmt = db.prepare(&sql)?;
        let mut params: Vec<rusqlite::types::Value> = Vec::with_capacity(chunk.len() + 1);
        params.push(rusqlite::types::Value::Integer(ROOT_CONVERSATION.0 as i64));
        for &key in chunk {
            params.push(rusqlite::types::Value::Text(key.to_owned()));
        }
        let mut rows = stmt.query(params_from_iter(params))?;
        let mut current: Option<(i64, String, String, Vec<String>)> = None;
        while let Some(row) = rows.next()? {
            let doc_id: i64 = row.get(0)?;
            let key: String = row.get(1)?;
            let is_base: i64 = row.get(2)?;
            let content: String = row.get(3)?;
            if let Some((prev_id, prev_key, prev_base, prev_deltas)) = current.take() {
                if prev_id == doc_id {
                    let mut deltas = prev_deltas;
                    let mut base = prev_base;
                    if is_base != 0 {
                        base = content;
                        deltas.clear();
                    } else {
                        deltas.push(content);
                    }
                    current = Some((prev_id, prev_key, base, deltas));
                    continue;
                }
                let doc: RowDoc = decode_doc(&prev_base, &prev_deltas)?;
                found.insert(prev_key, doc.kept);
            }
            current = Some((doc_id, key, content, Vec::new()));
        }
        if let Some((_, key, base, deltas)) = current {
            let doc: RowDoc = decode_doc(&base, &deltas)?;
            found.insert(key, doc.kept);
        }
    }
    Ok(found)
}
