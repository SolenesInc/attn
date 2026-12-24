use std::collections::BTreeMap;
use std::sync::Arc;

use attn_protocol::PR;
use attn_rt::CancelCtx;
use parking_lot::RwLock;

use crate::Result;
use crate::error::Error;
use crate::github::client::{Client, LogFunc, resolve_api_url};

/// A client for each host.
#[derive(Default)]
pub struct ClientRegistry {
    clients: RwLock<BTreeMap<String, Arc<Client>>>,
}

impl ClientRegistry {
    /// Keeps the client of the host, with what it knows of its limits, unless its address or token is another.
    pub fn ensure(
        &self,
        stop_pacing: &CancelCtx,
        logf: &LogFunc,
        host: &str,
        api_url: &str,
        token: &str,
    ) -> Result<()> {
        let mut clients = self.clients.write();
        let current = clients.get(host);
        if current.is_some_and(|client| client.serves(&resolve_api_url(host, api_url), token)) {
            return Ok(());
        }
        let client = Client::new(stop_pacing, logf.clone(), host, api_url, token)?;
        clients.insert(host.into(), Arc::new(client));
        Ok(())
    }

    pub fn remove(&self, host: &str) {
        self.clients.write().remove(host);
    }

    pub fn get(&self, host: &str) -> Option<Arc<Client>> {
        self.clients.read().get(host).cloned()
    }

    pub fn hosts(&self) -> Vec<String> {
        self.clients.read().keys().cloned().collect()
    }

    /// The pull requests of the hosts that answered, and the first error of one that did not.
    pub async fn fetch_all_prs(&self) -> (Vec<PR>, Option<Error>) {
        let clients = self.clients.read().clone();
        let (mut all, mut failed) = (Vec::new(), None);
        for (host, client) in clients {
            match client.fetch_all().await {
                Ok(prs) => all.extend(prs),
                Err(err) if failed.is_none() => {
                    failed = Some(err.within(&format!("fetch PRs for {host}")));
                }
                Err(_) => {}
            }
        }
        (all, failed)
    }
}
