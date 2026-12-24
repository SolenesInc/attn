use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use parking_lot::Mutex;
use serde::Deserialize;
use tokio::sync::Notify;

use super::rows::rounded;
use super::{
    CHANGED, COLLECTION_REDECLARED, COLLECTION_REMOVED, DocStore, Document, Query, QueryRead,
    Result,
};
use crate::bus::{Bus, Event, Logf, Subscription};
use crate::golang::{self, quote};

// Go's own number: one frame, unmeasured there too.
const SLOW_FAN_OUT: Duration = Duration::from_millis(16);

#[derive(Default)]
pub(super) struct LiveQueries(Mutex<Open>);

#[derive(Default)]
struct Open {
    next: u64,
    by_id: HashMap<u64, Arc<Waiting>>,
}

struct Waiting {
    target: String,
    wake: Notify,
    /// How many live queries the last write to this collection woke.
    siblings: AtomicU32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Target {
    namespace: String,
    collection: String,
}

impl LiveQueries {
    fn wake(&self, event: &Event, logf: &Logf) {
        let target: Target = match event.decode() {
            Ok(target) => target,
            Err(err) => {
                return logf(format!(
                    "bus: decoding {} payload for {}: {err}",
                    event.name, event.subject
                ));
            }
        };
        let target = format!("{}/{}", target.namespace, target.collection);
        let open = self.0.lock();
        let woken = || open.by_id.values().filter(|live| live.target == target);
        let siblings = woken().count() as u32;
        for live in woken() {
            live.siblings.store(siblings, Ordering::Relaxed);
            live.wake.notify_one();
        }
    }
}

/// A query that is asked again each time its collection changes. Dropping it ends it.
pub struct LiveQuery {
    docs: Arc<DocStore>,
    query: Query,
    id: u64,
    waiting: Arc<Waiting>,
    held: HashMap<String, i64>,
    delivered: i64,
}

/// The window of a live query: the ids in order, and the documents the reader does not hold at this revision.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    pub number: i64,
    pub as_of_seq: i64,
    pub order: Vec<String>,
    pub upsert: Vec<Document>,
}

impl DocStore {
    /// Wakes live queries for as long as the subscription is kept.
    pub fn listen(&self, bus: &Bus) -> Subscription {
        let (live, logf) = (self.live.clone(), self.logf.clone());
        let names = [CHANGED, COLLECTION_REMOVED, COLLECTION_REDECLARED];
        bus.subscribe(names.into(), move |event| {
            live.wake(&event, &logf);
            async {}
        })
    }

    /// `held` is what the reader has from before, by id and revision.
    pub fn watch(self: &Arc<Self>, query: Query, held: HashMap<String, i64>) -> Result<LiveQuery> {
        if !query.after.is_empty() {
            return Err(query.refused(format!("cannot subscribe with the after cursor {}: a live query is a window and a cursor is a walk, so the document the cursor names moves out from under the subscription. Set a limit instead and render each delivery's window; a delivery already carries only what changed", quote(&query.after))));
        }
        let waiting = Arc::new(Waiting {
            target: query.target(),
            wake: Notify::new(),
            siblings: AtomicU32::new(0),
        });
        let id = {
            let mut open = self.live.0.lock();
            open.next += 1;
            let id = open.next;
            open.by_id.insert(id, waiting.clone());
            id
        };
        Ok(LiveQuery {
            docs: self.clone(),
            query,
            id,
            waiting,
            held,
            delivered: 0,
        })
    }

    pub fn live_queries(&self) -> usize {
        self.live.0.lock().by_id.len()
    }
}

impl Drop for LiveQuery {
    fn drop(&mut self) {
        self.docs.live.0.lock().by_id.remove(&self.id);
    }
}

impl LiveQuery {
    /// The window as it is, the first time at once and then after each change. Changes that come while the reader is busy
    /// make one delivery. An error ends the query. Not cancel safe: dropping it can lose a wake, so drop the query too.
    pub async fn next(&mut self) -> Result<Delivery> {
        if self.delivered > 0 {
            self.waiting.wake.notified().await;
        }
        let (read, took) = self.docs.timed_query(self.query.clone()).await?;
        self.log_slow(&read, took).await;
        self.delivered += 1;
        let mut delivery = Delivery {
            number: self.delivered,
            as_of_seq: read.as_of_seq,
            order: Vec::with_capacity(read.documents.len()),
            upsert: Vec::new(),
        };
        let before = std::mem::take(&mut self.held);
        for document in read.documents {
            delivery.order.push(document.id.clone());
            self.held.insert(document.id.clone(), document.rev);
            if before.get(&document.id) != Some(&document.rev) {
                delivery.upsert.push(document);
            }
        }
        Ok(delivery)
    }

    pub fn delivered(&self) -> bool {
        self.delivered > 0
    }

    async fn log_slow(&self, read: &QueryRead, took: Duration) {
        let live = self.waiting.siblings.load(Ordering::Relaxed).max(1);
        let a_write = took * live;
        if a_write >= SLOW_FAN_OUT {
            (self.docs.logf)(format!(
                "docstore: {} live query took {} over {} documents; {live} subscription(s) make one write to this collection cost about {} (slow past {})",
                self.query.target(),
                rounded(took),
                self.docs.count(&read.collection).await.unwrap_or(-1),
                rounded(a_write),
                golang::duration_string(SLOW_FAN_OUT)
            ));
        }
    }
}
