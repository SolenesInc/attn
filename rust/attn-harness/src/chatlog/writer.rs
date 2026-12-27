//! Where each part of a chat is in its session. A row of the chat log is a JSON object by the names of its columns.
//!
//! What is one for the chat, and each row that can still change, is a document. A row of the timeline becomes an entry when its
//! run has ended. An entry never changes, so a later change to the row is a new entry with the row's id, and the newest counts.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use attn_rt::golang;
use attnx_kernel::{
    Document, DocumentQuery, EntryId, EntryQuery, History, LatestFork, NewEntry, Place, Point,
    ROOT_CONVERSATION, ScanOrder, Scope, Session, SessionError, delta,
};
use parking_lot::Mutex;
use rusqlite::hooks::Action;
use rusqlite::types::ValueRef;
use rusqlite::{Connection, ToSql, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::{Kind, Result};

pub type Row = Map<String, Value>;

/// The rows of a chat, by the table that has them in the log.
pub type Rows = BTreeMap<String, Vec<Row>>;

/// The tables whose rows for one chat are few, with what they are sorted by.
const SMALL_TABLES: [(&str, &str); 6] = [
    ("outbox", "seq"),
    ("waiting", "rpc_id"),
    ("held", "rowid"),
    ("harness_session", "harness"),
    ("session_mark", "entry"),
    ("aside_session", "go_back, harness"),
];
const MAPPER_STATE: &str = "journal_state";

macro_rules! documents {
    ($($(#[$meta:meta])* $name:ident($value:ty) = $kind:literal, $of:ty, $key:expr;)*) => {$(
        $(#[$meta])*
        #[derive(Default, Serialize, Deserialize)]
        #[serde(transparent)]
        struct $name($value);

        impl Document for $name {
            const KIND: &'static str = $kind;
            const VERSION: u32 = 1;
            type Of = $of;

            fn place(of: $of) -> Place {
                let history = History::Latest(LatestFork::Initial);
                let place = Place::conversation(ROOT_CONVERSATION, history);
                let key: fn($of) -> Option<String> = $key;
                match key(of) {
                    Some(key) => place.member(key),
                    None => place,
                }
            }

            /// The kernel's changes to a value are smaller only for text that grows at its end, which JSON in a column does not.
            fn checkpoint(&self, _: &[delta::Op], _: usize) -> bool {
                true
            }
        }
    )*};
}

documents! {
    /// The chat's own row, with the position of its last change.
    Head(Row) = "chat.head", (), |()| None;
    MapperState(Row) = "chat.mapper", (), |()| None;
    /// A row of the timeline that is no entry yet, by its id.
    OpenRow(Row) = "chat.open", String, Some;
    InputRow(Row) = "chat.input", String, Some;
    /// All rows of a small table, by its name.
    Table(BTreeMap<String, Vec<Row>>) = "chat.table", String, Some;
}

/// The rows that the open transaction wrote or deleted, by table and rowid.
pub(super) type Touched = Arc<Mutex<BTreeSet<(String, i64)>>>;

pub(super) fn track(db: &mut Connection) -> Result<Touched> {
    let touched = Touched::default();
    let to = touched.clone();
    db.update_hook(Some(move |_: Action, _: &str, table: &str, row| {
        to.lock().insert((table.into(), row));
    }))?;
    Ok(touched)
}

fn from_sql(value: ValueRef) -> Result<Value> {
    Ok(match value {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(number) => number.into(),
        ValueRef::Text(text) | ValueRef::Blob(text) => golang::tolerant_text(text).into(),
        ValueRef::Real(_) => return Err("the chat log has no real numbers".into()),
    })
}

fn rows(db: &Connection, query: &str, args: &[&dyn ToSql]) -> Result<Vec<Row>> {
    let mut query = db.prepare_cached(query)?;
    let names: Vec<String> = query.column_names().map(ToString::to_string).collect();
    let mut found = query.query(args)?;
    let mut rows = Vec::new();
    while let Some(row) = found.next()? {
        let columns = names.iter().enumerate();
        let columns = columns.filter(|(_, name)| *name != "chat");
        let row = columns.map(|(at, name)| Ok((name.clone(), from_sql(row.get_ref(at)?)?)));
        rows.push(row.collect::<Result<Row>>()?);
    }
    Ok(rows)
}

fn text_of(row: &Row, column: &str) -> String {
    row[column].as_str().unwrap_or_default().into()
}

fn number_of(row: &Row, column: &str) -> i64 {
    row[column].as_i64().unwrap_or_default()
}

/// What one transaction changed, as whole rows.
pub(super) struct Changes {
    head: Row,
    entries: Vec<Row>,
    inputs: Vec<Row>,
    tables: Rows,
}

impl Changes {
    pub(super) fn touched(tx: &Transaction, chat: &str, touched: &Touched) -> Result<Changes> {
        let touched = std::mem::take(&mut *touched.lock());
        let of = |table: &str| -> Result<Vec<Row>> {
            let query = format!("SELECT * FROM {table} WHERE rowid = ? AND chat = ?");
            let here = touched.iter().filter(|(changed, _)| changed == table);
            let found = here.map(|(_, row)| rows(tx, &query, &[row, &chat]));
            Ok(found.collect::<Result<Vec<_>>>()?.concat())
        };
        let is_touched = |table: &str| touched.iter().any(|(changed, _)| changed == table);
        Changes::read(tx, chat, of("entry")?, of("input")?, is_touched)
    }

    pub(super) fn whole(tx: &Transaction, chat: &str) -> Result<Changes> {
        let of = |table: &str| {
            let query = format!("SELECT * FROM {table} WHERE chat = ?");
            rows(tx, &query, &[&chat])
        };
        Changes::read(tx, chat, of("entry")?, of("input")?, |_| true)
    }

    fn read(
        tx: &Transaction,
        chat: &str,
        mut entries: Vec<Row>,
        mut inputs: Vec<Row>,
        has: impl Fn(&str) -> bool,
    ) -> Result<Changes> {
        let head = rows(tx, "SELECT * FROM chat WHERE id = ?", &[&chat])?;
        for rows in [&mut entries, &mut inputs] {
            rows.sort_by_key(|row| number_of(row, "seq"));
        }
        let small = SMALL_TABLES.iter().filter(|(table, _)| has(table));
        let tables = small.map(|(table, order)| {
            let query = format!("SELECT * FROM {table} WHERE chat = ? ORDER BY {order}");
            Ok((table.to_string(), rows(tx, &query, &[&chat])?))
        });
        Ok(Changes {
            head: head.into_iter().next().unwrap_or_default(),
            entries,
            inputs,
            tables: tables.collect::<Result<_>>()?,
        })
    }

    fn position(&self) -> i64 {
        number_of(&self.head, "position")
    }

    pub(super) fn into_rows(self) -> Rows {
        let mut all = self.tables;
        all.insert("chat".into(), vec![self.head]);
        all.insert("entry".into(), self.entries);
        all.insert("input".into(), self.inputs);
        all
    }
}

/// Where the newest form of a timeline row is.
enum Held {
    /// In a document. The number is the row's place in the timeline.
    Open(i64),
    Entry(EntryId),
}

/// A chat's session, with what its records do not tell by a key: the kernel finds an entry only by its number.
pub(super) struct Kept {
    session: Session,
    position: i64,
    timeline: HashMap<String, Held>,
}

// pi-durable reads as many at a time.
const PAGE: usize = 256;

impl Kept {
    pub(super) async fn load(session: Session) -> Result<Kept, SessionError> {
        let head = session.snapshot::<Head>(()).await?;
        let mut timeline = HashMap::new();
        let query = EntryQuery {
            conversation: ROOT_CONVERSATION,
            oldest: None,
            newest: None,
            order: Some(ScanOrder::Ascending),
        };
        let mut cursor = None;
        loop {
            let page = session.read(|records| records.scan_entries(query, PAGE, cursor));
            let page = page.await?;
            for entry in page.items {
                if let Some(Value::Object(row)) = entry.data {
                    timeline.insert(text_of(&row, "id"), Held::Entry(entry.id));
                }
            }
            cursor = page.next;
            if cursor.is_none() {
                break;
            }
        }
        for id in keys::<OpenRow>(&session).await? {
            if let Some(OpenRow(row)) = session.snapshot::<OpenRow>(id.clone()).await? {
                timeline.insert(id, Held::Open(number_of(&row, "seq")));
            }
        }
        Ok(Kept {
            session,
            position: head.map_or(0, |Head(row)| number_of(&row, "position")),
            timeline,
        })
    }

    /// Whether the changes are those right after the last ones that it took.
    pub(super) fn continues_in(&self, changes: &Changes) -> bool {
        changes.position() == self.position + 1
    }

    /// Takes the changes in one commit. After an error it no longer knows what is stored.
    pub(super) async fn keep(&mut self, changes: Changes) -> Result<(), SessionError> {
        let position = changes.position();
        let timeline = &mut self.timeline;
        let keep = async |tx: &mut attnx_kernel::Tx<'_>| {
            let ends = changes.entries.iter();
            let ends = ends.filter(|row| text_of(row, "kind") == Kind::End.to_string());
            let ended = ends.map(|row| number_of(row, "seq")).max();
            let has_ended = |seq: i64| ended.is_some_and(|ended| seq <= ended);
            let mut closing = BTreeMap::new();
            for row in changes.entries {
                let (id, seq) = (text_of(&row, "id"), number_of(&row, "seq"));
                let is_entry = matches!(timeline.get(&id), Some(Held::Entry(_)));
                if is_entry || has_ended(seq) {
                    closing.insert((seq, id), row);
                } else {
                    tx.doc::<OpenRow>(id.clone(), OpenRow::default).await?.0 = row;
                    timeline.insert(id, Held::Open(seq));
                }
            }
            for (id, held) in &*timeline {
                let Held::Open(seq) = held else { continue };
                if !has_ended(*seq) {
                    continue;
                }
                let stored = tx.existing_doc::<OpenRow>(id.clone()).await?;
                if let Some(OpenRow(row)) = stored {
                    let row = std::mem::take(row);
                    closing.entry((*seq, id.clone())).or_insert(row);
                }
                tx.retire_doc::<OpenRow>(id.clone()).await?;
            }
            for ((_, id), row) in closing {
                let entry = NewEntry {
                    kind: format!("chat.{}", text_of(&row, "kind")),
                    data: Some(row.into()),
                    ..NewEntry::default()
                };
                let entry = tx.append_entry(ROOT_CONVERSATION, entry).await?;
                timeline.insert(id, Held::Entry(entry));
            }
            for row in changes.inputs {
                let id = text_of(&row, "id");
                tx.doc::<InputRow>(id, InputRow::default).await?.0 = row;
            }
            for (table, rows) in changes.tables {
                let kept = tx.doc::<Table>(table.clone(), Table::default).await?;
                kept.0.insert(table, rows);
            }
            let mut head = changes.head;
            let state = head.remove(MAPPER_STATE).unwrap_or_default();
            let state = Row::from_iter([(MAPPER_STATE.to_string(), state)]);
            tx.doc::<MapperState>((), MapperState::default).await?.0 = state;
            tx.doc::<Head>((), Head::default).await?.0 = head;
            Ok::<_, SessionError>(())
        };
        self.session.commit(keep).await?;
        self.position = position;
        Ok(())
    }

    /// Every row that it has, sorted as the rows of a whole chat are.
    pub(super) async fn rows(&self) -> Result<Rows, SessionError> {
        let session = &self.session;
        let mut all = Rows::new();
        for (table, _) in SMALL_TABLES {
            let kept = session.snapshot::<Table>(table.into()).await?;
            let rows = kept.and_then(|Table(mut kept)| kept.remove(table));
            all.insert(table.into(), rows.unwrap_or_default());
        }
        let mut chat = Row::new();
        if let Some(Head(row)) = session.snapshot::<Head>(()).await? {
            chat.extend(row);
        }
        if let Some(MapperState(row)) = session.snapshot::<MapperState>(()).await? {
            chat.extend(row);
        }
        all.insert("chat".into(), vec![chat]);
        let mut inputs = Vec::new();
        for id in keys::<InputRow>(session).await? {
            let input = session.snapshot::<InputRow>(id).await?;
            inputs.extend(input.map(|InputRow(row)| row));
        }
        let mut entries = Vec::new();
        for (id, held) in &self.timeline {
            let row = match held {
                Held::Open(_) => {
                    let row = session.snapshot::<OpenRow>(id.clone()).await?;
                    row.map(|OpenRow(row)| row)
                }
                Held::Entry(entry) => {
                    let entry = session.read(|records| records.entry(*entry)).await?;
                    match entry.and_then(|stored| stored.entry.data) {
                        Some(Value::Object(row)) => Some(row),
                        _ => None,
                    }
                }
            };
            entries.extend(row);
        }
        for rows in [&mut entries, &mut inputs] {
            rows.sort_by_key(|row| number_of(row, "seq"));
        }
        all.insert("input".into(), inputs);
        all.insert("entry".into(), entries);
        Ok(all)
    }

    pub(super) async fn close(&self) -> Result<(), SessionError> {
        self.session.close().await
    }
}

/// The keys of every document of the kind.
async fn keys<T: Document>(session: &Session) -> Result<Vec<String>, SessionError> {
    let query = DocumentQuery {
        scope: Scope::Conversation {
            conversation_id: ROOT_CONVERSATION,
        },
        at: Point::Current,
        kind: Some(T::KIND.into()),
    };
    let mut keys = Vec::new();
    let mut cursor = None;
    loop {
        let page = session.read(|records| records.scan_documents(query.clone(), PAGE, cursor));
        let page = page.await?;
        let found = page.items.into_iter();
        keys.extend(found.filter_map(|record| record.document.key));
        cursor = page.next;
        if cursor.is_none() {
            return Ok(keys);
        }
    }
}
