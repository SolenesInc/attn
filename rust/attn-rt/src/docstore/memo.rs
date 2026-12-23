use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::Mutex;

use super::rows::Collection;
use super::{DocError, DocStore, Result};

/// How many written ids a table keeps for refreshing a memo instead of reading it again. Go's receipt: the largest plot
/// (81 children) and the busiest minute of seed writes (94) on a 2,520-seed garden, 2026-11-01, fit many times over. A
/// memo further behind reads the collection again.
const RECENT_WRITES: usize = 1024;

/// How often each table was written, and which documents lately.
#[derive(Default)]
pub(super) struct Writes {
    by_table: Mutex<HashMap<String, TableWrites>>,
    fenced: AtomicBool,
}

#[derive(Default)]
struct TableWrites {
    writes: u64,
    recent: Vec<String>,
}

#[derive(Clone)]
struct Generation {
    of: Arc<Writes>,
    table: String,
    writes: u64,
}

impl PartialEq for Generation {
    fn eq(&self, other: &Generation) -> bool {
        self.same_table(other) && self.writes == other.writes
    }
}

impl Generation {
    fn same_table(&self, other: &Generation) -> bool {
        Arc::ptr_eq(&self.of, &other.of) && self.table == other.table
    }
}

impl Writes {
    pub fn check_open(&self) -> Result<()> {
        if self.fenced.load(Ordering::Acquire) {
            return Err(DocError::Fenced);
        }
        Ok(())
    }

    pub fn fence(&self, fenced: bool) {
        self.fenced.store(fenced, Ordering::Release);
    }

    /// Counted before the commit and under the database's lock, so a memo that takes the lock sees both or neither. A
    /// write that is rolled back counts too, and costs one refresh.
    pub fn count(&self, table: &str, id: &str) {
        let mut tables = self.by_table.lock();
        let table = tables.entry(table.into()).or_default();
        table.writes += 1;
        table.recent.push(id.into());
        let past = table.recent.len().saturating_sub(RECENT_WRITES);
        table.recent.drain(..past);
    }

    /// Every memo of the table reads it again.
    pub fn reset(&self, table: &str) {
        let mut tables = self.by_table.lock();
        let table = tables.entry(table.into()).or_default();
        table.writes += 1;
        table.recent.clear();
    }

    fn generation(self: &Arc<Self>, table: &str) -> Generation {
        let mut tables = self.by_table.lock();
        Generation {
            of: self.clone(),
            table: table.into(),
            writes: tables.entry(table.into()).or_default().writes,
        }
    }

    /// The documents written since, or None when they are no longer known.
    fn written_since(&self, before: &Generation) -> Option<Vec<String>> {
        let tables = self.by_table.lock();
        let table = tables.get(&before.table)?;
        let behind = usize::try_from(table.writes - before.writes).ok()?;
        let from = table.recent.len().checked_sub(behind)?;
        Some(table.recent[from..].to_vec())
    }
}

/// A value made of a whole collection, kept until a document of it is written.
pub struct DocumentsMemo<T>(tokio::sync::Mutex<Option<(Generation, T)>>);

impl<T> Default for DocumentsMemo<T> {
    fn default() -> Self {
        DocumentsMemo(Default::default())
    }
}

impl DocStore {
    /// The value for the collection as it is now, never older than a write that had returned. One caller at a time makes
    /// it: `refresh` gets the ids written since the kept one, and `read` makes it from nothing.
    pub async fn remember<T, R, F>(
        &self,
        memo: &DocumentsMemo<T>,
        of: &Collection,
        read: impl Fn() -> R,
        refresh: impl Fn(T, Vec<String>) -> F,
    ) -> Result<T>
    where
        T: Clone,
        R: Future<Output = Result<T>>,
        F: Future<Output = Result<T>>,
    {
        let mut kept = memo.0.lock().await;
        loop {
            let writes = self.writing().writes;
            let before = kept.as_ref().map(|(before, _)| before.clone());
            let table = of.table.clone();
            let look = move |_: &rusqlite::Transaction| {
                let now = writes.generation(&table);
                let before = before.filter(|before| before.same_table(&now));
                let written = before.and_then(|before| writes.written_since(&before));
                Ok::<_, DocError>((now, written))
            };
            let (now, written) = self.db.read(look).await?;
            let value = match (&*kept, written) {
                (Some((before, value)), _) if *before == now => return Ok(value.clone()),
                (Some((_, value)), Some(written)) => refresh(value.clone(), written).await?,
                _ => read().await?,
            };
            *kept = Some((now, value));
        }
    }
}
