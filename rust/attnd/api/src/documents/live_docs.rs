use std::collections::HashMap;
use std::sync::Arc;

use attn_documents::livedoc::Collab;

use crate::prelude::*;
use attnd_macros::methods;
use attnd_state::daemon::Daemon;
use attnd_state::daemon::websocket::WsClient;
use attnd_state::documents::doc_backing::DocBacking;
use attnd_state::documents::live_doc::{Actor, Borrowed};
use attnd_state::documents::live_docs::{CollabEntry, LiveDocs, Registry};

#[methods]
impl Registry {
    fn touch_collab(&mut self, key: &str) {
        self.collab_generation += 1;
        if !self.collabs_hydrated {
            self.collab_touched.insert(key.to_owned());
        }
    }
}

#[methods]
impl LiveDocs {
    pub fn count(&self) -> usize {
        self.registry.lock().by_id.len()
    }

    pub fn members(&self, id: &str) -> HashMap<String, Arc<WsClient>> {
        let registry = self.registry.lock();
        let open = registry.by_id.get(id);
        open.map(|open| open.members.clone()).unwrap_or_default()
    }

    pub fn set_collab(&self, backing: &DocBacking, collab: Option<&Collab>) {
        let mut registry = self.registry.lock();
        let key = backing.key();
        registry.touch_collab(&key);
        match collab.filter(|collab| collab.active) {
            Some(collab) => {
                let entry = CollabEntry {
                    backing: backing.clone(),
                    collab: collab.clone(),
                };
                registry.collabs.insert(key, entry);
            }
            None => drop(registry.collabs.remove(&key)),
        }
    }
}

#[methods]
impl Daemon {
    /// Runs the work in the document if it is open and could be loaded.
    pub async fn with_open_live_doc<T: Send + 'static>(
        self: &Arc<Self>,
        backing: &DocBacking,
        work: impl for<'a> FnOnce(&'a mut Actor) -> Borrowed<'a, T> + Send + 'static,
    ) -> Option<T> {
        let (doc, holder) = self.acquire_live_doc(backing, None, false).await?;
        let done = doc
            .call(|actor| {
                Box::pin(async move {
                    match actor.load_error() {
                        None => Some(work(actor).await),
                        Some(_) => None,
                    }
                })
            })
            .await;
        self.release_live_doc(&doc, holder).await;
        done.flatten()
    }
}
