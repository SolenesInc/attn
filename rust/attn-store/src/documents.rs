//! What the Garden writes and reads beside its documents. The documents themselves are `attn_rt::docstore`, over
//! `Store::database`.

use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::who::Party;
use attn_rt::bus::Event;
use attn_rt::docstore::{self, Collection, DocStore, Write, Written};

use crate::Store;
use crate::error::{Doing, Result};
use crate::garden_nudges::{SeedWatch, subscribe};
use crate::seed_waits::{WaitEnding, end_seed_wait};
use crate::sql::Sql;

/// The body of a seed that still holds it itself, from before bodies had a collection of their own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InlineSeedBody {
    pub id: String,
    pub body: String,
}

impl Store {
    /// Every write of a document goes through this one, also a write beside other rows (`DocStore::writing`), or a memo
    /// would not hear of it.
    pub fn documents(&self) -> Arc<DocStore> {
        self.0.documents.clone()
    }

    /// Commits the dispatch of a session together with its watch of the seed.
    pub async fn commit_garden_dispatch_writes(
        &self,
        writes: Vec<Write>,
        watch: Option<SeedWatch>,
        now: SystemTime,
    ) -> docstore::Result<Vec<Written>> {
        let (written, _) = self
            .0
            .documents
            .commit_all_with(writes, Vec::new(), now, move |tx| {
                Ok(subscribe(tx, watch.as_slice(), now)?)
            })
            .await?;
        Ok(written)
    }

    /// The seed has a new tender, so a wait that another one set ends.
    pub async fn commit_garden_dispatch_writes_with_events(
        &self,
        writes: Vec<Write>,
        seed: &str,
        tender: Option<Party>,
        watches: Vec<SeedWatch>,
        events: Vec<Event>,
        now: SystemTime,
    ) -> docstore::Result<(Vec<Written>, Vec<i64>)> {
        let seed = seed.to_string();
        self.0
            .documents
            .commit_all_with(writes, events, now, move |tx| {
                end_seed_wait(tx, &seed, &WaitEnding::by_new_tender(tender, now))?;
                Ok(subscribe(tx, &watches, now)?)
            })
            .await
    }

    pub async fn read_inline_seed_bodies(&self, seeds: &Collection) -> Result<Vec<InlineSeedBody>> {
        let query = format!(
            "SELECT id, json_extract(body, '$.body') FROM {} WHERE json_type(body, '$.body') = 'text' AND json_extract(body, '$.body') <> ''",
            seeds.table()
        );
        self.0
            .unlocked_read(move |home| {
                let inline = |row: &rusqlite::Row| {
                    Ok(InlineSeedBody {
                        id: row.get(0)?,
                        body: row.get(1)?,
                    })
                };
                home.all(&query, [], inline)
                    .doing(|| "store: reading inline seed bodies")
            })
            .await
    }
}
