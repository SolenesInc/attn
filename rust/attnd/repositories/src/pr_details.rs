use std::sync::Arc;
use std::time::SystemTime;

use attn_foundation::protocol::HEAT_HOT_INTERVAL;
use attn_git::github::Client;
use attn_git::{Error, Result};
use attn_rt::bus::Event;
use attn_store::{PRDetails, Store};

use crate::ws_pr::PR_DETAILS_CHANGED;
use attnd_macros::methods;
use attnd_state::repositories::pr_details::{LaunchFetch, PrDetailFetches};

pub struct PrDetailFetch<'a> {
    all: &'a PrDetailFetches,
    id: &'a str,
    started: u64,
    accepted: Arc<tokio::sync::Mutex<u64>>,
}

#[methods]
impl PrDetailFetches {
    pub fn begin<'a>(&'a self, id: &'a str) -> PrDetailFetch<'a> {
        let mut fetches = self.0.lock();
        fetches.started += 1;
        let started = fetches.started;
        let overlap = fetches.overlaps.entry(id.to_string()).or_default();
        overlap.active += 1;
        PrDetailFetch {
            all: self,
            id,
            started,
            accepted: overlap.accepted.clone(),
        }
    }
}

impl PrDetailFetch<'_> {
    /// Whether the read changed what is stored.
    pub async fn accept_unless_superseded(
        &self,
        apply: impl Future<Output = Result<bool>>,
    ) -> Result<bool> {
        let mut accepted = self.accepted.lock().await;
        if self.started < *accepted {
            return Ok(false);
        }
        let changed = apply.await?;
        *accepted = self.started;
        Ok(changed)
    }
}

impl Drop for PrDetailFetch<'_> {
    fn drop(&mut self) {
        let mut fetches = self.all.0.lock();
        if let Some(overlap) = fetches.overlaps.get_mut(self.id) {
            overlap.active -= 1;
            if overlap.active == 0 {
                fetches.overlaps.remove(self.id);
            }
        }
    }
}

/// Whether what is stored of the pull request changed.
pub async fn fetch_pr_details(
    fetches: &PrDetailFetches,
    store: &Store,
    client: &Client,
    id: &str,
    repo: &str,
    number: i64,
) -> Result<bool> {
    let fetch = fetches.begin(id);
    let details = client.fetch_pr_details(repo, number).await?;
    let found = PRDetails {
        mergeable: details.mergeable,
        mergeable_state: details.mergeable_state,
        ci_status: details.ci_status,
        review_status: details.review_status,
        head_sha: details.head_sha,
        head_branch: details.head_branch,
    };
    let apply = async {
        let stored = store
            .update_pr_details(id, found, vec![Event::new(PR_DETAILS_CHANGED, id)])
            .await;
        stored.map_err(|err| Error::new(err.to_string()))
    };
    fetch.accept_unless_superseded(apply).await
}

/// A read that goes on. Dropped before its end, it lets the next start read again.
pub struct LaunchRead<'a>(&'a LaunchFetch);

#[methods]
impl LaunchFetch {
    pub fn forget(&self) {
        self.0.lock().finished_at = None;
    }

    /// None while one runs or the last one is fresh.
    pub fn begin(&self, now: SystemTime) -> Option<LaunchRead<'_>> {
        let mut launch = self.0.lock();
        let fresh = launch
            .finished_at
            .is_some_and(|at| now.duration_since(at).unwrap_or_default() < HEAT_HOT_INTERVAL);
        if launch.running || fresh {
            return None;
        }
        launch.running = true;
        Some(LaunchRead(self))
    }
}

impl LaunchRead<'_> {
    pub fn asked_every_pr(self, now: SystemTime) {
        self.0.0.lock().finished_at = Some(now);
    }
}

impl Drop for LaunchRead<'_> {
    fn drop(&mut self) {
        self.0.0.lock().running = false;
    }
}
