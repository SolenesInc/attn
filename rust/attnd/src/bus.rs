use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};

use attn_rt::{BoxFuture, pausepoint};
use tokio::sync::Mutex;

use crate::pausepoints;
use crate::store::{BusEvent, Result, Store};

const DEFAULT_BATCH_SIZE: usize = 200;

type Subscriber = Box<dyn Fn(BusEvent) -> BoxFuture<()> + Send + Sync>;

/// The part of Go's bus the slice runs: the log, the announce mark and the subscribers told in log order. It has no
/// durable consumer, because every one of Go's belongs to a feature outside the slice.
pub struct Bus {
    store: Arc<Store>,
    publishing: Mutex<()>,
    announced: AtomicI64,
    subscriber: OnceLock<Subscriber>,
    logf: Arc<dyn Fn(String) + Send + Sync>,
}

impl Bus {
    pub async fn start(store: Arc<Store>, logf: Arc<dyn Fn(String) + Send + Sync>) -> Result<Bus> {
        let (_, head) = store.bounds().await?;
        Ok(Bus {
            store,
            publishing: Mutex::new(()),
            announced: AtomicI64::new(head),
            subscriber: OnceLock::new(),
            logf,
        })
    }

    pub fn subscribe(&self, subscriber: Subscriber) {
        let _ = self.subscriber.set(subscriber);
    }

    pub async fn publish(&self, events: Vec<BusEvent>) {
        let _publishing = self.publishing.lock().await;
        let names = events
            .iter()
            .map(|event| event.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        if let Err(err) = self.store.append(events).await {
            return (self.logf)(format!("bus: appending {names}: {err}"));
        }
        self.announce_locked().await;
    }

    /// Tells the subscribers what store writes committed together with their own change.
    pub async fn announce(&self) {
        pausepoint::at(pausepoints::BUS_ANNOUNCE).await;
        let _publishing = self.publishing.lock().await;
        self.announce_locked().await;
    }

    async fn announce_locked(&self) {
        loop {
            let announced = self.announced.load(Ordering::Acquire);
            let events = match self.store.since(announced, DEFAULT_BATCH_SIZE).await {
                Ok(events) => events,
                Err(err) => {
                    return (self.logf)(format!(
                        "bus: reading the log forward from seq {announced} to announce: {err}"
                    ));
                }
            };
            let read = events.len();
            for event in events {
                let seq = event.seq;
                if let Some(subscriber) = self.subscriber.get() {
                    subscriber(event).await;
                }
                self.announced.store(seq, Ordering::Release);
            }
            if read < DEFAULT_BATCH_SIZE {
                return;
            }
        }
    }

    pub async fn status(&self) -> Result<serde_json::Value> {
        let (earliest, head) = self.store.bounds().await?;
        let (producers, rows, bytes) = self.store.bus_rows().await?;
        Ok(
            serde_json::json!({"head": head, "earliest": earliest, "rows": rows, "bytes": bytes, "producers": producers, "consumers": [], "health": []}),
        )
    }
}
